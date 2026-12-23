use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, HashMap},
    net::IpAddr,
    ops::AddAssign,
    path::{Path, PathBuf},
};

use serde::Serialize;

use crate::{
    cause::{self, Cause, Subject},
    evidence::Evidence,
    geo::Geo,
    identity::{Owner, visible},
    nettop::{Endpoint, Row},
    notice::Notices,
};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Traffic {
    pub down: u64,
    pub up: u64,
}

impl Traffic {
    fn saturating_sub(self, other: Self) -> Self {
        Self {
            down: self.down.saturating_sub(other.down),
            up: self.up.saturating_sub(other.up),
        }
    }
}

impl AddAssign for Traffic {
    fn add_assign(&mut self, other: Self) {
        self.down += other.down;
        self.up += other.up;
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Route {
    remote: Option<Endpoint>,
    uses_vpn: bool,
}

#[derive(Default)]
struct Group {
    traffic: Traffic,
    processes: BTreeMap<i32, String>,
    executable: Option<PathBuf>,
    routes: HashMap<Route, Traffic>,
}

impl Group {
    fn record(&mut self, row: &Row, is_baseline: bool) {
        let mut unexplained = row.traffic;
        for connection in &row.connections {
            unexplained = unexplained.saturating_sub(connection.traffic);
            let route = Route {
                remote: connection.remote,
                uses_vpn: connection.uses_vpn,
            };
            let total = self.routes.entry(route).or_default();
            if !is_baseline {
                *total += connection.traffic;
            }
        }
        if is_baseline {
            return;
        }
        self.traffic += row.traffic;
        if unexplained != Traffic::default() {
            let route = Route {
                remote: None,
                uses_vpn: false,
            };
            *self.routes.entry(route).or_default() += unexplained;
        }
    }
}

#[derive(Default)]
struct AppGroup {
    own: Group,
    tools: BTreeMap<String, Group>,
}

#[derive(Default)]
pub struct Usage {
    seconds: u64,
    has_baseline: bool,
    apps: BTreeMap<String, AppGroup>,
    vpns: BTreeSet<String>,
}

#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Report {
    pub apps: Vec<App>,
    pub active_vpns: Vec<String>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct App {
    pub name: String,
    pub pids: Vec<i32>,
    pub processes: Vec<String>,
    pub executable: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cause: Option<Cause>,
    pub worth_a_look: Vec<String>,
    #[serde(skip)]
    pub program: Option<PathBuf>,
    #[serde(flatten)]
    pub rate: Rate,
    pub countries: Vec<String>,
    pub destinations: Vec<Destination>,
    pub tools: Vec<Tool>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Tool {
    pub name: String,
    pub pids: Vec<i32>,
    pub processes: Vec<String>,
    pub executable: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cause: Option<Cause>,
    pub worth_a_look: Vec<String>,
    #[serde(skip)]
    pub program: Option<PathBuf>,
    #[serde(flatten)]
    pub rate: Rate,
    pub countries: Vec<String>,
    pub destinations: Vec<Destination>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Rate {
    pub down_bytes_per_second: u64,
    pub up_bytes_per_second: u64,
}

impl Rate {
    pub fn total(self) -> u64 {
        self.down_bytes_per_second + self.up_bytes_per_second
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Destination {
    pub ip: Option<IpAddr>,
    pub port: Option<u16>,
    pub network: Option<String>,
    pub country: Option<String>,
    pub uses_vpn: bool,
    #[serde(flatten)]
    pub rate: Rate,
}

impl Usage {
    pub fn after_baseline() -> Self {
        Self {
            has_baseline: true,
            ..Self::default()
        }
    }

    pub fn record_sample<'a>(&mut self, rows: impl IntoIterator<Item = (&'a Owner, &'a Row)>) {
        let is_baseline = !self.has_baseline;
        for (owner, row) in rows {
            let app = self.apps.entry(owner.app.clone()).or_default();
            let group = match &owner.tool {
                Some(tool) => app.tools.entry(tool.clone()).or_default(),
                None => &mut app.own,
            };
            group.record(row, is_baseline);
            group
                .processes
                .entry(row.pid)
                .or_insert_with(|| process_name(owner, row));
            if group.executable.is_none() {
                group.executable.clone_from(&owner.executable);
            }
            if owner.is_vpn {
                self.vpns.insert(owner.app.clone());
            }
        }
        if is_baseline {
            self.has_baseline = true;
        } else {
            self.seconds += 1;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.seconds == 0
    }

    pub fn report(&self, geo: &Geo, include_idle: bool) -> Report {
        let mut apps: Vec<App> = self
            .apps
            .iter()
            .map(|(name, app)| self.app(name, app, geo, include_idle))
            .filter(|app| include_idle || app.rate != Rate::default())
            .collect();
        apps.sort_by_key(|app| Reverse(app.rate.total()));

        let is_vpn_active = self
            .apps
            .values()
            .flat_map(|app| app.tools.values().chain([&app.own]))
            .flat_map(|group| group.routes.keys())
            .any(|route| route.uses_vpn);
        let active_vpns = if is_vpn_active {
            self.vpns.iter().cloned().collect()
        } else {
            Vec::new()
        };
        Report { apps, active_vpns }
    }

    fn app(&self, name: &str, app: &AppGroup, geo: &Geo, include_idle: bool) -> App {
        let destinations = self.destinations(&app.own, geo, include_idle);
        let mut tools: Vec<Tool> = app
            .tools
            .iter()
            .map(|(name, group)| {
                let destinations = self.destinations(group, geo, include_idle);
                Tool {
                    name: name.clone(),
                    pids: group.processes.keys().copied().collect(),
                    processes: distinct(&group.processes),
                    executable: group.executable.as_deref().map(display_path),
                    cause: None,
                    worth_a_look: Vec::new(),
                    program: group.executable.clone(),
                    rate: self.rate(group.traffic),
                    countries: countries(&destinations),
                    destinations,
                }
            })
            .filter(|tool| include_idle || tool.rate != Rate::default())
            .collect();
        tools.sort_by_key(|tool| Reverse(tool.rate.total()));

        let mut traffic = app.own.traffic;
        let mut processes = app.own.processes.clone();
        for group in app.tools.values() {
            traffic += group.traffic;
            processes.extend(group.processes.clone());
        }
        let everywhere = tools.iter().flat_map(|tool| &tool.destinations);
        App {
            name: name.to_owned(),
            pids: processes.keys().copied().collect(),
            processes: distinct(&processes),
            executable: app.own.executable.as_deref().map(display_path),
            cause: None,
            worth_a_look: Vec::new(),
            program: app.own.executable.clone(),
            rate: self.rate(traffic),
            countries: countries(destinations.iter().chain(everywhere)),
            destinations,
            tools,
        }
    }

    fn destinations(&self, group: &Group, geo: &Geo, include_idle: bool) -> Vec<Destination> {
        let mut destinations: Vec<Destination> = group
            .routes
            .iter()
            .filter(|(_, traffic)| include_idle || **traffic != Traffic::default())
            .map(|(route, &traffic)| {
                let place = route
                    .remote
                    .map_or_default(|remote| geo.locate(remote.address));
                Destination {
                    ip: route.remote.map(|remote| remote.address),
                    port: route.remote.map(|remote| remote.port),
                    network: place.network,
                    country: place.country,
                    uses_vpn: route.uses_vpn,
                    rate: self.rate(traffic),
                }
            })
            .collect();
        destinations.sort_by_key(|destination| {
            (
                Reverse(destination.rate.total()),
                destination.ip,
                destination.port,
            )
        });
        destinations
    }

    fn rate(&self, traffic: Traffic) -> Rate {
        let per_second = |bytes: u64| bytes.div_ceil(self.seconds.max(1));
        Rate {
            down_bytes_per_second: per_second(traffic.down),
            up_bytes_per_second: per_second(traffic.up),
        }
    }
}

impl Report {
    pub fn explain(&mut self, evidence: &Evidence) {
        for app in &mut self.apps {
            app.cause = Some(app.explain(evidence));
            for tool in &mut app.tools {
                tool.cause = Some(tool.explain(&app.name, evidence));
            }
        }
    }
}

impl Report {
    pub fn programs(&self) -> impl Iterator<Item = &Path> {
        self.apps.iter().flat_map(|app| {
            let tools = app.tools.iter().map(|tool| &tool.program);
            tools.chain([&app.program]).filter_map(Option::as_deref)
        })
    }

    pub fn add_notices(&mut self, notices: &Notices) {
        for app in &mut self.apps {
            app.worth_a_look = app.notices(notices);
            for tool in &mut app.tools {
                tool.worth_a_look = tool.notices(notices);
            }
        }
    }
}

impl App {
    pub fn notices(&self, notices: &Notices) -> Vec<String> {
        let networks = self
            .destinations
            .iter()
            .filter_map(|to| to.network.as_deref());
        let mut found = program_notices(self.program.as_deref(), notices);
        found.extend(notices.about_networks(&self.name, networks));
        found
    }

    pub fn explain(&self, evidence: &Evidence) -> Cause {
        let subject = Subject {
            name: &self.name,
            host: None,
            executable: self.executable.as_deref(),
            tools: self.tools.iter().map(|tool| tool.name.as_str()).collect(),
        };
        cause::explain(&subject, evidence)
    }
}

impl Tool {
    pub fn notices(&self, notices: &Notices) -> Vec<String> {
        program_notices(self.program.as_deref(), notices)
    }

    pub fn explain(&self, host: &str, evidence: &Evidence) -> Cause {
        let subject = Subject {
            name: &self.name,
            host: Some(host),
            executable: self.executable.as_deref(),
            tools: Vec::new(),
        };
        cause::explain(&subject, evidence)
    }
}

fn program_notices(program: Option<&Path>, notices: &Notices) -> Vec<String> {
    program.map_or_default(|program| notices.about_program(program))
}

fn display_path(path: &Path) -> String {
    let home = std::env::home_dir().unwrap_or_default();
    match path.strip_prefix(&home) {
        Ok(rest) if !home.as_os_str().is_empty() => format!("~/{}", rest.display()),
        _ => path.display().to_string(),
    }
}

fn process_name(owner: &Owner, row: &Row) -> String {
    let file_name = owner.executable.as_deref().and_then(Path::file_name);
    file_name.map_or_else(|| row.name.clone(), |name| visible(&name.to_string_lossy()))
}

fn distinct(processes: &BTreeMap<i32, String>) -> Vec<String> {
    let names: BTreeSet<&String> = processes.values().collect();
    names.into_iter().cloned().collect()
}

fn countries<'a>(destinations: impl IntoIterator<Item = &'a Destination>) -> Vec<String> {
    let mut totals: BTreeMap<&str, u64> = BTreeMap::new();
    for destination in destinations {
        if let Some(country) = &destination.country {
            *totals.entry(country).or_default() += destination.rate.total();
        }
    }
    let mut countries: Vec<_> = totals.into_iter().collect();
    countries.sort_by_key(|&(_, total)| Reverse(total));
    countries
        .into_iter()
        .map(|(country, _)| country.to_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nettop::Connection;

    fn owner(app: &str, tool: Option<&str>) -> Owner {
        Owner {
            app: app.to_owned(),
            tool: tool.map(str::to_owned),
            is_vpn: app == "VPN",
            executable: None,
        }
    }

    fn row(pid: i32, down: u64, connections: &[(&str, u64, bool)]) -> Row {
        Row {
            name: String::new(),
            pid,
            traffic: Traffic { down, up: 0 },
            connections: connections
                .iter()
                .map(|&(address, down, uses_vpn)| Connection {
                    remote: Some(Endpoint {
                        address: address.parse().unwrap(),
                        port: 443,
                    }),
                    uses_vpn,
                    traffic: Traffic { down, up: 0 },
                })
                .collect(),
        }
    }

    fn report(rows: &[(Owner, Row)], include_idle: bool) -> Report {
        let mut usage = Usage::default();
        usage.record_sample([]);
        usage.record_sample(rows.iter().map(|(owner, row)| (owner, row)));
        usage.report(&Geo::default(), include_idle)
    }

    fn rows() -> Vec<(Owner, Row)> {
        vec![
            (owner("Slack", None), row(1, 100, &[])),
            (owner("Terminal", Some("curl")), row(2, 400, &[])),
            (owner("Terminal", Some("curl")), row(3, 200, &[])),
            (owner("Terminal", Some("git")), row(4, 1000, &[])),
            (owner("Terminal", None), row(5, 20, &[])),
            (owner("Idle", None), row(6, 0, &[])),
        ]
    }

    #[test]
    fn totals_apps_and_sorts_by_rate() {
        let apps = report(&rows(), false).apps;
        let names: Vec<_> = apps.iter().map(|app| app.name.as_str()).collect();
        assert_eq!(names, ["Terminal", "Slack"]);
        assert_eq!(apps[0].rate.down_bytes_per_second, 1620);
        assert_eq!(apps[0].pids, [2, 3, 4, 5]);
    }

    #[test]
    fn groups_repeated_tools() {
        let apps = report(&rows(), false).apps;
        let tools: Vec<_> = apps[0]
            .tools
            .iter()
            .map(|tool| (tool.name.as_str(), tool.pids.len(), tool.rate.total()))
            .collect();
        assert_eq!(tools, [("git", 1, 1000), ("curl", 2, 600)]);
    }

    #[test]
    fn includes_idle_apps_on_request() {
        assert_eq!(report(&rows(), true).apps.len(), 3);
    }

    #[test]
    fn ignores_traffic_from_before_the_measurement() {
        let owner = owner("Slack", None);
        let mut usage = Usage::default();
        usage.record_sample([(&owner, &row(1, 9000, &[("192.0.2.1", 9000, false)]))]);
        assert!(usage.is_empty());
        for _ in 0..2 {
            usage.record_sample([(&owner, &row(1, 50, &[("192.0.2.1", 50, false)]))]);
        }
        let apps = usage.report(&Geo::default(), false).apps;
        assert_eq!(apps[0].rate.total(), 50);
        assert_eq!(apps[0].destinations[0].rate.total(), 50);
    }

    #[test]
    fn combines_connections_to_the_same_destination() {
        let connections = [
            ("192.0.2.1", 10, false),
            ("192.0.2.1", 20, false),
            ("192.0.2.2", 5, false),
        ];
        let rows = [(owner("Slack", None), row(1, 35, &connections))];
        let apps = report(&rows, false).apps;
        let rates: Vec<_> = apps[0]
            .destinations
            .iter()
            .map(|d| d.rate.total())
            .collect();
        assert_eq!(rates, [30, 5]);
    }

    #[test]
    fn reports_traffic_without_a_connection_as_unknown() {
        let rows = [(
            owner("Slack", None),
            row(1, 100, &[("192.0.2.1", 40, false)]),
        )];
        let destinations = &report(&rows, false).apps[0].destinations;
        assert_eq!(destinations[0].ip, None);
        assert_eq!(destinations[0].rate.total(), 60);
    }

    #[test]
    fn names_vpns_only_while_apps_use_one() {
        let vpn = (
            owner("VPN", None),
            row(1, 100, &[("192.0.2.1", 100, false)]),
        );
        let app = (owner("Slack", None), row(2, 90, &[("192.0.2.9", 90, true)]));
        assert_eq!(report(&[vpn, app], false).active_vpns, ["VPN"]);

        let vpn = (
            owner("VPN", None),
            row(1, 100, &[("192.0.2.1", 100, false)]),
        );
        assert_eq!(report(&[vpn], false).active_vpns.len(), 0);
    }
}

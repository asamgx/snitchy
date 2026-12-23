use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet, VecDeque},
    net::IpAddr,
    path::Path,
};

use crate::{
    cause::Cause,
    evidence::Evidence,
    geo::Geo,
    identity::Owner,
    nettop::Row,
    notice::Notices,
    output::destination_label,
    usage::{App, Destination, Rate, Report, Usage},
};

const AVERAGED_SECONDS: usize = 3;
const HISTORY_SECONDS: usize = 60;
const NEW_FOR_SECONDS: u64 = 5;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub app: String,
    pub tool: Option<String>,
}

type DestinationKey = (Key, Option<IpAddr>, Option<u16>, bool);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Sort {
    #[default]
    Total,
    Down,
    Up,
    Name,
}

impl Sort {
    pub fn next(self) -> Self {
        match self {
            Self::Total => Self::Down,
            Self::Down => Self::Up,
            Self::Up => Self::Name,
            Self::Name => Self::Total,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Total => "total speed",
            Self::Down => "download",
            Self::Up => "upload",
            Self::Name => "name",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    New,
    Open,
    Closed,
}

pub struct Item {
    pub key: Key,
    pub pids: Vec<i32>,
    pub processes: Vec<String>,
    pub rate: Rate,
    pub countries: Vec<String>,
}

pub struct Detail {
    pub destination: Destination,
    pub state: State,
}

pub struct Live {
    geo: Geo,
    seconds: u64,
    has_baseline: bool,
    window: VecDeque<Vec<(Owner, Row)>>,
    report: Report,
    open: HashSet<DestinationKey>,
    first_seen: HashMap<DestinationKey, u64>,
    history: HashMap<Key, VecDeque<u64>>,
    selected: Option<Key>,
    pub sort: Sort,
    pub filter: String,
    pub show_idle: bool,
    pub is_paused: bool,
}

impl Live {
    pub fn new(geo: Geo, show_idle: bool) -> Self {
        Self {
            geo,
            seconds: 0,
            has_baseline: false,
            window: VecDeque::new(),
            report: Report::default(),
            open: HashSet::new(),
            first_seen: HashMap::new(),
            history: HashMap::new(),
            selected: None,
            sort: Sort::default(),
            filter: String::new(),
            show_idle,
            is_paused: false,
        }
    }

    pub fn update(&mut self, rows: Vec<(Owner, Row)>) {
        if !self.has_baseline {
            self.has_baseline = true;
            return;
        }
        if self.is_paused {
            return;
        }
        self.seconds += 1;
        self.window.push_back(rows);
        if self.window.len() > AVERAGED_SECONDS {
            self.window.pop_front();
        }

        let latest = self.summarise(self.window.len() - 1);
        self.report = self.summarise(0);
        self.record_history(&latest);
        self.open = destination_keys(&latest);
        let known = destination_keys(&self.report);
        self.first_seen.retain(|key, _| known.contains(key));
        for key in known {
            self.first_seen.entry(key).or_insert(self.seconds);
        }
    }

    fn summarise(&self, skip: usize) -> Report {
        let mut usage = Usage::after_baseline();
        for rows in self.window.iter().skip(skip) {
            usage.record_sample(rows.iter().map(|(owner, row)| (owner, row)));
        }
        usage.report(&self.geo, true)
    }

    fn record_history(&mut self, latest: &Report) {
        let mut totals: HashMap<Key, u64> = HashMap::new();
        for app in &latest.apps {
            totals.insert(app_key(app), app.rate.total());
            for tool in &app.tools {
                totals.insert(tool_key(app, &tool.name), tool.rate.total());
            }
        }
        for key in totals.keys() {
            self.history.entry(key.clone()).or_default();
        }
        for (key, history) in &mut self.history {
            history.push_back(totals.get(key).copied().unwrap_or_default());
            if history.len() > HISTORY_SECONDS {
                history.pop_front();
            }
        }
        self.history.retain(|key, history| {
            totals.contains_key(key) || history.iter().any(|&rate| rate > 0)
        });
    }

    pub fn has_data(&self) -> bool {
        self.seconds > 0
    }

    pub fn geo(&self) -> &Geo {
        &self.geo
    }

    pub fn has_places(&self) -> bool {
        self.geo.is_complete()
    }

    pub fn active_vpns(&self) -> &[String] {
        &self.report.active_vpns
    }

    pub fn total(&self) -> Rate {
        let mut total = Rate::default();
        let is_counted = |app: &&App| !self.report.active_vpns.contains(&app.name);
        for app in self.report.apps.iter().filter(is_counted) {
            total.down_bytes_per_second += app.rate.down_bytes_per_second;
            total.up_bytes_per_second += app.rate.up_bytes_per_second;
        }
        total
    }

    pub fn history(&self, key: &Key) -> impl DoubleEndedIterator<Item = u64> {
        self.history.get(key).into_iter().flatten().copied()
    }

    fn is_shown(&self, key: &Key) -> bool {
        self.show_idle || self.history(key).any(|rate| rate > 0)
    }

    pub fn items(&self) -> Vec<Item> {
        let mut apps: Vec<&App> = self.report.apps.iter().collect();
        self.sort(&mut apps, |app| (app.rate, &app.name));

        let filter = self.filter.to_lowercase();
        let mut items = Vec::new();
        for app in apps {
            let key = app_key(app);
            if !self.is_shown(&key) {
                continue;
            }
            let app_matches = matches(&filter, &app.name, &app.destinations);
            let mut tools: Vec<_> = app
                .tools
                .iter()
                .filter(|tool| app_matches || matches(&filter, &tool.name, &tool.destinations))
                .collect();
            if !app_matches && tools.is_empty() {
                continue;
            }
            self.sort(&mut tools, |tool| (tool.rate, &tool.name));
            items.push(Item {
                key,
                pids: app.pids.clone(),
                processes: app.processes.clone(),
                rate: app.rate,
                countries: app.countries.clone(),
            });
            for tool in tools {
                let key = tool_key(app, &tool.name);
                if self.is_shown(&key) {
                    items.push(Item {
                        key,
                        pids: tool.pids.clone(),
                        processes: tool.processes.clone(),
                        rate: tool.rate,
                        countries: tool.countries.clone(),
                    });
                }
            }
        }
        items
    }

    fn sort<T>(&self, entries: &mut [&T], describe: impl Fn(&T) -> (Rate, &String)) {
        entries.sort_by_cached_key(|entry| {
            let (rate, name) = describe(entry);
            let speed = match self.sort {
                Sort::Total => rate.total(),
                Sort::Down => rate.down_bytes_per_second,
                Sort::Up => rate.up_bytes_per_second,
                Sort::Name => 0,
            };
            (Reverse(speed), name.to_lowercase())
        });
    }

    pub fn selected_index(&self, items: &[Item]) -> usize {
        self.selected
            .as_ref()
            .and_then(|selected| items.iter().position(|item| item.key == *selected))
            .unwrap_or_default()
    }

    pub fn select(&mut self, step: isize) {
        let items = self.items();
        let Some(last) = items.len().checked_sub(1) else {
            return;
        };
        let index = self.selected_index(&items).saturating_add_signed(step);
        self.selected = items.into_iter().nth(index.min(last)).map(|item| item.key);
    }

    pub fn programs(&self) -> impl Iterator<Item = &Path> {
        self.report.programs()
    }

    pub fn notices(&self, notices: &Notices) -> HashMap<Key, Vec<String>> {
        let mut found = HashMap::new();
        for app in &self.report.apps {
            found.insert(app_key(app), app.notices(notices));
            for tool in &app.tools {
                found.insert(tool_key(app, &tool.name), tool.notices(notices));
            }
        }
        found.retain(|_, reasons| !reasons.is_empty());
        found
    }

    pub fn select_index(&mut self, index: usize) {
        if let Some(item) = self.items().into_iter().nth(index) {
            self.selected = Some(item.key);
        }
    }

    pub fn explain(&self, key: &Key, evidence: &Evidence) -> Option<Cause> {
        let app = self.report.apps.iter().find(|app| app.name == key.app)?;
        match &key.tool {
            None => Some(app.explain(evidence)),
            Some(name) => {
                let tool = app.tools.iter().find(|tool| tool.name == *name)?;
                Some(tool.explain(&app.name, evidence))
            }
        }
    }

    pub fn details(&self, key: &Key) -> Vec<Detail> {
        let Some(app) = self.report.apps.iter().find(|app| app.name == key.app) else {
            return Vec::new();
        };
        let own = app
            .destinations
            .iter()
            .filter(|_| key.tool.is_none())
            .map(|destination| (app_key(app), destination));
        let tools = app
            .tools
            .iter()
            .filter(|tool| key.tool.as_ref().is_none_or(|name| *name == tool.name))
            .flat_map(|tool| {
                let key = tool_key(app, &tool.name);
                tool.destinations
                    .iter()
                    .map(move |destination| (key.clone(), destination))
            });
        let mut details: Vec<Detail> = own
            .chain(tools)
            .map(|(key, destination)| Detail {
                state: self.state(&destination_key(&key, destination)),
                destination: destination.clone(),
            })
            .collect();
        details.sort_by_key(|detail| {
            let destination = &detail.destination;
            (
                Reverse(destination.rate.total()),
                destination.ip,
                destination.port,
            )
        });
        details
    }

    fn state(&self, key: &DestinationKey) -> State {
        if key.1.is_none() {
            return State::Open;
        }
        if !self.open.contains(key) {
            return State::Closed;
        }
        match self.first_seen.get(key) {
            Some(&first) if first > 1 && self.seconds - first < NEW_FOR_SECONDS => State::New,
            _ => State::Open,
        }
    }
}

fn app_key(app: &App) -> Key {
    Key {
        app: app.name.clone(),
        tool: None,
    }
}

fn tool_key(app: &App, tool: &str) -> Key {
    Key {
        app: app.name.clone(),
        tool: Some(tool.to_owned()),
    }
}

fn destination_key(key: &Key, destination: &Destination) -> DestinationKey {
    (
        key.clone(),
        destination.ip,
        destination.port,
        destination.uses_vpn,
    )
}

fn destination_keys(report: &Report) -> HashSet<DestinationKey> {
    let mut keys = HashSet::new();
    for app in &report.apps {
        let key = app_key(app);
        keys.extend(app.destinations.iter().map(|to| destination_key(&key, to)));
        for tool in &app.tools {
            let key = tool_key(app, &tool.name);
            keys.extend(tool.destinations.iter().map(|to| destination_key(&key, to)));
        }
    }
    keys
}

fn matches(filter: &str, name: &str, destinations: &[Destination]) -> bool {
    let contains = |text: &str| text.to_lowercase().contains(filter);
    contains(name)
        || destinations.iter().any(|destination| {
            contains(&destination_label(destination))
                || destination.network.as_deref().is_some_and(contains)
                || destination.country.as_deref().is_some_and(contains)
        })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::{
        nettop::{Connection, Endpoint},
        usage::Traffic,
    };

    pub fn row(app: &str, tool: Option<&str>, down: u64, addresses: &[&str]) -> (Owner, Row) {
        let owner = Owner {
            app: app.to_owned(),
            tool: tool.map(str::to_owned),
            is_vpn: false,
            executable: None,
        };
        let connections = addresses.iter().map(|address| Connection {
            remote: Some(Endpoint {
                address: address.parse().unwrap(),
                port: 443,
            }),
            uses_vpn: false,
            traffic: Traffic { down, up: 0 },
        });
        let row = Row {
            name: app.to_owned(),
            pid: 1,
            traffic: Traffic { down, up: 0 },
            connections: connections.collect(),
        };
        (owner, row)
    }

    pub fn live(samples: Vec<Vec<(Owner, Row)>>) -> Live {
        let mut live = Live::new(Geo::default(), false);
        live.update(vec![row("Earlier", None, 9_000_000, &[])]);
        for sample in samples {
            live.update(sample);
        }
        live
    }

    fn names(live: &Live) -> Vec<String> {
        let name = |item: Item| item.key.tool.unwrap_or(item.key.app);
        live.items().into_iter().map(name).collect()
    }

    fn key(app: &str) -> Key {
        Key {
            app: app.to_owned(),
            tool: None,
        }
    }

    fn states(live: &Live) -> Vec<(String, State)> {
        let mut states: Vec<_> = live
            .details(&key("Slack"))
            .iter()
            .map(|detail| (detail.destination.ip.unwrap().to_string(), detail.state))
            .collect();
        states.sort_by(|a, b| a.0.cmp(&b.0));
        states
    }

    #[test]
    fn ignores_the_cumulative_first_sample() {
        let live = live(vec![]);
        assert!(!live.has_data());
        assert_eq!(live.total(), Rate::default());
    }

    #[test]
    fn averages_recent_seconds() {
        let sample = |down| vec![row("Slack", None, down, &[])];
        let live = live(vec![sample(900), sample(30), sample(60), sample(90)]);
        assert_eq!(live.total().down_bytes_per_second, 60);
        let history: Vec<_> = live.history(&key("Slack")).collect();
        assert_eq!(history, [900, 30, 60, 90]);
    }

    #[test]
    fn marks_new_and_closed_destinations() {
        let sample = |addresses: &[&str]| vec![row("Slack", None, 1, addresses)];
        let mut live = live(vec![sample(&["192.0.2.1", "192.0.2.2"])]);
        assert!(states(&live).iter().all(|(_, state)| *state == State::Open));

        live.update(sample(&["192.0.2.1", "192.0.2.3"]));
        let expected = [
            ("192.0.2.1".to_owned(), State::Open),
            ("192.0.2.2".to_owned(), State::Closed),
            ("192.0.2.3".to_owned(), State::New),
        ];
        assert_eq!(states(&live), expected);

        for _ in 0..NEW_FOR_SECONDS {
            live.update(sample(&["192.0.2.1", "192.0.2.3"]));
        }
        let expected = [
            ("192.0.2.1".to_owned(), State::Open),
            ("192.0.2.3".to_owned(), State::Open),
        ];
        assert_eq!(states(&live), expected);
    }

    #[test]
    fn keeps_the_selection_when_the_order_changes() {
        let mut live = live(vec![vec![
            row("Slack", None, 10, &[]),
            row("Mail", None, 5, &[]),
        ]]);
        live.select(1);
        for _ in 0..3 {
            live.update(vec![
                row("Slack", None, 10, &[]),
                row("Mail", None, 500, &[]),
            ]);
        }
        assert_eq!(names(&live), ["Mail", "Slack"]);
        assert_eq!(live.selected_index(&live.items()), 0);
        live.select(100);
        assert_eq!(live.selected_index(&live.items()), 1);
        live.select(-100);
        assert_eq!(live.selected_index(&live.items()), 0);
    }

    #[test]
    fn sorts_apps_and_keeps_tools_under_them() {
        let mut live = live(vec![vec![
            row("Slack", None, 100, &[]),
            row("Terminal", Some("curl"), 40, &[]),
            row("Terminal", Some("git"), 90, &[]),
        ]]);
        assert_eq!(names(&live), ["Terminal", "git", "curl", "Slack"]);
        live.sort = Sort::Name;
        assert_eq!(names(&live), ["Slack", "Terminal", "curl", "git"]);
    }

    #[test]
    fn filters_by_name_or_address() {
        let mut live = live(vec![vec![
            row("Slack", None, 100, &["192.0.2.1"]),
            row("Terminal", Some("curl"), 40, &["192.0.2.2"]),
            row("Terminal", Some("git"), 90, &["192.0.2.3"]),
        ]]);
        for (filter, expected) in [
            ("sla", &["Slack"][..]),
            ("CURL", &["Terminal", "curl"]),
            ("0.2.3", &["Terminal", "git"]),
            ("term", &["Terminal", "git", "curl"]),
            ("nothing", &[]),
        ] {
            filter.clone_into(&mut live.filter);
            assert_eq!(names(&live), expected, "{filter}");
        }
    }

    #[test]
    fn hides_apps_that_have_been_idle() {
        let mut live = live(vec![vec![
            row("Slack", None, 1, &[]),
            row("Idle", None, 0, &[]),
        ]]);
        assert_eq!(names(&live), ["Slack"]);
        live.show_idle = true;
        assert_eq!(
            names(&live),
            ["Idle", "Slack"]
                .map(str::to_owned)
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn pausing_freezes_the_numbers() {
        let mut live = live(vec![vec![row("Slack", None, 10, &[])]]);
        live.is_paused = true;
        live.update(vec![row("Slack", None, 1000, &[])]);
        assert_eq!(live.total().down_bytes_per_second, 10);
    }

    #[test]
    fn an_app_lists_the_destinations_of_its_tools() {
        let live = live(vec![vec![
            row("Terminal", None, 1, &["192.0.2.1"]),
            row("Terminal", Some("curl"), 2, &["192.0.2.2"]),
        ]]);
        assert_eq!(live.details(&key("Terminal")).len(), 2);
        let curl = Key {
            tool: Some("curl".to_owned()),
            ..key("Terminal")
        };
        assert_eq!(live.details(&curl).len(), 1);
    }
}

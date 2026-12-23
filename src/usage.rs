use std::{
    collections::{BTreeMap, HashSet},
    ops::AddAssign,
};

use serde::Serialize;

use crate::identity::Owner;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Traffic {
    pub down: u64,
    pub up: u64,
}

impl AddAssign for Traffic {
    fn add_assign(&mut self, other: Self) {
        self.down += other.down;
        self.up += other.up;
    }
}

#[derive(Default)]
struct Group {
    traffic: Traffic,
    pids: HashSet<i32>,
}

impl Group {
    fn record(&mut self, pid: i32, traffic: Traffic) {
        self.pids.insert(pid);
        self.traffic += traffic;
    }
}

#[derive(Default)]
struct AppGroup {
    total: Group,
    tools: BTreeMap<String, Group>,
}

#[derive(Default)]
pub struct Usage {
    pub seconds: u64,
    apps: BTreeMap<String, AppGroup>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct App {
    #[serde(flatten)]
    pub total: Entry,
    pub tools: Vec<Entry>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Entry {
    pub name: String,
    pub processes: usize,
    pub down_bytes_per_second: u64,
    pub up_bytes_per_second: u64,
}

impl Entry {
    fn rate(&self) -> u64 {
        self.down_bytes_per_second + self.up_bytes_per_second
    }
}

impl Usage {
    pub fn record(&mut self, owner: &Owner, pid: i32, traffic: Traffic) {
        let app = self.apps.entry(owner.app.clone()).or_default();
        app.total.record(pid, traffic);
        if let Some(tool) = &owner.tool {
            app.tools
                .entry(tool.clone())
                .or_default()
                .record(pid, traffic);
        }
    }

    pub fn apps(&self, include_idle: bool) -> Vec<App> {
        let is_shown = |group: &Group| include_idle || group.traffic != Traffic::default();
        let mut apps: Vec<App> = self
            .apps
            .iter()
            .filter(|(_, app)| is_shown(&app.total))
            .map(|(name, app)| {
                let mut tools: Vec<Entry> = app
                    .tools
                    .iter()
                    .filter(|(_, tool)| is_shown(tool))
                    .map(|(name, tool)| self.entry(name, tool))
                    .collect();
                tools.sort_by_key(|tool| std::cmp::Reverse(tool.rate()));
                App {
                    total: self.entry(name, &app.total),
                    tools,
                }
            })
            .collect();
        apps.sort_by_key(|app| std::cmp::Reverse(app.total.rate()));
        apps
    }

    fn entry(&self, name: &str, group: &Group) -> Entry {
        let per_second = |bytes: u64| bytes.div_ceil(self.seconds.max(1));
        Entry {
            name: name.to_owned(),
            processes: group.pids.len(),
            down_bytes_per_second: per_second(group.traffic.down),
            up_bytes_per_second: per_second(group.traffic.up),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage() -> Usage {
        let mut usage = Usage {
            seconds: 2,
            ..Usage::default()
        };
        for (app, tool, pid, down) in [
            ("Slack", None, 1, 100),
            ("Terminal", Some("curl"), 2, 400),
            ("Terminal", Some("curl"), 3, 200),
            ("Terminal", Some("git"), 4, 1000),
            ("Terminal", None, 5, 20),
            ("Idle", None, 6, 0),
        ] {
            let owner = Owner {
                app: app.to_owned(),
                tool: tool.map(str::to_owned),
            };
            usage.record(&owner, pid, Traffic { down, up: 0 });
        }
        usage
    }

    #[test]
    fn totals_apps_and_sorts_by_rate() {
        let apps = usage().apps(false);
        let names: Vec<_> = apps.iter().map(|app| app.total.name.as_str()).collect();
        assert_eq!(names, ["Terminal", "Slack"]);
        assert_eq!(apps[0].total.down_bytes_per_second, 810);
        assert_eq!(apps[0].total.processes, 4);
    }

    #[test]
    fn groups_repeated_tools() {
        let apps = usage().apps(false);
        let tools: Vec<_> = apps[0]
            .tools
            .iter()
            .map(|tool| {
                (
                    tool.name.as_str(),
                    tool.processes,
                    tool.down_bytes_per_second,
                )
            })
            .collect();
        assert_eq!(tools, [("git", 1, 500), ("curl", 2, 300)]);
    }

    #[test]
    fn includes_idle_apps_on_request() {
        assert_eq!(usage().apps(true).len(), 3);
    }
}

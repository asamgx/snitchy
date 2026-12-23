use std::{
    collections::HashMap,
    io::{BufRead, BufReader},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result};
use serde::Deserialize;

const PREDICATE: &str = r#"
(process == "nsurlsessiond" AND subsystem == "com.apple.nsurlsessiond" AND eventMessage CONTAINS " for ")
OR (process == "mobileassetd" AND (eventMessage CONTAINS "[StartDownload]" OR eventMessage CONTAINS "writtenBytes:"))
OR (process IN {"appstoreagent", "appstored"} AND subsystem == "com.apple.appstored" AND category IN {"Download", "Progress"})
"#;
const BACKFILL: &str = "10m";
const FRESH_SECONDS: i64 = 120;
const MAX_AGE_SECONDS: i64 = 900;

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    BackgroundTransfer {
        client: String,
    },
    AssetStarted {
        asset: String,
    },
    AssetProgress {
        job: String,
        expected: u64,
        written: u64,
    },
    StoreDownload {
        app: String,
        is_update: bool,
    },
    StoreFinished {
        app: String,
    },
    Backup(Backup),
    LogUnavailable,
}

type Timed = (i64, Event);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Backup {
    pub percent: Option<u8>,
}

pub struct Collector {
    stream: Child,
    backfill: Option<JoinHandle<()>>,
    events: Receiver<Timed>,
}

impl Collector {
    pub fn start() -> Result<Self> {
        let (sender, events) = mpsc::channel();
        let mut stream = log(&["stream"])
            .spawn()
            .context("could not read the macOS log")?;
        if let Some(output) = stream.stdout.take() {
            let sender = sender.clone();
            thread::spawn(move || read_log(BufReader::new(output), &sender));
        }
        let backfill = thread::spawn(move || read_recent(&sender));
        Ok(Self {
            stream,
            backfill: Some(backfill),
            events,
        })
    }

    pub fn wait_for_recent(&mut self) {
        if let Some(backfill) = self.backfill.take() {
            let _ = backfill.join();
        }
    }

    pub fn drain(&self, evidence: &mut Evidence) -> bool {
        let mut has_changed = false;
        for (time, event) in self.events.try_iter() {
            evidence.record(time, event);
            has_changed = true;
        }
        has_changed
    }
}

impl Drop for Collector {
    fn drop(&mut self) {
        let _ = self.stream.kill();
        let _ = self.stream.wait();
    }
}

fn log(action: &[&str]) -> Command {
    let mut command = Command::new("/usr/bin/log");
    command
        .args(action)
        .args(["--info", "--style", "ndjson", "--predicate"])
        .arg(PREDICATE)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    command
}

fn read_recent(sender: &Sender<Timed>) {
    if let Some(backup) = running_backup() {
        let _ = sender.send((now(), Event::Backup(backup)));
    }
    let is_readable = log(&["show", "--last", BACKFILL])
        .spawn()
        .and_then(|mut child| {
            if let Some(output) = child.stdout.take() {
                read_log(BufReader::new(output), sender);
            }
            child.wait()
        })
        .is_ok_and(|status| status.success());
    if !is_readable {
        let _ = sender.send((now(), Event::LogUnavailable));
    }
}

fn read_log(input: impl BufRead, sender: &Sender<Timed>) {
    let mut names = HashMap::new();
    for line in input.lines().map_while(Result::ok) {
        let Some((time, event)) = parse_record(&line) else {
            continue;
        };
        let event = with_app_name(event, |id| {
            names
                .entry(id.to_owned())
                .or_insert_with(|| app_name(id))
                .clone()
        });
        if sender.send((time, event)).is_err() {
            return;
        }
    }
}

fn running_backup() -> Option<Backup> {
    let output = Command::new("/usr/bin/tmutil")
        .arg("status")
        .output()
        .ok()?;
    parse_backup(&String::from_utf8_lossy(&output.stdout))
}

fn parse_backup(status: &str) -> Option<Backup> {
    let value = |name: &str| {
        status.lines().find_map(|line| {
            let (key, value) = line.trim().trim_end_matches(';').split_once(" = ")?;
            (key.trim_matches('"') == name).then(|| value.trim_matches('"').to_owned())
        })
    };
    if value("Running")? != "1" {
        return None;
    }
    let percent =
        value("Percent").and_then(|percent| percent.strip_prefix("0.")?.get(..2)?.parse().ok());
    Some(Backup { percent })
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
        .unwrap_or_default()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    timestamp: String,
    event_message: String,
    process_image_path: String,
}

fn parse_record(line: &str) -> Option<Timed> {
    let record: Record = serde_json::from_str(line).ok()?;
    let process = Path::new(&record.process_image_path)
        .file_name()?
        .to_str()?;
    let event = parse_message(process, &record.event_message)?;
    Some((parse_timestamp(&record.timestamp)?, event))
}

fn parse_message(process: &str, message: &str) -> Option<Event> {
    match process {
        "nsurlsessiond" => {
            let client = message.split(" for ").skip(1).find_map(|rest| {
                let rest = rest.strip_prefix("client ").unwrap_or(rest);
                bundle_id(rest)
            })?;
            Some(Event::BackgroundTransfer { client })
        }
        "mobileassetd" if message.contains("[StartDownload]") => {
            let asset = bundle_id(message.split_once("assetType:")?.1)?;
            Some(Event::AssetStarted { asset })
        }
        "mobileassetd" => {
            let number = |name| leading_number(message.split_once(name)?.1);
            Some(Event::AssetProgress {
                job: message.split(['[', ']']).nth(1)?.to_owned(),
                expected: number("expectedBytes:")?,
                written: number("writtenBytes:")?,
            })
        }
        "appstoreagent" | "appstored" => {
            let (tag, rest) = message.strip_prefix('[')?.split_once(']')?;
            let (kind, app) = tag.split_once('/')?;
            let app = bundle_id(app)?;
            if rest.contains("teardown") {
                return Some(Event::StoreFinished { app });
            }
            Some(Event::StoreDownload {
                app,
                is_update: kind.starts_with("UPD"),
            })
        }
        _ => None,
    }
}

fn bundle_id(text: &str) -> Option<String> {
    let end = text
        .find(|letter: char| !letter.is_ascii_alphanumeric() && !".-_".contains(letter))
        .unwrap_or(text.len());
    let id = text[..end].trim_end_matches('.');
    id.contains('.').then(|| id.to_owned())
}

fn leading_number(text: &str) -> Option<u64> {
    let end = text
        .find(|letter: char| !letter.is_ascii_digit())
        .unwrap_or(text.len());
    text[..end].parse().ok()
}

fn parse_timestamp(text: &str) -> Option<i64> {
    let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    let zone = text.get(text.len().checked_sub(5)?..)?;
    let sign = if zone.starts_with('-') { -1 } else { 1 };
    let offset =
        zone.get(1..3)?.parse::<i64>().ok()? * 3600 + zone.get(3..5)?.parse::<i64>().ok()? * 60;
    let seconds = days_since_epoch(year, month, day) * 86400 + hour * 3600 + minute * 60 + second;
    Some(seconds - sign * offset)
}

fn days_since_epoch(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn with_app_name(event: Event, mut name: impl FnMut(&str) -> String) -> Event {
    match event {
        Event::BackgroundTransfer { client } if !is_asset_service(&client) => {
            Event::BackgroundTransfer {
                client: name(&client),
            }
        }
        Event::StoreDownload { app, is_update } => Event::StoreDownload {
            app: name(&app),
            is_update,
        },
        Event::StoreFinished { app } => Event::StoreFinished { app: name(&app) },
        other => other,
    }
}

fn app_name(id: &str) -> String {
    let known = match id {
        "com.apple.bird" => "iCloud Drive",
        _ if id.starts_with("com.apple.clouddocs") => "iCloud Drive",
        "com.apple.cloudd" => "iCloud",
        "com.apple.cloudphotod" | "com.apple.photolibraryd" => "Photos",
        "com.apple.remindd" => "Reminders",
        "com.apple.routined" => "Location services",
        "com.apple.syncdefaultsd" => "app settings",
        _ => "",
    };
    if !known.is_empty() {
        return known.to_owned();
    }
    let query = format!("kMDItemCFBundleIdentifier == '{id}'");
    Command::new("/usr/bin/mdfind")
        .arg(query)
        .output()
        .ok()
        .and_then(|output| {
            let paths = String::from_utf8_lossy(&output.stdout).into_owned();
            let is_app = |path: &&Path| path.extension().is_some_and(|kind| kind == "app");
            let app = paths.lines().map(Path::new).find(is_app)?;
            let name = app.file_stem()?.to_string_lossy();
            Some(crate::identity::visible(&name))
        })
        .unwrap_or_else(|| id.to_owned())
}

pub fn is_asset_service(client: &str) -> bool {
    client.starts_with("com.apple.MobileAsset")
}

pub struct Progress {
    pub expected: u64,
    pub written: u64,
}

#[derive(Default)]
pub struct Evidence {
    transfers: HashMap<String, i64>,
    assets: HashMap<String, i64>,
    progress: HashMap<String, (i64, u64, u64)>,
    store: HashMap<(String, bool), i64>,
    backup: Option<(i64, Backup)>,
    pub is_log_unavailable: bool,
}

pub struct Seen<T> {
    pub what: T,
    pub is_fresh: bool,
}

impl Evidence {
    pub fn record(&mut self, time: i64, event: Event) {
        fn note<K: Eq + std::hash::Hash>(seen: &mut HashMap<K, i64>, key: K, time: i64) {
            let last = seen.entry(key).or_insert(time);
            *last = time.max(*last);
        }
        match event {
            Event::BackgroundTransfer { client } => note(&mut self.transfers, client, time),
            Event::AssetStarted { asset } => note(&mut self.assets, asset, time),
            Event::AssetProgress {
                job,
                expected,
                written,
            } => {
                let latest = self.progress.entry(job).or_insert((time, 0, 0));
                if time >= latest.0 {
                    *latest = (time, expected, written);
                }
            }
            Event::StoreDownload { app, is_update } => {
                note(&mut self.store, (app, is_update), time);
            }
            Event::StoreFinished { app } => {
                self.store
                    .retain(|(other, _), seen| *other != app || *seen > time);
            }
            Event::Backup(backup) => self.backup = Some((time, backup)),
            Event::LogUnavailable => self.is_log_unavailable = true,
        }
    }

    pub fn transfers(&self) -> Vec<Seen<&String>> {
        recent(&self.transfers, now())
    }

    pub fn assets(&self) -> Vec<Seen<&String>> {
        recent(&self.assets, now())
    }

    pub fn store_downloads(&self) -> Vec<Seen<&(String, bool)>> {
        recent(&self.store, now())
    }

    pub fn backup(&self) -> Option<Backup> {
        let (time, backup) = self.backup?;
        (now() - time < MAX_AGE_SECONDS).then_some(backup)
    }

    pub fn asset_progress(&self) -> Option<Progress> {
        let now = now();
        let mut total = Progress {
            expected: 0,
            written: 0,
        };
        for &(time, expected, written) in self.progress.values() {
            if now - time < FRESH_SECONDS {
                total.expected += expected;
                total.written += written;
            }
        }
        (total.expected > 0).then_some(total)
    }
}

fn recent<K: Ord>(seen: &HashMap<K, i64>, now: i64) -> Vec<Seen<&K>> {
    let mut entries: Vec<_> = seen
        .iter()
        .filter(|(_, time)| now - **time < MAX_AGE_SECONDS)
        .collect();
    entries.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
    entries
        .into_iter()
        .map(|(what, time)| Seen {
            what,
            is_fresh: now - time < FRESH_SECONDS,
        })
        .collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn evidence(events: &[(i64, Event)]) -> Evidence {
        let mut evidence = Evidence::default();
        for (age, event) in events {
            evidence.record(now() - age, event.clone());
        }
        evidence
    }

    #[test]
    fn reads_who_a_background_transfer_is_for() {
        for message in [
            "NDSession <A> Task <B>.<1> for client com.example.app completed successfully",
            "NDSession <A> Task <B>.<1> for com.example.app is overriding discretionary status - forcing to 0",
            "NDSession <A> Task <B>.<1> protection space: <private> for client com.example.app received auth challenge",
        ] {
            let client = "com.example.app".to_owned();
            assert_eq!(
                parse_message("nsurlsessiond", message),
                Some(Event::BackgroundTransfer { client })
            );
        }
        let message = "Task <B>.<1> waiting for extraction";
        assert_eq!(parse_message("nsurlsessiond", message), None);
    }

    #[test]
    fn reads_assets_and_progress() {
        assert_eq!(
            parse_message(
                "mobileassetd",
                "[StartDownload]: Starting service managed asset download | assetType:com.apple.MobileAsset.Example"
            ),
            Some(Event::AssetStarted {
                asset: "com.apple.MobileAsset.Example".to_owned()
            })
        );
        assert_eq!(
            parse_message(
                "mobileassetd",
                "[JOB] (progress) [expectedBytes:200|writtenBytes:50|stalled:N|timeRemainingSecs:1.5]"
            ),
            Some(Event::AssetProgress {
                job: "JOB".to_owned(),
                expected: 200,
                written: 50
            })
        );
    }

    #[test]
    fn reads_app_store_downloads() {
        let app = || "com.example.app".to_owned();
        for (message, expected) in [
            (
                "[UPD1A2B/com.example.app:1] Downloading payload to: /private",
                Some(Event::StoreDownload {
                    app: app(),
                    is_update: true,
                }),
            ),
            (
                "[INS1A2B/com.example.app:1]: Ensuring progress exists",
                Some(Event::StoreDownload {
                    app: app(),
                    is_update: false,
                }),
            ),
            (
                "[UPD1A2B/com.example.app:1]: Progress teardown (complete install)",
                Some(Event::StoreFinished { app: app() }),
            ),
            ("Progress store now holds 0 entries:", None),
        ] {
            assert_eq!(parse_message("appstoreagent", message), expected);
        }
    }

    #[test]
    fn reads_log_records() {
        let line = r#"{"timestamp":"2026-12-24 02:00:00.000000+0200","processImagePath":"/usr/libexec/nsurlsessiond","eventMessage":"Task for client com.example.app completed"}"#;
        let (time, _) = parse_record(line).unwrap();
        assert_eq!(time, 1_798_070_400);
        assert_eq!(parse_record(r#"{"count":0,"finished":1}"#), None);
    }

    #[test]
    fn reads_timestamps_in_any_time_zone() {
        assert_eq!(parse_timestamp("1970-01-01 00:00:00.000000+0000"), Some(0));
        assert_eq!(
            parse_timestamp("2000-02-29 19:30:00.000000-0430"),
            Some(951_868_800)
        );
        assert_eq!(parse_timestamp("yesterday"), None);
    }

    #[test]
    fn reads_time_machine_status() {
        let running = "{\n    Percent = \"0.4215\";\n    Running = 1;\n}";
        assert_eq!(parse_backup(running), Some(Backup { percent: Some(42) }));
        let starting = "{\n    Percent = \"-1\";\n    Running = 1;\n}";
        assert_eq!(parse_backup(starting), Some(Backup { percent: None }));
        assert_eq!(parse_backup("{\n    Running = 0;\n}"), None);
    }

    #[test]
    fn forgets_old_and_finished_work() {
        let download = Event::StoreDownload {
            app: "Example".to_owned(),
            is_update: true,
        };
        let finished = Event::StoreFinished {
            app: "Example".to_owned(),
        };
        assert_eq!(
            evidence(&[(10, download.clone())]).store_downloads().len(),
            1
        );
        assert_eq!(
            evidence(&[(MAX_AGE_SECONDS, download.clone())])
                .store_downloads()
                .len(),
            0
        );
        assert_eq!(
            evidence(&[(10, download), (5, finished)])
                .store_downloads()
                .len(),
            0
        );
    }
}

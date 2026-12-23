use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions, TryLockError},
    net::IpAddr,
    os::unix::fs::OpenOptionsExt,
    path::Path,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, params};
use serde::Serialize;

use crate::{
    evidence::now,
    geo::{self, Geo},
    identity::Owner,
    nettop::Row,
    usage::Traffic,
};

const FLUSH_INTERVAL: Duration = Duration::from_secs(10);
const USAGE_DAYS: i64 = 30;
const DESTINATION_DAYS: i64 = 90;
const DAY: i64 = 86_400;
const MIN_RECORDED_DAYS: i64 = 3;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS usage (
    minute INTEGER NOT NULL,
    app TEXT NOT NULL,
    tool TEXT NOT NULL,
    down INTEGER NOT NULL,
    up INTEGER NOT NULL,
    PRIMARY KEY (minute, app, tool)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS destinations (
    app TEXT NOT NULL,
    tool TEXT NOT NULL,
    ip TEXT NOT NULL,
    network TEXT,
    country TEXT,
    first_seen INTEGER NOT NULL,
    last_seen INTEGER NOT NULL,
    PRIMARY KEY (app, tool, ip)
) WITHOUT ROWID;
";

pub type UsualNetworks = HashMap<String, HashSet<String>>;

pub struct Store(Connection);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Source {
    app: String,
    tool: String,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct PastApp {
    #[serde(flatten)]
    pub total: PastUsage,
    pub tools: Vec<PastUsage>,
}

#[derive(Debug, Default, PartialEq, Serialize)]
pub struct PastUsage {
    pub name: String,
    pub down_bytes: u64,
    pub up_bytes: u64,
}

impl PastUsage {
    fn total(&self) -> u64 {
        self.down_bytes + self.up_bytes
    }
}

#[derive(Debug, PartialEq, Serialize)]
pub struct PastDestination {
    pub app: String,
    pub tool: Option<String>,
    pub ip: String,
    pub network: Option<String>,
    pub country: Option<String>,
    pub first_seen: String,
    pub last_seen: String,
}

impl Store {
    pub fn open() -> Result<Self> {
        let directory = geo::directory().context("could not find your home folder")?;
        fs::create_dir_all(&directory)?;
        Self::open_in(&directory)
    }

    fn open_in(directory: &Path) -> Result<Self> {
        let path = directory.join("history.db");
        // SQLite gives its extra files the same permissions as the database.
        private_file(&path)?;
        let connection = Connection::open(&path)?;
        connection.busy_timeout(Duration::from_secs(2))?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        Self::new(connection)
    }

    fn new(connection: Connection) -> Result<Self> {
        connection.execute_batch(SCHEMA)?;
        Ok(Self(connection))
    }

    pub fn open_existing() -> Result<Option<Self>> {
        match geo::directory() {
            Some(directory) if directory.join("history.db").exists() => {
                Self::open_in(&directory).map(Some)
            }
            _ => Ok(None),
        }
    }

    pub fn usual_networks(&self, geo: &Geo, now: i64) -> Result<UsualNetworks> {
        let mut statement = self.0.prepare(
            "SELECT app, ip, network FROM destinations
             WHERE tool = '' AND first_seen < ?1 AND app IN (
                SELECT app FROM usage WHERE tool = '' AND minute < ?1
                GROUP BY app HAVING COUNT(DISTINCT minute / 86400) >= ?2)",
        )?;
        let rows = statement.query_map([now - DAY, MIN_RECORDED_DAYS], |row| {
            let network: Option<String> = row.get(2)?;
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, network))
        })?;
        let mut usual = UsualNetworks::new();
        for row in rows {
            let (app, ip, network) = row?;
            let network = match network {
                Some(network) => Some(network),
                None => geo.locate(ip.parse()?).network,
            };
            usual.entry(app).or_default().extend(network);
        }
        Ok(usual)
    }

    pub fn clear(&self) -> Result<()> {
        self.0.execute_batch(
            "DELETE FROM usage; DELETE FROM destinations; VACUUM; PRAGMA wal_checkpoint(TRUNCATE);",
        )?;
        Ok(())
    }

    fn remove_expired(&self, now: i64) -> Result<()> {
        self.0.execute(
            "DELETE FROM usage WHERE minute < ?1",
            [now - USAGE_DAYS * DAY],
        )?;
        self.0.execute(
            "DELETE FROM destinations WHERE last_seen < ?1",
            [now - DESTINATION_DAYS * DAY],
        )?;
        Ok(())
    }

    pub fn usage_since(&self, start: i64) -> Result<Vec<PastApp>> {
        let mut statement = self.0.prepare(
            "SELECT app, tool, SUM(down), SUM(up) FROM usage WHERE minute >= ?1 GROUP BY app, tool",
        )?;
        let rows = statement.query_map([start - start.rem_euclid(60)], |row| {
            let source: (String, String) = (row.get(0)?, row.get(1)?);
            let bytes: (i64, i64) = (row.get(2)?, row.get(3)?);
            Ok((source, bytes))
        })?;

        let mut apps: HashMap<String, PastApp> = HashMap::new();
        for row in rows {
            let ((name, tool), (down, up)) = row?;
            let (down, up) = (down.cast_unsigned(), up.cast_unsigned());
            let app = apps.entry(name.clone()).or_insert_with(|| PastApp {
                total: PastUsage {
                    name,
                    ..PastUsage::default()
                },
                tools: Vec::new(),
            });
            app.total.down_bytes += down;
            app.total.up_bytes += up;
            if !tool.is_empty() {
                app.tools.push(PastUsage {
                    name: tool,
                    down_bytes: down,
                    up_bytes: up,
                });
            }
        }
        let mut apps: Vec<PastApp> = apps.into_values().collect();
        apps.sort_by(|a, b| by_size(&a.total, &b.total));
        for app in &mut apps {
            app.tools.sort_by(by_size);
        }
        Ok(apps)
    }

    pub fn destinations(&self, name: &str, start: i64) -> Result<Vec<PastDestination>> {
        let mut statement = self.0.prepare(
            "SELECT app, NULLIF(tool, ''), ip, network, country,
                    strftime('%Y-%m-%d %H:%M', first_seen, 'unixepoch', 'localtime'),
                    strftime('%Y-%m-%d %H:%M', last_seen, 'unixepoch', 'localtime')
             FROM destinations
             WHERE last_seen >= ?2 AND (instr(lower(app), ?1) OR instr(lower(tool), ?1))
             ORDER BY app, tool, last_seen DESC, ip",
        )?;
        let rows = statement.query_map(params![name.to_lowercase(), start], |row| {
            Ok(PastDestination {
                app: row.get(0)?,
                tool: row.get(1)?,
                ip: row.get(2)?,
                network: row.get(3)?,
                country: row.get(4)?,
                first_seen: row.get(5)?,
                last_seen: row.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

fn by_size(a: &PastUsage, b: &PastUsage) -> std::cmp::Ordering {
    b.total().cmp(&a.total()).then_with(|| a.name.cmp(&b.name))
}

fn private_file(path: &Path) -> Result<File> {
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(path)
        .with_context(|| format!("could not open {}", path.display()))
}

pub struct Recorder {
    store: Store,
    _lock: Option<File>,
    has_baseline: bool,
    usage: HashMap<(i64, Source), Traffic>,
    destinations: HashSet<(Source, IpAddr)>,
    last_flush: Instant,
}

impl Recorder {
    pub fn open() -> Result<Option<Self>> {
        let directory = geo::directory().context("could not find your home folder")?;
        fs::create_dir_all(&directory)?;
        let lock = private_file(&directory.join("history.lock"))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(None),
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
        let store = Store::open_in(&directory)?;
        store.remove_expired(now())?;
        Ok(Some(Self::new(store, Some(lock))))
    }

    fn new(store: Store, lock: Option<File>) -> Self {
        Self {
            store,
            _lock: lock,
            has_baseline: false,
            usage: HashMap::new(),
            destinations: HashSet::new(),
            last_flush: Instant::now(),
        }
    }

    pub fn record(&mut self, rows: &[(Owner, Row)], geo: &Geo) -> Result<()> {
        self.add(rows, now());
        if self.last_flush.elapsed() >= FLUSH_INTERVAL {
            self.flush(geo, now())?;
        }
        Ok(())
    }

    fn add(&mut self, rows: &[(Owner, Row)], now: i64) {
        let minute = now - now.rem_euclid(60);
        for (owner, row) in rows {
            let source = Source {
                app: owner.app.clone(),
                tool: owner.tool.clone().unwrap_or_default(),
            };
            for connection in &row.connections {
                if let Some(remote) = connection.remote {
                    self.destinations.insert((source.clone(), remote.address));
                }
            }
            if self.has_baseline && row.traffic != Traffic::default() {
                *self.usage.entry((minute, source)).or_default() += row.traffic;
            }
        }
        self.has_baseline = true;
    }

    pub fn finish(&mut self, geo: &Geo) -> Result<()> {
        self.flush(geo, now())
    }

    fn flush(&mut self, geo: &Geo, now: i64) -> Result<()> {
        self.last_flush = Instant::now();
        let transaction = self.store.0.transaction()?;
        {
            let mut add_usage = transaction.prepare_cached(
                "INSERT INTO usage VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT DO UPDATE SET down = down + excluded.down, up = up + excluded.up",
            )?;
            for ((minute, source), traffic) in &self.usage {
                add_usage.execute(params![
                    minute,
                    source.app,
                    source.tool,
                    i64::try_from(traffic.down)?,
                    i64::try_from(traffic.up)?,
                ])?;
            }
            let mut add_destination = transaction.prepare_cached(
                "INSERT INTO destinations VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)
                 ON CONFLICT DO UPDATE SET last_seen = excluded.last_seen,
                    network = COALESCE(excluded.network, network),
                    country = COALESCE(excluded.country, country)",
            )?;
            for (source, address) in &self.destinations {
                let place = geo.locate(*address);
                add_destination.execute(params![
                    source.app,
                    source.tool,
                    address.to_string(),
                    place.network,
                    place.country,
                    now,
                ])?;
            }
        }
        transaction.commit()?;
        self.usage.clear();
        self.destinations.clear();
        Ok(())
    }
}

pub fn parse_period(text: &str) -> Result<i64> {
    let Some((index, unit)) = text.char_indices().next_back() else {
        bail!("use a number and a unit, such as 30m, 24h or 7d");
    };
    let seconds = match unit {
        'm' => 60,
        'h' => 3600,
        'd' => DAY,
        _ => bail!("use a number and a unit, such as 30m, 24h or 7d"),
    };
    let count: i64 = text[..index]
        .parse()
        .context("use a number and a unit, such as 30m, 24h or 7d")?;
    match count.checked_mul(seconds) {
        Some(period) if (1..=USAGE_DAYS * DAY).contains(&period) => Ok(period),
        _ => bail!("choose between 1m and {USAGE_DAYS}d"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::tests::row;

    const NOON: i64 = 1_798_200_000;

    fn recorder() -> Recorder {
        let store = Store::new(Connection::open_in_memory().unwrap()).unwrap();
        let mut recorder = Recorder::new(store, None);
        recorder.add(&[row("Slack", None, 9_000, &["192.0.2.1"])], NOON);
        recorder
    }

    fn flush(recorder: &mut Recorder, now: i64) {
        recorder.flush(&Geo::default(), now).unwrap();
    }

    #[test]
    fn adds_up_usage_across_saves() {
        let mut recorder = recorder();
        for (second, down) in [(1, 10), (2, 20), (70, 30)] {
            recorder.add(&[row("Slack", None, down, &[])], NOON + second);
            flush(&mut recorder, NOON + second);
        }
        let apps = recorder.store.usage_since(NOON).unwrap();
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].total.down_bytes, 60);
        let apps = recorder.store.usage_since(NOON + 60).unwrap();
        assert_eq!(apps[0].total.down_bytes, 30);
    }

    #[test]
    fn puts_tools_under_their_app() {
        let mut recorder = recorder();
        let rows = [
            row("Slack", None, 100, &[]),
            row("Terminal", Some("curl"), 50, &[]),
            row("Terminal", Some("git"), 70, &[]),
        ];
        recorder.add(&rows, NOON);
        flush(&mut recorder, NOON);
        let apps = recorder.store.usage_since(NOON).unwrap();
        let names: Vec<_> = apps.iter().map(|app| app.total.name.as_str()).collect();
        assert_eq!(names, ["Terminal", "Slack"]);
        assert_eq!(apps[0].total.down_bytes, 120);
        assert_eq!(apps[0].tools[0].name, "git");
    }

    #[test]
    fn remembers_when_a_destination_was_first_used() {
        let mut recorder = recorder();
        flush(&mut recorder, NOON);
        recorder.add(&[row("Slack", None, 1, &["192.0.2.1"])], NOON + DAY);
        flush(&mut recorder, NOON + DAY);
        let destinations = recorder.store.destinations("SLA", 0).unwrap();
        assert_eq!(destinations.len(), 1);
        assert_eq!(destinations[0].ip, "192.0.2.1");
        assert!(destinations[0].first_seen < destinations[0].last_seen);
        assert_eq!(recorder.store.destinations("mail", 0).unwrap().len(), 0);
    }

    #[test]
    fn removes_expired_and_cleared_data() {
        let mut recorder = recorder();
        recorder.add(&[row("Slack", None, 1, &["192.0.2.1"])], NOON);
        flush(&mut recorder, NOON);
        let store = &recorder.store;
        let count = || {
            let usage = store.usage_since(0).unwrap().len();
            (usage, store.destinations("", 0).unwrap().len())
        };
        store.remove_expired(NOON + DAY).unwrap();
        assert_eq!(count(), (1, 1));
        store.remove_expired(NOON + 31 * DAY).unwrap();
        assert_eq!(count(), (0, 1));
        store.clear().unwrap();
        assert_eq!(count(), (0, 0));
    }

    #[test]
    fn learns_usual_networks_after_enough_days() {
        let mut recorder = recorder();
        for day in 0..3 {
            recorder.add(&[row("Slack", None, 1, &[])], NOON + day * DAY);
            flush(&mut recorder, NOON + day * DAY);
        }
        let store = &recorder.store;
        store
            .0
            .execute("UPDATE destinations SET network = 'Example'", [])
            .unwrap();
        let usual = |now| store.usual_networks(&Geo::default(), now).unwrap();
        assert!(usual(NOON + 2 * DAY).is_empty());
        let usual = usual(NOON + 3 * DAY + 60);
        assert_eq!(usual["Slack"], HashSet::from(["Example".to_owned()]));
    }

    #[test]
    fn keeps_the_database_private() {
        use std::os::unix::fs::PermissionsExt;
        let name = format!("snitchy-test-{}", std::process::id());
        let directory = std::env::temp_dir().join(name);
        fs::create_dir_all(&directory).unwrap();
        let store = Store::open_in(&directory).unwrap();
        store.usage_since(0).unwrap();
        for file in fs::read_dir(&directory).unwrap() {
            let mode = file.unwrap().metadata().unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        drop(store);
        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn parses_periods() {
        for (text, seconds) in [("30m", 1800), ("24h", DAY), ("7d", 7 * DAY)] {
            assert_eq!(parse_period(text).unwrap(), seconds);
        }
        for text in [
            "",
            "h",
            "10",
            "0h",
            "-1h",
            "31d",
            "1w",
            "99999999999999999d",
        ] {
            assert!(parse_period(text).is_err(), "{text}");
        }
    }
}

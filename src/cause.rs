use std::path::Path;

use serde::Serialize;

use crate::{
    evidence::{Evidence, Seen, is_asset_service},
    services,
};

const MAX_NAMES: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    Known,
    Likely,
    Unknown,
}

impl Confidence {
    pub fn label(self) -> &'static str {
        match self {
            Self::Known => "Known",
            Self::Likely => "Likely",
            Self::Unknown => "Unknown",
        }
    }

    fn when_fresh(is_fresh: bool) -> Self {
        if is_fresh { Self::Known } else { Self::Likely }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Cause {
    pub confidence: Confidence,
    pub summary: String,
    pub evidence: Vec<String>,
}

pub struct Subject<'a> {
    pub name: &'a str,
    pub host: Option<&'a str>,
    pub executable: Option<&'a str>,
    pub tools: Vec<&'a str>,
}

pub fn explain(subject: &Subject, evidence: &Evidence) -> Cause {
    let path = subject.executable.unwrap_or_default();
    let process = Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();

    let specific = match process {
        "nsurlsessiond" => background_transfers(evidence),
        "mobileassetd" | "softwareupdated" => assets(evidence),
        "appstoreagent" | "appstored" => store(evidence),
        "backupd" => backup(evidence),
        _ => None,
    };
    if let Some(cause) = specific {
        return cause;
    }
    if let Some(service) = services::find(process) {
        return general_service(&service, process, evidence);
    }
    if let Some(host) = subject.host {
        return Cause {
            confidence: Confidence::Known,
            summary: format!("{} is running inside {host}", subject.name),
            evidence: vec![format!("Program: {path}")],
        };
    }
    if path.contains(".app/") {
        return Cause {
            confidence: Confidence::Known,
            summary: format!("{} itself is using the network", subject.name),
            evidence: vec![
                format!("Program: {path}"),
                "macOS does not record what an app's own traffic is for".to_owned(),
            ],
        };
    }
    if !subject.tools.is_empty() {
        return Cause {
            confidence: Confidence::Known,
            summary: format!("Tools running inside it: {}", list(&subject.tools)),
            evidence: Vec::new(),
        };
    }
    Cause {
        confidence: Confidence::Unknown,
        summary: "Snitchy does not know what this program is for".to_owned(),
        evidence: subject
            .executable
            .map(|path| format!("Program: {path}"))
            .into_iter()
            .collect(),
    }
}

fn general_service(service: &services::Service, process: &str, evidence: &Evidence) -> Cause {
    let reason = if matches!(process, "cloudd" | "bird") {
        "macOS does not say which app is syncing"
    } else if evidence.is_log_unavailable {
        "This account cannot read the macOS log, which would say more"
    } else {
        "This is what the service is for. macOS gave no details about this traffic"
    };
    Cause {
        confidence: Confidence::Likely,
        summary: service.purpose.to_owned(),
        evidence: vec![format!("macOS service: {process}"), reason.to_owned()],
    }
}

fn background_transfers(evidence: &Evidence) -> Option<Cause> {
    let transfers = evidence.transfers();
    let current = most_recent(&transfers)?;
    let mut names = Vec::new();
    let mut facts = Vec::new();
    for client in &current.what {
        if is_asset_service(client) {
            if let Some(cause) = assets(evidence) {
                names.push(cause.summary.trim_start_matches("Downloading ").to_owned());
                facts.extend(cause.evidence);
            } else {
                names.push("extra macOS files".to_owned());
            }
            facts.push("nsurlsessiond log: transfer for the macOS asset service".to_owned());
        } else {
            names.push(format!("files for {client}"));
            facts.push(format!("nsurlsessiond log: transfer for {client}"));
        }
    }
    Some(Cause {
        confidence: Confidence::when_fresh(current.is_fresh),
        summary: format!("Transferring {}", list(&names)),
        evidence: facts,
    })
}

fn assets(evidence: &Evidence) -> Option<Cause> {
    let assets = evidence.assets();
    let current = most_recent(&assets)?;
    let mut names: Vec<String> = Vec::new();
    for asset in &current.what {
        let name = asset_name(asset);
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let mut summary = format!("Downloading {}", list(&names));
    let mut facts: Vec<String> = current
        .what
        .iter()
        .take(MAX_NAMES)
        .map(|asset| format!("mobileassetd log: started {asset}"))
        .collect();
    if let Some(progress) = evidence.asset_progress() {
        let percent = u128::from(progress.written) * 100 / u128::from(progress.expected);
        summary = format!("{summary}, {}% done", percent.min(100));
        facts.push(format!(
            "mobileassetd log: {} of {}",
            format_size(progress.written),
            format_size(progress.expected)
        ));
    }
    Some(Cause {
        confidence: Confidence::when_fresh(current.is_fresh),
        summary,
        evidence: facts,
    })
}

fn asset_name(asset: &str) -> String {
    let name = asset
        .strip_prefix("com.apple.MobileAsset.")
        .unwrap_or(asset);
    let known = [
        ("SoftwareUpdate", "a macOS update"),
        ("UAF.FM", "Apple Intelligence models"),
        ("Siri", "Siri files"),
        ("VoiceServices", "Siri voices"),
        ("Translation", "Translation languages"),
        ("MetalToolchain", "Metal tools for Xcode"),
        ("DeveloperDocumentation", "Xcode documentation"),
    ];
    known
        .iter()
        .find(|(part, _)| name.contains(part))
        .map_or_else(
            || format!("macOS files ({name})"),
            |(_, known)| (*known).to_owned(),
        )
}

fn store(evidence: &Evidence) -> Option<Cause> {
    let downloads = evidence.store_downloads();
    let current = most_recent(&downloads)?;
    let names: Vec<String> = current
        .what
        .iter()
        .map(|(app, is_update)| {
            let action = if *is_update { "updating" } else { "installing" };
            format!("{action} {app}")
        })
        .collect();
    let mut summary = list(&names);
    if let Some(first) = summary.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    let facts = names.iter().map(|name| format!("App Store log: {name}"));
    Some(Cause {
        confidence: Confidence::when_fresh(current.is_fresh),
        summary,
        evidence: facts.collect(),
    })
}

fn backup(evidence: &Evidence) -> Option<Cause> {
    let progress = match evidence.backup()?.percent {
        Some(percent) => format!("Backing up your Mac, {percent}% done"),
        None => "Backing up your Mac".to_owned(),
    };
    Some(Cause {
        confidence: Confidence::Known,
        summary: progress,
        evidence: vec!["tmutil status: a backup is running".to_owned()],
    })
}

struct Current<'a, T> {
    what: Vec<&'a T>,
    is_fresh: bool,
}

fn most_recent<'a, T>(seen: &[Seen<&'a T>]) -> Option<Current<'a, T>> {
    let is_fresh = seen.first()?.is_fresh;
    let what = seen
        .iter()
        .filter(|entry| entry.is_fresh == is_fresh)
        .map(|entry| entry.what)
        .collect();
    Some(Current { what, is_fresh })
}

fn list(names: &[impl AsRef<str>]) -> String {
    let shown = names.len().min(MAX_NAMES);
    let shown_names: Vec<&str> = names[..shown].iter().map(AsRef::as_ref).collect();
    match (names.len() - shown, shown_names.split_last()) {
        (0, Some((last, rest))) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        (0, _) => shown_names.join(""),
        (more, _) => format!("{} and {more} more", shown_names.join(", ")),
    }
}

fn format_size(bytes: u64) -> String {
    crate::output::format_rate(bytes).replace("/s", "")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evidence::{Backup, Event, tests::evidence};

    fn service(path: &str, events: &[(i64, Event)]) -> Cause {
        let subject = Subject {
            name: "Service",
            host: None,
            executable: Some(path),
            tools: Vec::new(),
        };
        explain(&subject, &evidence(events))
    }

    fn transfer(client: &str) -> Event {
        Event::BackgroundTransfer {
            client: client.to_owned(),
        }
    }

    fn asset(name: &str) -> Event {
        Event::AssetStarted {
            asset: format!("com.apple.MobileAsset.{name}"),
        }
    }

    const DOWNLOADER: &str = "/usr/libexec/nsurlsessiond";

    #[test]
    fn follows_a_background_download_to_the_asset_and_its_progress() {
        let progress = Event::AssetProgress {
            job: "JOB".to_owned(),
            expected: 2_000_000_000,
            written: 1_300_000_000,
        };
        let cause = service(
            DOWNLOADER,
            &[
                (5, transfer("com.apple.MobileAsset.DownloadService.Builtin")),
                (5, asset("UAF.FM.GenerativeModels")),
                (5, progress),
            ],
        );
        assert_eq!(cause.confidence, Confidence::Known);
        assert_eq!(
            cause.summary,
            "Transferring Apple Intelligence models, 65% done"
        );
        assert!(
            cause
                .evidence
                .iter()
                .any(|fact| fact.contains("1.3 GB of 2.0 GB"))
        );
    }

    #[test]
    fn names_the_app_behind_a_background_download() {
        let cause = service(DOWNLOADER, &[(5, transfer("Podcasts"))]);
        assert_eq!(cause.summary, "Transferring files for Podcasts");
    }

    #[test]
    fn is_less_sure_about_older_evidence() {
        let cause = service(DOWNLOADER, &[(300, transfer("Podcasts"))]);
        assert_eq!(cause.confidence, Confidence::Likely);
        let cause = service(
            DOWNLOADER,
            &[(300, transfer("Podcasts")), (5, transfer("Music"))],
        );
        assert_eq!(cause.summary, "Transferring files for Music");
    }

    #[test]
    fn describes_a_service_without_claiming_more() {
        let cause = service(DOWNLOADER, &[]);
        assert_eq!(cause.confidence, Confidence::Likely);
        assert!(cause.summary.contains("in the background"));
        let cause = service("/usr/libexec/exampled", &[]);
        assert_eq!(cause.confidence, Confidence::Unknown);
    }

    #[test]
    fn explains_app_store_updates_and_backups() {
        let update = Event::StoreDownload {
            app: "Xcode".to_owned(),
            is_update: true,
        };
        let backup = Event::Backup(Backup { percent: Some(42) });
        for (path, event, summary, confidence) in [
            (
                "/x/appstoreagent",
                update,
                "Updating Xcode",
                Confidence::Known,
            ),
            (
                "/x/backupd",
                backup,
                "Backing up your Mac, 42% done",
                Confidence::Known,
            ),
        ] {
            let cause = service(path, &[(5, event)]);
            assert_eq!(
                (cause.summary.as_str(), cause.confidence),
                (summary, confidence)
            );
        }
    }

    #[test]
    fn explains_apps_and_tools() {
        let evidence = Evidence::default();
        let app = Subject {
            name: "Slack",
            host: None,
            executable: Some("/Applications/Slack.app/Contents/MacOS/Slack"),
            tools: Vec::new(),
        };
        assert_eq!(
            explain(&app, &evidence).summary,
            "Slack itself is using the network"
        );
        let tool = Subject {
            name: "curl",
            host: Some("Ghostty"),
            executable: Some("/usr/bin/curl"),
            tools: Vec::new(),
        };
        assert_eq!(
            explain(&tool, &evidence).summary,
            "curl is running inside Ghostty"
        );
        let host = Subject {
            name: "Ghostty",
            host: None,
            executable: None,
            tools: vec!["curl", "git"],
        };
        assert_eq!(
            explain(&host, &evidence).summary,
            "Tools running inside it: curl and git"
        );
    }

    #[test]
    fn shortens_long_lists() {
        assert_eq!(list(&["a"]), "a");
        assert_eq!(list(&["a", "b", "c"]), "a, b and c");
        assert_eq!(list(&["a", "b", "c", "d", "e"]), "a, b, c and 2 more");
    }
}

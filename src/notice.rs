use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread,
};

use crate::history::UsualNetworks;

const MAX_USUAL_NETWORKS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Signature {
    Identified,
    Unidentified,
    Changed,
    Unsigned,
    Unknown,
}

impl Signature {
    fn check(program: &Path) -> Self {
        // Only a requirement check proves the chain ends at Apple. Printed names can be faked.
        let checked = Command::new("/usr/bin/codesign")
            .args(["--verify", "--ignore-resources", "-R=anchor apple generic"])
            .arg(program)
            .stdin(Stdio::null())
            .output();
        let Ok(checked) = checked else {
            return Self::Unknown;
        };
        let message = String::from_utf8_lossy(&checked.stderr);
        if checked.status.success() {
            Self::Identified
        } else if message.contains("failed to satisfy specified code requirement") {
            Self::Unidentified
        } else if message.contains("not signed at all") {
            Self::Unsigned
        } else if message.contains("have been modified") {
            Self::Changed
        } else {
            Self::Unknown
        }
    }

    fn notice(self) -> Option<&'static str> {
        match self {
            Self::Unidentified => Some(
                "Its signature names no developer known to Apple, as with some open-source apps",
            ),
            Self::Changed => Some("The program was changed after its developer signed it"),
            Self::Unsigned => Some("It has no signature, so nothing shows who made it"),
            Self::Identified | Self::Unknown => None,
        }
    }
}

pub struct SignatureChecker {
    requests: Sender<PathBuf>,
    results: Receiver<(PathBuf, Signature)>,
    requested: HashSet<PathBuf>,
}

impl SignatureChecker {
    pub fn start() -> Self {
        let (requests, programs) = mpsc::channel::<PathBuf>();
        let (sender, results) = mpsc::channel();
        thread::spawn(move || {
            for program in programs {
                let signature = Signature::check(&program);
                if sender.send((program, signature)).is_err() {
                    return;
                }
            }
        });
        Self {
            requests,
            results,
            requested: HashSet::new(),
        }
    }

    pub fn request<'a>(&mut self, programs: impl IntoIterator<Item = &'a Path>) {
        for program in programs {
            if is_app(program) && self.requested.insert(program.to_owned()) {
                let _ = self.requests.send(program.to_owned());
            }
        }
    }

    pub fn drain(&self, notices: &mut Notices) -> bool {
        let mut has_changed = false;
        for (program, signature) in self.results.try_iter() {
            notices.signatures.insert(program, signature);
            has_changed = true;
        }
        has_changed
    }
}

#[derive(Default)]
pub struct Notices {
    signatures: HashMap<PathBuf, Signature>,
    usual_networks: UsualNetworks,
}

impl Notices {
    pub fn new(usual_networks: UsualNetworks) -> Self {
        Self {
            signatures: HashMap::new(),
            usual_networks,
        }
    }

    pub fn check(&mut self, program: &Path) {
        if is_app(program) && !self.signatures.contains_key(program) {
            let signature = Signature::check(program);
            self.signatures.insert(program.to_owned(), signature);
        }
    }

    pub fn about_program(&self, program: &Path) -> Vec<String> {
        let home = std::env::home_dir().unwrap_or_default();
        let signature = self.signatures.get(program);
        location_notice(program, &home)
            .into_iter()
            .chain(signature.and_then(|signature| signature.notice()))
            .map(str::to_owned)
            .collect()
    }

    pub fn about_networks<'a>(
        &self,
        app: &str,
        networks: impl IntoIterator<Item = &'a str>,
    ) -> Option<String> {
        const MAX_NAMES: usize = 2;
        let usual = self.usual_networks.get(app)?;
        if usual.is_empty() || usual.len() > MAX_USUAL_NETWORKS {
            return None;
        }
        let new: BTreeSet<&str> = networks
            .into_iter()
            .filter(|network| !usual.contains(*network))
            .collect();
        let names: Vec<&str> = new.iter().copied().take(MAX_NAMES).collect();
        let names = match new.len() {
            0 => return None,
            1 | 2 => names.join(" or "),
            3 => format!("{} or 1 other", names.join(", ")),
            count => format!("{} or {} others", names.join(", "), count - MAX_NAMES),
        };
        Some(format!(
            "It has not used {names} before, going by your Snitchy history"
        ))
    }
}

fn is_app(program: &Path) -> bool {
    program
        .ancestors()
        .any(|part| part.extension().is_some_and(|kind| kind == "app"))
}

fn location_notice(program: &Path, home: &Path) -> Option<&'static str> {
    let is_in = |directory: &str| program.starts_with(directory);
    let is_in_home =
        |directory: &str| !home.as_os_str().is_empty() && program.starts_with(home.join(directory));
    if program
        .components()
        .any(|part| part.as_os_str() == "AppTranslocation")
    {
        Some("It was downloaded and never moved to Applications, so macOS runs a temporary copy")
    } else if [
        "/tmp",
        "/private/tmp",
        "/private/var/tmp",
        "/private/var/folders",
    ]
    .into_iter()
    .any(is_in)
    {
        Some("It is running from a temporary folder")
    } else if is_in_home("Downloads") {
        Some("It is running from your Downloads folder")
    } else if is_in_home(".Trash") {
        Some("It is running from the Trash")
    } else if is_in("/Users/Shared") {
        Some("It is running from a folder shared by all accounts on this Mac")
    } else if is_in("/Volumes") {
        Some("It is running from a disk image or external drive")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn location(program: &str) -> Option<&'static str> {
        location_notice(Path::new(program), Path::new("/Users/example"))
    }

    #[test]
    fn points_out_unusual_locations() {
        for (program, expected) in [
            ("/private/tmp/tool", "temporary folder"),
            (
                "/private/var/folders/x/AppTranslocation/1/d/A.app/Contents/MacOS/A",
                "never moved",
            ),
            ("/private/var/folders/x/build/tool", "temporary folder"),
            (
                "/Users/example/Downloads/A.app/Contents/MacOS/A",
                "Downloads",
            ),
            ("/Users/example/.Trash/A.app/Contents/MacOS/A", "Trash"),
            ("/Users/Shared/tool", "shared"),
            ("/Volumes/Installer/A.app/Contents/MacOS/A", "disk image"),
        ] {
            assert!(location(program).unwrap().contains(expected), "{program}");
        }
    }

    #[test]
    fn accepts_usual_locations() {
        for program in [
            "/Applications/A.app/Contents/MacOS/A",
            "/opt/homebrew/bin/git",
            "/usr/bin/curl",
            "/Users/example/.local/bin/tool",
            "/Users/example/code/project/target/release/tool",
            "/Users/example/DownloadsManager/tool",
        ] {
            assert_eq!(location(program), None, "{program}");
        }
    }

    #[test]
    fn tells_signatures_apart() {
        let system = Path::new("/usr/bin/true");
        assert_eq!(Signature::check(system), Signature::Identified);
        let missing = Path::new("/nonexistent/program");
        assert_eq!(Signature::check(missing), Signature::Unknown);

        let name = format!("snitchy-signature-{}", std::process::id());
        let copy = std::env::temp_dir().join(name);
        std::fs::write(&copy, std::fs::read(system).unwrap()).unwrap();
        let codesign = |arguments: &[&str]| {
            let mut command = Command::new("/usr/bin/codesign");
            let output = command.args(arguments).arg(&copy).output().unwrap();
            assert!(output.status.success());
        };
        codesign(&["--force", "--sign", "-"]);
        assert_eq!(Signature::check(&copy), Signature::Unidentified);
        codesign(&["--remove-signature"]);
        assert_eq!(Signature::check(&copy), Signature::Unsigned);
        std::fs::remove_file(&copy).unwrap();
    }

    #[test]
    fn points_out_networks_an_app_has_not_used() {
        let usual = |count: usize| (0..count).map(|index| format!("Network {index}")).collect();
        let notices = Notices::new(HashMap::from([
            ("Mail".to_owned(), usual(2)),
            ("Browser".to_owned(), usual(MAX_USUAL_NETWORKS + 1)),
        ]));
        let about =
            |app, networks: &[&'static str]| notices.about_networks(app, networks.iter().copied());
        assert_eq!(about("Mail", &["Network 1"]), None);
        assert!(
            about("Mail", &["Network 1", "Other"])
                .unwrap()
                .contains("used Other before")
        );
        assert!(
            about("Mail", &["A", "B", "C", "C"])
                .unwrap()
                .contains("A, B or 1 other")
        );
        assert_eq!(about("Browser", &["Other"]), None);
        assert_eq!(about("Unrecorded", &["Other"]), None);
    }

    #[test]
    fn checks_signatures_of_apps_only() {
        let app = Path::new("/Applications/A.app/Contents/MacOS/A");
        let tool = Path::new("/opt/homebrew/bin/git");
        let mut notices = Notices::default();
        for program in [app, tool] {
            notices
                .signatures
                .insert(program.to_owned(), Signature::Unsigned);
        }
        assert!(is_app(app) && !is_app(tool));
        assert_eq!(notices.about_program(app).len(), 1);

        let mut checker = SignatureChecker::start();
        checker.request([tool]);
        assert_eq!(checker.requested.len(), 0);
    }
}

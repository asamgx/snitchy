use std::path::{Component, Path, PathBuf};

use crate::process::Process;

#[derive(Clone, Debug, PartialEq)]
pub struct Owner {
    pub app: String,
    pub tool: Option<String>,
    pub is_vpn: bool,
}

pub fn identify(process: &Process, fallback_name: &str) -> Owner {
    let is_vpn = is_vpn(process);
    let Some(executable) = process.executable.as_deref() else {
        return Owner {
            app: service_name(fallback_name).map_or_else(|| visible(fallback_name), str::to_owned),
            tool: None,
            is_vpn,
        };
    };

    let own_bundle = bundle(executable);
    let host_bundle = process
        .responsible
        .as_deref()
        .and_then(bundle)
        .or_else(|| own_bundle.clone())
        .or_else(|| {
            let has_responsible = process.responsible.is_some();
            (!has_responsible && !is_system_component(executable))
                .then(|| process.ancestors.iter().find_map(|path| bundle(path)))
                .flatten()
        });

    let Some(host) = host_bundle else {
        return Owner {
            app: standalone_name(executable, &process.arguments),
            tool: None,
            is_vpn,
        };
    };

    let tool = if own_bundle.as_ref() == Some(&host) || is_system_component(executable) {
        None
    } else if let Some(own) = &own_bundle {
        Some(bundle_name(own))
    } else {
        Some(tool_name(executable, &process.arguments))
    };
    Owner {
        app: bundle_name(&host),
        tool,
        is_vpn,
    }
}

fn is_vpn(process: &Process) -> bool {
    let Some(executable) = process.executable.as_deref() else {
        return false;
    };
    let is_network_extension = executable.starts_with("/Library/SystemExtensions")
        && file_name(executable).contains("network-extension");
    let is_known = matches!(
        file_name(executable).as_str(),
        "CloudflareWARP" | "openvpn" | "tailscaled" | "wireguard-go"
    );
    is_network_extension || is_known
}

fn bundle(path: &Path) -> Option<PathBuf> {
    let mut found = PathBuf::new();
    for component in path.components() {
        found.push(component);
        if let Component::Normal(name) = component
            && Path::new(name)
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("app"))
        {
            return Some(found);
        }
    }
    None
}

fn bundle_name(bundle: &Path) -> String {
    file_stem(bundle)
}

fn file_stem(path: &Path) -> String {
    visible(&path.file_stem().unwrap_or_default().to_string_lossy())
}

fn file_name(path: &Path) -> String {
    visible(&path.file_name().unwrap_or_default().to_string_lossy())
}

pub fn visible(name: &str) -> String {
    name.chars()
        .filter(|&letter| !letter.is_control() && !is_invisible(letter))
        .collect()
}

fn is_invisible(letter: char) -> bool {
    matches!(
        letter,
        '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}'
    )
}

fn is_system_component(executable: &Path) -> bool {
    ["/System", "/usr/libexec", "/usr/sbin"]
        .iter()
        .any(|directory| executable.starts_with(directory))
}

fn standalone_name(executable: &Path, arguments: &[String]) -> String {
    service_name(&file_name(executable))
        .map_or_else(|| tool_name(executable, arguments), str::to_owned)
}

fn tool_name(executable: &Path, arguments: &[String]) -> String {
    let name = command_name(executable);
    if let Some(interpreter) = interpreter(&name) {
        return match script_name(arguments) {
            Some(script) => format!("{interpreter} ({script})"),
            None => interpreter.to_owned(),
        };
    }
    match name.as_str() {
        "claude" => "Claude Code".to_owned(),
        "codex" => "Codex".to_owned(),
        "git-remote-http" | "git-remote-https" => "git".to_owned(),
        _ => name,
    }
}

fn command_name(executable: &Path) -> String {
    let name = file_name(executable);
    let is_version = name.starts_with(|first: char| first.is_ascii_digit());
    match executable.parent() {
        Some(versions) if is_version && versions.ends_with("versions") => {
            versions.parent().map_or(name, file_name)
        }
        _ => name,
    }
}

fn interpreter(name: &str) -> Option<&'static str> {
    let base = name.trim_end_matches(|last: char| last.is_ascii_digit() || last == '.');
    ["node", "python", "ruby", "perl", "deno", "bun"]
        .into_iter()
        .find(|interpreter| base.eq_ignore_ascii_case(interpreter))
}

fn script_name(arguments: &[String]) -> Option<String> {
    let mut arguments = arguments.iter().skip(1).map(String::as_str);
    let script = loop {
        match arguments.next()? {
            "-c" | "-e" | "-p" | "-pe" | "--eval" | "--print" => return None,
            "-m" => break arguments.next()?,
            "run" => {}
            flag if flag.starts_with('-') => {}
            script => break script,
        }
    };
    let name = file_name(Path::new(script));
    let is_plain = name
        .chars()
        .all(|letter| letter.is_ascii_alphanumeric() || "._-".contains(letter));
    (is_plain && (1..=40).contains(&name.len())).then_some(name)
}

fn service_name(name: &str) -> Option<&'static str> {
    Some(match name {
        "apsd" => "Apple push notifications",
        "appstoreagent" | "appstored" => "App Store",
        "bird" | "cloudd" => "iCloud",
        "com.apple.Safari.SafeBrowsing.Service" => "Safari Safe Browsing",
        "io.tailscale.ipn.macsys.network-extension" => "Tailscale",
        "mDNSResponder" => "DNS lookups",
        "mobileassetd" => "macOS asset downloads",
        "netbiosd" => "Windows file sharing discovery",
        "nsurlsessiond" => "macOS background downloads",
        "rapportd" => "Nearby Apple devices",
        "sharingd" => "AirDrop and sharing",
        "softwareupdated" => "macOS software updates",
        "syspolicyd" => "macOS app security checks",
        "timed" => "Date and time",
        "trustd" => "Certificate checks",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TERMINAL: &str = "/Applications/Ghostty.app/Contents/MacOS/ghostty";

    fn owner(executable: &str, responsible: Option<&str>, arguments: &[&str]) -> (String, String) {
        let process = Process {
            executable: Some(executable.into()),
            responsible: responsible.map(Into::into),
            ancestors: Vec::new(),
            arguments: arguments.iter().map(ToString::to_string).collect(),
        };
        let owner = identify(&process, "fallback");
        (owner.app, owner.tool.unwrap_or_default())
    }

    fn pair(app: &str, tool: &str) -> (String, String) {
        (app.to_owned(), tool.to_owned())
    }

    #[test]
    fn merges_helpers_into_their_app() {
        let helper = "/Applications/Slack.app/Contents/Frameworks/Slack Helper.app/Contents/MacOS/Slack Helper";
        let app = "/Applications/Slack.app/Contents/MacOS/Slack";
        assert_eq!(owner(helper, Some(app), &[]), pair("Slack", ""));
        assert_eq!(owner(helper, None, &[]), pair("Slack", ""));
    }

    #[test]
    fn merges_shared_system_components_into_the_app_using_them() {
        let webkit = "/System/Library/Frameworks/WebKit.framework/com.apple.WebKit.Networking";
        let app = "/Applications/Spotify.app/Contents/MacOS/Spotify";
        assert_eq!(owner(webkit, Some(app), &[]), pair("Spotify", ""));
    }

    #[test]
    fn shows_tools_under_the_app_they_run_in() {
        assert_eq!(
            owner("/usr/bin/curl", Some(TERMINAL), &[]),
            pair("Ghostty", "curl")
        );
        assert_eq!(
            owner("/opt/homebrew/bin/claude", Some(TERMINAL), &[]),
            pair("Ghostty", "Claude Code")
        );
    }

    #[test]
    fn a_desktop_app_is_not_its_command_line_tool() {
        let app = "/Applications/Claude.app/Contents/MacOS/Claude";
        assert_eq!(owner(app, Some(app), &[]), pair("Claude", ""));
        assert_eq!(
            owner("/opt/homebrew/bin/claude", Some(app), &[]),
            pair("Claude", "Claude Code")
        );
    }

    #[test]
    fn names_tools_installed_by_version_number() {
        let path = "/Users/example/.local/share/claude/versions/2.1.0";
        assert_eq!(
            owner(path, Some(TERMINAL), &[]),
            pair("Ghostty", "Claude Code")
        );
    }

    #[test]
    fn names_the_script_behind_an_interpreter() {
        let node = "/usr/local/bin/node";
        let python = "/usr/local/bin/python3.14";
        for (executable, arguments, expected) in [
            (
                node,
                &["node", "/srv/app/server.js", "--token=x"][..],
                "node (server.js)",
            ),
            (
                node,
                &["node", "--inspect", "server.js"][..],
                "node (server.js)",
            ),
            (
                python,
                &["python3", "-m", "http.server"][..],
                "python (http.server)",
            ),
            (python, &["python3"][..], "python"),
        ] {
            assert_eq!(
                owner(executable, Some(TERMINAL), arguments),
                pair("Ghostty", expected)
            );
        }
    }

    #[test]
    fn never_shows_inline_code_or_unusual_arguments() {
        for arguments in [
            &["node", "-e", "secret"][..],
            &["node", "--eval", "secret"][..],
            &["node", "https://example.com/a.js?key=secret"][..],
            &["node", "a b"][..],
        ] {
            assert_eq!(
                owner("/usr/local/bin/node", Some(TERMINAL), arguments),
                pair("Ghostty", "node")
            );
        }
    }

    #[test]
    fn gives_system_services_plain_names() {
        let path = "/usr/libexec/nsurlsessiond";
        let expected = pair("macOS background downloads", "");
        assert_eq!(owner(path, None, &[]), expected);
        assert_eq!(owner(path, Some(path), &[]), expected);
        assert_eq!(
            owner("/usr/libexec/exampled", None, &[]),
            pair("exampled", "")
        );
    }

    #[test]
    fn falls_back_to_ancestors_when_no_app_is_responsible() {
        let process = Process {
            executable: Some("/usr/bin/curl".into()),
            ancestors: vec!["/bin/zsh".into(), TERMINAL.into()],
            ..Process::default()
        };
        let owner = identify(&process, "curl");
        assert_eq!(owner.app, "Ghostty");
        assert_eq!(owner.tool.as_deref(), Some("curl"));
    }

    #[test]
    fn recognises_vpn_processes() {
        let process = |path: &str| Process {
            executable: Some(path.into()),
            ..Process::default()
        };
        let extension = "/Library/SystemExtensions/ID/com.example.network-extension.systemextension/Contents/MacOS/com.example.network-extension";
        assert!(is_vpn(&process(extension)));
        assert!(is_vpn(&process("/opt/homebrew/bin/openvpn")));
        assert!(!is_vpn(&process("/usr/bin/curl")));
        assert!(!is_vpn(&Process::default()));
    }

    #[test]
    fn removes_invisible_characters_from_names() {
        let app = "/Applications/\u{200E}Chat\u{1B}.app/Contents/MacOS/Chat";
        assert_eq!(owner(app, Some(app), &[]), pair("Chat", ""));
    }

    #[test]
    fn uses_the_reported_name_when_the_process_is_gone() {
        assert_eq!(identify(&Process::default(), "curl").app, "curl");
    }
}

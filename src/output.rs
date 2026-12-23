use std::{
    io::{self, Write},
    net::SocketAddr,
};

use crate::{
    cause::Cause,
    usage::{Destination, Rate, Report},
};

const MAX_COUNTRIES: usize = 3;

pub fn write_json(out: &mut impl Write, report: &Report) -> io::Result<()> {
    serde_json::to_writer_pretty(&mut *out, report)?;
    writeln!(out)
}

pub fn write_cause(out: &mut impl Write, name: &str, cause: &Cause) -> io::Result<()> {
    writeln!(out, "{name}: {}", cause.summary)?;
    writeln!(out, "  Confidence: {}", cause.confidence.label())?;
    for fact in &cause.evidence {
        writeln!(out, "  - {fact}")?;
    }
    Ok(())
}

struct Line {
    label: String,
    rate: Rate,
    place: String,
}

pub fn write_text(out: &mut impl Write, report: &Report, show_connections: bool) -> io::Result<()> {
    if report.apps.is_empty() {
        return writeln!(out, "Nothing used the network.");
    }
    let lines = lines(report, show_connections);
    let width = lines
        .iter()
        .map(|line| line.label.chars().count())
        .max()
        .unwrap_or_default();

    write_line(out, width, ["App", "Down", "Up", "Where"])?;
    for line in &lines {
        let down = format_rate(line.rate.down_bytes_per_second);
        let up = format_rate(line.rate.up_bytes_per_second);
        write_line(out, width, [&line.label, &down, &up, &line.place])?;
    }
    if !report.active_vpns.is_empty() {
        writeln!(
            out,
            "\nA VPN is on. {} also carries other apps' traffic, so that data is listed twice.",
            report.active_vpns.join(" and ")
        )?;
    }
    if report.apps.iter().any(|app| !app.countries.is_empty()) {
        writeln!(out, "\nIP data by DB-IP.com")?;
    }
    Ok(())
}

fn write_line(out: &mut impl Write, width: usize, columns: [&str; 4]) -> io::Result<()> {
    let [label, down, up, place] = columns;
    let line = format!("{label:width$}  {down:>10}  {up:>10}  {place}");
    writeln!(out, "{}", line.trim_end())
}

fn lines(report: &Report, show_connections: bool) -> Vec<Line> {
    let mut lines = Vec::new();
    for app in &report.apps {
        lines.push(Line {
            label: app.name.clone(),
            rate: app.rate,
            place: summarise(&app.countries),
        });
        if show_connections {
            lines.extend(
                app.destinations
                    .iter()
                    .map(|to| destination_line("    ", to)),
            );
        }
        for tool in &app.tools {
            let label = match tool.pids.len() {
                1 => format!("  └ {}", tool.name),
                count => format!("  └ {} ({count})", tool.name),
            };
            lines.push(Line {
                label,
                rate: tool.rate,
                place: summarise(&tool.countries),
            });
            if show_connections {
                let destinations = tool.destinations.iter();
                lines.extend(destinations.map(|to| destination_line("      ", to)));
            }
        }
    }
    lines
}

pub fn destination_label(destination: &Destination) -> String {
    match (destination.ip, destination.port) {
        (Some(ip), Some(port)) => SocketAddr::new(ip, port).to_string(),
        _ => "unknown destination".to_owned(),
    }
}

fn destination_line(indent: &str, destination: &Destination) -> Line {
    let label = destination_label(destination);
    let vpn = destination.uses_vpn.then(|| "via VPN".to_owned());
    let place = [&destination.network, &destination.country, &vpn];
    Line {
        label: format!("{indent}{label}"),
        rate: destination.rate,
        place: place
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", "),
    }
}

pub fn summarise(countries: &[String]) -> String {
    let shown = countries.len().min(MAX_COUNTRIES);
    let names = countries[..shown].join(", ");
    match countries.len() - shown {
        0 => names,
        more => format!("{names} +{more} more"),
    }
}

pub fn format_rate(bytes: u64) -> String {
    let (unit, name) = match bytes {
        0..1_000 => return format!("{bytes} B/s"),
        1_000..1_000_000 => (1_000, "KB/s"),
        1_000_000..1_000_000_000 => (1_000_000, "MB/s"),
        _ => (1_000_000_000, "GB/s"),
    };
    format!("{}.{} {name}", bytes / unit, bytes % unit * 10 / unit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::{App, Tool};

    fn rate(down: u64) -> Rate {
        Rate {
            down_bytes_per_second: down,
            up_bytes_per_second: 0,
        }
    }

    fn report() -> Report {
        let destination = Destination {
            ip: Some("2001:db8::1".parse().unwrap()),
            port: Some(443),
            network: Some("Example Networks".to_owned()),
            country: Some("Ireland".to_owned()),
            uses_vpn: true,
            rate: rate(1_200_000),
        };
        Report {
            apps: vec![App {
                name: "Terminal".to_owned(),
                pids: vec![1, 2, 3],
                executable: None,
                cause: None,
                rate: rate(1_250_000),
                countries: vec!["Ireland".to_owned()],
                destinations: Vec::new(),
                tools: vec![Tool {
                    name: "curl".to_owned(),
                    pids: vec![1, 2],
                    executable: None,
                    cause: None,
                    rate: rate(1_200_000),
                    countries: vec!["Ireland".to_owned()],
                    destinations: vec![destination],
                }],
            }],
            active_vpns: vec!["Example VPN".to_owned()],
        }
    }

    fn text(show_connections: bool) -> String {
        let mut out = Vec::new();
        write_text(&mut out, &report(), show_connections).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn formats_rates() {
        for (bytes, expected) in [
            (0, "0 B/s"),
            (999, "999 B/s"),
            (1_500, "1.5 KB/s"),
            (12_340_000, "12.3 MB/s"),
            (2_000_000_000, "2.0 GB/s"),
        ] {
            assert_eq!(format_rate(bytes), expected);
        }
    }

    #[test]
    fn indents_tools_under_their_app() {
        let text = text(false);
        let lines: Vec<_> = text.lines().collect();
        assert!(lines[1].starts_with("Terminal"));
        assert!(lines[1].contains("1.2 MB/s"));
        assert!(lines[1].ends_with("Ireland"));
        assert!(lines[2].starts_with("  └ curl (2)"));
        assert!(!text.contains("2001:db8::1"));
    }

    #[test]
    fn lists_connections_on_request() {
        let text = text(true);
        let line = text.lines().nth(3).unwrap();
        assert!(line.starts_with("      [2001:db8::1]:443"));
        assert!(line.ends_with("Example Networks, Ireland, via VPN"));
    }

    #[test]
    fn explains_vpn_double_counting_and_credits_the_database() {
        let text = text(false);
        assert!(text.contains("Example VPN also carries other apps' traffic"));
        assert!(text.ends_with("IP data by DB-IP.com\n"));
    }

    #[test]
    fn shortens_long_country_lists() {
        let countries = ["A", "B", "C", "D", "E"].map(str::to_owned);
        assert_eq!(summarise(&countries), "A, B, C +2 more");
        assert_eq!(summarise(&countries[..2]), "A, B");
        assert_eq!(summarise(&[]), "");
    }

    #[test]
    fn writes_json() {
        let mut out = Vec::new();
        write_json(&mut out, &report()).unwrap();
        let json: serde_json::Value = serde_json::from_slice(&out).unwrap();
        let tool = &json["apps"][0]["tools"][0];
        assert_eq!(json["apps"][0]["name"], "Terminal");
        assert_eq!(tool["down_bytes_per_second"], 1_200_000);
        assert_eq!(tool["destinations"][0]["country"], "Ireland");
    }
}

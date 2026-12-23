use std::io::{self, Write};

use crate::usage::{App, Entry};

pub fn write_json(out: &mut impl Write, apps: &[App]) -> io::Result<()> {
    serde_json::to_writer_pretty(&mut *out, &serde_json::json!({ "apps": apps }))?;
    writeln!(out)
}

pub fn write_text(out: &mut impl Write, apps: &[App]) -> io::Result<()> {
    if apps.is_empty() {
        return writeln!(out, "Nothing used the network.");
    }
    let rows: Vec<(String, &Entry)> = apps
        .iter()
        .flat_map(|app| {
            let tools = app.tools.iter().map(|tool| (tool_label(tool), tool));
            std::iter::once((app.total.name.clone(), &app.total)).chain(tools)
        })
        .collect();
    let width = rows
        .iter()
        .map(|(label, _)| label.chars().count())
        .max()
        .unwrap_or_default();

    writeln!(out, "{:width$}  {:>10}  {:>10}", "App", "Down", "Up")?;
    for (label, entry) in rows {
        writeln!(
            out,
            "{label:width$}  {:>10}  {:>10}",
            format_rate(entry.down_bytes_per_second),
            format_rate(entry.up_bytes_per_second),
        )?;
    }
    Ok(())
}

fn tool_label(tool: &Entry) -> String {
    match tool.processes {
        1 => format!("  └ {}", tool.name),
        count => format!("  └ {} ({count})", tool.name),
    }
}

fn format_rate(bytes: u64) -> String {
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

    fn entry(name: &str, processes: usize, down: u64) -> Entry {
        Entry {
            name: name.to_owned(),
            processes,
            down_bytes_per_second: down,
            up_bytes_per_second: 0,
        }
    }

    fn apps() -> Vec<App> {
        vec![App {
            total: entry("Terminal", 3, 1_250_000),
            tools: vec![entry("curl", 2, 1_200_000)],
        }]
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
        let mut out = Vec::new();
        write_text(&mut out, &apps()).unwrap();
        let text = String::from_utf8(out).unwrap();
        let lines: Vec<_> = text.lines().collect();
        assert!(lines[1].starts_with("Terminal"));
        assert!(lines[1].contains("1.2 MB/s"));
        assert!(lines[2].starts_with("  └ curl (2)"));
    }

    #[test]
    fn writes_json() {
        let mut out = Vec::new();
        write_json(&mut out, &apps()).unwrap();
        let json: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(json["apps"][0]["name"], "Terminal");
        assert_eq!(json["apps"][0]["tools"][0]["processes"], 2);
    }
}

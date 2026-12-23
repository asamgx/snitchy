mod cause;
mod evidence;
mod geo;
mod identity;
mod live;
mod nettop;
mod output;
mod process;
mod services;
mod tui;
mod usage;

use std::{
    collections::HashMap,
    io::{self, IsTerminal},
};

use anyhow::{Result, ensure};
use clap::{Parser, Subcommand};

use crate::{
    evidence::{Collector, Evidence},
    geo::Geo,
    identity::Owner,
    nettop::{Row, Sample},
    usage::{Report, Usage},
};

#[derive(Parser)]
#[command(version, about, args_conflicts_with_subcommands = true)]
#[allow(clippy::struct_excessive_bools)]
struct Cli {
    #[command(subcommand)]
    command: Option<Action>,

    /// Print one measurement instead of opening the live view
    #[arg(short, long)]
    once: bool,

    /// Measure for this many seconds, then print the result [default: 3]
    #[arg(short, long, value_parser = clap::value_parser!(u32).range(1..=3600))]
    seconds: Option<u32>,

    /// Include apps that used no data
    #[arg(short, long)]
    all: bool,

    /// Print the IP addresses each app talked to
    #[arg(short, long)]
    connections: bool,

    /// Print JSON instead of text
    #[arg(long)]
    json: bool,
}

#[derive(Subcommand)]
enum Action {
    /// Explain why an app is using the network
    Why {
        /// Part of the app's name
        app: String,
    },
    /// Download the latest offline country and network data
    UpdateDb,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match &cli.command {
        Some(Action::UpdateDb) => return geo::update(),
        Some(Action::Why { app }) => return print_why(app),
        None => {}
    }

    let geo = Geo::load();
    let prints_once = cli.once || cli.json || cli.connections || cli.seconds.is_some();
    if prints_once || !io::stdout().is_terminal() {
        print_once(&cli, &geo)
    } else {
        tui::run(geo, cli.all)
    }
}

fn print_once(cli: &Cli, geo: &Geo) -> Result<()> {
    let seconds = cli.seconds.unwrap_or(3);
    if io::stderr().is_terminal() {
        if !geo.is_complete() {
            eprintln!("Run `snitchy update-db` once to see countries and network owners.");
        }
        eprintln!("Measuring for {seconds} s...");
    }

    let report = if cli.json {
        measure_and_explain(seconds, geo, cli.all)?
    } else {
        measure(seconds)?.report(geo, cli.all)
    };
    let written = if cli.json {
        output::write_json(&mut io::stdout().lock(), &report)
    } else {
        output::write_text(&mut io::stdout().lock(), &report, cli.connections)
    };
    match written {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        result => Ok(result?),
    }
}

fn measure_and_explain(seconds: u32, geo: &Geo, include_idle: bool) -> Result<Report> {
    let mut collector = Collector::start()?;
    let mut report = measure(seconds)?.report(geo, include_idle);
    collector.wait_for_recent();
    let mut evidence = Evidence::default();
    collector.drain(&mut evidence);
    report.explain(&evidence);
    Ok(report)
}

fn print_why(name: &str) -> Result<()> {
    const SECONDS: u32 = 3;
    if io::stderr().is_terminal() {
        eprintln!("Measuring for {SECONDS} s and checking the macOS log...");
    }
    let report = measure_and_explain(SECONDS, &Geo::default(), true)?;
    let wanted = name.to_lowercase();
    let mut out = io::stdout().lock();
    let mut has_match = false;
    for app in &report.apps {
        let tools = app.tools.iter().map(|tool| (&tool.name, &tool.cause));
        for (name, cause) in [(&app.name, &app.cause)].into_iter().chain(tools) {
            if let Some(cause) = cause
                && name.to_lowercase().contains(&wanted)
            {
                output::write_cause(&mut out, name, cause)?;
                has_match = true;
            }
        }
    }
    ensure!(
        has_match,
        "nothing called \"{name}\" has a network connection"
    );
    Ok(())
}

fn measure(seconds: u32) -> Result<Usage> {
    let stream = nettop::Stream::start(Some(seconds))?;
    let mut owners = Owners::default();
    let mut usage = Usage::default();
    for sample in stream.samples() {
        let rows = owners.resolve(sample);
        usage.record_sample(rows.iter().map(|(owner, row)| (owner, row)));
    }
    ensure!(
        !usage.is_empty(),
        "nettop did not report any network traffic"
    );
    Ok(usage)
}

#[derive(Default)]
struct Owners(HashMap<i32, Owner>);

impl Owners {
    fn resolve(&mut self, sample: Sample) -> Vec<(Owner, Row)> {
        // macOS reuses pids, so forget the ones that are gone.
        self.0
            .retain(|pid, _| sample.iter().any(|row| row.pid == *pid));
        sample
            .into_iter()
            .map(|row| {
                let owner = self
                    .0
                    .entry(row.pid)
                    .or_insert_with(|| identity::identify(&process::inspect(row.pid), &row.name));
                (owner.clone(), row)
            })
            .collect()
    }
}

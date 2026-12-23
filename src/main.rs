mod geo;
mod identity;
mod live;
mod nettop;
mod output;
mod process;
mod tui;
mod usage;

use std::{
    collections::HashMap,
    io::{self, IsTerminal},
};

use anyhow::{Result, ensure};
use clap::{Parser, Subcommand};

use crate::{
    geo::Geo,
    identity::Owner,
    nettop::{Row, Sample},
    usage::Usage,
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
    /// Download the latest offline country and network data
    UpdateDb,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if let Some(Action::UpdateDb) = cli.command {
        return geo::update();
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

    let report = measure(seconds)?.report(geo, cli.all);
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

mod geo;
mod identity;
mod nettop;
mod output;
mod process;
mod usage;

use std::{
    collections::HashMap,
    io::{self, IsTerminal},
};

use anyhow::{Result, ensure};
use clap::{Parser, Subcommand};

use crate::{geo::Geo, identity::Owner, usage::Usage};

#[derive(Parser)]
#[command(version, about, args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Action>,

    /// How long to measure, in seconds
    #[arg(short, long, default_value_t = 3, value_parser = clap::value_parser!(u32).range(1..=3600))]
    seconds: u32,

    /// Include apps that used no data while measuring
    #[arg(short, long)]
    all: bool,

    /// List the IP addresses each app talked to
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
    if io::stderr().is_terminal() {
        if !geo.is_complete() {
            eprintln!("Run `snitchy update-db` once to see countries and network owners.");
        }
        eprintln!("Measuring for {} s...", cli.seconds);
    }

    let report = measure(cli.seconds)?.report(&geo, cli.all);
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
    let stream = nettop::Stream::start(seconds)?;
    let mut owners: HashMap<i32, Owner> = HashMap::new();
    let mut usage = Usage::default();

    for sample in stream.samples() {
        for row in &sample {
            owners
                .entry(row.pid)
                .or_insert_with(|| identity::identify(&process::inspect(row.pid), &row.name));
        }
        usage.record_sample(sample.iter().map(|row| (&owners[&row.pid], row)));
    }

    ensure!(
        !usage.is_empty(),
        "nettop did not report any network traffic"
    );
    Ok(usage)
}

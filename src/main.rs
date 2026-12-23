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
use clap::Parser;

use crate::{identity::Owner, usage::Usage};

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// How long to measure, in seconds
    #[arg(short, long, default_value_t = 3, value_parser = clap::value_parser!(u32).range(1..=3600))]
    seconds: u32,

    /// Include apps that used no data while measuring
    #[arg(short, long)]
    all: bool,

    /// Print JSON instead of text
    #[arg(long)]
    json: bool,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if io::stderr().is_terminal() {
        eprintln!("Measuring for {} s...", cli.seconds);
    }

    let usage = measure(cli.seconds)?;
    let apps = usage.apps(cli.all);
    let written = if cli.json {
        output::write_json(&mut io::stdout().lock(), &apps)
    } else {
        output::write_text(&mut io::stdout().lock(), &apps)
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
    let mut samples = 0;

    for sample in stream.samples() {
        let is_cumulative = samples == 0;
        for row in &sample {
            let owner = owners
                .entry(row.pid)
                .or_insert_with(|| identity::identify(&process::inspect(row.pid), &row.name));
            let traffic = if is_cumulative {
                usage::Traffic::default()
            } else {
                row.traffic
            };
            usage.record(owner, row.pid, traffic);
        }
        samples += 1;
    }

    ensure!(samples > 1, "nettop did not report any network traffic");
    usage.seconds = samples - 1;
    Ok(usage)
}

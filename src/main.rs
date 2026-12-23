mod cause;
mod evidence;
mod geo;
mod history;
mod identity;
mod live;
mod nettop;
mod notice;
mod output;
mod process;
mod services;
mod text;
mod theme;
mod tui;
mod usage;

use std::{
    collections::HashMap,
    io::{self, IsTerminal, Write},
};

use anyhow::{Result, ensure};
use clap::{Parser, Subcommand};

use crate::{
    evidence::{Collector, Evidence},
    geo::Geo,
    history::{Store, UsualNetworks},
    identity::Owner,
    nettop::{Row, Sample},
    notice::Notices,
    theme::Themes,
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

    /// Colours of the live view
    #[arg(long, value_enum, default_value_t)]
    theme: theme::Choice,

    /// Do not save history while the live view is open
    #[arg(long)]
    no_history: bool,
}

#[derive(Subcommand)]
enum Action {
    /// Explain why an app is using the network
    Why {
        /// Part of the app's name
        app: String,
    },
    /// Show which apps used the network while Snitchy was open
    History {
        /// Show the destinations of apps with this in their name
        app: Option<String>,

        /// How far back to look, such as 30m, 24h or 7d
        #[arg(short, long, default_value = "24h", value_parser = history::parse_period)]
        last: i64,

        /// Print JSON instead of text
        #[arg(long)]
        json: bool,

        /// Erase everything recorded so far
        #[arg(long, exclusive = true)]
        clear: bool,
    },
    /// Download the latest offline country and network data
    UpdateDb,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match &cli.command {
        Some(Action::UpdateDb) => return geo::update(),
        Some(Action::Why { app }) => return print_why(app),
        Some(Action::History { clear: true, .. }) => {
            Store::open()?.clear()?;
            println!("History erased.");
            return Ok(());
        }
        Some(Action::History {
            app, last, json, ..
        }) => return print_history(app.as_deref(), *last, *json),
        None => {}
    }

    let geo = Geo::load();
    let prints_once = cli.once || cli.json || cli.connections || cli.seconds.is_some();
    if prints_once || !io::stdout().is_terminal() {
        print_once(&cli, &geo)
    } else {
        let geo = if geo.is_complete() {
            geo
        } else {
            offer_places()?;
            Geo::load()
        };
        tui::run(geo, Themes::load(cli.theme), cli.all, !cli.no_history)
    }
}

fn offer_places() -> Result<()> {
    if !io::stdin().is_terminal() || geo::is_offer_declined() {
        return Ok(());
    }
    println!("Snitchy can show the country and owner of each address.");
    println!("This needs free offline data from DB-IP.com, about 20 MB on disk.");
    println!("Your connections are never looked up online.");
    print!("Download it now? [Y/n] ");
    io::stdout().flush()?;
    let mut answer = String::new();
    if io::stdin().read_line(&mut answer)? == 0 {
        return Ok(());
    }
    if matches!(answer.trim().to_lowercase().as_str(), "" | "y" | "yes") {
        if let Err(error) = geo::update() {
            println!("The download failed: {error:#}");
            println!("You can try again with `snitchy update-db`. Press Enter to continue.");
            io::stdin().read_line(&mut answer)?;
        }
    } else {
        geo::decline_offer()?;
    }
    Ok(())
}

fn print_once(cli: &Cli, geo: &Geo) -> Result<()> {
    let seconds = cli.seconds.unwrap_or(3);
    if io::stderr().is_terminal() {
        if !geo.is_complete() {
            eprintln!("Run `snitchy update-db` once to see countries and network owners.");
        }
        eprintln!("Measuring for {seconds} s...");
    }

    let mut report = if cli.json {
        measure_and_explain(seconds, geo, cli.all)?
    } else {
        measure(seconds)?.report(geo, cli.all)
    };
    add_notices(&mut report, geo)?;
    let mut out = io::stdout().lock();
    let written = if cli.json {
        output::write_json(&mut out, &report)
    } else {
        output::write_text(&mut out, &report, cli.connections)
            .and_then(|()| output::write_notices(&mut out, &report))
    };
    ignore_closed_pipe(written)
}

fn add_notices(report: &mut Report, geo: &Geo) -> Result<()> {
    let mut notices = Notices::new(usual_networks(geo)?);
    for program in report.programs() {
        notices.check(program);
    }
    report.add_notices(&notices);
    Ok(())
}

fn usual_networks(geo: &Geo) -> Result<UsualNetworks> {
    match Store::open_existing()? {
        Some(store) => store.usual_networks(geo, evidence::now()),
        None => Ok(UsualNetworks::new()),
    }
}

fn ignore_closed_pipe(written: io::Result<()>) -> Result<()> {
    match written {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        result => Ok(result?),
    }
}

fn print_history(app: Option<&str>, last: i64, json: bool) -> Result<()> {
    let store = Store::open()?;
    let start = evidence::now() - last;
    let mut out = io::stdout().lock();
    let written = if let Some(app) = app {
        let destinations = store.destinations(app, start)?;
        if json {
            output::write_json(&mut out, &destinations)
        } else {
            output::write_past_destinations(&mut out, &destinations)
        }
    } else {
        let apps = store.usage_since(start)?;
        if json {
            output::write_json(&mut out, &apps)
        } else {
            output::write_history(&mut out, &apps)
        }
    };
    ignore_closed_pipe(written)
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
    let geo = Geo::load();
    let mut report = measure_and_explain(SECONDS, &geo, true)?;
    add_notices(&mut report, &geo)?;
    let wanted = name.to_lowercase();
    let mut out = io::stdout().lock();
    let mut has_match = false;
    for app in &report.apps {
        let tools = app
            .tools
            .iter()
            .map(|tool| (&tool.name, &tool.cause, &tool.worth_a_look));
        let own = (&app.name, &app.cause, &app.worth_a_look);
        for (name, cause, notices) in [own].into_iter().chain(tools) {
            if let Some(cause) = cause
                && name.to_lowercase().contains(&wanted)
            {
                output::write_cause(&mut out, name, cause, notices)?;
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

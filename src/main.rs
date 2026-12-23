use clap::Parser;

#[derive(Parser)]
#[command(version, about)]
struct Cli {}

fn main() {
    Cli::parse();
    println!("Snitchy can't show network use yet. See the roadmap for progress.");
}

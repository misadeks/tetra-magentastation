mod host;
mod legacy;

use clap::Parser;
use std::path::PathBuf;

#[derive(Parser)]
#[command(version, about = "MagentaStation persistent host and supervised radio engine")]
struct Args {
    /// Host config.toml. Legacy 0.6/0.7 radio TOML remains an explicit compatibility input.
    config: Option<PathBuf>,
    #[arg(long, hide = true)]
    engine: bool,
}

fn main() {
    let args = Args::parse();
    let result = if args.engine {
        host::engine::run()
    } else if let Some(path) = args.config {
        match std::fs::read_to_string(&path) {
            Ok(text) if text.lines().any(|line| line.trim_start().starts_with("config_version")) => {
                legacy::run(path.to_string_lossy().into_owned());
                return;
            }
            Ok(_) => host::run(&path),
            Err(error) => Err(format!("cannot read host configuration: {error}")),
        }
    } else {
        Err("a host configuration path is required".into())
    };
    if let Err(error) = result {
        eprintln!("MagentaStation: {error}");
        std::process::exit(1);
    }
}

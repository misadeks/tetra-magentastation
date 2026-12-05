mod convert;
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
    /// Convert legacy radio TOML to typed codeplug JSON without starting the host or radio.
    #[arg(long, value_name = "RADIO_TOML", conflicts_with_all = ["config", "engine"])]
    convert_legacy: Option<PathBuf>,
    /// Write converted UTF-8 JSON to a new file rather than stdout; never overwrite a file.
    #[arg(long, value_name = "STATION_JSON", requires = "convert_legacy")]
    output: Option<PathBuf>,
    /// Extract host-owned SDR hardware as a new protected [device] TOML fragment.
    #[arg(long, value_name = "HOST_DEVICE_TOML", requires = "convert_legacy")]
    hardware_output: Option<PathBuf>,
    /// Export shared contacts to a new address-book JSON file.
    #[arg(long, value_name = "CONTACTS_JSON", requires = "convert_legacy")]
    contacts_output: Option<PathBuf>,
    /// Migrate a supported older station database offline, keeping a protected backup and receipt.
    #[arg(long, value_name = "HOST_TOML", conflicts_with_all = ["config", "engine", "convert_legacy"])]
    migrate_store: Option<PathBuf>,
    /// Explicitly prepare disabled, unprovisioned radio-key storage without generating a key.
    #[arg(long, value_name = "HOST_TOML", conflicts_with_all = ["config", "engine", "convert_legacy", "migrate_store"])]
    initialize_radio_key_store: Option<PathBuf>,
}

fn main() {
    let args = Args::parse();
    let result = if let Some(input) = args.convert_legacy {
        convert::legacy(
            &input,
            args.output.as_deref(),
            args.hardware_output.as_deref(),
            args.contacts_output.as_deref(),
        )
    } else if let Some(path) = args.migrate_store {
        host::migrate_store(&path)
    } else if let Some(path) = args.initialize_radio_key_store {
        host::initialize_radio_key_store(&path)
    } else if args.engine {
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

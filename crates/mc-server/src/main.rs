use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;

use mc_core::Config;
use mc_server::{run, shutdown};
use tokio::sync::watch;
use tracing_subscriber::EnvFilter;

const DEFAULT_CONFIG_PATH: &str = "server.toml";

enum CliAction {
    Run(PathBuf),
    Help,
    Version,
}

fn help_text() -> String {
    format!(
        "mc-server {}\n\n\
         Usage:\n  mc-server [--config <path>]\n  mc-server --help\n  mc-server --version\n\n\
         Options:\n  --config <path>   TOML configuration file (default: {DEFAULT_CONFIG_PATH}).\n                     Created with defaults if it does not exist.\n  -h, --help        Show this help.\n  -V, --version     Show server version.\n\n\
         Environment:\n  RUST_LOG          Optional tracing filter; overrides logging.level.",
        env!("CARGO_PKG_VERSION")
    )
}

fn parse_args() -> Result<CliAction, String> {
    let mut args = std::env::args().skip(1);
    let mut config_path: Option<PathBuf> = None;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(CliAction::Help),
            "-V" | "--version" => return Ok(CliAction::Version),
            "--config" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--config requires a path argument".to_owned())?;
                config_path = Some(PathBuf::from(value));
            }
            other => {
                if let Some(value) = other.strip_prefix("--config=") {
                    if value.is_empty() {
                        return Err("--config requires a non-empty path".to_owned());
                    }
                    config_path = Some(PathBuf::from(value));
                } else {
                    return Err(format!("unknown argument '{other}' (try --help)"));
                }
            }
        }
    }

    Ok(CliAction::Run(
        config_path.unwrap_or_else(|| PathBuf::from(DEFAULT_CONFIG_PATH)),
    ))
}

fn build_filter(level: &str) -> Result<EnvFilter, String> {
    match std::env::var("RUST_LOG") {
        Ok(value) if !value.trim().is_empty() => {
            EnvFilter::try_new(value).map_err(|error| format!("invalid RUST_LOG filter: {error}"))
        }
        _ => EnvFilter::try_new(level)
            .map_err(|error| format!("invalid logging.level '{}': {error}", level)),
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let action = match parse_args() {
        Ok(action) => action,
        Err(error) => {
            eprintln!("mc-server: {error}");
            return ExitCode::from(2);
        }
    };

    let config_path = match action {
        CliAction::Help => {
            println!("{}", help_text());
            return ExitCode::SUCCESS;
        }
        CliAction::Version => {
            println!("mc-server {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        CliAction::Run(path) => path,
    };

    let config = match Config::load_or_create(&config_path) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("mc-server: {error}");
            return ExitCode::from(2);
        }
    };

    let filter = match build_filter(&config.logging.level) {
        Ok(filter) => filter,
        Err(error) => {
            eprintln!("mc-server: {error}");
            return ExitCode::from(2);
        }
    };

    if let Err(error) = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .with_ansi(std::io::stderr().is_terminal())
        .with_writer(std::io::stderr)
        .try_init()
    {
        eprintln!("mc-server: failed to initialize logging: {error}");
        return ExitCode::FAILURE;
    }

    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        config = %config_path.display(),
        "starting server core"
    );

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    tokio::spawn(async move {
        shutdown::os_signal().await;
        let _ = shutdown_tx.send(true);
    });

    match run(config, shutdown_rx).await {
        Ok(()) => {
            tracing::info!("server stopped");
            ExitCode::SUCCESS
        }
        Err(error) => {
            tracing::error!(%error, "server stopped with an error");
            ExitCode::FAILURE
        }
    }
}

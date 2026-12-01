//! `demonsend`: a long-running LocalSend node controlled over a local
//! IPC socket.
//!
//! The process never daemonizes itself; `run` stays in the foreground for the
//! whole lifetime of the node. Run it under a systemd user unit, launchd, or
//! another supervisor that keeps it alive, for example:
//!
//! ```ini
//! [Service]
//! ExecStart=/usr/bin/demonsend run --alias %H
//! Restart=on-failure
//! ```
//!
//! On macOS give the launchd plist the same `run` command and
//! `KeepAlive`/`RunAtLoad` keys instead of asking the binary to fork.

#![forbid(unsafe_code)]

mod client;
mod config;
mod daemon;
mod ipc;
mod paths;
mod service;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use localsend_core::{DEFAULT_PORT, Pin};
use serde_json::Value;

use crate::{client::Client, ipc::Command, paths::Paths};

/// LocalSend node daemon.
#[derive(Debug, Parser)]
#[command(name = "demonsend", version, about)]
struct Cli {
    /// Control socket path (default: $XDG_RUNTIME_DIR/demonsend/demonsend.sock,
    /// else ~/.local/state/demonsend/demonsend.sock).
    #[arg(long, global = true, env = "DEMONSEND_SOCKET", value_name = "PATH")]
    socket: Option<PathBuf>,

    /// Configuration file (default: platform config dir; see `config path`)
    #[arg(long, global = true, env = "DEMONSEND_CONFIG", value_name = "PATH")]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Run the daemon in the foreground (use a service manager for background operation)
    Run(RunArgs),
    /// Print daemon status as JSON
    Status,
    /// Stop the running daemon
    Stop,
    /// List discovered peers
    Devices,
    /// List incoming requests awaiting a decision
    Pending,
    /// Accept an incoming request
    Accept {
        /// Session id from `pending`
        session: String,
        /// Accept only these file ids (default: all files)
        #[arg(long = "file", value_name = "ID")]
        files: Vec<String>,
        /// Accept every file
        #[arg(long)]
        all: bool,
    },
    /// Reject an incoming request
    Reject {
        /// Session id from `pending`
        session: String,
    },
    /// Send files to a peer or address
    Send {
        /// Peer fingerprint, alias, address, or host:port
        target: String,
        /// Files and directories to send
        #[arg(value_name = "PATH", required = true)]
        paths: Vec<PathBuf>,
        /// Receive PIN required by the peer
        #[arg(long)]
        pin: Option<String>,
    },
    /// Share files through the browser download surface
    Share {
        /// Files and directories to share
        #[arg(value_name = "PATH", required = true)]
        paths: Vec<PathBuf>,
    },
    /// Set or clear the receive PIN
    Pin {
        /// New PIN value
        value: Option<String>,
        /// Remove the receive PIN
        #[arg(long, conflicts_with = "value")]
        clear: bool,
    },
    /// Cancel an outgoing transfer
    Cancel {
        /// Session id from `send`
        session: String,
    },
    /// Stream daemon events as JSON lines
    Subscribe,
    /// Inspect or create the configuration file
    Config {
        #[command(subcommand)]
        command: ConfigCommands,
    },
    /// Install, remove or inspect the systemd/launchd service
    Service {
        #[command(subcommand)]
        command: ServiceCommands,
    },
}

#[derive(Debug, Clone, Subcommand)]
enum ConfigCommands {
    /// Print the configuration path
    Path,
    /// Print the effective file configuration
    Show,
    /// Write a commented template
    Init {
        /// Overwrite an existing file
        #[arg(long)]
        force: bool,
    },
}

#[derive(Debug, Subcommand)]
enum ServiceCommands {
    /// Install and start the user service
    Install {
        /// Binary to run (default: the current executable)
        #[arg(long, value_name = "PATH")]
        binary: Option<PathBuf>,
        /// Print the unit instead of installing it
        #[arg(long)]
        dry_run: bool,
    },
    /// Stop and remove the user service
    Uninstall,
    /// Report whether the unit is installed
    Status,
}

#[derive(Debug, Args)]
struct RunArgs {
    /// Device name shown to peers (default: host name)
    #[arg(long)]
    alias: Option<String>,
    /// TCP port; 0 asks the OS for an ephemeral port
    #[arg(long)]
    port: Option<u16>,
    /// Directory for received files (default: ~/Downloads)
    #[arg(long, value_name = "DIR")]
    dir: Option<PathBuf>,
    /// Require this PIN from senders
    #[arg(long)]
    pin: Option<String>,
    /// Accept incoming transfers without waiting for `accept`
    #[arg(long)]
    auto_accept: bool,
    /// Accepted for clarity; `run` is always foreground
    #[arg(long)]
    foreground: bool,
    /// Disable multicast and HTTP peer discovery
    #[arg(long)]
    no_discovery: bool,
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    if let Commands::Config { command } = &cli.command {
        let path = cli.config.clone().unwrap_or_else(config::default_path);
        return config_command(command.clone(), &path);
    }
    if matches!(
        &cli.command,
        Commands::Service {
            command: ServiceCommands::Uninstall
        }
    ) {
        let paths = Paths::resolve(cli.socket.as_deref());
        return service_command(
            ServiceCommands::Uninstall,
            &config::default_path(),
            cli.config.clone(),
            &config::FileConfig::default(),
            &paths,
        );
    }
    let (config_path, file_config) = match config::load(cli.config.as_deref()) {
        Ok(value) => value,
        Err(error) => {
            eprintln!("demonsend: {error}");
            return ExitCode::from(2);
        }
    };
    let socket = cli.socket.or_else(|| file_config.socket.clone());
    let paths = Paths::resolve(socket.as_deref());

    match cli.command {
        Commands::Run(args) => run(args, paths, file_config).await,
        Commands::Status => exec(Command::Status, paths).await,
        Commands::Stop => exec(Command::Stop, paths).await,
        Commands::Devices => exec(Command::Devices, paths).await,
        Commands::Pending => exec(Command::Pending, paths).await,
        Commands::Accept {
            session,
            files,
            all,
        } => {
            let all = all || files.is_empty();
            exec(
                Command::Accept {
                    session,
                    all,
                    files,
                },
                paths,
            )
            .await
        }
        Commands::Reject { session } => exec(Command::Reject { session }, paths).await,
        Commands::Send {
            target,
            paths: files,
            pin,
        } => {
            exec(
                Command::Send {
                    target,
                    paths: files,
                    pin,
                },
                paths,
            )
            .await
        }
        Commands::Share { paths: files } => exec(Command::Share { paths: files }, paths).await,
        Commands::Pin { value, clear } => {
            let value = match (value, clear) {
                (Some(value), false) => {
                    if let Err(error) = Pin::new(value.clone()) {
                        eprintln!("demonsend: {error}");
                        return ExitCode::from(2);
                    }
                    Some(value)
                }
                (None, true) => None,
                _ => {
                    eprintln!("demonsend: pin requires a value or --clear");
                    return ExitCode::from(2);
                }
            };
            exec(Command::Pin { value }, paths).await
        }
        Commands::Cancel { session } => exec(Command::Cancel { session }, paths).await,
        Commands::Subscribe => {
            let client = Client::new(paths);
            match client.subscribe().await {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => client_failure(error),
            }
        }
        Commands::Config { .. } => unreachable!("handled before configuration loading"),
        Commands::Service { command } => service_command(
            command,
            &config_path,
            cli.config.clone(),
            &file_config,
            &paths,
        ),
    }
}

async fn exec(cmd: Command, paths: Paths) -> ExitCode {
    let client = Client::new(paths);
    match client.request(cmd).await {
        Ok(data) => {
            print_json(&data);
            ExitCode::SUCCESS
        }
        Err(error) => client_failure(error),
    }
}

async fn run(args: RunArgs, paths: Paths, file_config: config::FileConfig) -> ExitCode {
    init_tracing();

    let alias = args
        .alias
        .or(file_config.alias)
        .unwrap_or_else(paths::default_alias);
    if alias.trim().is_empty() {
        eprintln!("demonsend: alias must not be empty");
        return ExitCode::from(2);
    }
    let pin = match args.pin.or(file_config.pin) {
        Some(value) => match Pin::new(value) {
            Ok(pin) => Some(pin),
            Err(error) => {
                eprintln!("demonsend: {error}");
                return ExitCode::from(2);
            }
        },
        None => None,
    };

    if args.foreground {
        tracing::debug!("running in the foreground");
    }

    let options = daemon::RunOptions {
        alias,
        port: args.port.or(file_config.port).unwrap_or(DEFAULT_PORT),
        download_dir: paths::expand_tilde(
            args.dir
                .or(file_config.dir)
                .unwrap_or_else(paths::default_download_dir),
        ),
        pin,
        auto_accept: args.auto_accept || file_config.auto_accept.unwrap_or(false),
        discovery: !args.no_discovery && file_config.discovery.unwrap_or(true),
    };

    match daemon::run(options, paths).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("demonsend: {error}");
            ExitCode::FAILURE
        }
    }
}

fn config_command(command: ConfigCommands, path: &std::path::Path) -> ExitCode {
    match command {
        ConfigCommands::Path => println!("{}", path.display()),
        ConfigCommands::Show => {
            let config = match config::load(Some(path)) {
                Ok((_, config)) => config,
                Err(error) => {
                    eprintln!("demonsend: {error}");
                    return ExitCode::from(2);
                }
            };
            match toml::to_string_pretty(&config) {
                Ok(encoded) => print!("{encoded}"),
                Err(error) => {
                    eprintln!("demonsend: {error}");
                    return ExitCode::FAILURE;
                }
            }
        }
        ConfigCommands::Init { force } => match config::init(path, force) {
            Ok(true) => println!("wrote {}", path.display()),
            Ok(false) => println!("{} already exists (use --force)", path.display()),
            Err(error) => {
                eprintln!("demonsend: {error}");
                return ExitCode::FAILURE;
            }
        },
    }
    ExitCode::SUCCESS
}

fn absolute(path: PathBuf) -> Result<PathBuf, String> {
    if path.is_absolute() {
        Ok(path)
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .map_err(|error| format!("cannot resolve relative path: {error}"))
    }
}

fn canonical_or_self(path: PathBuf) -> Result<PathBuf, String> {
    Ok(path.canonicalize().unwrap_or(path))
}

fn service_command(
    command: ServiceCommands,
    config_path: &std::path::Path,
    explicit_config: Option<PathBuf>,
    file_config: &config::FileConfig,
    paths: &Paths,
) -> ExitCode {
    let unit_config =
        explicit_config.or_else(|| config_path.exists().then(|| config_path.to_path_buf()));
    match command {
        ServiceCommands::Install { binary, dry_run } => {
            let binary = match binary.or_else(|| std::env::current_exe().ok()) {
                Some(binary) => binary,
                None => {
                    eprintln!("demonsend: cannot determine the current executable");
                    return ExitCode::FAILURE;
                }
            };
            let binary = match absolute(binary) {
                Ok(path) => path.canonicalize().unwrap_or(path),
                Err(error) => {
                    eprintln!("demonsend: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let unit_config = match unit_config.map(absolute).transpose() {
                Ok(path) => path,
                Err(error) => {
                    eprintln!("demonsend: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let download_dir = paths::expand_tilde(
                file_config
                    .dir
                    .clone()
                    .unwrap_or_else(paths::default_download_dir),
            );
            let options = service::Options {
                binary,
                config: unit_config.clone(),
                download_dir: match absolute(download_dir).and_then(canonical_or_self) {
                    Ok(path) => path,
                    Err(error) => {
                        eprintln!("demonsend: {error}");
                        return ExitCode::FAILURE;
                    }
                },
                state_dir: match absolute(paths.state_dir().to_path_buf()) {
                    Ok(path) => path,
                    Err(error) => {
                        eprintln!("demonsend: {error}");
                        return ExitCode::FAILURE;
                    }
                },
                data_dir: match absolute(paths::default_data_dir()) {
                    Ok(path) => path,
                    Err(error) => {
                        eprintln!("demonsend: {error}");
                        return ExitCode::FAILURE;
                    }
                },
            };
            match service::install(&options, dry_run) {
                Ok(rendered) => {
                    if dry_run {
                        println!("# {}", rendered.path.display());
                        print!("{}", rendered.contents);
                    } else {
                        println!(
                            "installed {} unit at {}",
                            rendered.manager,
                            rendered.path.display()
                        );
                    }
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("demonsend: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        ServiceCommands::Uninstall => match service::uninstall() {
            Ok(_) => {
                println!("service removed");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("demonsend: {error}");
                ExitCode::FAILURE
            }
        },
        ServiceCommands::Status => match service::render(&service::Options {
            binary: std::env::current_exe().unwrap_or_default(),
            config: unit_config,
            download_dir: paths::default_download_dir(),
            state_dir: paths.state_dir().to_path_buf(),
            data_dir: paths::default_data_dir(),
        }) {
            Ok(rendered) => {
                println!(
                    "{}: {} ({})",
                    rendered.manager,
                    if rendered.path.exists() {
                        "installed"
                    } else {
                        "not installed"
                    },
                    rendered.path.display()
                );
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("demonsend: {error}");
                ExitCode::FAILURE
            }
        },
    }
}

fn client_failure(error: client::Error) -> ExitCode {
    eprintln!("demonsend: {error}");
    ExitCode::from(error.exit_code())
}

fn print_json(data: &Value) {
    match serde_json::to_string_pretty(data) {
        Ok(encoded) => println!("{encoded}"),
        Err(error) => eprintln!("demonsend: cannot encode result: {error}"),
    }
}

fn init_tracing() {
    use tracing_subscriber::EnvFilter;

    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();
}

use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use ether_client::{BackendKind, ClientConfig, SessionOptions};
use ether_server::ServerConfig;

#[derive(Debug, Parser)]
#[command(
    name = "virtualether",
    version,
    about = "Éter virtual de audio para probar modos digitales",
    long_about = "Servidor UDP que mezcla audio de varias estaciones y comando que crea un \
                  dispositivo de audio virtual en Linux para conectarse a un canal."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Levanta el servidor de mezcla.
    Server {
        /// Archivo TOML de configuración.
        #[arg(short, long, default_value = "ether.toml")]
        config: PathBuf,
    },
    /// Crea el dispositivo virtual y se conecta como estación.
    Join {
        /// Servidor en formato host:puerto.
        #[arg(long)]
        server: String,
        /// Nombre de la estación.
        #[arg(long)]
        name: String,
        /// Canal al que unirse.
        #[arg(long, default_value = "default")]
        channel: String,
        /// Token compartido.
        #[arg(long, env = "ETHER_TOKEN")]
        token: String,
        /// Nombre base del dispositivo virtual.
        #[arg(long, default_value = "VirtualEther")]
        device: String,
        /// Recibir el bus completo en vez de mix-minus.
        #[arg(long)]
        monitor: bool,
        /// Backend de audio.
        #[arg(long, value_enum, default_value = "auto")]
        backend: BackendArg,
    },
    /// Muestra canales, estaciones y niveles de un servidor.
    Status {
        /// Servidor en formato host:puerto.
        #[arg(long)]
        server: String,
        /// Token compartido.
        #[arg(long, env = "ETHER_TOKEN")]
        token: String,
    },
    /// Graba el bus de un canal a un WAV.
    Record {
        /// Servidor en formato host:puerto.
        #[arg(long)]
        server: String,
        /// Canal a grabar.
        #[arg(long, default_value = "default")]
        channel: String,
        /// Archivo WAV de salida.
        #[arg(long)]
        out: PathBuf,
        /// Token compartido.
        #[arg(long, env = "ETHER_TOKEN")]
        token: String,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum BackendArg {
    Auto,
    Pipewire,
    Pulse,
    Null,
}

fn main() -> std::process::ExitCode {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(filter)
        .init();

    let cli = Cli::parse();
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("error: no se pudo iniciar el runtime: {error}");
            return std::process::ExitCode::FAILURE;
        }
    };

    match runtime.block_on(run(cli)) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> Result<()> {
    match cli.command {
        Command::Server { config } => {
            let config = ServerConfig::load(&config)?;
            ether_server::run(config).await
        }
        Command::Join {
            server,
            name,
            channel,
            token,
            device,
            monitor,
            backend,
        } => {
            let server = ether_client::resolve(&server).await?;
            let backend = match backend {
                BackendArg::Auto => BackendKind::Auto,
                BackendArg::Pipewire => BackendKind::Pipewire,
                BackendArg::Pulse => BackendKind::Pulse,
                BackendArg::Null => BackendKind::Null,
            };
            ether_client::join(ClientConfig {
                server,
                channel,
                station: name,
                token,
                monitor,
                device,
                backend,
            })
            .await
        }
        Command::Status { server, token } => {
            let server = ether_client::resolve(&server).await?;
            let channels = ether_client::status(server, &token).await?;
            if channels.is_empty() {
                println!("(sin canales)");
            }
            for channel in channels {
                let busy = channel.stations.iter().any(|station| station.tx);
                println!("{}{}", channel.name, if busy { "  [ocupado]" } else { "" });
                if channel.stations.is_empty() {
                    println!("  (sin estaciones)");
                }
                for station in &channel.stations {
                    let level = station
                        .level_dbfs
                        .map(|level| format!("{level:>7.1} dBFS"))
                        .unwrap_or_else(|| "      -".to_string());
                    let snr = station
                        .snr_db
                        .map(|snr| format!("  SNR {snr:.1} dB"))
                        .unwrap_or_default();
                    let monitor = if station.monitor { " (monitor)" } else { "" };
                    let buffer = station
                        .buffer_frames
                        .map(|frames| format!("  buf {frames:.1}f"))
                        .unwrap_or_default();
                    let rate = station
                        .rate_ppm
                        .map(|ppm| format!("  {ppm:+.0} ppm"))
                        .unwrap_or_default();
                    println!(
                        "  {:<16} {:>2} {}{}{}{}{}",
                        station.name,
                        if station.tx { "TX" } else { "" },
                        level,
                        snr,
                        buffer,
                        rate,
                        monitor
                    );
                }
            }
            Ok(())
        }
        Command::Record {
            server,
            channel,
            out,
            token,
        } => {
            let server = ether_client::resolve(&server).await?;
            if out.as_os_str().is_empty() {
                bail!("la ruta de salida no puede estar vacía");
            }
            let options = SessionOptions {
                server,
                channel,
                station: "recorder".to_string(),
                token,
                monitor: true,
            };
            ether_client::record(options, out)
                .await
                .context("la grabación falló")
        }
    }
}

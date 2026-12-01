//! `slipstra-agent`: the always-on, user-level background service. It serves the local API
//! the desktop app and CLI use. Watchers and sync arrive in Phase 2.

mod service;

use std::time::Instant;

use clap::{Parser, Subcommand};
use slipstra_ipc::{read_msg, transport::Listener, write_msg, Request, Response, SyncState};
use tokio::io::{AsyncRead, AsyncWrite, BufReader};
use tracing::{info, warn};

#[derive(Parser)]
#[command(name = "slipstra-agent", version, about = "Slipstra background agent")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Run the agent in the foreground (what the login service runs).
    Run,
    /// Start the agent at every login for this user.
    Install,
    /// Stop starting the agent at login.
    Uninstall,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    match Cli::parse().command.unwrap_or(Command::Run) {
        Command::Run => run().await,
        Command::Install => {
            service::install()?;
            println!("installed: {}", service::definition_path()?.display());
            Ok(())
        }
        Command::Uninstall => {
            service::uninstall()?;
            println!("uninstalled");
            Ok(())
        }
    }
}

async fn run() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let started = Instant::now();
    let endpoint = slipstra_ipc::endpoint();
    let mut listener = Listener::bind(&endpoint)?;
    info!(endpoint = %endpoint.display(), "slipstra-agent listening");

    let shutdown = shutdown_signal();
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            conn = listener.accept() => match conn {
                Ok(stream) => {
                    tokio::spawn(async move {
                        if let Err(e) = serve(stream, started).await {
                            warn!(error = %e, "connection ended with error");
                        }
                    });
                }
                Err(e) => warn!(error = %e, "accept failed"),
            },
            _ = &mut shutdown => {
                info!("shutting down");
                return Ok(());
            }
        }
    }
}

/// Ctrl-C everywhere, plus SIGTERM on Unix (what launchd and systemd send on stop).
async fn shutdown_signal() {
    #[cfg(unix)]
    {
        let mut term =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async {
                match term.as_mut() {
                    Some(t) => { t.recv().await; }
                    None => std::future::pending::<()>().await,
                }
            } => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

async fn serve<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    started: Instant,
) -> Result<(), slipstra_ipc::IpcError> {
    let (r, mut w) = tokio::io::split(stream);
    let mut r = BufReader::new(r);
    loop {
        let req: Request = match read_msg(&mut r).await {
            Ok(req) => req,
            Err(slipstra_ipc::IpcError::Closed) => return Ok(()),
            Err(e) => return Err(e),
        };
        write_msg(&mut w, &handle(req, started).await).await?;
    }
}

async fn handle(req: Request, started: Instant) -> Response {
    match req {
        Request::Ping => Response::Pong {
            version: env!("CARGO_PKG_VERSION").into(),
        },
        Request::Status => Response::Status {
            sync: SyncState::SignedOut,
            uptime_secs: started.elapsed().as_secs(),
        },
        Request::Scan => match tokio::task::spawn_blocking(slipstra_scan::scan).await {
            Ok(report) => Response::Scan {
                report: serde_json::to_value(report).unwrap_or_default(),
            },
            Err(e) => Response::Error {
                message: e.to_string(),
            },
        },
    }
}

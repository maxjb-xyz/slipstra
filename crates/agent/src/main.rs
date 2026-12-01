//! `slipstra-agent`: runs as a user-level service (LaunchAgent, systemd user unit, Windows
//! logon task) and serves the local API. Sync, watchers and snapshots arrive in Phases 1 and 2.

use std::time::Instant;

use slipstra_ipc::{read_msg, transport::Listener, write_msg, Request, Response, SyncState};
use tokio::io::{AsyncRead, AsyncWrite, BufReader};
use tracing::{info, warn};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let started = Instant::now();
    let endpoint = slipstra_ipc::endpoint();
    let mut listener = Listener::bind(&endpoint)?;
    info!(endpoint = %endpoint.display(), "slipstra-agent listening");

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
            _ = tokio::signal::ctrl_c() => {
                info!("shutting down");
                return Ok(());
            }
        }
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

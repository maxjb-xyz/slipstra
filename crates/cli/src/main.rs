use clap::{Parser, Subcommand};
use slipstra_ipc::{Request, Response};

#[derive(Parser)]
#[command(name = "slipstra", version, about = "Your setup, on every computer.")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Scan this computer and print what was found.
    Scan {
        /// Print JSON instead of a summary.
        #[arg(long)]
        json: bool,
    },
    /// Show the background agent's status.
    Status,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    match Cli::parse().command {
        Command::Scan { json } => {
            let report = tokio::task::spawn_blocking(slipstra_scan::scan).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!("{} apps found on {:?}", report.apps.len(), report.os);
                for app in &report.apps {
                    match &app.version {
                        Some(v) => println!("  {} {v}", app.name),
                        None => println!("  {}", app.name),
                    }
                }
            }
        }
        Command::Status => match slipstra_ipc::call(&Request::Status).await {
            Ok(Response::Status { sync, uptime_secs }) => {
                println!("agent running for {uptime_secs}s, sync: {sync:?}")
            }
            Ok(other) => println!("unexpected response: {other:?}"),
            Err(e) => {
                eprintln!(
                    "agent not reachable at {}: {e}",
                    slipstra_ipc::endpoint().display()
                );
                std::process::exit(1);
            }
        },
    }
    Ok(())
}

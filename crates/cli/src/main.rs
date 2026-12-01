use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context};
use clap::{Parser, Subcommand};
use serde_json::Value;
use slipstra_core::{Item, Profile};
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
    /// Dry run: show what applying a profile file would change on this computer.
    Plan {
        /// A Profile JSON file, or a JSON array of items.
        file: PathBuf,
    },
    /// Apply a profile file. Every change is snapshotted and can be undone.
    Apply {
        file: PathBuf,
        /// Don't ask before applying.
        #[arg(long, short)]
        yes: bool,
    },
    /// List recent changes Slipstra made to this computer.
    Timeline {
        #[arg(long, default_value_t = 20)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// Undo a change from the Timeline (the newest one by default).
    Undo { entry_id: Option<String> },
}

fn read_items(file: &Path) -> anyhow::Result<Vec<Item>> {
    let text =
        std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
    if let Ok(profile) = serde_json::from_str::<Profile>(&text) {
        return Ok(profile.items);
    }
    serde_json::from_str::<Vec<Item>>(&text).with_context(|| {
        format!(
            "{} is neither a profile nor a list of items",
            file.display()
        )
    })
}

/// Send a request to the agent; exit with a hint if it isn't running.
async fn agent(req: Request) -> anyhow::Result<Response> {
    match slipstra_ipc::call(&req).await {
        Ok(Response::Error { message }) => bail!(message),
        Ok(resp) => Ok(resp),
        Err(e) => bail!(
            "the agent isn't reachable at {} ({e}). Start it with `slipstra-agent`.",
            slipstra_ipc::endpoint().display()
        ),
    }
}

fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn print_steps(steps: &[Value]) {
    for step in steps {
        match step.get("skip").and_then(Value::as_str) {
            Some(reason) => println!("  - {}  (skipped: {reason})", s(step, "description")),
            None => println!("  + {}", s(step, "description")),
        }
    }
}

fn print_entry(entry: &Value) {
    let kind = s(entry, "kind");
    println!(
        "{} {} ({})",
        s(entry, "id"),
        kind.replace('_', " "),
        s(entry, "source")
    );
    if let Some(err) = entry.get("error").and_then(Value::as_str) {
        println!("  error: {err}");
    }
    for step in entry
        .get("steps")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let outcome = step.get("outcome").map(|o| s(o, "status")).unwrap_or("");
        let detail = step
            .get("outcome")
            .and_then(|o| o.get("reason").or_else(|| o.get("error")))
            .and_then(Value::as_str)
            .map(|d| format!(": {d}"))
            .unwrap_or_default();
        println!(
            "  {:<14} {}{detail}",
            outcome.replace('_', " "),
            s(step, "description")
        );
    }
}

#[tokio::main]
async fn main() {
    if let Err(e) = run().await {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}

async fn run() -> anyhow::Result<()> {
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
        Command::Plan { file } => {
            let items = read_items(&file)?;
            if let Response::Plan { steps } = agent(Request::Plan { items }).await? {
                let steps = steps.as_array().cloned().unwrap_or_default();
                if steps.is_empty() {
                    println!("Nothing to change.");
                } else {
                    println!("{} change(s):", steps.len());
                    print_steps(&steps);
                }
            }
        }
        Command::Apply { file, yes } => {
            let items = read_items(&file)?;
            let Response::Plan { steps } = agent(Request::Plan {
                items: items.clone(),
            })
            .await?
            else {
                bail!("unexpected response from the agent");
            };
            let steps = steps.as_array().cloned().unwrap_or_default();
            if steps.is_empty() {
                println!("Nothing to change.");
                return Ok(());
            }
            println!("{} change(s):", steps.len());
            print_steps(&steps);
            if !yes {
                print!("Apply? Every change can be undone with `slipstra undo`. [y/N] ");
                std::io::stdout().flush()?;
                let mut answer = String::new();
                std::io::stdin().read_line(&mut answer)?;
                if !answer.trim().eq_ignore_ascii_case("y") {
                    println!("Cancelled.");
                    return Ok(());
                }
            }
            let req = Request::Apply {
                items,
                source: "cli".into(),
            };
            if let Response::Entry { entry } = agent(req).await? {
                print_entry(&entry);
            }
        }
        Command::Timeline { limit, json } => {
            if let Response::Timeline { entries } =
                agent(Request::Timeline { limit: Some(limit) }).await?
            {
                if json {
                    println!("{}", serde_json::to_string_pretty(&entries)?);
                } else {
                    let entries = entries.as_array().cloned().unwrap_or_default();
                    if entries.is_empty() {
                        println!("No changes yet.");
                    }
                    for e in &entries {
                        print_entry(e);
                        if let Some(by) = e.get("undoneBy").and_then(Value::as_str) {
                            println!("  undone by {by}");
                        }
                    }
                }
            }
        }
        Command::Undo { entry_id } => {
            if let Response::Entry { entry } = agent(Request::Undo { entry_id }).await? {
                print_entry(&entry);
            }
        }
    }
    Ok(())
}

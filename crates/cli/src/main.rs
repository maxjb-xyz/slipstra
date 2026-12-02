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
    /// Sign in with a code sent to your email.
    Signin {
        email: String,
        /// The Slipstra API. Defaults to $SLIPSTRA_API_URL, then a local `wrangler dev`.
        #[arg(long)]
        api: Option<String>,
        /// What to call this computer. Defaults to its host name.
        #[arg(long)]
        name: Option<String>,
    },
    /// Show this computer's account and approval status.
    Account,
    /// List the computers on your account.
    Devices,
    /// Approve a computer waiting to join. Check its six digits match first.
    Approve { device_id: String },
    /// Sign a computer out of your account.
    Revoke { device_id: String },
    /// Approve this computer with your recovery code.
    Recover,
    /// Sign this computer out.
    Signout,
    /// Show sync status and the synced profile.
    Sync {
        #[arg(long)]
        json: bool,
    },
    /// Change synced items from a file (a profile or a list of items). They're applied here
    /// and on your other computers.
    Edit { file: PathBuf },
    /// Keep this computer as it is for these items: changes from your other computers stop
    /// applying here. Nothing is removed.
    Skip {
        #[arg(required = true)]
        items: Vec<String>,
    },
    /// Sync items on this computer again after `skip` or an undo.
    Resume {
        #[arg(required = true)]
        items: Vec<String>,
    },
    /// Changes two of your computers made at the same time. The newest one is in use; the
    /// other is kept here so you can pick it instead.
    Conflicts {
        #[command(subcommand)]
        action: Option<ConflictAction>,
    },
    /// Clipboard history shared between your computers.
    Clipboard {
        #[command(subcommand)]
        action: Option<ClipAction>,
    },
    /// App updates for your apps. Each update checks the app still opens and goes back if it
    /// doesn't.
    Updates {
        #[command(subcommand)]
        action: Option<UpdateAction>,
    },
    /// Set up a new computer from your others: shows what would come over, then `start`.
    Move {
        #[command(subcommand)]
        action: Option<MoveAction>,
    },
    /// Public setup pages: publish yours, find others in Discover and try one here.
    Setup {
        #[command(subcommand)]
        action: SetupAction,
    },
    /// Choose what on this computer to sync. With no arguments, lists what can be synced.
    Share {
        /// Item ids or names to start syncing, e.g. `app:vscode` or "uBlock Origin".
        items: Vec<String>,
        /// Start syncing everything listed.
        #[arg(long, conflicts_with = "stop")]
        all: bool,
        /// Stop syncing these items instead (nothing is uninstalled).
        #[arg(long)]
        stop: bool,
    },
}

#[derive(Subcommand)]
enum UpdateAction {
    /// Update these apps (catalog ids from the list), or every app with `--all`.
    Install {
        apps: Vec<String>,
        #[arg(long)]
        all: bool,
    },
}

#[derive(Subcommand)]
enum MoveAction {
    /// Bring everything over, except what you skip.
    Start {
        /// Item ids to keep off this computer, e.g. `app:notepad-plus-plus`.
        #[arg(long)]
        skip: Vec<String>,
        /// Install another catalog app instead of one with no match here, as
        /// `<item id>=<app id>`, e.g. `app:paint-net=krita`.
        #[arg(long)]
        choose: Vec<String>,
    },
}

#[derive(Subcommand)]
enum SetupAction {
    /// Publish a public page of your apps, tools, extensions and settings. Without
    /// `--title`, shows what would be shared and changes nothing.
    Publish {
        #[arg(long)]
        title: Option<String>,
        #[arg(long, default_value = "")]
        description: String,
        /// Item ids to leave off the page.
        #[arg(long)]
        skip: Vec<String>,
    },
    /// Your published setup pages.
    Mine,
    /// Take one of your setup pages down.
    Unpublish { id: String },
    /// Find setups other people shared, by a word in the title.
    Discover { query: Option<String> },
    /// Show what a setup would change here, by its link or id. With `--yes`, bring it over.
    Try {
        link: String,
        /// Item ids to leave out.
        #[arg(long)]
        skip: Vec<String>,
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum ConflictAction {
    /// Keep the version in use, by its number in the list.
    Keep { number: usize },
    /// Use the other version instead, by its number in the list.
    Use { number: usize },
}

#[derive(Subcommand)]
enum ClipAction {
    /// Turn clipboard sync on for all your computers.
    On,
    /// Turn clipboard sync off for all your computers.
    Off,
    /// Put an entry back on this clipboard, by its number in the list.
    Copy { number: usize },
    /// Delete an entry everywhere, by its number in the list.
    Delete { number: usize },
    /// Delete the whole history everywhere.
    Clear,
}

fn api_url(arg: Option<String>) -> String {
    arg.or_else(|| std::env::var("SLIPSTRA_API_URL").ok())
        .unwrap_or_else(|| "http://127.0.0.1:8787".into())
}

fn host_name() -> String {
    std::process::Command::new("hostname")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "My computer".into())
}

fn prompt(question: &str) -> anyhow::Result<String> {
    print!("{question}");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    Ok(answer.trim().to_string())
}

fn print_account(state: &Value) {
    if state.is_null() {
        println!("Not signed in. Run `slipstra signin <email>`.");
        return;
    }
    println!("Signed in as {}", s(state, "email"));
    match s(state, "status") {
        "approved" if state.get("hasVault") == Some(&Value::Bool(true)) => {
            println!("This computer is approved and holds your encryption key.")
        }
        "approved" => println!("Approved; picking up your encryption key on the next check."),
        "pending" => println!(
            "Waiting for approval. On a computer you already use, run `slipstra devices` and \
             approve the one showing {}. Or run `slipstra recover` with your recovery code.",
            s(state, "fingerprint")
        ),
        other => println!("This computer was signed out ({other}). Sign in again."),
    }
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

fn print_candidates(candidates: &[Value]) {
    if candidates.is_empty() {
        println!("Nothing on this computer that Slipstra can sync yet.");
        return;
    }
    let mut group = "";
    for c in candidates {
        if s(c, "group") != group {
            group = s(c, "group");
            println!("{group}");
        }
        let mark = if c["synced"].as_bool() == Some(true) {
            "x"
        } else {
            " "
        };
        let detail = match s(c, "detail") {
            "" => String::new(),
            d => format!(" ({d})"),
        };
        println!(
            "  [{mark}] {}{detail}  {}",
            s(c, "label"),
            s(&c["item"], "id")
        );
    }
    println!(
        "\nStart syncing with `slipstra share <id>` or `slipstra share --all`. \
         Stop with `slipstra share --stop <id>`."
    );
}

fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

/// A short, readable summary of what an item version holds.
fn describe(item: &Value) -> String {
    if item.is_null() {
        return "nothing".into();
    }
    if item.get("deleted") == Some(&Value::Bool(true)) {
        return "removed".into();
    }
    let v = &item["value"];
    if let Some(dark) = v.get("dark").and_then(Value::as_bool) {
        return if dark { "dark mode" } else { "light mode" }.into();
    }
    if let Some(on) = v
        .get("enabled")
        .or_else(|| v.get("on"))
        .and_then(Value::as_bool)
    {
        return if on { "on" } else { "off" }.into();
    }
    if v.get("game").is_some() {
        return match v.get("bytes").and_then(Value::as_u64) {
            Some(b) => format!("saves ({b} bytes)"),
            None => "saves".into(),
        };
    }
    if let Some(path) = v.get("path").and_then(Value::as_str) {
        if let Some(text) = v.get("content").and_then(Value::as_str) {
            let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
            let short: String = flat.chars().take(40).collect();
            let more = if flat.chars().count() > 40 { "..." } else { "" };
            return format!("{path}: \"{short}{more}\"");
        }
        let bytes = v.get("bytes").and_then(Value::as_u64).or_else(|| {
            v.get("content")
                .and_then(Value::as_str)
                .map(|c| c.len() as u64)
        });
        return match bytes {
            Some(b) => format!("{path} ({b} bytes)"),
            None => path.to_string(),
        };
    }
    let mut text = v.to_string();
    if text.chars().count() > 60 {
        text = text.chars().take(57).collect::<String>() + "...";
    }
    text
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
        Command::Signin { email, api, name } => {
            let api_url = api_url(api);
            agent(Request::SignInStart {
                api_url: api_url.clone(),
                email: email.clone(),
            })
            .await?;
            let code = prompt(&format!("We emailed a 6-digit code to {email}. Code: "))?;
            let req = Request::SignInFinish {
                api_url,
                email,
                code,
                device_name: name.unwrap_or_else(host_name),
            };
            if let Response::SignedIn { result } = agent(req).await? {
                if let Some(code) = result.get("recoveryCode").and_then(Value::as_str) {
                    println!(
                        "Your account is ready, and this computer holds its encryption key.\n"
                    );
                    println!(
                        "Recovery code (write it down; it's shown only once):\n\n    {code}\n"
                    );
                    println!("Without it and without a signed-in computer, your synced data can't be recovered. Not even by us.");
                } else {
                    print_account(&result["state"]);
                }
            }
        }
        Command::Account => {
            if let Response::Account { state } = agent(Request::Account).await? {
                print_account(&state);
            }
        }
        Command::Devices => {
            if let Response::Devices { devices } = agent(Request::Devices).await? {
                for d in devices.as_array().into_iter().flatten() {
                    let me = if d.get("thisDevice") == Some(&Value::Bool(true)) {
                        " (this computer)"
                    } else {
                        ""
                    };
                    println!(
                        "{}  {:<20} {:<8} {:<9} {}{me}",
                        s(d, "id"),
                        s(d, "name"),
                        s(d, "os"),
                        s(d, "status"),
                        s(d, "fingerprint")
                    );
                }
            }
        }
        Command::Approve { device_id } => {
            agent(Request::ApproveDevice { device_id }).await?;
            println!("Approved. It will start syncing within a few seconds.");
        }
        Command::Revoke { device_id } => {
            agent(Request::RevokeDevice { device_id }).await?;
            println!("Signed out that computer.");
        }
        Command::Recover => {
            let code = prompt("Recovery code: ")?;
            if let Response::Account { state } = agent(Request::Recover { code }).await? {
                print_account(&state);
            }
        }
        Command::Sync { json } => {
            if let Response::Sync {
                status,
                items,
                device_id: me,
            } = agent(Request::SyncStatus).await?
            {
                if json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(
                            &serde_json::json!({ "status": status, "items": items })
                        )?
                    );
                } else if status.is_null() {
                    println!("Not syncing: sign in and approve this computer first.");
                } else {
                    let connected = status.get("connected") == Some(&Value::Bool(true));
                    let pending = status.get("pending").and_then(Value::as_u64).unwrap_or(0);
                    println!(
                        "{}{}",
                        if connected { "Connected" } else { "Offline" },
                        if pending > 0 {
                            format!(", {pending} change(s) waiting to send")
                        } else {
                            String::new()
                        }
                    );
                    if let Some(err) = status.get("lastError").and_then(Value::as_str) {
                        println!("Last problem: {err}");
                    }
                    let (records, items): (Vec<Value>, Vec<Value>) = items
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .partition(|i| s(i, "category") == "conflict");
                    let open = records
                        .iter()
                        .filter(|r| r.get("deleted") != Some(&Value::Bool(true)))
                        .count();
                    if open > 0 {
                        println!("{open} conflict(s): see `slipstra conflicts`");
                    }
                    println!("{} synced item(s)", items.len());
                    for i in &items {
                        let scope = &i["scope"];
                        let deleted = i.get("deleted") == Some(&Value::Bool(true));
                        let label = match s(scope, "layer") {
                            "device" if s(scope, "deviceId") == me => {
                                let skipped = i["excludedOn"]
                                    .as_array()
                                    .is_some_and(|d| d.iter().any(|d| d.as_str() == Some(&me)));
                                match (deleted, skipped) {
                                    (true, _) => continue,
                                    (false, true) => "[this computer] not synced here".to_string(),
                                    (false, false) => "[this computer] kept as it is".to_string(),
                                }
                            }
                            layer => {
                                format!("[{layer}]{}", if deleted { " (removed)" } else { "" })
                            }
                        };
                        println!("  {} {label}", s(i, "id"));
                    }
                }
            }
        }
        Command::Edit { file } => {
            let items = read_items(&file)?;
            let n = items.len();
            agent(Request::Edit { items }).await?;
            println!("Saved {n} item(s). They're applied here and sent to your other computers.");
        }
        Command::Updates { action } => {
            let Response::Updates { updates } = agent(Request::Updates).await? else {
                bail!("unexpected answer from the agent");
            };
            let updates = updates.as_array().cloned().unwrap_or_default();
            match action {
                None => {
                    if updates.is_empty() {
                        println!("Your apps are up to date.");
                    }
                    for u in &updates {
                        let back = if u["canRollBack"] == true {
                            ""
                        } else {
                            "  (can't go back)"
                        };
                        println!(
                            "  {}  {} -> {}  {}{back}",
                            s(u, "name"),
                            u["current"].as_str().unwrap_or("?"),
                            u["latest"].as_str().unwrap_or("?"),
                            s(u, "app")
                        );
                    }
                    if !updates.is_empty() {
                        println!("\nUpdate with `slipstra updates install <app>` or `--all`.");
                    }
                }
                Some(UpdateAction::Install { apps, all }) => {
                    let apps: Vec<String> = if all {
                        updates.iter().map(|u| s(u, "app").to_string()).collect()
                    } else {
                        apps
                    };
                    for app in apps {
                        let Response::Entry { entry } =
                            agent(Request::UpdateApp { app: app.clone() }).await?
                        else {
                            bail!("unexpected answer from the agent");
                        };
                        match entry["kind"].as_str() {
                            Some("applied") => println!("{app}: updated"),
                            _ => println!(
                                "{app}: put back to the version it had ({})",
                                s(&entry, "error")
                            ),
                        }
                    }
                }
            }
        }
        Command::Move { action: None } => {
            let Response::Move { overview } = agent(Request::Move).await? else {
                bail!("unexpected answer from the agent");
            };
            let p = &overview["progress"];
            if p["running"] == true {
                println!(
                    "Moving: {} of {} done. {}",
                    p["done"],
                    p["total"],
                    s(p, "current")
                );
                return Ok(());
            }
            if overview["stage"] != "review" {
                println!("This computer isn't waiting for a Move; it syncs as usual.");
                return Ok(());
            }
            let steps = overview["steps"].as_array().cloned().unwrap_or_default();
            println!("This is what would come over from your other computers:");
            for st in &steps {
                match st.get("skip").and_then(Value::as_str) {
                    Some(why) => {
                        println!("  -  {}: {why}  {}", s(st, "description"), s(st, "itemId"))
                    }
                    None => println!("  +  {}  {}", s(st, "description"), s(st, "itemId")),
                }
            }
            println!(
                "\nStart with `slipstra move start`. Keep things off with `--skip <id>`, or pick an \
                 app for one with no match here with `--choose <id>=<app>`."
            );
        }
        Command::Move {
            action: Some(MoveAction::Start { skip, choose }),
        } => {
            let choose = choose
                .iter()
                .map(|c| {
                    c.split_once('=')
                        .map(|(i, a)| (i.to_string(), a.to_string()))
                        .with_context(|| format!("{c}: use <item id>=<app id>"))
                })
                .collect::<anyhow::Result<Vec<_>>>()?;
            agent(Request::MoveStart { skip, choose }).await?;
            println!("The Move has started. `slipstra move` shows how far it's got.");
        }
        Command::Setup { action } => setup(action).await?,
        Command::Conflicts { action } => {
            let Response::Conflicts { conflicts } = agent(Request::Conflicts).await? else {
                bail!("unexpected answer from the agent");
            };
            let conflicts = conflicts.as_array().cloned().unwrap_or_default();
            let pick = |n: usize| -> anyhow::Result<String> {
                conflicts
                    .get(n.wrapping_sub(1))
                    .map(|c| s(c, "id").to_string())
                    .with_context(|| format!("there's no conflict {n}; run `slipstra conflicts`"))
            };
            match action {
                None => {
                    if conflicts.is_empty() {
                        println!("No conflicts.");
                    }
                    let names: std::collections::HashMap<String, String> =
                        match agent(Request::Devices).await {
                            Ok(Response::Devices { devices }) => devices
                                .as_array()
                                .into_iter()
                                .flatten()
                                .map(|d| (s(d, "id").to_string(), s(d, "name").to_string()))
                                .collect(),
                            _ => Default::default(),
                        };
                    let from = |version: &str| {
                        let node = version.splitn(3, '-').nth(2).unwrap_or("");
                        names.get(node).cloned().unwrap_or_else(|| node.to_string())
                    };
                    for (n, c) in conflicts.iter().enumerate() {
                        let lost = &c["lost"];
                        let current = &c["current"];
                        println!("{:>3}. {}", n + 1, s(c, "itemId"));
                        println!(
                            "     in use: {}  (from {})",
                            describe(current),
                            from(s(current, "version"))
                        );
                        println!(
                            "     other:  {}  (from {})",
                            describe(lost),
                            from(s(lost, "version"))
                        );
                    }
                    if !conflicts.is_empty() {
                        println!(
                            "Pick with `slipstra conflicts keep N` or `slipstra conflicts use N`."
                        );
                    }
                }
                Some(ConflictAction::Keep { number }) => {
                    agent(Request::ResolveConflict {
                        id: pick(number)?,
                        use_other: false,
                    })
                    .await?;
                    println!("Kept the version in use on all your computers.");
                }
                Some(ConflictAction::Use { number }) => {
                    agent(Request::ResolveConflict {
                        id: pick(number)?,
                        use_other: true,
                    })
                    .await?;
                    println!("Switched to the other version on all your computers.");
                }
            }
        }
        Command::Clipboard { action } => {
            let Response::Clipboard {
                enabled,
                available,
                entries,
            } = agent(Request::Clipboard { limit: None }).await?
            else {
                bail!("unexpected answer from the agent");
            };
            let entries = entries.as_array().cloned().unwrap_or_default();
            let pick = |n: usize| -> anyhow::Result<String> {
                entries
                    .get(n.wrapping_sub(1))
                    .map(|e| s(e, "id").to_string())
                    .with_context(|| format!("there's no entry {n}; run `slipstra clipboard`"))
            };
            match action {
                None => {
                    println!(
                        "Clipboard sync is {}.{}",
                        if enabled {
                            "on"
                        } else {
                            "off. Turn it on with `slipstra clipboard on`"
                        },
                        if available {
                            ""
                        } else {
                            " This computer's clipboard isn't available."
                        }
                    );
                    for (n, e) in entries.iter().enumerate() {
                        let v = &e["value"];
                        let text = if s(v, "kind") == "image" {
                            format!(
                                "[image {}×{}, {} KB]",
                                v["width"],
                                v["height"],
                                v["bytes"].as_u64().unwrap_or(0) / 1024
                            )
                        } else {
                            let t: String = s(v, "text").chars().take(70).collect();
                            t.replace('\n', " ")
                        };
                        println!("{:>3}. {text}  ({})", n + 1, s(v, "fromName"));
                    }
                }
                Some(ClipAction::On | ClipAction::Off) => {
                    let on = matches!(action, Some(ClipAction::On));
                    agent(Request::ClipboardSync { enabled: on }).await?;
                    println!(
                        "Clipboard sync is {} on all your computers.",
                        if on { "on" } else { "off" }
                    );
                }
                Some(ClipAction::Copy { number }) => {
                    agent(Request::ClipboardCopy { id: pick(number)? }).await?;
                    println!("Copied.");
                }
                Some(ClipAction::Delete { number }) => {
                    agent(Request::ClipboardDelete {
                        ids: vec![pick(number)?],
                    })
                    .await?;
                    println!("Deleted on all your computers.");
                }
                Some(ClipAction::Clear) => {
                    agent(Request::ClipboardDelete { ids: vec![] }).await?;
                    println!("Clipboard history cleared on all your computers.");
                }
            }
        }
        Command::Skip { items } => {
            let n = items.len();
            agent(Request::Skip {
                item_ids: items,
                skip: true,
            })
            .await?;
            println!(
                "This computer keeps {n} item(s) as they are. Run `slipstra resume` to sync them again."
            );
        }
        Command::Resume { items } => {
            let n = items.len();
            agent(Request::Skip {
                item_ids: items,
                skip: false,
            })
            .await?;
            println!("{n} item(s) sync to this computer again.");
        }
        Command::Share { items, all, stop } => {
            let Response::Share { candidates } = agent(Request::Share).await? else {
                bail!("unexpected answer from the agent");
            };
            let candidates = candidates.as_array().cloned().unwrap_or_default();
            if items.is_empty() && !all {
                print_candidates(&candidates);
                return Ok(());
            }
            let wanted = |c: &Value| {
                let id = s(&c["item"], "id");
                // SSH keys are only synced when named one by one.
                (all && c["sensitive"] != true)
                    || items.iter().any(|w| {
                        w == id
                            || id.rsplit(':').next() == Some(w.as_str())
                            || w.eq_ignore_ascii_case(s(c, "label"))
                    })
            };
            let mut edits = Vec::new();
            for c in candidates.iter().filter(|c| wanted(c)) {
                let synced = c["synced"].as_bool().unwrap_or(false);
                if synced == stop {
                    let mut item: Item = serde_json::from_value(c["item"].clone())?;
                    item.deleted = stop;
                    edits.push(item);
                }
            }
            if edits.is_empty() {
                println!("Nothing to change. Run `slipstra share` to see what can be synced.");
                return Ok(());
            }
            let n = edits.len();
            agent(Request::Edit { items: edits }).await?;
            if stop {
                println!("Stopped syncing {n} item(s). Nothing was uninstalled.");
            } else {
                println!("Syncing {n} more item(s) to your other computers.");
            }
        }
        Command::Signout => {
            agent(Request::SignOut).await?;
            println!("Signed out.");
        }
        Command::Undo { entry_id } => {
            if let Response::Entry { entry } = agent(Request::Undo { entry_id }).await? {
                print_entry(&entry);
            }
        }
    }
    Ok(())
}

async fn setups(req: Request) -> anyhow::Result<Value> {
    let Response::Setups { value } = agent(req).await? else {
        bail!("unexpected answer from the agent");
    };
    Ok(value)
}

async fn setup(action: SetupAction) -> anyhow::Result<()> {
    match action {
        SetupAction::Publish {
            title: None, skip, ..
        } => {
            let v = setups(Request::PublishPreview).await?;
            let items = v["items"].as_array().cloned().unwrap_or_default();
            println!("A setup page would show (nothing else leaves this computer):");
            for i in items
                .iter()
                .filter(|i| !skip.iter().any(|s| i["id"] == s.as_str()))
            {
                println!("  {}  {}", s(i, "label"), s(i, "id"));
            }
            println!("\nPublish with `slipstra setup publish --title \"…\"`, leaving things out with `--skip <id>`.");
        }
        SetupAction::Publish {
            title: Some(title),
            description,
            skip,
        } => {
            let v = setups(Request::Publish {
                title,
                description,
                skip,
            })
            .await?;
            println!("Published: {}", s(&v, "url"));
        }
        SetupAction::Mine => {
            let v = setups(Request::MySetups).await?;
            let list = v["setups"].as_array().cloned().unwrap_or_default();
            if list.is_empty() {
                println!("You haven't published a setup.");
            }
            for x in list {
                println!(
                    "{}  {} ({} items)",
                    s(&x, "id"),
                    s(&x, "title"),
                    x["itemCount"]
                );
            }
        }
        SetupAction::Unpublish { id } => {
            agent(Request::Unpublish { id }).await?;
            println!("Taken down.");
        }
        SetupAction::Discover { query } => {
            let v = setups(Request::Discover {
                query: query.unwrap_or_default(),
            })
            .await?;
            let list = v["setups"].as_array().cloned().unwrap_or_default();
            if list.is_empty() {
                println!("No setups found.");
            }
            for x in list {
                println!(
                    "{}  {} ({} items)",
                    s(&x, "id"),
                    s(&x, "title"),
                    x["itemCount"]
                );
                if !s(&x, "description").is_empty() {
                    println!("              {}", s(&x, "description"));
                }
            }
        }
        SetupAction::Try { link, skip, yes } => {
            if yes {
                setups(Request::TrySetup { link, skip }).await?;
                println!("Bringing it over. `slipstra timeline` shows each change and `slipstra undo` takes it back.");
                return Ok(());
            }
            let v = setups(Request::Setup { link: link.clone() }).await?;
            println!("{}", s(&v, "title"));
            if !s(&v, "description").is_empty() {
                println!("{}", s(&v, "description"));
            }
            let steps = v["steps"].as_array().cloned().unwrap_or_default();
            if steps.is_empty() {
                println!("\nYou have all of it already.");
                return Ok(());
            }
            println!("\nTrying it would:");
            for st in &steps {
                let left_out = skip.iter().any(|x| st["itemId"] == x.as_str());
                match st.get("skip").and_then(Value::as_str) {
                    _ if left_out => {}
                    Some(why) => {
                        println!("  -  {}: {why}  {}", s(st, "description"), s(st, "itemId"))
                    }
                    None => println!("  +  {}  {}", s(st, "description"), s(st, "itemId")),
                }
            }
            println!("\nGo ahead with `slipstra setup try {link} --yes`, leaving things out with `--skip <id>`.");
        }
    }
    Ok(())
}

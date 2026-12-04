//! `slipstra-agent`: the always-on, user-level background service. It serves the local API
//! the desktop app and CLI use, and owns the apply engine and its Timeline.

mod brief;
mod catalog;
mod clipboard;
mod deploy;
mod files;
mod helper;
mod launch;
mod moving;
mod saves;
mod scans;
mod service;
mod sync;
mod wifi;

use std::sync::{Arc, Mutex};
use std::time::Instant;

use clap::{Parser, Subcommand};
use slipstra_account::Account;
use slipstra_apply::{ApplyError, Engine};
use slipstra_core::layers::DeviceContext;
use slipstra_ipc::{read_msg, transport::Listener, write_msg, Request, Response};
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
    /// Make this copy the running agent: stop the running one gracefully, copy this one to
    /// the data folder and start it at login. The desktop app runs this after an update.
    Deploy,
    /// Install or remove a catalog app's system package as root. The agent runs this
    /// through pkexec; it isn't meant to be run by hand.
    #[command(hide = true)]
    Helper {
        /// `install`, `remove` or `setup`, or `add-extension` / `remove-extension` for
        /// `chrome`.
        action: String,
        /// `apt`, `pacman` or `snap`, `flatpak` for `setup`, or `chrome`.
        manager: String,
        /// The catalog app id, or the Chrome extension id.
        app: String,
        /// The agent's data folder, whose signed copy of the generated catalog is checked
        /// for apps the built-in catalog doesn't have.
        #[arg(long)]
        data_dir: Option<std::path::PathBuf>,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Post-quantum TLS for every connection to the API (see slipstra_account::tls).
    slipstra_account::tls::install();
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
        Command::Deploy => deploy::run().await,
        Command::Helper {
            action,
            manager,
            app,
            data_dir,
        } => helper::run(&action, &manager, &app, data_dir.as_deref()),
    }
}

async fn run() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    raise_open_file_limit();

    // Find Homebrew, cargo, npm and Flatpak even though a login service starts with a
    // bare PATH. Set before anything runs a command.
    let path = slipstra_apply::paths::with_tool_dirs(
        std::env::var_os("PATH").as_deref(),
        slipstra_apply::paths::home().as_deref(),
    );
    std::env::set_var("PATH", path);

    let data_dir = slipstra_apply::paths::data_dir();
    // The generated app catalog kept from last time, before the engine reads the catalog.
    match slipstra_catalog::remote::load(&data_dir) {
        Some(at) => info!(generated_at = %at, "using the generated app catalog"),
        None => info!("using the built-in app catalog"),
    }
    let (engine, ctx) = slipstra_apply::open_local(&data_dir)?;
    info!(data = %data_dir.display(), device = %ctx.device_id, "engine ready");
    let account = Account::new(
        &data_dir,
        slipstra_account::store::platform(data_dir.clone()),
    );
    let state = Arc::new(State {
        started: Instant::now(),
        data_dir: data_dir.clone(),
        sync: tokio::sync::Mutex::new(None),
        engine: Mutex::new(engine),
        timeline: slipstra_apply::Timeline::open(&data_dir)?,
        scans: scans::Cache::default(),
        ctx,
        account,
        clip: clipboard::Handle::new(&data_dir),
        moving: Mutex::new(moving::Progress::default()),
        draining: std::sync::atomic::AtomicBool::new(false),
        changes: tokio::sync::watch::channel(0).0,
        account_refreshed: std::sync::atomic::AtomicU64::new(0),
        installed_checked: tokio::sync::watch::channel(false).0,
        catalog_kick: tokio::sync::Notify::new(),
    });
    // Scan once now, so My Setup has something to show the moment it opens.
    tokio::spawn({
        let state = state.clone();
        async move {
            let _ = scans::refresh(&state).await;
        }
    });
    clipboard::spawn(state.clone());
    saves::spawn(state.clone());
    catalog::spawn(state.clone());
    files::spawn_folder_rescan(state.clone());
    // Look for what Slipstra installed here before syncing applies anything: the record may
    // be older than the system (a restore, a reinstall).
    tokio::spawn({
        let state = state.clone();
        async move { moving::check_installed(&state).await }
    });
    // Start sync when signed in, and keep checking: a computer waiting for approval picks
    // up its key and starts syncing on its own.
    tokio::spawn({
        let state = state.clone();
        async move {
            loop {
                let waiting = state.account.state().ok().flatten().is_some_and(|a| {
                    a.status == "pending" || (a.status == "approved" && !a.has_vault)
                });
                if waiting {
                    let before = state.account.state().ok().flatten();
                    let _ = state.account.refresh().await;
                    let after = state.account.state().ok().flatten();
                    if before.map(|a| (a.status, a.has_vault))
                        != after.map(|a| (a.status, a.has_vault))
                    {
                        state.catalog_kick.notify_one();
                        state.touch();
                    }
                }
                sync::reconcile(&state).await;
                // A computer waiting for approval checks every few seconds, so it starts
                // the moment it's approved; the request is tiny.
                let wait = if waiting { 3 } else { 15 };
                tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
            }
        }
    });
    let endpoint = slipstra_ipc::endpoint();
    let mut listener = Listener::bind(&endpoint)?;
    info!(endpoint = %endpoint.display(), "slipstra-agent listening");

    let shutdown = shutdown_signal();
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            conn = listener.accept() => match conn {
                Ok(stream) => {
                    let state = state.clone();
                    tokio::spawn(async move {
                        if let Err(e) = serve(stream, state).await {
                            warn!(error = %e, "connection ended with error");
                        }
                    });
                }
                Err(e) => {
                    // Out of file handles, say: wait instead of spinning on the error.
                    warn!(error = %e, "accept failed");
                    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                }
            },
            _ = &mut shutdown => {
                info!("shutting down");
                return Ok(());
            }
        }
    }
}

/// A login service on macOS may keep only 256 files open at once, which a sync with
/// several downloads and package-manager runs can reach. Raise it to what the system allows.
fn raise_open_file_limit() {
    #[cfg(unix)]
    {
        // SAFETY: getrlimit/setrlimit only read and write the struct we pass.
        unsafe {
            let mut lim = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            if libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) != 0 {
                return;
            }
            // macOS refuses more than OPEN_MAX for the soft limit even when the hard
            // limit says "unlimited".
            let want: libc::rlim_t = if cfg!(target_os = "macos") {
                10240
            } else {
                65536
            };
            let target = want.min(lim.rlim_max);
            if lim.rlim_cur < target {
                lim.rlim_cur = target;
                if libc::setrlimit(libc::RLIMIT_NOFILE, &lim) != 0 {
                    warn!("couldn't raise the open file limit");
                }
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

pub struct State {
    started: Instant,
    data_dir: std::path::PathBuf,
    /// The sync client while this computer is signed in and approved.
    sync: tokio::sync::Mutex<Option<sync::Runtime>>,
    /// One apply, undo or plan at a time.
    pub engine: Mutex<Engine>,
    /// The Timeline, for reading without waiting on the engine: an apply can hold the
    /// engine for minutes while apps install. Its files are replaced whole, so reads are
    /// safe while an apply writes.
    pub timeline: slipstra_apply::Timeline,
    /// The last scan of this computer.
    pub scans: scans::Cache,
    pub ctx: DeviceContext,
    pub account: Account,
    pub clip: clipboard::Handle,
    /// How far a running Move has got.
    pub moving: Mutex<moving::Progress>,
    /// Set when the agent is about to be stopped for an update: no more changes.
    pub draining: std::sync::atomic::AtomicBool,
    /// Counts changes the app shows, so it can wait for the next one instead of polling.
    pub changes: tokio::sync::watch::Sender<u64>,
    /// When the app's `Account` request last asked the server, in ms since the agent started.
    account_refreshed: std::sync::atomic::AtomicU64,
    /// Set once the apps Slipstra installed here have been looked for on the system at
    /// start (see [`moving::check_installed`]). Nothing synced is applied before that.
    pub installed_checked: tokio::sync::watch::Sender<bool>,
    /// Wakes the catalog updater, e.g. right after this computer signs in.
    pub catalog_kick: tokio::sync::Notify,
}

impl State {
    /// Tell a waiting app that something changed.
    pub fn touch(&self) {
        self.changes.send_modify(|n| *n += 1);
    }

    pub fn draining(&self) -> bool {
        self.draining.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Whether the app's `Account` request may ask the server now; claims the slot if so.
    fn account_refresh_due(&self) -> bool {
        use std::sync::atomic::Ordering;
        const EVERY_MS: u64 = 60_000;
        let now = self.started.elapsed().as_millis() as u64 + EVERY_MS;
        let last = self.account_refreshed.load(Ordering::SeqCst);
        now.saturating_sub(last) >= EVERY_MS
            && self
                .account_refreshed
                .compare_exchange(last, now, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
    }
}

/// Stop taking changes, let the change in progress finish, save sync state and stop syncing.
async fn drain(state: &Arc<State>) {
    state
        .draining
        .store(true, std::sync::atomic::Ordering::SeqCst);
    // Waits for an apply or undo in progress.
    let s = state.clone();
    let _ = tokio::task::spawn_blocking(move || drop(s.engine.lock())).await;
    if let Some(rt) = state.sync.lock().await.take() {
        let mut r = rt.replica.lock().unwrap_or_else(|p| p.into_inner());
        if let Err(e) = r.save() {
            warn!(error = %e, "couldn't save sync state before stopping");
        }
    }
    info!("ready to stop for an update");
}

async fn serve<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    state: Arc<State>,
) -> Result<(), slipstra_ipc::IpcError> {
    let (r, mut w) = tokio::io::split(stream);
    let mut r = BufReader::new(r);
    loop {
        let req: Request = match read_msg(&mut r).await {
            Ok(req) => req,
            Err(slipstra_ipc::IpcError::Closed) => return Ok(()),
            Err(e) => return Err(e),
        };
        let changes_account = matches!(
            req,
            Request::SignInFinish { .. }
                | Request::Account
                | Request::Recover { .. }
                | Request::SignOut
        );
        let before = changes_account.then(|| state.account.state().ok().flatten());
        let resp = handle(req, state.clone()).await;
        if changes_account && before != Some(state.account.state().ok().flatten()) {
            // Just signed in, say: fetch the full app catalog now, not hours from now.
            state.catalog_kick.notify_one();
            sync::reconcile(&state).await;
        }
        write_msg(&mut w, &resp).await?;
    }
}

fn error(e: impl std::fmt::Display) -> Response {
    Response::Error {
        message: e.to_string(),
    }
}

fn ok<E: std::fmt::Display>(r: Result<(), E>) -> Response {
    match r {
        Ok(()) => Response::Ok,
        Err(e) => error(e),
    }
}

/// A live clipboard history entry by id.
async fn clip_entry(state: &State, id: &str) -> Option<slipstra_core::Item> {
    let guard = state.sync.lock().await;
    let rt = guard.as_ref()?;
    let r = rt.replica.lock().unwrap_or_else(|p| p.into_inner());
    r.items().iter().find(|i| i.id == id && !i.deleted).cloned()
}

fn to_value<T: serde::Serialize>(v: &T) -> serde_json::Value {
    serde_json::to_value(v).unwrap_or_default()
}

/// Run engine work off the async threads, holding the engine lock.
async fn with_engine<F>(state: Arc<State>, f: F) -> Response
where
    F: FnOnce(&Engine, &DeviceContext) -> Result<Response, ApplyError> + Send + 'static,
{
    let joined = tokio::task::spawn_blocking(move || {
        let engine = state.engine.lock().unwrap_or_else(|p| p.into_inner());
        f(&engine, &state.ctx)
    })
    .await;
    match joined {
        Ok(Ok(resp)) => resp,
        Ok(Err(e)) => error(e),
        Err(e) => error(e),
    }
}

async fn handle(req: Request, state: Arc<State>) -> Response {
    if let Request::WaitForChange { since } = req {
        let mut rx = state.changes.subscribe();
        if *rx.borrow_and_update() == since {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(25), rx.changed()).await;
        }
        let seq = *rx.borrow();
        return Response::Changed { seq };
    }
    // Requests that only read leave nothing new to show.
    let reads = matches!(
        req,
        Request::Ping
            | Request::Status
            | Request::Scan
            | Request::Plan { .. }
            | Request::Timeline { .. }
            | Request::Devices
            | Request::SyncStatus
            | Request::Share
            | Request::Clipboard { .. }
            | Request::ClipboardImage { .. }
            | Request::Conflicts
            | Request::Updates
            | Request::Move
            | Request::Brief
            | Request::BriefAct { .. }
            | Request::Account
    );
    // Only a real change wakes the app. Reading the account used to count as a change, so
    // every page reload woke every page again: an endless refresh loop.
    let account = |s: &State| s.account.state().ok().flatten().map(|a| to_value(&a));
    let before = account(&state);
    let resp = handle_inner(req, state.clone()).await;
    let after = account(&state);
    if !reads || before != after {
        state.touch();
    }
    resp
}

async fn handle_inner(req: Request, state: Arc<State>) -> Response {
    if state.draining() && !matches!(req, Request::Ping | Request::Status | Request::Shutdown) {
        return error("Slipstra is restarting to finish an update. Try again in a moment.");
    }
    match req {
        Request::Shutdown => {
            drain(&state).await;
            Response::Ok
        }
        // Answered in `handle`.
        Request::WaitForChange { .. } => Response::Ok,
        Request::Ping => Response::Pong {
            version: env!("CARGO_PKG_VERSION").into(),
        },
        Request::Status => Response::Status {
            sync: sync::tray_state(&state).await,
            uptime_secs: state.started.elapsed().as_secs(),
        },
        Request::Scan => match scans::get(&state).await {
            Ok(report) => Response::Scan {
                report: serde_json::to_value(&*report).unwrap_or_default(),
            },
            Err(e) => error(e),
        },
        Request::Plan { items } => {
            with_engine(state, move |e, ctx| {
                Ok(Response::Plan {
                    steps: to_value(&e.plan(&items, ctx)?),
                })
            })
            .await
        }
        Request::Apply { items, source } => {
            with_engine(state, move |e, ctx| {
                let entry = e.apply(&items, ctx, &source)?;
                info!(entry = %entry.id, steps = entry.steps.len(), "applied");
                Ok(Response::Entry {
                    entry: to_value(&entry),
                })
            })
            .await
        }
        Request::Timeline { limit } => {
            let s = state.clone();
            match tokio::task::spawn_blocking(move || s.timeline.list()).await {
                Ok(Ok(mut entries)) => {
                    entries.truncate(limit.unwrap_or(usize::MAX));
                    Response::Timeline {
                        entries: to_value(&entries),
                    }
                }
                Ok(Err(e)) => error(e),
                Err(e) => error(e),
            }
        }
        Request::SignInStart { api_url, email } => {
            match Account::start_sign_in(&api_url, &email).await {
                Ok(()) => Response::Ok,
                Err(e) => error(e),
            }
        }
        Request::SignInFinish {
            api_url,
            email,
            code,
            device_name,
        } => {
            let os = serde_json::to_value(state.ctx.os)
                .ok()
                .and_then(|v| v.as_str().map(String::from))
                .unwrap_or_default();
            match state
                .account
                .finish_sign_in(&api_url, &email, &code, &device_name, &os)
                .await
            {
                Ok(result) => {
                    info!(status = %result.state.status, "signed in");
                    Response::SignedIn {
                        result: to_value(&result),
                    }
                }
                Err(e) => error(e),
            }
        }
        Request::Account => {
            // The app asks for this on every page change and every agent change. Asking the
            // server each time (and the keychain behind it) is what made the app crawl, so
            // the server is asked at most once a minute; a computer waiting for approval is
            // refreshed every few seconds by the loop in `run` instead.
            let due = state.account_refresh_due();
            let known = state.account.state();
            if let (true, Ok(Some(_))) = (due, &known) {
                if let Err(e) = state.account.refresh().await {
                    // Offline or the server had a bad moment: show what we know. The app
                    // must never read a failed refresh as "the agent isn't running".
                    warn!(error = %e, "couldn't refresh the account; showing the saved state");
                }
            }
            match state.account.state() {
                Ok(s) => Response::Account {
                    state: to_value(&s),
                },
                Err(e) => error(e),
            }
        }
        Request::Devices => match state.account.devices().await {
            Ok(d) => Response::Devices {
                devices: to_value(&d),
            },
            Err(e) => error(e),
        },
        Request::ApproveDevice { device_id, code } => {
            ok(state.account.approve(&device_id, &code).await)
        }
        Request::RevokeDevice { device_id } => match state.account.revoke(&device_id).await {
            Ok(r) => {
                // The profile key may have changed: restart sync with the new one.
                sync::reconcile(&state).await;
                Response::Revoked {
                    result: to_value(&r),
                }
            }
            Err(e) => error(e),
        },
        Request::Recover { code } => match state.account.recover(&code).await {
            Ok(s) => Response::Account {
                state: to_value(&s),
            },
            Err(e) => error(e),
        },
        Request::SignOut => ok(state.account.sign_out().await),
        Request::Edit { mut items } => {
            // A deletion carries no content: it only has to win over the older version.
            for i in items.iter_mut().filter(|i| i.deleted) {
                i.value.clear();
                i.children = None;
            }
            ok(sync::edit(&state, items).await)
        }
        Request::SyncFromHere { mut items } => {
            for i in items.iter_mut().filter(|i| i.deleted) {
                i.value.clear();
                i.children = None;
            }
            // Wi-Fi networks being turned on: read their passwords now.
            let items = match wifi::fill(state.ctx.os, items).await {
                Ok(i) => i,
                Err(e) => return error(e),
            };
            ok(sync::sync_from_here(&state, items).await)
        }
        Request::Brief => Response::Brief {
            brief: brief::overview(&state).await,
        },
        Request::BriefAct { id } => ok(brief::act(&state, &id).await),
        Request::BriefMark { id, done } => {
            let s = state.clone();
            ok(
                tokio::task::spawn_blocking(move || brief::mark(&s, id.as_deref(), done))
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|r| r),
            )
        }
        Request::Updates => {
            let os = state.ctx.os;
            match tokio::task::spawn_blocking(move || {
                slipstra_apply::appliers::update::Updates::new(
                    os,
                    Arc::new(slipstra_apply::shell::System),
                    slipstra_catalog::current(),
                )
                .available()
            })
            .await
            {
                Ok(list) => Response::Updates {
                    updates: to_value(&list),
                },
                Err(e) => error(e),
            }
        }
        Request::UpdateApp { app } => {
            with_engine(state.clone(), move |e, _| {
                let entry = e.run_once(&slipstra_apply::appliers::update::item(&app), "update")?;
                Ok(Response::Entry {
                    entry: to_value(&entry),
                })
            })
            .await
        }
        Request::Move => match moving::overview(&state).await {
            Ok(v) => Response::Move { overview: v },
            Err(e) => error(e),
        },
        Request::MoveStart { skip, choose } => {
            let choose = choose
                .into_iter()
                .map(|(item_id, app_id)| moving::Choice { item_id, app_id })
                .collect();
            ok(moving::start(state.clone(), skip, choose).await)
        }
        Request::ConfirmMatch {
            app,
            manager,
            package,
        } => ok(moving::confirm_match(&state, &app, &manager, &package)),
        Request::Share => {
            let report = match scans::get(&state).await {
                Ok(r) => r,
                Err(e) => return error(e),
            };
            // Matching thousands of catalog apps is real work: off the async threads.
            let mut candidates = match tokio::task::spawn_blocking(move || {
                slipstra_scan::share::candidates(&report, &slipstra_catalog::current())
            })
            .await
            {
                Ok(c) => c,
                Err(e) => return error(e),
            };
            if let Some(rt) = state.sync.lock().await.as_ref() {
                let r = rt.replica.lock().unwrap_or_else(|p| p.into_inner());
                slipstra_scan::share::mark_synced(&mut candidates, r.items());
                // Folders this computer shares, with their switch on.
                for i in r
                    .items()
                    .iter()
                    .filter(|i| !i.deleted && files::is_own_folder(&state, i))
                {
                    let n = slipstra_apply::appliers::folder::files(i).len();
                    let mut item = i.clone();
                    item.value.remove("files");
                    let path = item
                        .value
                        .get("path")
                        .and_then(|p| p.as_str())
                        .unwrap_or("")
                        .to_string();
                    candidates.push(slipstra_scan::share::Candidate {
                        label: path.rsplit('/').next().unwrap_or(&path).to_string(),
                        group: "Folders".into(),
                        detail: Some(format!(
                            "{path} · {n} file{}",
                            if n == 1 { "" } else { "s" }
                        )),
                        synced: true,
                        sensitive: false,
                        runs_on: vec![],
                        item,
                    });
                }
            }
            Response::Share {
                candidates: to_value(&candidates),
            }
        }
        Request::SyncStatus => match state.sync.lock().await.as_ref() {
            Some(rt) => {
                let items = rt
                    .replica
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .items()
                    .to_vec();
                Response::Sync {
                    status: to_value(&*rt.status.borrow()),
                    items: to_value(&items),
                    device_id: state.ctx.device_id.clone(),
                }
            }
            None => Response::Sync {
                status: serde_json::Value::Null,
                items: serde_json::Value::Array(vec![]),
                device_id: state.ctx.device_id.clone(),
            },
        },
        Request::Undo { entry_id } => {
            let resp = with_engine(state.clone(), move |e, _| {
                let id = match entry_id {
                    Some(id) => id,
                    None => e
                        .timeline()
                        .latest_undoable()?
                        .map(|x| x.id)
                        .ok_or_else(|| ApplyError::NotUndoable("nothing to undo".into()))?,
                };
                Ok(Response::Entry {
                    entry: to_value(&e.undo(&id)?),
                })
            })
            .await;
            if let Response::Entry { entry } = &resp {
                if let Ok(undo) = serde_json::from_value::<slipstra_apply::Entry>(entry.clone()) {
                    sync::keep_after_undo(&state, &undo).await;
                }
            }
            resp
        }
        Request::Clipboard { limit } => {
            let available = state
                .clip
                .available
                .load(std::sync::atomic::Ordering::Relaxed);
            match state.sync.lock().await.as_ref() {
                Some(rt) => {
                    let r = rt.replica.lock().unwrap_or_else(|p| p.into_inner());
                    let entries: Vec<&slipstra_core::Item> = slipstra_clipboard::history(r.items())
                        .into_iter()
                        .take(limit.unwrap_or(slipstra_clipboard::MAX_ENTRIES))
                        .collect();
                    Response::Clipboard {
                        enabled: slipstra_clipboard::enabled(r.items()),
                        available,
                        entries: to_value(&entries),
                    }
                }
                None => Response::Clipboard {
                    enabled: false,
                    available,
                    entries: serde_json::Value::Array(vec![]),
                },
            }
        }
        Request::ClipboardSync { enabled } => {
            let guard = state.sync.lock().await;
            let Some(rt) = guard.as_ref() else {
                return error("sign in and approve this computer to sync");
            };
            let mut r = rt.replica.lock().unwrap_or_else(|p| p.into_inner());
            r.edit(vec![slipstra_clipboard::setting(enabled)]);
            if let Err(e) = r.save() {
                return error(e);
            }
            rt.wake.notify_one();
            Response::Ok
        }
        Request::ClipboardCopy { id } => match clip_entry(&state, &id).await {
            Some(entry) => match clipboard::content(&state, &entry).await {
                Ok(c) => ok(state.clip.set(c)),
                Err(e) => error(e),
            },
            None => error(format!("{id} isn't in the clipboard history")),
        },
        Request::ClipboardImage { id } => match clip_entry(&state, &id).await {
            Some(entry) => match clipboard::content(&state, &entry).await {
                Ok(slipstra_clipboard::Content::Image(img)) => Response::Image {
                    png_base64: {
                        use base64::Engine as _;
                        base64::engine::general_purpose::STANDARD.encode(img.png)
                    },
                },
                Ok(_) => error(format!("{id} isn't an image")),
                Err(e) => error(e),
            },
            None => error(format!("{id} isn't in the clipboard history")),
        },
        Request::ClipboardDelete { ids } => {
            let guard = state.sync.lock().await;
            let Some(rt) = guard.as_ref() else {
                return error("sign in and approve this computer to sync");
            };
            let mut r = rt.replica.lock().unwrap_or_else(|p| p.into_inner());
            let gone: Vec<slipstra_core::Item> = slipstra_clipboard::history(r.items())
                .into_iter()
                .filter(|i| ids.is_empty() || ids.contains(&i.id))
                .map(|i| slipstra_core::Item {
                    deleted: true,
                    value: serde_json::Map::new(),
                    ..i.clone()
                })
                .collect();
            r.edit(gone);
            if let Err(e) = r.save() {
                return error(e);
            }
            rt.wake.notify_one();
            state.clip.tidy(r.items());
            Response::Ok
        }
        Request::Conflicts => Response::Conflicts {
            conflicts: sync::conflicts(&state).await,
        },
        Request::ResolveConflict { id, use_other } => {
            ok(sync::resolve(state, &id, use_other).await)
        }
        Request::Skip { item_ids, skip } => match sync::skip(state, &item_ids, skip).await {
            Ok(()) => Response::Ok,
            Err(e) => error(e),
        },
    }
}

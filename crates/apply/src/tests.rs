use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use slipstra_core::layers::DeviceContext;
use slipstra_core::plan::Action;
use slipstra_core::{Category, Item, Os, Scope};

use crate::appliers::file::FileApplier;
use crate::appliers::look::{parse_reg_dword, DarkMode};
use crate::appliers::package::{Manager, Packages};
use crate::shell::{Output, Shell};
use crate::*;

fn ctx() -> DeviceContext {
    DeviceContext {
        device_id: "laptop".into(),
        os: Os::Linux,
    }
}

fn item(id: &str, category: Category, value: Value) -> Item {
    Item {
        id: id.into(),
        category,
        scope: Scope::Everywhere,
        version: "1764615600000-0000-a".parse().unwrap(),
        base: None,
        deleted: false,
        excluded_on: vec![],
        children: None,
        value: value.as_object().unwrap().clone(),
    }
}

fn file_item(id: &str, path: &str, content: &str) -> Item {
    item(
        id,
        Category::File,
        json!({ "path": path, "content": content }),
    )
}

struct Fixture {
    _dir: tempfile::TempDir,
    home: PathBuf,
    data: PathBuf,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let data = dir.path().join("data");
    std::fs::create_dir_all(&home).unwrap();
    Fixture {
        home,
        data,
        _dir: dir,
    }
}

/// Fails `apply` for one item id, to exercise rollback.
struct Failing(&'static str);

impl Applier for Failing {
    fn name(&self) -> &'static str {
        "failing"
    }
    fn handles(&self, item: &Item) -> bool {
        item.id == self.0
    }
    fn describe(&self, _: &Action, _: &Item) -> String {
        "always fails".into()
    }
    fn capture(&self, _: &Item) -> Result<Value> {
        Ok(Value::Null)
    }
    fn apply(&self, _: &Item) -> Result<()> {
        Err(failed("disk on fire"))
    }
    fn remove(&self, _: &Item) -> Result<()> {
        Ok(())
    }
    fn restore(&self, _: &Item, _: &Value) -> Result<()> {
        Ok(())
    }
}

fn engine(f: &Fixture, extra: Vec<Box<dyn Applier>>) -> Engine {
    let mut appliers: Vec<Box<dyn Applier>> = extra;
    appliers.push(Box::new(FileApplier::new(Some(f.home.clone()))));
    Engine::new(appliers, Timeline::open(&f.data).unwrap())
}

#[test]
fn dry_run_changes_nothing() {
    let f = fixture();
    let e = engine(&f, vec![]);
    let desired = vec![
        file_item("dev:gitconfig", "~/.gitconfig", "[user]\n"),
        item("setting:mouse", Category::Setting, json!({ "speed": 3 })),
    ];
    let plan = e.plan(&desired, &ctx()).unwrap();
    assert_eq!(plan.len(), 2);
    assert_eq!(plan[0].description, "write ~/.gitconfig (7 bytes)");
    assert_eq!(plan[0].skip, None);
    assert!(plan[1].skip.is_some());
    assert!(!f.home.join(".gitconfig").exists());
    assert!(e.timeline().list().unwrap().is_empty());
}

#[test]
fn apply_then_undo_restores_files() {
    let f = fixture();
    let e = engine(&f, vec![]);
    std::fs::write(f.home.join(".zshrc"), "old").unwrap();
    let desired = vec![
        file_item("dev:zshrc", "~/.zshrc", "new"),
        file_item("dev:vimrc", ".config/nvim/init.vim", "set nu"),
    ];
    let entry = e.apply(&desired, &ctx(), "cli").unwrap();
    assert_eq!(entry.kind, EntryKind::Applied);
    assert_eq!(
        std::fs::read_to_string(f.home.join(".zshrc")).unwrap(),
        "new"
    );
    assert_eq!(
        std::fs::read_to_string(f.home.join(".config/nvim/init.vim")).unwrap(),
        "set nu"
    );
    assert_eq!(e.timeline().applied().unwrap().len(), 2);

    // Applying the same thing again is a no-op plan.
    assert!(e.plan(&desired, &ctx()).unwrap().is_empty());

    let undo = e.undo(&entry.id).unwrap();
    assert_eq!(undo.kind, EntryKind::Undo);
    assert_eq!(undo.undoes.as_deref(), Some(entry.id.as_str()));
    assert_eq!(
        std::fs::read_to_string(f.home.join(".zshrc")).unwrap(),
        "old"
    );
    assert!(!f.home.join(".config/nvim/init.vim").exists());
    assert!(e.timeline().applied().unwrap().is_empty());
    assert!(matches!(e.undo(&entry.id), Err(ApplyError::NotUndoable(_))));
    let list = e.timeline().list().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[1].undone_by.as_deref(), Some(undo.id.as_str()));
}

#[test]
fn failure_rolls_back_earlier_steps() {
    let f = fixture();
    let e = engine(&f, vec![Box::new(Failing("setting:boom"))]);
    std::fs::write(f.home.join(".bashrc"), "mine").unwrap();
    // Steps run in id order: dev:bashrc before setting:boom.
    let desired = vec![
        file_item("dev:bashrc", "~/.bashrc", "theirs"),
        item("setting:boom", Category::Setting, json!({})),
        file_item("setting:zzz", "zzz.txt", "never"),
    ];
    let entry = e.apply(&desired, &ctx(), "cli").unwrap();
    assert!(matches!(entry.kind, EntryKind::RolledBack { ref error } if error == "disk on fire"));
    assert_eq!(entry.steps[0].outcome, Outcome::Restored);
    assert!(matches!(entry.steps[1].outcome, Outcome::Failed { .. }));
    assert_eq!(entry.steps[2].outcome, Outcome::NotRun);
    assert_eq!(
        std::fs::read_to_string(f.home.join(".bashrc")).unwrap(),
        "mine"
    );
    assert!(e.timeline().applied().unwrap().is_empty());
    assert!(matches!(e.undo(&entry.id), Err(ApplyError::NotUndoable(_))));
}

#[test]
fn keep_going_puts_back_only_the_failed_step_and_reports_progress() {
    let f = fixture();
    let e = engine(&f, vec![Box::new(Failing("setting:boom"))]);
    let desired = vec![
        file_item("dev:bashrc", "~/.bashrc", "theirs"),
        item("setting:boom", Category::Setting, json!({})),
        file_item("setting:zzz", "zzz.txt", "written"),
    ];
    let seen = Mutex::new(Vec::new());
    let progress = |done: usize, total: usize, _: &str| seen.lock().unwrap().push((done, total));
    let opts = ApplyOptions {
        keep_going: true,
        progress: Some(&progress),
    };
    let entry = e.apply_with(&desired, &ctx(), "move", &opts).unwrap();
    assert_eq!(entry.kind, EntryKind::Applied);
    assert_eq!(entry.steps[0].outcome, Outcome::Done);
    assert!(matches!(entry.steps[1].outcome, Outcome::Failed { .. }));
    assert_eq!(entry.steps[2].outcome, Outcome::Done);
    assert_eq!(
        std::fs::read_to_string(f.home.join("zzz.txt")).unwrap(),
        "written"
    );
    let applied: Vec<String> = e
        .timeline()
        .applied()
        .unwrap()
        .into_iter()
        .map(|i| i.id)
        .collect();
    assert_eq!(applied, ["dev:bashrc", "setting:zzz"]);
    assert_eq!(*seen.lock().unwrap(), [(0, 3), (1, 3), (2, 3), (3, 3)]);
    // Undo takes back what was done.
    e.undo(&entry.id).unwrap();
    assert!(!f.home.join("zzz.txt").exists());
}

#[test]
fn removal_only_touches_what_slipstra_applied() {
    let f = fixture();
    let e = engine(&f, vec![]);
    let first = e
        .apply(&[file_item("dev:a", "a.txt", "1")], &ctx(), "cli")
        .unwrap();
    assert_eq!(first.steps.len(), 1);
    let second = e.apply(&[], &ctx(), "cli").unwrap();
    assert_eq!(second.steps[0].action, Action::Remove);
    assert_eq!(
        second.steps[0].description,
        "stop syncing a.txt (left as it is)"
    );
    // Stopping the sync leaves the file.
    assert_eq!(std::fs::read_to_string(f.home.join("a.txt")).unwrap(), "1");
    // Only the newest change can be undone, so snapshots never apply out of order.
    assert!(matches!(e.undo(&first.id), Err(ApplyError::NotUndoable(_))));
    e.undo(&second.id).unwrap();
    assert_eq!(std::fs::read_to_string(f.home.join("a.txt")).unwrap(), "1");
    e.undo(&first.id).unwrap();
    assert!(!f.home.join("a.txt").exists());
}

#[test]
fn skipped_steps_stay_pending() {
    let f = fixture();
    let e = engine(&f, vec![]);
    let desired = vec![item("setting:x", Category::Setting, json!({}))];
    let entry = e.apply(&desired, &ctx(), "cli").unwrap();
    assert_eq!(entry.kind, EntryKind::Applied);
    assert!(matches!(entry.steps[0].outcome, Outcome::Skipped { .. }));
    assert_eq!(e.plan(&desired, &ctx()).unwrap().len(), 1);
}

#[test]
fn adopted_items_need_no_steps_and_leave_no_entry() {
    let f = fixture();
    let e = engine(&f, vec![]);
    // Synced from this computer: the file is here already and must not be rewritten.
    std::fs::write(f.home.join(".zshrc"), "mine").unwrap();
    let mut desired = vec![
        file_item("dev:zshrc", "~/.zshrc", "mine"),
        item("app:firefox", Category::App, json!({ "name": "Firefox" })),
    ];
    e.adopt(
        &desired,
        &ctx(),
        &["dev:zshrc".into(), "app:firefox".into()],
    )
    .unwrap();
    assert!(e.plan(&desired, &ctx()).unwrap().is_empty());
    assert!(e.timeline().list().unwrap().is_empty());
    assert_eq!(e.timeline().applied().unwrap().len(), 2);

    // Stopping sync from here drops it from the applied state without removing anything.
    desired[1].deleted = true;
    e.adopt(&desired, &ctx(), &["app:firefox".into()]).unwrap();
    assert!(e.plan(&desired, &ctx()).unwrap().is_empty());
    assert_eq!(e.timeline().applied().unwrap().len(), 1);
    assert_eq!(
        std::fs::read_to_string(f.home.join(".zshrc")).unwrap(),
        "mine"
    );
}

#[test]
fn file_paths_cannot_leave_home() {
    let a = FileApplier::new(Some(PathBuf::from("/home/u")));
    assert_eq!(
        a.resolve("~/.gitconfig").unwrap(),
        PathBuf::from("/home/u/.gitconfig")
    );
    for bad in ["../etc/passwd", "~/../x", "/etc/passwd", "", "a/../../b"] {
        assert!(a.resolve(bad).is_err(), "{bad}");
    }
}

#[test]
fn bad_paths_are_skipped_not_applied() {
    let f = fixture();
    let e = engine(&f, vec![]);
    let entry = e
        .apply(&[file_item("file:x", "../escape", "x")], &ctx(), "cli")
        .unwrap();
    assert!(matches!(entry.steps[0].outcome, Outcome::Skipped { .. }));
    assert!(!f.home.parent().unwrap().join("escape").exists());
}

#[test]
fn timeline_ids_are_safe() {
    let f = fixture();
    let t = Timeline::open(&f.data).unwrap();
    assert!(matches!(t.get("../applied"), Err(ApplyError::NotFound(_))));
}

/// Records commands and answers from a script.
#[derive(Default)]
struct FakeShell {
    calls: Mutex<Vec<String>>,
    answers: Mutex<BTreeMap<String, Output>>,
    missing: Mutex<Vec<String>>,
    /// What `launch` reports; it opens by default.
    falls_over: Mutex<bool>,
    /// Commands starting with any of these fail.
    failing: Mutex<Vec<String>>,
    /// Once a command is run, another command starts answering differently:
    /// (command run, command, success).
    then: Mutex<Vec<(String, String, bool)>>,
}

impl FakeShell {
    fn answer(&self, cmd: &str, success: bool, stdout: &str) {
        self.answers.lock().unwrap().insert(
            cmd.into(),
            Output {
                success,
                stdout: stdout.into(),
                stderr: String::new(),
            },
        );
    }
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
    /// After `trigger` runs, `cmd` answers with `success`.
    fn answer_after(&self, trigger: &str, cmd: &str, success: bool) {
        self.then
            .lock()
            .unwrap()
            .push((trigger.into(), cmd.into(), success));
    }
    fn fail_prefix(&self, prefix: &str) {
        self.failing.lock().unwrap().push(prefix.into());
    }
}

impl Shell for FakeShell {
    /// Every program is here unless it's listed in `missing`, whatever this computer has.
    fn has(&self, program: &str) -> bool {
        !self.missing.lock().unwrap().iter().any(|m| m == program)
    }

    fn launch(
        &self,
        program: &str,
        args: &[&str],
        _wait: std::time::Duration,
    ) -> std::io::Result<bool> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("launch {program} {}", args.join(" ")));
        Ok(!*self.falls_over.lock().unwrap())
    }

    fn run(&self, program: &str, args: &[&str]) -> std::io::Result<Output> {
        let cmd = format!("{program} {}", args.join(" "));
        self.calls.lock().unwrap().push(cmd.clone());
        let due: Vec<(String, bool)> = self
            .then
            .lock()
            .unwrap()
            .iter()
            .filter(|(t, _, _)| *t == cmd)
            .map(|(_, c, ok)| (c.clone(), *ok))
            .collect();
        for (c, ok) in due {
            self.answer(&c, ok, "");
        }
        if self
            .failing
            .lock()
            .unwrap()
            .iter()
            .any(|p| cmd.starts_with(p.as_str()))
        {
            return Ok(Output {
                success: false,
                stdout: String::new(),
                stderr: "failed".into(),
            });
        }
        Ok(self
            .answers
            .lock()
            .unwrap()
            .get(&cmd)
            .cloned()
            .unwrap_or(Output {
                success: true,
                stdout: String::new(),
                stderr: String::new(),
            }))
    }
}

fn dark(on: bool) -> Item {
    item("look:dark-mode", Category::Look, json!({ "dark": on }))
}

#[test]
fn dark_mode_on_linux_round_trips() {
    let shell = Arc::new(FakeShell::default());
    shell
        .missing
        .lock()
        .unwrap()
        .push("plasma-apply-colorscheme".into());
    shell.answer(
        "gsettings get org.gnome.desktop.interface color-scheme",
        true,
        "'default'",
    );
    let a = DarkMode::new(Os::Linux, shell.clone());
    let before = a.capture(&dark(true)).unwrap();
    a.apply(&dark(true)).unwrap();
    a.restore(&dark(true), &before).unwrap();
    let sets: Vec<String> = shell
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("gsettings set"))
        .collect();
    assert_eq!(
        sets,
        [
            "gsettings set org.gnome.desktop.interface color-scheme prefer-dark",
            "gsettings set org.gnome.desktop.interface color-scheme default"
        ]
    );
}

#[test]
fn dark_mode_on_kde_uses_plasmas_color_scheme() {
    let shell = Arc::new(FakeShell::default());
    shell.missing.lock().unwrap().push("kreadconfig6".into());
    shell.answer(
        "kreadconfig5 --file kdeglobals --group General --key ColorScheme",
        true,
        "CachyOSLight\n",
    );
    let a = DarkMode::new(Os::Linux, shell.clone());
    assert_eq!(a.check(&Action::Add, &dark(true)), Ok(()));
    let before = a.capture(&dark(true)).unwrap();
    assert_eq!(before, json!({ "kdeColorScheme": "CachyOSLight" }));
    a.apply(&dark(true)).unwrap();
    a.restore(&dark(true), &before).unwrap();
    let sets: Vec<String> = shell
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("plasma-apply-colorscheme"))
        .collect();
    assert_eq!(
        sets,
        [
            "plasma-apply-colorscheme BreezeDark",
            "plasma-apply-colorscheme CachyOSLight"
        ]
    );
}

#[test]
fn dark_mode_on_windows_and_mac() {
    let shell = Arc::new(FakeShell::default());
    let a = DarkMode::new(Os::Windows, shell.clone());
    a.apply(&dark(true)).unwrap();
    assert!(shell.calls()[0].ends_with("/v AppsUseLightTheme /t REG_DWORD /d 0 /f"));
    assert_eq!(
        parse_reg_dword("\r\nHKEY...\r\n    AppsUseLightTheme    REG_DWORD    0x1\r\n"),
        Some(1)
    );

    let shell = Arc::new(FakeShell::default());
    shell.answer("defaults read -g AppleInterfaceStyle", false, "");
    let a = DarkMode::new(Os::Macos, shell.clone());
    assert_eq!(a.capture(&dark(true)).unwrap(), json!({ "dark": false }));
    a.apply(&dark(true)).unwrap();
    assert!(shell.calls()[1].ends_with("set dark mode to true"));
}

fn catalog() -> BTreeMap<String, slipstra_catalog::CatalogApp> {
    slipstra_catalog::builtin()
}

#[test]
fn packages_pick_the_manager_for_each_os() {
    let shell: Arc<dyn Shell> = Arc::new(FakeShell::default());
    let vscode = item("app:vscode", Category::App, json!({}));
    let want = [
        (Os::Windows, "install Visual Studio Code with winget"),
        (Os::Macos, "install Visual Studio Code with Homebrew"),
        (Os::Linux, "install Visual Studio Code with Flatpak"),
    ];
    for (os, text) in want {
        let p = Packages::new(os, shell.clone(), catalog());
        assert_eq!(p.describe(&Action::Add, &vscode), text);
    }
    let fake = Arc::new(FakeShell::default());
    fake.missing.lock().unwrap().push("flatpak".into());
    let p = Packages::new(Os::Linux, fake, catalog());
    assert_eq!(
        p.check(&Action::Add, &vscode),
        Err("Flatpak isn't installed on this computer".into())
    );
    let p = Packages::new(Os::Linux, shell, catalog());
    let unknown = item("app:not-a-real-app", Category::App, json!({}));
    assert!(p.check(&Action::Add, &unknown).is_err());
    assert_eq!(
        p.describe(&Action::Remove, &vscode),
        "stop syncing Visual Studio Code (stays installed)"
    );
}

/// A generated app: confident on the Mac and Linux, matched by name only on Windows.
fn generated_catalog() -> BTreeMap<String, slipstra_catalog::CatalogApp> {
    let mut c = catalog();
    let mut app = slipstra_catalog::parse(
        "lens.yaml",
        "id: lens\nname: Lens\npackages:\n  winget: Mirantis.Lens\n  brew_cask: lens\n  flatpak: dev.k8slens.OpenLens\n",
    )
    .unwrap();
    app.generated = true;
    app.confidence = BTreeMap::from([
        ("winget".into(), 65),
        ("brew_cask".into(), 97),
        ("flatpak".into(), 70),
    ]);
    c.insert(app.id.clone(), app);
    c
}

#[test]
fn unsure_matches_wait_for_the_person() {
    let lens = item("app:lens", Category::App, json!({}));
    let shell = Arc::new(FakeShell::default());
    let mac = Packages::new(Os::Macos, shell.clone(), generated_catalog());
    assert_eq!(mac.check(&Action::Add, &lens), Ok(()));
    assert_eq!(mac.unchecked(&lens), None);

    let dir = tempfile::tempdir().unwrap();
    let win = Packages::new(Os::Windows, shell.clone(), generated_catalog())
        .with_data_dir(Some(dir.path().to_path_buf()));
    let err = win.check(&Action::Add, &lens).unwrap_err();
    assert!(err.contains("isn't sure Mirantis.Lens"), "{err}");
    assert!(win.apply(&lens).is_err());
    assert!(shell.calls().iter().all(|c| !c.contains("Mirantis.Lens")));
    let u = win.unchecked(&lens).unwrap();
    assert_eq!(
        (u.app_id.as_str(), u.manager, u.package.as_str()),
        ("lens", Manager::Winget, "Mirantis.Lens")
    );

    // Once checked on this computer, it installs.
    slipstra_catalog::remote::confirm(dir.path(), "lens", "winget", "Mirantis.Lens").unwrap();
    assert_eq!(win.check(&Action::Add, &lens), Ok(()));
    assert_eq!(win.unchecked(&lens), None);
    win.apply(&lens).unwrap();
    assert!(shell
        .calls()
        .iter()
        .any(|c| c.starts_with("winget install --id Mirantis.Lens")));

    // A check is for one package: another package under the same app still waits.
    slipstra_catalog::remote::confirm(dir.path(), "lens", "flatpak", "something.else").unwrap();
    let linux = Packages::new(Os::Linux, shell, generated_catalog())
        .with_data_dir(Some(dir.path().to_path_buf()));
    assert!(linux.check(&Action::Add, &lens).is_err());
}

#[test]
fn windows_without_winget_registers_app_installer_first() {
    let shell = Arc::new(FakeShell::default());
    shell.missing.lock().unwrap().push("winget".into());
    let vscode = item("app:vscode", Category::App, json!({}));
    let p = Packages::new(Os::Windows, shell.clone(), catalog());
    assert_eq!(p.check(&Action::Add, &vscode), Ok(()));
    assert_eq!(p.capture(&vscode).unwrap(), json!({ "installed": false }));
    p.apply(&vscode).unwrap();
    let calls = shell.calls();
    assert!(calls[0].starts_with("powershell -NoProfile -NonInteractive -Command Add-AppxPackage -RegisterByFamilyName -MainPackage Microsoft.DesktopAppInstaller_8wekyb3d8bbwe"));
    assert!(calls[1].starts_with("winget install --id Microsoft.VisualStudioCode --exact"));
}

#[test]
fn a_mac_without_homebrew_gets_it_set_up_first() {
    let shell = Arc::new(FakeShell::default());
    shell.missing.lock().unwrap().push("brew".into());
    let vscode = item("app:vscode", Category::App, json!({}));
    let p = Packages::new(Os::Macos, shell.clone(), catalog());
    assert_eq!(p.check(&Action::Add, &vscode), Ok(()));
    assert_eq!(
        p.describe(&Action::Add, &vscode),
        "install Visual Studio Code with Homebrew (sets up Homebrew first, asks for your password once)"
    );
    assert_eq!(p.capture(&vscode).unwrap(), json!({ "installed": false }));
    p.apply(&vscode).unwrap();
    let calls = shell.calls();
    let at = |prefix: &str| calls.iter().position(|c| c.starts_with(prefix)).unwrap();
    assert!(calls[at("curl")].ends_with("/Homebrew.pkg"));
    assert!(at("curl") < at("spctl --assess --type install"));
    assert!(at("spctl") < at("osascript"));
    assert!(calls[at("osascript")].contains("with administrator privileges"));
    assert!(at("osascript") < at("brew install --cask visual-studio-code"));

    // An installer Gatekeeper rejects is never run.
    let shell = Arc::new(FakeShell::default());
    shell.missing.lock().unwrap().push("brew".into());
    let p = Packages::new(Os::Macos, shell.clone(), catalog());
    shell.fail_prefix("spctl");
    assert!(p.apply(&vscode).is_err());
    assert!(!shell.calls().iter().any(|c| c.starts_with("osascript")));
}

#[test]
fn packages_fall_back_to_the_alternative_on_another_os() {
    let shell = Arc::new(FakeShell::default());
    let npp = item("app:notepad-plus-plus", Category::App, json!({}));
    let p = Packages::new(Os::Macos, shell.clone(), catalog());
    assert_eq!(
        p.describe(&Action::Add, &npp),
        "install CotEditor instead of Notepad++, with Homebrew"
    );
    shell.answer("brew list --cask coteditor", false, "");
    p.apply(&npp).unwrap();
    assert!(shell
        .calls()
        .contains(&"brew install --cask coteditor".into()));
    let p = Packages::new(Os::Windows, shell, catalog());
    assert_eq!(
        p.describe(&Action::Add, &npp),
        "install Notepad++ with winget"
    );
}

#[test]
fn undo_uninstalls_only_what_slipstra_installed() {
    let shell = Arc::new(FakeShell::default());
    shell.answer("flatpak info com.visualstudio.code", false, "");
    let p = Packages::new(Os::Linux, shell.clone(), catalog());
    let vscode = item("app:vscode", Category::App, json!({}));
    let before = p.capture(&vscode).unwrap();
    assert_eq!(before, json!({ "installed": false }));
    // An install Flatpak reports done but that isn't there is a failure, not a success.
    assert!(p
        .apply(&vscode)
        .unwrap_err()
        .to_string()
        .contains("isn't installed"));
    shell.answer_after(
        "flatpak install --user -y --noninteractive flathub com.visualstudio.code",
        "flatpak info com.visualstudio.code",
        true,
    );
    shell.answer("flatpak info com.visualstudio.code", false, "");
    p.apply(&vscode).unwrap();
    assert!(shell.calls().contains(
        &"flatpak install --user -y --noninteractive flathub com.visualstudio.code".into()
    ));

    shell.answer("flatpak info com.visualstudio.code", true, "");
    p.restore(&vscode, &before).unwrap();
    assert!(shell
        .calls()
        .contains(&"flatpak uninstall --user -y --noninteractive com.visualstudio.code".into()));

    // It was already installed: applying and undoing leave it alone.
    let shell = Arc::new(FakeShell::default());
    let p = Packages::new(Os::Linux, shell.clone(), catalog());
    let before = p.capture(&vscode).unwrap();
    p.apply(&vscode).unwrap();
    p.restore(&vscode, &before).unwrap();
    assert!(shell.calls().iter().all(|c| c.starts_with("flatpak info")));
}

#[test]
#[cfg(unix)]
fn flatpak_apps_are_linked_into_the_app_menu() {
    use crate::appliers::package::link_flatpak_exports;
    let home = tempfile::tempdir().unwrap();
    let exports = home.path().join(".local/share/flatpak/exports/share");
    let icon = exports.join("icons/hicolor/128x128/apps");
    std::fs::create_dir_all(exports.join("applications")).unwrap();
    std::fs::create_dir_all(&icon).unwrap();
    std::fs::write(
        exports.join("applications/com.discordapp.Discord.desktop"),
        "[Desktop Entry]",
    )
    .unwrap();
    std::fs::write(icon.join("com.discordapp.Discord.png"), "png").unwrap();
    // One the person made themselves is left alone.
    let apps = home.path().join(".local/share/applications");
    std::fs::create_dir_all(&apps).unwrap();
    std::fs::write(apps.join("mine.desktop"), "mine").unwrap();

    link_flatpak_exports(home.path());
    link_flatpak_exports(home.path());
    assert_eq!(
        std::fs::read_to_string(apps.join("com.discordapp.Discord.desktop")).unwrap(),
        "[Desktop Entry]"
    );
    assert!(home
        .path()
        .join(".local/share/icons/hicolor/128x128/apps/com.discordapp.Discord.png")
        .exists());
    assert_eq!(
        std::fs::read_to_string(apps.join("mine.desktop")).unwrap(),
        "mine"
    );
}

#[test]
fn device_id_is_stable() {
    let f = fixture();
    let a = crate::paths::device_id(&f.data).unwrap();
    assert_eq!(a, crate::paths::device_id(&f.data).unwrap());
}

const UBLOCK: &str = "cjpalhdlnbpafiamejdnhcphjbkeiagm";

fn ublock() -> Item {
    item(
        &format!("extension:chrome:{UBLOCK}"),
        Category::Extension,
        json!({ "browser": "chrome", "name": "uBlock Origin" }),
    )
}

#[test]
fn chrome_extension_on_mac_applies_and_undoes_through_the_engine() {
    use crate::appliers::extension::{mac_entry, ChromeExtensions};
    let f = fixture();
    let shell: Arc<dyn Shell> = Arc::new(FakeShell::default());
    let e = engine(
        &f,
        vec![Box::new(ChromeExtensions::new(
            Os::Macos,
            shell,
            Some(f.home.clone()),
        ))],
    );
    let file = f.home.join(format!(
        "Library/Application Support/Google/Chrome/External Extensions/{UBLOCK}.json"
    ));
    let plan = e.plan(&[ublock()], &ctx()).unwrap();
    assert_eq!(plan[0].skip, None);
    assert!(plan[0].description.contains("uBlock Origin"));

    let entry = e.apply(&[ublock()], &ctx(), "test").unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), mac_entry());

    // Removing it from the profile leaves it installed.
    e.apply(&[], &ctx(), "test").unwrap();
    assert!(file.exists());

    e.undo(&entry.id).unwrap_err(); // a later change depends on it
    let newest = e.timeline().list().unwrap()[0].id.clone();
    e.undo(&newest).unwrap();
    e.undo(&entry.id).unwrap();
    assert!(!file.exists());
}

#[test]
fn chrome_extension_on_windows_and_linux() {
    use crate::appliers::extension::ChromeExtensions;
    let shell = Arc::new(FakeShell::default());
    shell.answer(
        &format!(r"reg query HKCU\Software\Google\Chrome\Extensions\{UBLOCK}"),
        false,
        "",
    );
    let a = ChromeExtensions::new(Os::Windows, shell.clone(), None);
    let before = a.capture(&ublock()).unwrap();
    assert_eq!(before, json!({ "present": false }));
    a.apply(&ublock()).unwrap();
    a.restore(&ublock(), &before).unwrap();
    let calls = shell.calls();
    assert!(calls[1].starts_with(&format!(
        r"reg add HKCU\Software\Google\Chrome\Extensions\{UBLOCK} /v update_url /t REG_SZ"
    )));
    assert_eq!(
        calls[2],
        format!(r"reg delete HKCU\Software\Google\Chrome\Extensions\{UBLOCK} /f")
    );

    let a = ChromeExtensions::new(Os::Linux, Arc::new(FakeShell::default()), None);
    assert!(a
        .check(&Action::Add, &ublock())
        .unwrap_err()
        .contains("admin"));
    let bad = item("extension:chrome:nope", Category::Extension, json!({}));
    assert!(a.check(&Action::Add, &bad).is_err());

    // Linux: the helper writes Chrome's system folder; undo takes the file away again.
    let shell = Arc::new(FakeShell::default());
    let a = ChromeExtensions::new(Os::Linux, shell.clone(), None)
        .with_helper(Some(PathBuf::from("/opt/slipstra/slipstra-agent")));
    assert_eq!(a.check(&Action::Add, &ublock()), Ok(()));
    a.apply(&ublock()).unwrap();
    a.restore(&ublock(), &json!({ "file": null })).unwrap();
    let calls = shell.calls();
    assert_eq!(
        calls[calls.len() - 2..],
        [
            format!("pkexec /opt/slipstra/slipstra-agent helper add-extension chrome {UBLOCK}"),
            format!("pkexec /opt/slipstra/slipstra-agent helper remove-extension chrome {UBLOCK}"),
        ]
    );

    // Chrome from Flathub can't see that folder.
    shell
        .missing
        .lock()
        .unwrap()
        .extend(["google-chrome-stable", "google-chrome"].map(String::from));
    assert!(a
        .check(&Action::Add, &ublock())
        .unwrap_err()
        .contains("Flathub"));
}

#[test]
fn chunked_files_wait_for_their_chunks() {
    use crate::appliers::file::FileApplier;
    let f = fixture();
    let chunks = f.data.join("chunks");
    let e = Engine::new(
        vec![Box::new(
            FileApplier::new(Some(f.home.clone())).with_chunks(chunks.clone()),
        )],
        Timeline::open(&f.data).unwrap(),
    );
    let (a, b) = ("a".repeat(64), "b".repeat(64));
    let big = item(
        "dev:big",
        Category::File,
        json!({ "path": "~/big.bin", "chunks": [a, b], "bytes": 6 }),
    );
    let plan = e.plan(std::slice::from_ref(&big), &ctx()).unwrap();
    assert_eq!(plan[0].description, "write ~/big.bin (6 bytes)");
    assert_eq!(
        plan[0].skip.as_deref(),
        Some("waiting to download this file")
    );

    std::fs::create_dir_all(&chunks).unwrap();
    std::fs::write(chunks.join(&a), b"abc").unwrap();
    std::fs::write(chunks.join(&b), [0u8, 159, 255]).unwrap();
    e.apply(std::slice::from_ref(&big), &ctx(), "test").unwrap();
    assert_eq!(
        std::fs::read(f.home.join("big.bin")).unwrap(),
        [b'a', b'b', b'c', 0, 159, 255]
    );

    // A chunk that doesn't add up is refused, and bad ids never touch the disk.
    let mut wrong = big.clone();
    wrong.value.insert("bytes".into(), 7.into());
    assert!(e.plan(&[wrong], &ctx()).unwrap()[0].skip.is_some());
    let bad = item(
        "dev:bad",
        Category::File,
        json!({ "path": "~/x", "chunks": ["../../etc/passwd"], "bytes": 1 }),
    );
    assert!(e.plan(&[bad], &ctx()).unwrap()[0]
        .skip
        .as_deref()
        .unwrap()
        .contains("bad chunk id"));
}

#[test]
fn steam_games_are_installed_through_steam_once() {
    use crate::appliers::steam::SteamGames;
    let f = fixture();
    let root = f.home.join("Steam");
    std::fs::create_dir_all(root.join("steamapps")).unwrap();
    std::fs::write(
        root.join("steamapps/appmanifest_570.acf"),
        r#""AppState" { "appid" "570" "name" "Dota 2" }"#,
    )
    .unwrap();
    let shell = Arc::new(FakeShell::default());
    let e = engine(
        &f,
        vec![Box::new(SteamGames::new(
            Os::Linux,
            shell.clone(),
            vec![root.clone()],
        ))],
    );
    let dota = item(
        "steam:570",
        Category::App,
        json!({ "appId": 570, "name": "Dota 2" }),
    );
    let bg3 = item(
        "steam:1086940",
        Category::App,
        json!({ "appId": 1086940, "name": "Baldur's Gate 3" }),
    );
    let plan = e.plan(&[dota.clone(), bg3.clone()], &ctx()).unwrap();
    assert!(plan.iter().all(|s| s.skip.is_none()));
    assert!(plan[1].description.contains("ask Steam to install Dota 2"));
    let entry = e
        .apply(&[dota.clone(), bg3.clone()], &ctx(), "test")
        .unwrap();
    // The installed game is left alone; the other one goes to Steam.
    assert_eq!(shell.calls(), vec!["xdg-open steam://install/1086940"]);
    // Undo never uninstalls.
    e.undo(&entry.id).unwrap();
    assert_eq!(shell.calls().len(), 1);

    // Without Steam, the step waits.
    let none = engine(
        &f,
        vec![Box::new(SteamGames::new(
            Os::Linux,
            shell,
            vec![f.home.join("nope")],
        ))],
    );
    let plan = none.plan(&[bg3], &ctx()).unwrap();
    assert_eq!(
        plan[0].skip.as_deref(),
        Some("Steam isn't installed on this computer")
    );
}

fn font_item(chunk: &str) -> Item {
    item(
        "font:Inter.ttf",
        Category::Font,
        json!({ "file": "Inter.ttf", "chunks": [chunk], "bytes": 4 }),
    )
}

#[test]
fn fonts_install_per_user_and_undo_cleanly() {
    use crate::appliers::font::Fonts;
    let f = fixture();
    let chunks = f.data.join("chunks");
    let id = "c".repeat(64);
    std::fs::create_dir_all(&chunks).unwrap();
    std::fs::write(chunks.join(&id), b"font").unwrap();
    let files = || FileApplier::new(Some(f.home.clone())).with_chunks(chunks.clone());

    let shell = Arc::new(FakeShell::default());
    let e = Engine::new(
        vec![Box::new(Fonts::new(Os::Linux, shell.clone(), files()))],
        Timeline::open(&f.data).unwrap(),
    );
    let entry = e.apply(&[font_item(&id)], &ctx(), "test").unwrap();
    let path = f.home.join(".local/share/fonts/Inter.ttf");
    assert_eq!(std::fs::read(&path).unwrap(), b"font");
    e.undo(&entry.id).unwrap();
    assert!(!path.exists());

    // Windows registers the font under HKCU, and undo takes the entry away.
    let win = Arc::new(FakeShell::default());
    let fonts = Fonts::new(Os::Windows, win.clone(), files());
    fonts.apply(&font_item(&id)).unwrap();
    assert!(f
        .home
        .join("AppData/Local/Microsoft/Windows/Fonts/Inter.ttf")
        .exists());
    assert!(win.calls()[0].starts_with(
        r"reg add HKCU\Software\Microsoft\Windows NT\CurrentVersion\Fonts /v Inter (TrueType)"
    ));
    fonts
        .restore(&font_item(&id), &json!({ "exists": false }))
        .unwrap();
    assert!(win.calls()[1].starts_with("reg delete"));

    // Names that could leave the font folder are refused.
    assert!(!crate::appliers::font::valid_font_file("../evil.ttf"));
    assert!(!crate::appliers::font::valid_font_file("notes.txt"));
    assert!(crate::appliers::font::valid_font_file("Fira Code.OTF"));
}

#[test]
fn bookmarks_wait_for_the_browser_to_close_and_undo() {
    use crate::appliers::bookmarks::Bookmarks;
    let f = fixture();
    let profile = f.home.join(".config/google-chrome/Default");
    std::fs::create_dir_all(&profile).unwrap();
    std::fs::write(profile.join("Bookmarks"), r#"{"roots":{},"version":1}"#).unwrap();
    let shell = Arc::new(FakeShell::default());
    shell.answer("pgrep -x chrome", true, "123");
    let e = Engine::new(
        vec![Box::new(Bookmarks::new(
            Os::Linux,
            shell.clone(),
            FileApplier::new(Some(f.home.clone())),
        ))],
        Timeline::open(&f.data).unwrap(),
    );
    let incoming = item(
        "bookmarks:chrome",
        Category::AppConfig,
        json!({
            "browser": "chrome",
            "content": r#"{"checksum":"x","roots":{"bookmark_bar":{"children":[{"type":"url","url":"https://a.example"}]}},"sync_metadata":"y","version":1}"#
        }),
    );
    let plan = e.plan(std::slice::from_ref(&incoming), &ctx()).unwrap();
    assert_eq!(
        plan[0].skip.as_deref(),
        Some("waiting for Chrome to be closed")
    );

    shell.answer("pgrep -x chrome", false, "");
    let entry = e
        .apply(std::slice::from_ref(&incoming), &ctx(), "test")
        .unwrap();
    let written: Value =
        serde_json::from_slice(&std::fs::read(profile.join("Bookmarks")).unwrap()).unwrap();
    assert!(written.get("checksum").is_none());
    assert!(written.get("sync_metadata").is_none());
    assert_eq!(
        written["roots"]["bookmark_bar"]["children"][0]["url"],
        "https://a.example"
    );
    e.undo(&entry.id).unwrap();
    assert_eq!(
        std::fs::read_to_string(profile.join("Bookmarks")).unwrap(),
        r#"{"roots":{},"version":1}"#
    );
}

#[test]
fn app_settings_go_where_this_os_keeps_them() {
    use crate::appliers::app_config::AppConfigs;
    let f = fixture();
    let configs = |os| AppConfigs::new(os, catalog(), FileApplier::new(Some(f.home.clone())));
    let settings = item(
        "app_config:vscode:settings.json",
        Category::AppConfig,
        json!({ "app": "vscode", "file": "settings.json", "content": "{\"a\":1}" }),
    );
    assert_eq!(
        configs(Os::Macos).place(&settings).unwrap(),
        "Library/Application Support/Code/User/settings.json"
    );
    // With neither Linux folder there, the first is used; the Flatpak's wins once it exists.
    assert_eq!(
        configs(Os::Linux).place(&settings).unwrap(),
        ".config/Code/User/settings.json"
    );
    let flatpak = f
        .home
        .join(".var/app/com.visualstudio.code/config/Code/User");
    std::fs::create_dir_all(&flatpak).unwrap();
    let linux = configs(Os::Linux);
    assert_eq!(
        linux.describe(&Action::Add, &settings),
        "set up Visual Studio Code's settings.json"
    );
    let before = linux.capture(&settings).unwrap();
    linux.apply(&settings).unwrap();
    let written = flatpak.join("settings.json");
    assert_eq!(std::fs::read_to_string(&written).unwrap(), "{\"a\":1}");
    linux.restore(&settings, &before).unwrap();
    assert!(!written.exists());

    let unknown = item(
        "app_config:vscode:nope.json",
        Category::AppConfig,
        json!({ "app": "vscode", "file": "nope.json", "content": "" }),
    );
    assert!(linux.check(&Action::Add, &unknown).is_err());
    let elsewhere = item(
        "app_config:windows-terminal:settings.json",
        Category::AppConfig,
        json!({ "app": "windows-terminal", "file": "settings.json", "content": "{}" }),
    );
    assert!(linux.check(&Action::Add, &elsewhere).is_err());
}

#[test]
fn settings_carry_across_oses_and_undo() {
    use crate::appliers::settings::Settings;
    let ext = |on: bool| {
        item(
            "setting:show-file-extensions",
            Category::Setting,
            json!({ "on": on }),
        )
    };
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";

    let shell = Arc::new(FakeShell::default());
    shell.answer(
        &format!("reg query {key} /v HideFileExt"),
        true,
        "    HideFileExt    REG_DWORD    0x1\r\n",
    );
    let win = Settings::new(Os::Windows, shell.clone());
    assert_eq!(
        win.describe(&Action::Add, &ext(true)),
        "turn on \"Show file extensions\""
    );
    let before = win.capture(&ext(true)).unwrap();
    assert_eq!(before, json!({ "values": ["1"] }));
    win.apply(&ext(true)).unwrap();
    win.restore(&ext(true), &before).unwrap();
    let calls = shell.calls();
    assert_eq!(
        calls[1],
        format!("reg add {key} /v HideFileExt /t REG_DWORD /d 0 /f")
    );
    assert_eq!(
        calls[2],
        format!("reg add {key} /v HideFileExt /t REG_DWORD /d 1 /f")
    );

    // Not set before on a Mac: undo clears it again.
    let shell = Arc::new(FakeShell::default());
    shell.answer(
        "defaults read NSGlobalDomain AppleShowAllExtensions",
        false,
        "",
    );
    let mac = Settings::new(Os::Macos, shell.clone());
    let before = mac.capture(&ext(true)).unwrap();
    mac.apply(&ext(true)).unwrap();
    mac.restore(&ext(true), &before).unwrap();
    assert_eq!(
        shell.calls()[1..],
        [
            "defaults write NSGlobalDomain AppleShowAllExtensions -bool true".to_string(),
            "defaults delete NSGlobalDomain AppleShowAllExtensions".to_string(),
        ]
    );

    // GNOME's Files has no such setting.
    let linux = Settings::new(Os::Linux, shell);
    assert!(linux
        .check(&Action::Add, &ext(true))
        .unwrap_err()
        .contains("no match on this OS"));
}

#[test]
fn game_saves_merge_into_the_folder_wait_for_the_game_and_undo() {
    use crate::appliers::game_save::{pack, GameSaves};
    let f = fixture();
    // The save as another computer packed it.
    let src = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(src.path().join("Farm_1")).unwrap();
    std::fs::write(src.path().join("Farm_1/Farm_1"), b"year 3").unwrap();
    std::fs::write(src.path().join("SaveGameInfo"), b"new").unwrap();
    let archive = pack(src.path()).unwrap();
    let chunks = f.data.join("chunks");
    let id = "d".repeat(64);
    std::fs::create_dir_all(&chunks).unwrap();
    std::fs::write(chunks.join(&id), &archive).unwrap();
    let save = item(
        "game_save:stardew-valley",
        Category::GameSave,
        json!({ "game": "stardew-valley", "chunks": [id], "bytes": archive.len() }),
    );
    // Here: an older SaveGameInfo and a farm only this computer has.
    let dir = f.home.join(".config/StardewValley/Saves");
    std::fs::create_dir_all(dir.join("Farm_2")).unwrap();
    std::fs::write(dir.join("SaveGameInfo"), b"old").unwrap();
    std::fs::write(dir.join("Farm_2/Farm_2"), b"mine").unwrap();

    let shell = Arc::new(FakeShell::default());
    shell.answer("pgrep -x StardewValley", true, "123\n");
    let saves = || {
        GameSaves::new(
            Os::Linux,
            shell.clone(),
            slipstra_catalog::games::builtin(),
            Some(f.home.clone()),
            FileApplier::new(Some(f.home.clone())).with_chunks(chunks.clone()),
        )
    };
    assert_eq!(
        saves().check(&Action::Add, &save),
        Err("waiting until Stardew Valley is closed".into())
    );
    shell.answer("pgrep -x StardewValley", false, "");
    let e = Engine::new(vec![Box::new(saves())], Timeline::open(&f.data).unwrap());
    let entry = e.apply(&[save], &ctx(), "test").unwrap();
    assert_eq!(std::fs::read(dir.join("Farm_1/Farm_1")).unwrap(), b"year 3");
    assert_eq!(std::fs::read(dir.join("SaveGameInfo")).unwrap(), b"new");
    assert_eq!(std::fs::read(dir.join("Farm_2/Farm_2")).unwrap(), b"mine");

    e.undo(&entry.id).unwrap();
    assert!(!dir.join("Farm_1").join("Farm_1").exists());
    assert_eq!(std::fs::read(dir.join("SaveGameInfo")).unwrap(), b"old");
    assert_eq!(std::fs::read(dir.join("Farm_2/Farm_2")).unwrap(), b"mine");
}

#[test]
fn system_packages_go_through_the_elevated_helper() {
    let shell = Arc::new(FakeShell::default());
    shell.answer("dpkg-query -W -f=${Status} git", false, "");
    let git = item("app:git", Category::App, json!({}));
    let p = Packages::new(Os::Linux, shell.clone(), catalog())
        .with_helper(Some(PathBuf::from("/opt/slipstra/slipstra-agent")));
    assert_eq!(
        p.describe(&Action::Add, &git),
        "install Git with apt (asks for your password)"
    );
    let before = p.capture(&git).unwrap();
    p.apply(&git).unwrap();
    assert!(shell
        .calls()
        .contains(&"pkexec /opt/slipstra/slipstra-agent helper install apt git".into()));
    shell.answer(
        "dpkg-query -W -f=${Status} git",
        true,
        "install ok installed",
    );
    p.restore(&git, &before).unwrap();
    assert!(shell
        .calls()
        .contains(&"pkexec /opt/slipstra/slipstra-agent helper remove apt git".into()));

    // Flatpak needs no password, so it wins when the app has one.
    let vscode = item("app:vscode", Category::App, json!({}));
    assert_eq!(
        p.describe(&Action::Add, &vscode),
        "install Visual Studio Code with Flatpak"
    );
    // Without the helper (a development build), there's no way to install Git here.
    let bare = Packages::new(Os::Linux, shell, catalog());
    assert!(bare.check(&Action::Add, &git).is_err());
}

#[test]
fn arch_gets_flatpak_set_up_then_pacman_then_the_aur() {
    let helper = Some(PathBuf::from("/opt/slipstra/slipstra-agent"));
    let shell = Arc::new(FakeShell::default());
    shell
        .missing
        .lock()
        .unwrap()
        .extend(["flatpak", "apt-get", "snap", "yay"].map(String::from));
    let p = Packages::new(Os::Linux, shell.clone(), catalog()).with_helper(helper.clone());

    // Flatpak first: installed once with pacman, then Flathub added for the user.
    let vscode = item("app:vscode", Category::App, json!({}));
    assert_eq!(p.check(&Action::Add, &vscode), Ok(()));
    assert_eq!(
        p.describe(&Action::Add, &vscode),
        "install Visual Studio Code with Flatpak (sets up Flatpak first, asks for your password once)"
    );
    p.apply(&vscode).unwrap();
    let calls = shell.calls();
    let at = |c: &str| calls.iter().position(|x| x == c).unwrap();
    let setup = at("pkexec /opt/slipstra/slipstra-agent helper setup flatpak flatpak");
    let remote = at(
        "flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo",
    );
    let install = at("flatpak install --user -y --noninteractive flathub com.visualstudio.code");
    assert!(setup < remote && remote < install);

    // No Flatpak for Git: pacman, through the helper.
    let git = item("app:git", Category::App, json!({}));
    assert_eq!(
        p.describe(&Action::Add, &git),
        "install Git with pacman (asks for your password)"
    );
    shell.answer("pacman -Q git", false, "");
    p.apply(&git).unwrap();
    assert!(shell
        .calls()
        .contains(&"pkexec /opt/slipstra/slipstra-agent helper install pacman git".into()));

    // Only in the AUR: paru builds it.
    let op = item("app:1password", Category::App, json!({}));
    assert_eq!(
        p.describe(&Action::Add, &op),
        "install 1Password with the AUR (asks for your password)"
    );
    shell.answer("pacman -Q 1password", false, "");
    p.apply(&op).unwrap();
    assert!(shell
        .calls()
        .contains(&"paru -S --needed --noconfirm --skipreview --sudo pkexec 1password".into()));

    // Without paru or yay, it says what's needed.
    shell.missing.lock().unwrap().push("paru".into());
    let p = Packages::new(Os::Linux, shell, catalog()).with_helper(helper);
    assert_eq!(
        p.check(&Action::Add, &op),
        Err("1Password is in the AUR: install paru or yay to get it".into())
    );
}

#[test]
fn an_update_that_wont_open_goes_back_to_the_old_commit() {
    use crate::appliers::update::{item as update, Updates};
    let f = fixture();
    let shell = Arc::new(FakeShell::default());
    shell.answer(
        "flatpak info --user --show-commit com.visualstudio.code",
        true,
        "abc123\n",
    );
    *shell.falls_over.lock().unwrap() = true;
    let e = Engine::new(
        vec![Box::new(Updates::new(Os::Linux, shell.clone(), catalog()))],
        Timeline::open(&f.data).unwrap(),
    );
    let entry = e.run_once(&update("vscode"), "desktop").unwrap();
    assert!(
        matches!(entry.kind, EntryKind::RolledBack { ref error } if error.contains("didn't open"))
    );
    let calls = shell.calls();
    assert!(
        calls.contains(&"flatpak update --user -y --noninteractive com.visualstudio.code".into())
    );
    assert!(calls.contains(&"launch flatpak run com.visualstudio.code".into()));
    assert!(calls.contains(
        &"flatpak update --user -y --noninteractive --commit=abc123 com.visualstudio.code".into()
    ));

    // One that opens stays, and undo takes it back to the old commit too.
    let shell = Arc::new(FakeShell::default());
    shell.answer(
        "flatpak info --user --show-commit com.visualstudio.code",
        true,
        "abc123",
    );
    let e = Engine::new(
        vec![Box::new(Updates::new(Os::Linux, shell.clone(), catalog()))],
        Timeline::open(&f.data).unwrap(),
    );
    let entry = e.run_once(&update("vscode"), "desktop").unwrap();
    assert_eq!(entry.kind, EntryKind::Applied);
    assert_eq!(
        entry.steps[0].description,
        "update Visual Studio Code with Flatpak and check it opens"
    );
    e.undo(&entry.id).unwrap();
    assert!(shell.calls().iter().any(|c| c.contains("--commit=abc123")));
}

#[test]
fn lists_updates_for_catalog_apps_only() {
    use crate::appliers::update::Updates;
    let shell = Arc::new(FakeShell::default());
    shell.answer(
        "flatpak remote-ls --user --updates --columns=application,version",
        true,
        "com.visualstudio.code\t1.96.0\norg.example.NotInCatalog\t2.0\n",
    );
    shell.answer(
        "flatpak list --user --app --columns=application,version",
        true,
        "com.visualstudio.code\t1.95.0\n",
    );
    let u = Updates::new(Os::Linux, shell, catalog());
    let got = u.available();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].app, "vscode");
    assert_eq!(got[0].current.as_deref(), Some("1.95.0"));
    assert_eq!(got[0].latest.as_deref(), Some("1.96.0"));
    assert!(got[0].can_roll_back);
}

#[test]
fn cargo_and_npm_globals_install_and_undo() {
    use crate::appliers::dev_tool::DevTools;
    let shell = Arc::new(FakeShell::default());
    shell.answer("cargo install --list", true, "bat v0.24.0:\n    bat\n");
    let tools = DevTools::new(Os::Linux, shell.clone());
    let watch = item(
        "tool:cargo:cargo-watch",
        Category::Dev,
        json!({ "manager": "cargo", "name": "cargo-watch" }),
    );
    assert_eq!(
        tools.describe(&Action::Add, &watch),
        "cargo install cargo-watch"
    );
    let before = tools.capture(&watch).unwrap();
    tools.apply(&watch).unwrap();
    assert!(shell
        .calls()
        .contains(&"cargo install --locked cargo-watch".into()));
    shell.answer(
        "cargo install --list",
        true,
        "bat v0.24.0:\n    bat\ncargo-watch v8.5.2:\n    cargo-watch\n",
    );
    tools.restore(&watch, &before).unwrap();
    assert!(shell
        .calls()
        .contains(&"cargo uninstall cargo-watch".into()));

    let bad = item(
        "tool:npm:x",
        Category::Dev,
        json!({ "manager": "npm", "name": "--prefix=/etc" }),
    );
    assert!(tools.check(&Action::Add, &bad).is_err());
    let win = DevTools::new(Os::Windows, shell.clone());
    let ts = item(
        "tool:npm:typescript",
        Category::Dev,
        json!({ "manager": "npm", "name": "typescript" }),
    );
    win.apply(&ts).unwrap();
    assert!(shell
        .calls()
        .contains(&"npm.cmd install -g typescript".into()));
}

#[test]
fn templated_files_get_this_computers_home_folder() {
    let f = fixture();
    let e = engine(&f, vec![]);
    let mut gitconfig = file_item(
        "dev:.gitconfig",
        "~/.gitconfig",
        "[include]\n  path = {{home}}/.gitconfig.local\n",
    );
    gitconfig.value.insert("template".into(), true.into());
    e.apply(&[gitconfig], &ctx(), "test").unwrap();
    let home = f.home.to_string_lossy().replace('\\', "/");
    assert_eq!(
        std::fs::read_to_string(f.home.join(".gitconfig")).unwrap(),
        format!("[include]\n  path = {home}/.gitconfig.local\n")
    );
}

#[test]
fn ssh_keys_are_private_and_never_replace_another_key() {
    use crate::appliers::ssh_key::SshKeys;
    let f = fixture();
    let keys = SshKeys::new(FileApplier::new(Some(f.home.clone())));
    let key = item(
        "ssh_key:id_ed25519",
        Category::Dev,
        json!({ "name": "id_ed25519", "content": "PRIVATE", "public": "ssh-ed25519 AAAA ada@mac" }),
    );
    let before = keys.capture(&key).unwrap();
    keys.check(&Action::Add, &key).unwrap();
    keys.apply(&key).unwrap();
    let private = f.home.join(".ssh/id_ed25519");
    assert_eq!(std::fs::read_to_string(&private).unwrap(), "PRIVATE");
    assert_eq!(
        std::fs::read_to_string(f.home.join(".ssh/id_ed25519.pub")).unwrap(),
        "ssh-ed25519 AAAA ada@mac"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&private).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    keys.restore(&key, &before).unwrap();
    assert!(!private.exists());

    std::fs::write(&private, "ANOTHER").unwrap();
    assert!(keys
        .check(&Action::Add, &key)
        .unwrap_err()
        .contains("a different key"));
    let bad = item(
        "ssh_key:x",
        Category::Dev,
        json!({ "name": "../authorized_keys", "content": "x" }),
    );
    assert!(keys.check(&Action::Add, &bad).is_err());
}

#[test]
fn wallpaper_is_saved_and_set_on_each_desktop() {
    use crate::appliers::desktop::{parse_reg_sz, Wallpaper};
    let f = fixture();
    let chunks = f.data.join("chunks");
    let id = "d".repeat(64);
    std::fs::create_dir_all(&chunks).unwrap();
    std::fs::write(chunks.join(&id), b"jpeg").unwrap();
    let files = || FileApplier::new(Some(f.home.clone())).with_chunks(chunks.clone());
    let wall = item(
        "look:wallpaper",
        Category::Look,
        json!({ "file": "Lake View.jpg", "chunks": [id], "bytes": 4 }),
    );
    let saved = f.home.join("Pictures/Slipstra/Lake View.jpg");

    // KDE: Plasma's own tool, and undo goes back to the picture in its config.
    let old = f.home.join("Pictures/old.png");
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::write(&old, b"png").unwrap();
    std::fs::create_dir_all(f.home.join(".config")).unwrap();
    std::fs::write(
        f.home
            .join(".config/plasma-org.kde.plasma.desktop-appletsrc"),
        format!(
            "[Containments][1][Wallpaper][org.kde.image][General]\nImage=file://{}\n",
            old.display()
        ),
    )
    .unwrap();
    let kde = Arc::new(FakeShell::default());
    let w = Wallpaper::new(Os::Linux, kde.clone(), files());
    assert_eq!(w.check(&Action::Add, &wall), Ok(()));
    let before = w.capture(&wall).unwrap();
    assert_eq!(before["path"], old.display().to_string());
    w.apply(&wall).unwrap();
    assert_eq!(std::fs::read(&saved).unwrap(), b"jpeg");
    w.restore(&wall, &before).unwrap();
    let sets: Vec<String> = kde
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("plasma-apply-wallpaperimage"))
        .collect();
    assert_eq!(
        sets,
        [
            format!("plasma-apply-wallpaperimage {}", saved.display()),
            format!("plasma-apply-wallpaperimage {}", old.display()),
        ]
    );

    // GNOME: a file URI with the space escaped, for light and dark.
    let gnome = Arc::new(FakeShell::default());
    gnome
        .missing
        .lock()
        .unwrap()
        .push("plasma-apply-colorscheme".into());
    Wallpaper::new(Os::Linux, gnome.clone(), files())
        .apply(&wall)
        .unwrap();
    let uri = format!("file://{}", saved.display()).replace(' ', "%20");
    assert!(gnome.calls().contains(&format!(
        "gsettings set org.gnome.desktop.background picture-uri {uri}"
    )));
    assert!(gnome.calls().contains(&format!(
        "gsettings set org.gnome.desktop.background picture-uri-dark {uri}"
    )));

    // macOS through AppKit, Windows through SystemParametersInfo.
    let mac = Arc::new(FakeShell::default());
    Wallpaper::new(Os::Macos, mac.clone(), files())
        .apply(&wall)
        .unwrap();
    assert!(mac.calls()[0].starts_with("osascript -l JavaScript -e ObjC.import('AppKit')"));
    let win = Arc::new(FakeShell::default());
    Wallpaper::new(Os::Windows, win.clone(), files())
        .apply(&wall)
        .unwrap();
    assert!(win.calls()[0].contains("SystemParametersInfo(20, 0, '"));
    assert_eq!(
        parse_reg_sz("\r\nHKEY_CURRENT_USER\\Control Panel\\Desktop\r\n    WallPaper    REG_SZ    C:\\Users\\m\\a b.jpg\r\n"),
        Some(r"C:\Users\m\a b.jpg".into())
    );

    // A name that could leave the folder is refused.
    let bad = item(
        "look:wallpaper",
        Category::Look,
        json!({ "file": "../x.jpg", "chunks": [], "bytes": 0 }),
    );
    assert!(w.check(&Action::Add, &bad).is_err());
}

#[test]
fn accent_color_maps_to_each_desktop() {
    use crate::appliers::desktop::AccentColor;
    let purple = item(
        "look:accent-color",
        Category::Look,
        json!({ "accent": "purple" }),
    );

    let mac = Arc::new(FakeShell::default());
    mac.answer("defaults read -g AppleAccentColor", false, "");
    let a = AccentColor::new(Os::Macos, mac.clone());
    let before = a.capture(&purple).unwrap();
    assert_eq!(before, json!({ "macAccent": null }));
    a.apply(&purple).unwrap();
    a.restore(&purple, &before).unwrap();
    let calls = mac.calls();
    assert!(calls.contains(&"defaults write -g AppleAccentColor -int 5".to_string()));
    assert!(calls.contains(&"defaults delete -g AppleAccentColor".to_string()));

    let kde = Arc::new(FakeShell::default());
    kde.answer(
        "kreadconfig6 --file kdeglobals --group General --key AccentColor",
        true,
        "61,174,233\n",
    );
    let a = AccentColor::new(Os::Linux, kde.clone());
    let before = a.capture(&purple).unwrap();
    a.apply(&purple).unwrap();
    a.restore(&purple, &before).unwrap();
    let sets: Vec<String> = kde
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("plasma-apply-colorscheme"))
        .collect();
    assert_eq!(
        sets,
        [
            "plasma-apply-colorscheme --accent-color #a550a7",
            "plasma-apply-colorscheme --accent-color #3daee9"
        ]
    );

    let gnome = Arc::new(FakeShell::default());
    gnome
        .missing
        .lock()
        .unwrap()
        .push("plasma-apply-colorscheme".into());
    gnome.answer(
        "gsettings get org.gnome.desktop.interface accent-color",
        true,
        "'blue'",
    );
    let a = AccentColor::new(Os::Linux, gnome.clone());
    assert_eq!(a.check(&Action::Add, &purple), Ok(()));
    a.apply(&purple).unwrap();
    assert!(gnome
        .calls()
        .contains(&"gsettings set org.gnome.desktop.interface accent-color purple".to_string()));

    // Windows says plainly that it can't, rather than half-setting it.
    let win = AccentColor::new(Os::Windows, Arc::new(FakeShell::default()));
    assert!(win.check(&Action::Add, &purple).is_err());
}

#[test]
fn idle_lock_time_on_each_os() {
    use crate::appliers::desktop::IdleLock;
    let ten = item("look:idle-lock", Category::Look, json!({ "minutes": 10 }));
    let never = item("look:idle-lock", Category::Look, json!({ "minutes": 0 }));

    let kde = Arc::new(FakeShell::default());
    kde.answer(
        "kreadconfig6 --file kscreenlockerrc --group Daemon --key Timeout",
        true,
        "5\n",
    );
    let l = IdleLock::new(Os::Linux, kde.clone());
    let before = l.capture(&ten).unwrap();
    assert_eq!(before, json!({ "kdeAutolock": null, "kdeTimeout": "5" }));
    l.apply(&ten).unwrap();
    l.apply(&never).unwrap();
    l.restore(&ten, &before).unwrap();
    let writes: Vec<String> = kde
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("kwriteconfig6"))
        .collect();
    assert_eq!(
        writes,
        [
            "kwriteconfig6 --file kscreenlockerrc --group Daemon --key Autolock true",
            "kwriteconfig6 --file kscreenlockerrc --group Daemon --key Timeout 10",
            "kwriteconfig6 --file kscreenlockerrc --group Daemon --key Autolock false",
            "kwriteconfig6 --file kscreenlockerrc --group Daemon --key Autolock --delete",
            "kwriteconfig6 --file kscreenlockerrc --group Daemon --key Timeout 5",
        ]
    );

    let gnome = Arc::new(FakeShell::default());
    gnome
        .missing
        .lock()
        .unwrap()
        .push("plasma-apply-colorscheme".into());
    IdleLock::new(Os::Linux, gnome.clone()).apply(&ten).unwrap();
    assert!(gnome
        .calls()
        .contains(&"gsettings set org.gnome.desktop.session idle-delay 600".to_string()));

    let mac = Arc::new(FakeShell::default());
    IdleLock::new(Os::Macos, mac.clone()).apply(&ten).unwrap();
    assert_eq!(
        mac.calls(),
        ["defaults -currentHost write com.apple.screensaver idleTime -int 600"]
    );

    let win = Arc::new(FakeShell::default());
    win.answer(
        "powercfg /query SCHEME_CURRENT SUB_VIDEO VIDEOIDLE",
        true,
        "    Current AC Power Setting Index: 0x0000012c\r\n    Current DC Power Setting Index: 0x000000b4\r\n",
    );
    let l = IdleLock::new(Os::Windows, win.clone());
    let before = l.capture(&ten).unwrap();
    assert_eq!(before, json!({ "acSecs": 300, "dcSecs": 180 }));
    l.apply(&ten).unwrap();
    l.restore(&ten, &before).unwrap();
    let calls = win.calls();
    assert!(calls
        .contains(&"powercfg /setacvalueindex SCHEME_CURRENT SUB_VIDEO VIDEOIDLE 600".to_string()));
    assert!(calls
        .contains(&"powercfg /setdcvalueindex SCHEME_CURRENT SUB_VIDEO VIDEOIDLE 180".to_string()));
}

#[test]
fn folders_copy_new_files_keep_local_edits_and_undo() {
    use crate::appliers::folder::{conflict_name, valid_rel, Folders};
    use crate::appliers::game_save::sha256_hex;
    let f = fixture();
    let chunks = f.data.join("chunks");
    std::fs::create_dir_all(&chunks).unwrap();
    let put = |bytes: &[u8]| {
        let id = sha256_hex(bytes);
        std::fs::write(chunks.join(&id), bytes).unwrap();
        json!({ "rel": "", "bytes": bytes.len(), "sha256": sha256_hex(bytes), "chunks": [id] })
    };
    let file = |rel: &str, bytes: &[u8]| {
        let mut v = put(bytes);
        v["rel"] = json!(rel);
        v
    };
    let notes = |files: Vec<Value>| {
        item(
            "folder:~/Documents/Notes",
            Category::File,
            json!({ "path": "~/Documents/Notes", "from": "MacBook Pro", "files": files }),
        )
    };
    let root = f.home.join("Documents/Notes");
    let folders = || {
        Folders::new(
            FileApplier::new(Some(f.home.clone())).with_chunks(chunks.clone()),
            Some(f.data.join("folders")),
        )
    };

    // First copy: both files land.
    let v1 = notes(vec![file("a.md", b"one"), file("sub/b.txt", b"two")]);
    let a = folders();
    assert_eq!(a.check(&Action::Add, &v1), Ok(()));
    let before = a.capture(&v1).unwrap();
    a.apply(&v1).unwrap();
    assert_eq!(std::fs::read(root.join("a.md")).unwrap(), b"one");
    assert_eq!(std::fs::read(root.join("sub/b.txt")).unwrap(), b"two");

    // An update overwrites a file Slipstra wrote, but one edited here is kept and the
    // incoming one is saved next to it.
    std::fs::write(root.join("sub/b.txt"), b"edited here").unwrap();
    let v2 = notes(vec![file("a.md", b"one v2"), file("sub/b.txt", b"two v2")]);
    a.apply(&v2).unwrap();
    assert_eq!(std::fs::read(root.join("a.md")).unwrap(), b"one v2");
    assert_eq!(
        std::fs::read(root.join("sub/b.txt")).unwrap(),
        b"edited here"
    );
    assert_eq!(
        std::fs::read(root.join("sub/b (from MacBook Pro).txt")).unwrap(),
        b"two v2"
    );

    // Undo of the first copy takes away what it added and is still as Slipstra left it.
    a.restore(&v1, &before).unwrap();
    assert!(!root.join("a.md").exists());
    assert!(root.join("sub/b.txt").exists());

    // Paths that would leave the folder are refused.
    assert!(!valid_rel("../x"));
    assert!(!valid_rel("/etc/passwd"));
    assert!(valid_rel("a/b c.md"));
    let bad = notes(vec![file("../escape.txt", b"x")]);
    assert!(a.check(&Action::Add, &bad).is_err());
    assert_eq!(conflict_name("README", "PC"), "README (from PC)");
}

#[test]
fn touchpad_settings_skip_without_a_touchpad_and_carry_numbers() {
    use crate::appliers::settings::Settings;
    let shell = Arc::new(FakeShell::default());
    let tap = item(
        "setting:tap-to-click",
        Category::Setting,
        json!({ "on": true }),
    );
    let none = Settings::new(Os::Linux, shell.clone()).with_touchpad(|| Some(false));
    assert_eq!(
        none.check(&Action::Add, &tap).unwrap_err(),
        "this computer has no touchpad"
    );
    // macOS and Windows can't tell; the setting is written anyway.
    let mac = Settings::new(Os::Macos, shell.clone()).with_touchpad(|| None);
    assert!(mac.check(&Action::Add, &tap).is_ok());

    let speed = |v: &str| {
        item(
            "setting:touchpad-speed",
            Category::Setting,
            json!({ "value": v }),
        )
    };
    let linux = Settings::new(Os::Linux, shell.clone()).with_touchpad(|| Some(true));
    assert_eq!(
        linux.describe(&Action::Add, &speed("0.25")),
        "set \"Touchpad speed\" to 0.25"
    );
    linux.apply(&speed("0.25")).unwrap();
    mac.apply(&speed("1.5")).unwrap();
    assert!(linux.check(&Action::Add, &speed("fast; rm -rf")).is_err());
    let calls = shell.calls();
    assert!(
        calls.contains(&"gsettings set org.gnome.desktop.peripherals.touchpad speed 0.25".into())
    );
    assert!(calls
        .contains(&"defaults write NSGlobalDomain com.apple.trackpad.scaling -float 1.5".into()));
}

#[test]
fn default_browser_sets_on_linux_and_asks_elsewhere() {
    use crate::appliers::default_browser::DefaultBrowser;
    let home = tempfile::tempdir().unwrap();
    let apps = home.path().join(".local/share/applications");
    std::fs::create_dir_all(&apps).unwrap();
    let browser = |key: &str| {
        item(
            "browser:default",
            Category::Setting,
            json!({ "browser": key }),
        )
    };

    let shell = Arc::new(FakeShell::default());
    shell.answer(
        "xdg-settings get default-web-browser",
        true,
        "firefox.desktop",
    );
    // Only the test's own folder: the computer running the tests may have Chrome.
    let linux = DefaultBrowser::new(Os::Linux, shell.clone(), home.path().into())
        .with_app_dirs(vec![apps.clone()]);
    // Waits until Chrome is installed.
    assert_eq!(
        linux.check(&Action::Add, &browser("chrome")).unwrap_err(),
        "Chrome isn't installed here"
    );
    std::fs::write(apps.join("com.google.Chrome.desktop"), "").unwrap();
    assert!(linux.check(&Action::Add, &browser("chrome")).is_ok());
    assert_eq!(
        linux.describe(&Action::Add, &browser("chrome")),
        "make Chrome the default browser"
    );
    let before = linux.capture(&browser("chrome")).unwrap();
    linux.apply(&browser("chrome")).unwrap();
    linux.restore(&browser("chrome"), &before).unwrap();
    assert_eq!(
        shell.calls()[1..],
        [
            "xdg-settings set default-web-browser com.google.Chrome.desktop".to_string(),
            "xdg-settings set default-web-browser firefox.desktop".to_string(),
        ]
    );
    assert!(linux
        .check(&Action::Add, &browser("safari"))
        .unwrap_err()
        .contains("isn't available"));

    // Windows: nothing changes in the background; asking opens the browser's Settings page.
    let shell = Arc::new(FakeShell::default());
    shell.answer(
        r"reg query HKLM\Software\RegisteredApplications",
        true,
        "    Google Chrome    REG_SZ    Software\\Clients\\StartMenuInternet\\Google Chrome\\Capabilities",
    );
    shell.answer(
        r"reg query HKCU\Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice /v ProgId",
        true,
        "    ProgId    REG_SZ    MSEdgeHTM",
    );
    let win = DefaultBrowser::new(Os::Windows, shell.clone(), home.path().into());
    assert!(win.check(&Action::Add, &browser("chrome")).is_ok());
    assert_eq!(
        win.describe(&Action::Add, &browser("chrome")),
        "ask you to make Chrome your default browser"
    );
    win.apply(&browser("chrome")).unwrap();
    assert_eq!(win.current().unwrap().key, "edge");
    win.ask(slipstra_scan::default_browser::find("chrome").unwrap())
        .unwrap();
    assert!(shell.calls().contains(
        &"launch explorer.exe ms-settings:defaultapps?registeredAppMachine=Google%20Chrome".into()
    ));
    assert!(!shell.calls().iter().any(|c| c.starts_with("reg add")));
}

#[test]
fn wifi_joins_new_networks_keeps_known_ones_and_undoes() {
    use crate::appliers::wifi::Wifi;
    let net = |ssid: &str, pw: Option<&str>| {
        item(
            &format!("wifi:{ssid}"),
            Category::Wifi,
            json!({ "ssid": ssid, "security": if pw.is_some() { "wpa-psk" } else { "open" }, "password": pw }),
        )
    };
    let shell = Arc::new(FakeShell::default());
    shell.answer(
        "nmcli -t -f NAME,TYPE connection show",
        true,
        "Office:802-11-wireless\n",
    );
    let linux = Wifi::new(Os::Linux, shell.clone());
    assert!(linux
        .check(&Action::Add, &net("Home", Some("short")))
        .is_err());
    assert!(linux.check(&Action::Add, &net("Home", None)).is_ok());
    let home = net("Home", Some("correct horse"));
    assert_eq!(
        linux.describe(&Action::Add, &home),
        "join the Wi-Fi network Home automatically"
    );
    let before = linux.capture(&home).unwrap();
    assert_eq!(before, json!({ "known": false }));
    linux.apply(&home).unwrap();
    // Known here already: left alone.
    linux.apply(&net("Office", Some("different pw"))).unwrap();
    shell.answer(
        "nmcli -t -f NAME,TYPE connection show",
        true,
        "Office:802-11-wireless\nHome:802-11-wireless\n",
    );
    linux.restore(&home, &before).unwrap();
    let calls: Vec<String> = shell
        .calls()
        .into_iter()
        .filter(|c| !c.starts_with("nmcli -t"))
        .collect();
    assert_eq!(
        calls,
        [
            "nmcli connection add type wifi con-name Home ssid Home wifi-sec.key-mgmt wpa-psk wifi-sec.psk correct horse",
            "nmcli connection delete id Home",
        ]
    );

    // A Mac with no Wi-Fi.
    let shell = Arc::new(FakeShell::default());
    let mac = Wifi::new(Os::Macos, shell);
    assert_eq!(
        mac.check(&Action::Add, &home).unwrap_err(),
        "this computer has no Wi-Fi"
    );
}

/// Apps installed by hand (an `.app` dragged to Applications, an installer from the
/// website) aren't Homebrew's or winget's, so asking the package manager says "missing".
/// They must be recorded as here, never installed again.
#[test]
fn apps_installed_by_hand_are_never_installed_again() {
    let f = fixture();
    let shell = Arc::new(FakeShell::default());
    // Homebrew doesn't know these: they came from the apps' own downloads.
    shell.answer("brew list --cask visual-studio-code", false, "");
    shell.answer("brew list --cask firefox", false, "");
    let packages = Packages::new(Os::Macos, shell.clone(), catalog())
        .with_found(Arc::new(|_| vec!["vscode".to_string()]));
    let vscode = item("app:vscode", Category::App, json!({}));
    let firefox = item("app:firefox", Category::App, json!({}));
    assert!(packages.here_already(&vscode));
    assert!(!packages.here_already(&firefox));

    let e = Engine::new(vec![Box::new(packages)], Timeline::open(&f.data).unwrap());
    let desired = vec![vscode.clone()];
    // Nothing to plan, nothing run, no Timeline entry; it counts as applied.
    assert!(e.plan(&desired, &ctx()).unwrap().is_empty());
    let entry = e.apply(&desired, &ctx(), "sync").unwrap();
    assert!(entry.steps.is_empty());
    assert!(e.timeline().list().unwrap().is_empty());
    assert_eq!(e.timeline().applied().unwrap(), desired);
    assert!(!shell.calls().iter().any(|c| c.starts_with("brew install")));

    // An app that really is missing still installs.
    let desired = vec![vscode, firefox];
    let entry = e.apply(&desired, &ctx(), "sync").unwrap();
    assert_eq!(entry.steps.len(), 1);
    assert!(shell
        .calls()
        .contains(&"brew install --cask firefox".to_string()));
    assert!(!shell
        .calls()
        .contains(&"brew install --cask visual-studio-code".to_string()));
}

#[test]
fn command_errors_lead_with_the_tools_own_error_line() {
    let shell = FakeShell::default();
    shell.answers.lock().unwrap().insert(
        "brew install --cask claude".into(),
        Output {
            success: false,
            stdout: String::new(),
            stderr: "==> Auto-updating Homebrew...\n==> Downloading\nError: It seems there is already an App at '/Applications/Claude.app'.".into(),
        },
    );
    let err = shell
        .run_ok("brew", &["install", "--cask", "claude"])
        .unwrap_err()
        .to_string();
    assert!(
        err.ends_with("Error: It seems there is already an App at '/Applications/Claude.app'."),
        "{err}"
    );
}

/// A moving (aerial) wallpaper picked on one Mac: another Mac gets the same choice in its
/// wallpaper store, every display included; undo puts the store back.
#[test]
fn a_moving_mac_wallpaper_shows_on_another_mac_exactly() {
    use crate::appliers::desktop::Wallpaper;
    use slipstra_scan::mac_wallpaper::{parse_store, AERIALS};
    let f = fixture();
    let files = || FileApplier::new(Some(f.home.clone()));
    let store_path = f
        .home
        .join("Library/Application Support/com.apple.wallpaper/Store/Index.plist");
    std::fs::create_dir_all(store_path.parent().unwrap()).unwrap();
    // What the other Mac has now: a picture.
    let before = mac_store(&[(
        "AllSpacesAndDisplays",
        "com.apple.wallpaper.choice.image",
        None,
    )]);
    std::fs::write(&store_path, &before).unwrap();
    // The choice from the first Mac.
    let first = mac_store(&[("AllSpacesAndDisplays", AERIALS, Some("SONOMA-1"))]);
    let choice = parse_store(&first).unwrap().desktop.unwrap();
    let wall = item(
        "look:wallpaper",
        Category::Look,
        json!({ "name": "Sonoma Horizon (moving)", "mac": choice }),
    );

    let shell = Arc::new(FakeShell::default());
    let w = Wallpaper::new(Os::Macos, shell.clone(), files());
    assert_eq!(w.check(&Action::Add, &wall), Ok(()));
    let snapshot = w.capture(&wall).unwrap();
    w.apply(&wall).unwrap();
    let now = parse_store(&std::fs::read(&store_path).unwrap()).unwrap();
    assert_eq!(now.desktop.unwrap().asset_id.as_deref(), Some("SONOMA-1"));
    assert!(shell
        .calls()
        .contains(&"killall WallpaperAgent".to_string()));

    w.restore(&wall, &snapshot).unwrap();
    assert_eq!(std::fs::read(&store_path).unwrap(), before);

    // Windows and Linux can't play it: with no still picture it doesn't apply there.
    let win = Wallpaper::new(Os::Windows, Arc::new(FakeShell::default()), files());
    assert!(win.check(&Action::Add, &wall).is_err());
}

#[test]
fn screen_savers_carry_to_the_same_os() {
    use crate::appliers::desktop::ScreenSaver;
    let f = fixture();
    let sys32 = f.data.join("System32");
    std::fs::create_dir_all(&sys32).unwrap();
    std::fs::write(sys32.join("Mystify.scr"), b"scr").unwrap();
    let saver = item(
        "look:screensaver",
        Category::Look,
        json!({
            "name": "Mystify",
            "windows": { "file": "Mystify.scr", "active": true, "secure": true, "timeoutSecs": 300 }
        }),
    );
    let shell = Arc::new(FakeShell::default());
    let win = ScreenSaver::new(
        Os::Windows,
        shell.clone(),
        FileApplier::new(Some(f.home.clone())),
    )
    .with_system32(sys32.clone());
    assert_eq!(win.check(&Action::Add, &saver), Ok(()));
    win.apply(&saver).unwrap();
    let calls = shell.calls();
    let set = |name: &str, v: &str| {
        format!(r"reg add HKCU\Control Panel\Desktop /v {name} /t REG_SZ /d {v} /f")
    };
    assert!(calls.contains(&set(
        "SCRNSAVE.EXE",
        &sys32.join("Mystify.scr").to_string_lossy()
    )));
    assert!(calls.contains(&set("ScreenSaveActive", "1")));
    assert!(calls.contains(&set("ScreenSaverIsSecure", "1")));
    assert!(calls.contains(&set("ScreenSaveTimeOut", "300")));

    // A screen saver this Windows doesn't have, or one from a Mac, isn't set.
    let missing = item(
        "look:screensaver",
        Category::Look,
        json!({ "name": "Gone", "windows": { "file": "Gone.scr" } }),
    );
    assert!(win.check(&Action::Add, &missing).is_err());
    let mac_saver = item(
        "look:screensaver",
        Category::Look,
        json!({ "name": "Flurry", "macModule": { "name": "Flurry", "path": "/System/Library/Screen Savers/Flurry.saver" } }),
    );
    assert!(win.check(&Action::Add, &mac_saver).is_err());
    let linux = ScreenSaver::new(Os::Linux, shell, FileApplier::new(Some(f.home.clone())));
    assert!(linux.check(&Action::Add, &saver).is_err());
}

/// A wallpaper store with one place holding a Desktop choice.
fn mac_store(places: &[(&str, &str, Option<&str>)]) -> Vec<u8> {
    use plist::{Dictionary, Value};
    let mut root = Dictionary::new();
    for (place, provider, asset) in places {
        let mut cfg = Dictionary::new();
        if let Some(a) = asset {
            cfg.insert("assetID".into(), Value::String((*a).into()));
        }
        let mut cfg_bin = Vec::new();
        Value::Dictionary(cfg)
            .to_writer_binary(&mut cfg_bin)
            .unwrap();
        let mut choice = Dictionary::new();
        choice.insert("Provider".into(), Value::String((*provider).into()));
        choice.insert("Files".into(), Value::Array(vec![]));
        choice.insert("Configuration".into(), Value::Data(cfg_bin));
        let mut content = Dictionary::new();
        content.insert(
            "Choices".into(),
            Value::Array(vec![Value::Dictionary(choice)]),
        );
        let mut desktop = Dictionary::new();
        desktop.insert("Content".into(), Value::Dictionary(content));
        let mut p = Dictionary::new();
        p.insert("Desktop".into(), Value::Dictionary(desktop));
        root.insert((*place).into(), Value::Dictionary(p));
    }
    let mut out = Vec::new();
    Value::Dictionary(root).to_writer_binary(&mut out).unwrap();
    out
}

/// A system restored to an earlier state (a Snapper rollback) while Slipstra's own records
/// stayed: the apps it installed are gone, though the record says they're here. They're
/// looked for on the system and forgotten, so the next plan offers them again; nothing is
/// installed by the check itself. Apps that are still here, or that can't be checked, stay.
#[test]
fn apps_gone_from_the_system_are_forgotten_not_trusted() {
    let f = fixture();
    let shell = Arc::new(FakeShell::default());
    let packages = || {
        Packages::new(Os::Macos, shell.clone(), catalog())
            .with_found(Arc::new(|_| vec!["vscode".to_string()]))
    };
    let vscode = item("app:vscode", Category::App, json!({}));
    let firefox = item("app:firefox", Category::App, json!({}));
    let e = Engine::new(vec![Box::new(packages())], Timeline::open(&f.data).unwrap());
    // Firefox installs; VS Code was here already.
    let desired = vec![vscode.clone(), firefox.clone()];
    e.apply(&desired, &ctx(), "move").unwrap();
    assert_eq!(e.timeline().applied().unwrap().len(), 2);
    assert!(e.plan(&desired, &ctx()).unwrap().is_empty());

    // The rollback: Homebrew no longer has Firefox.
    shell.answer("brew list --cask firefox", false, "");
    let before = shell.calls().len();
    let gone = e.forget_missing().unwrap();
    assert_eq!(gone, vec![firefox.clone()]);
    assert!(!shell.calls()[before..]
        .iter()
        .any(|c| c.contains("install")));
    assert_eq!(e.timeline().applied().unwrap(), vec![vscode.clone()]);
    // Firefox is planned again; VS Code isn't.
    let plan = e.plan(&desired, &ctx()).unwrap();
    assert_eq!(plan.len(), 1);
    assert_eq!(plan[0].item_id, "app:firefox");

    // Without a look at the system, a missing package alone proves nothing.
    let f2 = fixture();
    let blind = Engine::new(
        vec![Box::new(Packages::new(Os::Macos, shell.clone(), catalog()))],
        Timeline::open(&f2.data).unwrap(),
    );
    blind
        .adopt(
            std::slice::from_ref(&firefox),
            &ctx(),
            &["app:firefox".into()],
        )
        .unwrap();
    assert!(blind.forget_missing().unwrap().is_empty());
}

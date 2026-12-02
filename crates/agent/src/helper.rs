//! `slipstra-agent helper`: the few things that need admin rights, run elevated on demand.
//!
//! The agent runs as the person. Installing a system package (apt or snap on Linux) needs
//! root, so the agent asks the OS to run this subcommand elevated (`pkexec` shows the
//! system's password prompt). It takes a catalog app id, never a package name or a command:
//! the package comes from the catalog built into this binary, so the helper can only
//! install or remove packages the catalog lists.

use anyhow::{bail, Context, Result};
use slipstra_apply::appliers::package::valid_system_package;

/// `action` is `install` or `remove`, `manager` is `apt` or `snap`.
pub fn run(action: &str, manager: &str, app_id: &str) -> Result<()> {
    #[cfg(unix)]
    {
        let uid = std::process::Command::new("id").arg("-u").output()?;
        if String::from_utf8_lossy(&uid.stdout).trim() != "0" {
            bail!("the helper needs to run as root (the agent starts it with pkexec)");
        }
    }
    let catalog = slipstra_catalog::builtin();
    let app = catalog
        .get(app_id)
        .with_context(|| format!("{app_id} isn't in the app catalog"))?;
    let pkg = match manager {
        "apt" => app.packages.apt.as_deref(),
        "snap" => app.packages.snap.as_deref(),
        _ => bail!("unknown package manager {manager}"),
    }
    .with_context(|| format!("{} has no {manager} package", app.name))?;
    if !valid_system_package(pkg) {
        bail!("{pkg} isn't a package name");
    }
    let mut cmd = match (manager, action) {
        ("apt", "install") => {
            let mut c = std::process::Command::new("apt-get");
            c.args(["install", "-y", "--", pkg]);
            c
        }
        ("apt", "remove") => {
            let mut c = std::process::Command::new("apt-get");
            c.args(["remove", "-y", "--", pkg]);
            c
        }
        ("snap", "install") => {
            let mut c = std::process::Command::new("snap");
            c.args(["install", pkg]);
            c
        }
        ("snap", "remove") => {
            let mut c = std::process::Command::new("snap");
            c.args(["remove", pkg]);
            c
        }
        _ => bail!("unknown action {action}"),
    };
    cmd.env("DEBIAN_FRONTEND", "noninteractive");
    let status = cmd.status().context("couldn't run the package manager")?;
    if !status.success() {
        bail!("{manager} {action} {pkg} failed ({status})");
    }
    Ok(())
}

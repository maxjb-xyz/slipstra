//! Running OS commands, behind a trait so appliers can be tested with a fake.

use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

pub trait Shell: Send + Sync {
    fn run(&self, program: &str, args: &[&str]) -> std::io::Result<Output>;

    /// Whether `program` can be found on PATH.
    fn has(&self, program: &str) -> bool {
        let exts: &[&str] = if cfg!(windows) {
            &["exe", "cmd", "bat"]
        } else {
            &[""]
        };
        std::env::var_os("PATH").is_some_and(|path| {
            std::env::split_paths(&path).any(|dir| {
                exts.iter().any(|ext| {
                    let mut p = dir.join(program);
                    if !ext.is_empty() {
                        p.set_extension(ext);
                    }
                    // winget is an "app execution alias" in WindowsApps: a reparse point
                    // that metadata can't follow, so is_file says no. It still runs.
                    p.is_file()
                        || (cfg!(windows) && p.symlink_metadata().is_ok_and(|m| !m.is_dir()))
                })
            })
        })
    }

    /// Start a program and give it `wait` to fall over. True if it's still running then, or
    /// it exited cleanly (some apps hand over to another process and exit). It's left
    /// running.
    fn launch(
        &self,
        program: &str,
        args: &[&str],
        wait: std::time::Duration,
    ) -> std::io::Result<bool> {
        let mut child = Command::new(program)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()?;
        let deadline = std::time::Instant::now() + wait;
        while std::time::Instant::now() < deadline {
            if let Some(status) = child.try_wait()? {
                return Ok(status.success());
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        Ok(true)
    }

    /// Run and fail with the command's own error text if it exits non-zero.
    fn run_ok(&self, program: &str, args: &[&str]) -> crate::Result<String> {
        let out = self
            .run(program, args)
            .map_err(|e| crate::failed(format!("couldn't run {program}: {e}")))?;
        if out.success {
            Ok(out.stdout)
        } else {
            let text = if out.stderr.trim().is_empty() {
                out.stdout.trim()
            } else {
                out.stderr.trim()
            };
            // Lead with the tool's own error line, not its progress chatter
            // ("==> Auto-updating Homebrew..." comes before Homebrew's "Error: ...").
            let detail = text
                .lines()
                .find(|l| {
                    l.trim_start().starts_with("Error:") || l.trim_start().starts_with("error:")
                })
                .map(str::trim)
                .unwrap_or(text);
            Err(crate::failed(format!(
                "{program} {}: {detail}",
                args.join(" ")
            )))
        }
    }
}

/// Runs real commands.
pub struct System;

impl Shell for System {
    fn run(&self, program: &str, args: &[&str]) -> std::io::Result<Output> {
        let out = Command::new(program).args(args).output()?;
        Ok(Output {
            success: out.status.success(),
            stdout: String::from_utf8_lossy(&out.stdout).trim().to_string(),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        })
    }
}

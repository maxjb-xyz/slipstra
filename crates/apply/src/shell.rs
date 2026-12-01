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
                    p.is_file()
                })
            })
        })
    }

    /// Run and fail with the command's own error text if it exits non-zero.
    fn run_ok(&self, program: &str, args: &[&str]) -> crate::Result<String> {
        let out = self
            .run(program, args)
            .map_err(|e| crate::failed(format!("couldn't run {program}: {e}")))?;
        if out.success {
            Ok(out.stdout)
        } else {
            let detail = if out.stderr.trim().is_empty() {
                out.stdout.trim()
            } else {
                out.stderr.trim()
            };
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

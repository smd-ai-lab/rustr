//! The system `git` binary is the only subprocess of rustr.

use std::process::Command;

use crate::{Error, Result};

/// First git version with protocol v2 on by default.
pub const MIN_VERSION: (u32, u32) = (2, 26);

/// A `git` command isolated from the user and system git configuration.
pub fn command() -> Command {
    let mut cmd = Command::new("git");
    cmd.env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
    cmd
}

/// Run git, return stdout. Fails with git's stderr.
pub fn run(cmd: &mut Command) -> Result<String> {
    let out = cmd
        .output()
        .map_err(|e| Error::Internal(format!("cannot run git: {e}")))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(Error::Internal(format!(
            "git failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )))
    }
}

/// The version line, for example `git version 2.50.1`, checked against [`MIN_VERSION`].
pub fn check_version() -> Result<String> {
    let line = run(command().arg("--version"))?.trim().to_string();
    let mut nums = line
        .split_whitespace()
        .nth(2)
        .unwrap_or("")
        .split('.')
        .map(|p| p.parse::<u32>().ok());
    match (nums.next().flatten(), nums.next().flatten()) {
        (Some(maj), Some(min)) if (maj, min) >= MIN_VERSION => Ok(line),
        _ => Err(Error::Internal(format!(
            "{line}: git {}.{} or later is required",
            MIN_VERSION.0, MIN_VERSION.1
        ))),
    }
}

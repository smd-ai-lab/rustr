//! The system `git` binary is the only subprocess of rustr.

use std::process::Command;

use crate::{Error, Result};

/// Oldest supported git. 2.32 is the first with `GIT_CONFIG_GLOBAL`, which keeps the operator's
/// `~/.gitconfig` out of the spawned git. It also covers the unborn HEAD advertised over
/// protocol v2 (2.31), so a clone of an empty repository gets the right default branch.
pub const MIN_VERSION: (u32, u32) = (2, 32);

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
    match parse_version(&line) {
        Some(v) if v >= MIN_VERSION => Ok(line),
        _ => Err(Error::Internal(format!(
            "{line}: git {}.{} or later is required",
            MIN_VERSION.0, MIN_VERSION.1
        ))),
    }
}

/// `git version 2.50.1 (Apple Git-155)` -> `(2, 50)`
fn parse_version(line: &str) -> Option<(u32, u32)> {
    let mut parts = line.split_whitespace().nth(2)?.split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_version_lines() {
        assert_eq!(
            parse_version("git version 2.50.1 (Apple Git-155)"),
            Some((2, 50))
        );
        assert_eq!(parse_version("git version 2.45.1.windows.1"), Some((2, 45)));
        assert_eq!(parse_version("git version 2.9.5"), Some((2, 9)));
        assert_eq!(parse_version("not git"), None);
        assert_eq!(parse_version(""), None);
    }

    #[test]
    fn minimum_is_compared_by_number_not_by_text() {
        assert!(parse_version("git version 2.9.5").unwrap() < MIN_VERSION);
        assert!(parse_version("git version 2.31.9").unwrap() < MIN_VERSION);
        assert!(parse_version("git version 2.32.0").unwrap() >= MIN_VERSION);
        assert!(parse_version("git version 3.0.0").unwrap() >= MIN_VERSION);
    }
}

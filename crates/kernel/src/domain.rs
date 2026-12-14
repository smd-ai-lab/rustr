use std::path::PathBuf;

use axum::Router;
use clap::{Arg, ArgAction, ArgMatches, Command};

use crate::Result;

pub type UserId = i64;

/// What the triage needs from a domain. Each domain crate also exposes a
/// `command()` function, used to build the CLI before any data is opened.
pub trait Domain: Send + Sync {
    /// CLI subcommand name, for example `user`.
    fn name(&self) -> &'static str;
    /// Append-only SQL steps, see [`crate::Db::migrate`]. Tables are prefixed by the domain name.
    fn migrations(&self) -> &'static [&'static str];
    /// Run one CLI command and return the text to print.
    fn run(&self, matches: &ArgMatches) -> Result<String>;
    /// HTTP routes of the domain.
    fn routes(&self) -> Router;
}

/// Base of a domain CLI command: `rustr <name> <COMMANDS>`, with the shared `--json` option.
pub fn command(name: &'static str, about: &'static str) -> Command {
    Command::new(name)
        .about(about)
        .subcommand_required(true)
        .arg_required_else_help(true)
        .arg(
            Arg::new("json")
                .long("json")
                .global(true)
                .action(ArgAction::SetTrue)
                .help("Print JSON instead of text"),
        )
}

/// Implemented by `user`, used by `repository` and `githttp`.
pub trait OwnerLookup: Send + Sync {
    fn id_by_login(&self, login: &str) -> Result<Option<UserId>>;
    fn login_by_id(&self, id: UserId) -> Result<Option<String>>;
}

/// Implemented by `repository`, used by `githttp`.
pub trait RepoLocator: Send + Sync {
    /// Directory of the bare repository `owner/name`, `None` if it does not exist.
    fn locate(&self, owner: &str, name: &str) -> Result<Option<PathBuf>>;
}

//! `rustr`: the triage. It parses the command line and sends it to a domain,
//! or starts the HTTP server that serves every domain and git.

mod server;

use std::{
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Arc,
};

use clap::{Arg, ArgMatches, Command, value_parser};
use kernel::{Db, Domain, Error, Result};
use repository::RepositoryService;
use user::UserService;

fn cli() -> Command {
    Command::new("rustr")
        .about("Git hosting. Each domain is a subcommand and an HTTP API.")
        .version(env!("CARGO_PKG_VERSION"))
        .subcommand_required(true)
        .arg_required_else_help(true)
        .arg(
            Arg::new("data-dir")
                .long("data-dir")
                .global(true)
                .value_name("DIR")
                .value_parser(value_parser!(PathBuf))
                .env("RUSTR_DATA_DIR")
                .default_value("rustr-data")
                .help("Directory of the database and the repositories"),
        )
        .subcommand(Command::new("version").about("Show the rustr and git versions"))
        .subcommand(
            Command::new("serve")
                .about("Start the HTTP server (API and git)")
                .arg(
                    Arg::new("listen")
                        .long("listen")
                        .value_name("ADDR")
                        .value_parser(value_parser!(SocketAddr))
                        .default_value("127.0.0.1:8080")
                        .help("Address to bind. There is no authentication: keep it on localhost"),
                ),
        )
        .subcommand(user::command())
        .subcommand(repository::command())
}

struct App {
    /// In migration order: repository tables reference user tables.
    domains: Vec<Arc<dyn Domain>>,
    repositories: RepositoryService,
}

fn open(data_dir: &Path) -> Result<App> {
    fs::create_dir_all(data_dir)?;
    let db = Db::open(&data_dir.join("rustr.db"))?;
    let users = UserService::new(db.clone());
    let repositories = RepositoryService::new(db.clone(), Arc::new(users.clone()), data_dir)?;
    let domains: Vec<Arc<dyn Domain>> = vec![Arc::new(users), Arc::new(repositories.clone())];
    for d in &domains {
        db.migrate(d.name(), d.migrations())?;
    }
    Ok(App {
        domains,
        repositories,
    })
}

fn run(matches: &ArgMatches) -> Result<()> {
    let data_dir: &PathBuf = matches.get_one("data-dir").expect("has a default");
    match matches.subcommand().expect("subcommand_required") {
        ("version", _) => {
            println!("rustr {}", env!("CARGO_PKG_VERSION"));
            println!("{}", kernel::git::check_version()?);
        }
        ("serve", m) => {
            tracing_subscriber::fmt()
                .with_writer(std::io::stderr)
                .init();
            kernel::git::check_version()?;
            let app = open(data_dir)?;
            for issue in app.repositories.reconcile()? {
                tracing::warn!("data mismatch: {issue}");
            }
            let listen = *m.get_one::<SocketAddr>("listen").expect("has a default");
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?
                .block_on(server::serve(
                    listen,
                    &app.domains,
                    Arc::new(app.repositories.clone()),
                ))?;
        }
        (name, m) => {
            let app = open(data_dir)?;
            let domain = app
                .domains
                .iter()
                .find(|d| d.name() == name)
                .ok_or_else(|| Error::Invalid(format!("unknown command `{name}`")))?;
            let out = domain.run(m)?;
            if !out.is_empty() {
                println!("{out}");
            }
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    match run(&cli().get_matches()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

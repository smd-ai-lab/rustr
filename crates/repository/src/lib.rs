//! Domain `repository`: bare git repositories owned by a user.
//!
//! Layout: metadata in SQLite, git data in `<data-dir>/repos/<repo id>.git`.
//! The path uses the id, so rename and move never touch the disk.
//! Refs live only on disk. The database never stores them.

use std::{fs, path::PathBuf, sync::Arc};

use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::get,
};
use clap::{Arg, ArgMatches, Command, value_parser};
use kernel::{
    Db, Domain, Error, OwnerLookup, RepoLocator, Result, Row, UserId, blocking,
    conflict_on_constraint, git, validate_slug,
};
use rusqlite::{OptionalExtension, Row as SqlRow, params};
use serde::{Deserialize, Serialize};

pub type RepoId = i64;

const DEFAULT_OWNER: &str = "default";
const DEFAULT_BRANCH: &str = "main";

const MIGRATIONS: &[&str] = &["
    CREATE TABLE repository_repos (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        owner_id INTEGER NOT NULL REFERENCES user_users(id) ON DELETE RESTRICT,
        name TEXT NOT NULL,
        default_branch TEXT NOT NULL DEFAULT 'main',
        created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
        UNIQUE (owner_id, name)
    );
"];

#[derive(Debug, Serialize)]
pub struct Repository {
    pub id: RepoId,
    pub owner: String,
    pub name: String,
    pub default_branch: String,
    pub created_at: String,
}

impl Row for Repository {
    fn text(&self) -> String {
        format!(
            "{}\t{}/{}\t{}\t{}",
            self.id, self.owner, self.name, self.default_branch, self.created_at
        )
    }
}

/// A database row, before the owner id is turned into a login.
struct Stored {
    id: RepoId,
    owner_id: UserId,
    name: String,
    default_branch: String,
    created_at: String,
}

const COLUMNS: &str = "id, owner_id, name, default_branch, created_at";

fn from_row(r: &SqlRow) -> rusqlite::Result<Stored> {
    Ok(Stored {
        id: r.get(0)?,
        owner_id: r.get(1)?,
        name: r.get(2)?,
        default_branch: r.get(3)?,
        created_at: r.get(4)?,
    })
}

#[derive(Clone)]
pub struct RepositoryService {
    db: Db,
    owners: Arc<dyn OwnerLookup>,
    repos_dir: PathBuf,
}

impl RepositoryService {
    pub fn new(db: Db, owners: Arc<dyn OwnerLookup>, data_dir: &std::path::Path) -> Result<Self> {
        let repos_dir = data_dir.join("repos");
        fs::create_dir_all(&repos_dir)?;
        Ok(RepositoryService {
            db,
            owners,
            repos_dir,
        })
    }

    fn dir(&self, id: RepoId) -> PathBuf {
        self.repos_dir.join(format!("{id}.git"))
    }

    fn owner_id(&self, login: &str) -> Result<UserId> {
        self.owners
            .id_by_login(login)?
            .ok_or_else(|| Error::NotFound(format!("user `{login}` not found")))
    }

    fn present(&self, s: Stored) -> Result<Repository> {
        let owner = self
            .owners
            .login_by_id(s.owner_id)?
            .ok_or_else(|| Error::Internal(format!("repository {} has no owner", s.id)))?;
        Ok(Repository {
            id: s.id,
            owner,
            name: s.name,
            default_branch: s.default_branch,
            created_at: s.created_at,
        })
    }

    /// Create the row and the bare repository, or neither.
    pub fn add(&self, name: &str, owner: Option<&str>) -> Result<Repository> {
        validate_slug("repository name", name)?;
        let owner = owner.unwrap_or(DEFAULT_OWNER);
        let owner_id = self.owner_id(owner)?;
        let id = self.db.with(|c| {
            let tx = c.transaction()?;
            tx.execute(
                "INSERT INTO repository_repos (owner_id, name) VALUES (?1, ?2)",
                params![owner_id, name],
            )
            .map_err(conflict_on_constraint(format!(
                "repository `{owner}/{name}` already exists"
            )))?;
            let id = tx.last_insert_rowid();
            let dir = self.dir(id);
            if let Err(e) = init_bare(&dir, DEFAULT_BRANCH) {
                let _ = fs::remove_dir_all(&dir);
                return Err(e); // the transaction rolls back
            }
            tx.commit()?;
            Ok(id)
        })?;
        self.get(id)
    }

    pub fn get(&self, id: RepoId) -> Result<Repository> {
        let stored = self
            .db
            .with(|c| {
                Ok(c.query_row(
                    &format!("SELECT {COLUMNS} FROM repository_repos WHERE id = ?1"),
                    [id],
                    from_row,
                )
                .optional()?)
            })?
            .ok_or_else(|| Error::NotFound(format!("repository {id} not found")))?;
        self.present(stored)
    }

    pub fn list(&self) -> Result<Vec<Repository>> {
        let stored = self.db.with(|c| {
            let mut stmt = c.prepare(&format!(
                "SELECT {COLUMNS} FROM repository_repos ORDER BY id"
            ))?;
            Ok(stmt
                .query_map([], from_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?)
        })?;
        stored.into_iter().map(|s| self.present(s)).collect()
    }

    /// Change metadata only. A new default branch also moves `HEAD` on disk,
    /// inside the transaction, so a git failure leaves the row unchanged.
    pub fn update(
        &self,
        id: RepoId,
        name: Option<&str>,
        owner: Option<&str>,
        default_branch: Option<&str>,
    ) -> Result<Repository> {
        if name.is_none() && owner.is_none() && default_branch.is_none() {
            return Err(Error::Invalid(
                "nothing to update: give a name, an owner or a default branch".into(),
            ));
        }
        if let Some(n) = name {
            validate_slug("repository name", n)?;
        }
        if let Some(b) = default_branch {
            validate_branch(b)?;
        }
        let owner_id = owner.map(|o| self.owner_id(o)).transpose()?;
        self.db.with(|c| {
            let tx = c.transaction()?;
            let n = tx
                .execute(
                    "UPDATE repository_repos SET
                        name = COALESCE(?2, name),
                        owner_id = COALESCE(?3, owner_id),
                        default_branch = COALESCE(?4, default_branch)
                     WHERE id = ?1",
                    params![id, name, owner_id, default_branch],
                )
                .map_err(conflict_on_constraint(
                    "a repository with this owner and name already exists",
                ))?;
            if n == 0 {
                return Err(Error::NotFound(format!("repository {id} not found")));
            }
            if let Some(b) = default_branch {
                set_head(&self.dir(id), b)?;
            }
            tx.commit()?;
            Ok(())
        })?;
        self.get(id)
    }

    /// The row goes first, so the repository is gone for clients at once.
    /// If the directory cannot be deleted, the error says so and [`Self::reconcile`] reports it.
    pub fn remove(&self, id: RepoId) -> Result<()> {
        let n = self
            .db
            .with(|c| Ok(c.execute("DELETE FROM repository_repos WHERE id = ?1", [id])?))?;
        if n == 0 {
            return Err(Error::NotFound(format!("repository {id} not found")));
        }
        match fs::remove_dir_all(self.dir(id)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(Error::Internal(format!(
                "repository {id} removed, but its directory could not be deleted: {e}"
            ))),
            _ => Ok(()),
        }
    }

    /// Compare rows and directories. Reports differences, never deletes or creates anything.
    pub fn reconcile(&self) -> Result<Vec<String>> {
        let ids: Vec<RepoId> = self.db.with(|c| {
            let mut stmt = c.prepare("SELECT id FROM repository_repos")?;
            Ok(stmt
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?)
        })?;
        let mut issues = Vec::new();
        for id in &ids {
            if !self.dir(*id).is_dir() {
                issues.push(format!("repository {id}: directory is missing"));
            }
        }
        for entry in fs::read_dir(&self.repos_dir)? {
            let path = entry?.path();
            let known = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".git"))
                .and_then(|n| n.parse::<RepoId>().ok())
                .is_some_and(|id| ids.contains(&id));
            if !known {
                issues.push(format!("{}: no repository row", path.display()));
            }
        }
        Ok(issues)
    }
}

impl RepoLocator for RepositoryService {
    fn locate(&self, owner: &str, name: &str) -> Result<Option<PathBuf>> {
        let Some(owner_id) = self.owners.id_by_login(owner)? else {
            return Ok(None);
        };
        let id: Option<RepoId> = self.db.with(|c| {
            Ok(c.query_row(
                "SELECT id FROM repository_repos WHERE owner_id = ?1 AND name = ?2",
                params![owner_id, name],
                |r| r.get(0),
            )
            .optional()?)
        })?;
        Ok(id.map(|id| self.dir(id)))
    }
}

fn init_bare(dir: &std::path::Path, branch: &str) -> Result<()> {
    // No templates: sample hooks are not needed and no hook may run on this server.
    git::run(
        git::command()
            .args(["init", "--bare", "--quiet", "--template="])
            .arg(dir),
    )?;
    set_head(dir, branch)
}

fn set_head(dir: &std::path::Path, branch: &str) -> Result<()> {
    git::run(git::command().arg("-C").arg(dir).args([
        "symbolic-ref",
        "HEAD",
        &format!("refs/heads/{branch}"),
    ]))?;
    Ok(())
}

/// Stricter than git: letters, digits and `._/-`, no leading `-` `.` `/`, no `..` `//`,
/// no trailing `/` `.` or `.lock`.
fn validate_branch(b: &str) -> Result<()> {
    let ok = (1..=200).contains(&b.len())
        && b.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._/-".contains(&c))
        && !b.starts_with(['-', '.', '/'])
        && !b.ends_with(['/', '.'])
        && !b.ends_with(".lock")
        && !b.contains("..")
        && !b.contains("//");
    if ok {
        Ok(())
    } else {
        Err(Error::Invalid(format!("branch name `{b}` is invalid")))
    }
}

fn opt<'a>(a: &'a ArgMatches, key: &str) -> Option<&'a str> {
    a.get_one::<String>(key).map(String::as_str)
}

/// CLI definition, built before any data is opened.
pub fn command() -> Command {
    let id = || {
        Arg::new("id")
            .required(true)
            .value_parser(value_parser!(i64))
    };
    kernel::command("repository", "Manage repositories")
        .subcommand(
            Command::new("add")
                .about("Create a repository")
                .arg(Arg::new("name").required(true))
                .arg(
                    Arg::new("owner")
                        .long("owner")
                        .value_name("LOGIN")
                        .help("Owner login [default: default]"),
                ),
        )
        .subcommand(Command::new("get").about("Show a repository").arg(id()))
        .subcommand(Command::new("list").about("List repositories"))
        .subcommand(
            Command::new("update")
                .about("Change a repository")
                .arg(id())
                .arg(Arg::new("name").long("name"))
                .arg(Arg::new("owner").long("owner").value_name("LOGIN"))
                .arg(
                    Arg::new("default-branch")
                        .long("default-branch")
                        .value_name("BRANCH"),
                ),
        )
        .subcommand(
            Command::new("remove")
                .about("Delete a repository")
                .arg(id()),
        )
}

impl Domain for RepositoryService {
    fn name(&self) -> &'static str {
        "repository"
    }

    fn migrations(&self) -> &'static [&'static str] {
        MIGRATIONS
    }

    fn run(&self, m: &ArgMatches) -> Result<String> {
        let json = m.get_flag("json");
        match m.subcommand() {
            Some(("add", a)) => kernel::one(
                json,
                &self.add(a.get_one::<String>("name").unwrap(), opt(a, "owner"))?,
            ),
            Some(("get", a)) => kernel::one(json, &self.get(*a.get_one("id").unwrap())?),
            Some(("list", _)) => kernel::many(json, &self.list()?),
            Some(("update", a)) => kernel::one(
                json,
                &self.update(
                    *a.get_one("id").unwrap(),
                    opt(a, "name"),
                    opt(a, "owner"),
                    opt(a, "default-branch"),
                )?,
            ),
            Some(("remove", a)) => {
                let id = *a.get_one("id").unwrap();
                self.remove(id)?;
                kernel::removed(json, id)
            }
            _ => unreachable!("subcommand_required"),
        }
    }

    fn routes(&self) -> Router {
        Router::new()
            .route("/api/repository", get(list).post(add))
            .route(
                "/api/repository/{id}",
                get(get_one).put(update).delete(remove),
            )
            .with_state(self.clone())
    }
}

type State_ = State<RepositoryService>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewRepository {
    name: String,
    owner: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateRepository {
    name: Option<String>,
    owner: Option<String>,
    default_branch: Option<String>,
}

async fn add(
    State(s): State_,
    Json(b): Json<NewRepository>,
) -> Result<(StatusCode, Json<Repository>)> {
    let repo = blocking(move || s.add(&b.name, b.owner.as_deref())).await?;
    Ok((StatusCode::CREATED, Json(repo)))
}

async fn list(State(s): State_) -> Result<Json<Vec<Repository>>> {
    Ok(Json(blocking(move || s.list()).await?))
}

async fn get_one(State(s): State_, Path(id): Path<RepoId>) -> Result<Json<Repository>> {
    Ok(Json(blocking(move || s.get(id)).await?))
}

async fn update(
    State(s): State_,
    Path(id): Path<RepoId>,
    Json(b): Json<UpdateRepository>,
) -> Result<Json<Repository>> {
    let repo = blocking(move || {
        s.update(
            id,
            b.name.as_deref(),
            b.owner.as_deref(),
            b.default_branch.as_deref(),
        )
    })
    .await?;
    Ok(Json(repo))
}

async fn remove(State(s): State_, Path(id): Path<RepoId>) -> Result<StatusCode> {
    blocking(move || s.remove(id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

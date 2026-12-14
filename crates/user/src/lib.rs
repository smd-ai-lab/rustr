//! Domain `user`: logins that own repositories.
//!
//! `default` is a built-in user (id 1). It owns repositories created without `--owner`.

use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::get,
};
use clap::{Arg, ArgMatches, Command, value_parser};
use kernel::{
    Db, Domain, Error, OwnerLookup, Result, Row, UserId, blocking, conflict_on_constraint,
    validate_slug,
};
use rusqlite::{OptionalExtension, Row as SqlRow, params};
use serde::{Deserialize, Serialize};

const DEFAULT_USER_ID: UserId = 1;
const RESERVED_LOGIN: &str = "api"; // first path segment of the HTTP API

const MIGRATIONS: &[&str] = &["
    CREATE TABLE user_users (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        login TEXT NOT NULL UNIQUE,
        created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    );
    INSERT INTO user_users (id, login) VALUES (1, 'default');
"];

#[derive(Debug, Serialize)]
pub struct User {
    pub id: UserId,
    pub login: String,
    pub created_at: String,
}

impl Row for User {
    fn text(&self) -> String {
        format!("{}\t{}\t{}", self.id, self.login, self.created_at)
    }
}

fn from_row(r: &SqlRow) -> rusqlite::Result<User> {
    Ok(User {
        id: r.get(0)?,
        login: r.get(1)?,
        created_at: r.get(2)?,
    })
}

#[derive(Clone)]
pub struct UserService {
    db: Db,
}

impl UserService {
    pub fn new(db: Db) -> Self {
        UserService { db }
    }

    fn validate_login(login: &str) -> Result<()> {
        validate_slug("login", login)?;
        if login == RESERVED_LOGIN {
            return Err(Error::Invalid(format!("login `{login}` is reserved")));
        }
        Ok(())
    }

    pub fn add(&self, login: &str) -> Result<User> {
        Self::validate_login(login)?;
        let id = self.db.with(|c| {
            c.execute("INSERT INTO user_users (login) VALUES (?1)", [login])
                .map_err(conflict_on_constraint(format!(
                    "login `{login}` already exists"
                )))?;
            Ok(c.last_insert_rowid())
        })?;
        self.get(id)
    }

    pub fn get(&self, id: UserId) -> Result<User> {
        self.db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT id, login, created_at FROM user_users WHERE id = ?1",
                    [id],
                    from_row,
                )
                .optional()?)
            })?
            .ok_or_else(|| Error::NotFound(format!("user {id} not found")))
    }

    pub fn list(&self) -> Result<Vec<User>> {
        self.db.with(|c| {
            let mut stmt = c.prepare("SELECT id, login, created_at FROM user_users ORDER BY id")?;
            Ok(stmt
                .query_map([], from_row)?
                .collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn update(&self, id: UserId, login: &str) -> Result<User> {
        Self::reject_default(id)?;
        Self::validate_login(login)?;
        let n = self.db.with(|c| {
            c.execute(
                "UPDATE user_users SET login = ?2 WHERE id = ?1",
                params![id, login],
            )
            .map_err(conflict_on_constraint(format!(
                "login `{login}` already exists"
            )))
        })?;
        if n == 0 {
            return Err(Error::NotFound(format!("user {id} not found")));
        }
        self.get(id)
    }

    pub fn remove(&self, id: UserId) -> Result<()> {
        Self::reject_default(id)?;
        let n = self.db.with(|c| {
            c.execute("DELETE FROM user_users WHERE id = ?1", [id])
                .map_err(conflict_on_constraint(format!(
                    "user {id} still owns repositories"
                )))
        })?;
        if n == 0 {
            return Err(Error::NotFound(format!("user {id} not found")));
        }
        Ok(())
    }

    fn reject_default(id: UserId) -> Result<()> {
        if id == DEFAULT_USER_ID {
            Err(Error::Invalid("the default user is built in".into()))
        } else {
            Ok(())
        }
    }
}

impl OwnerLookup for UserService {
    fn id_by_login(&self, login: &str) -> Result<Option<UserId>> {
        self.db.with(|c| {
            Ok(
                c.query_row("SELECT id FROM user_users WHERE login = ?1", [login], |r| {
                    r.get(0)
                })
                .optional()?,
            )
        })
    }

    fn login_by_id(&self, id: UserId) -> Result<Option<String>> {
        self.db.with(|c| {
            Ok(
                c.query_row("SELECT login FROM user_users WHERE id = ?1", [id], |r| {
                    r.get(0)
                })
                .optional()?,
            )
        })
    }
}

/// CLI definition, built before any data is opened.
pub fn command() -> Command {
    let id = || {
        Arg::new("id")
            .required(true)
            .value_parser(value_parser!(i64))
    };
    kernel::command("user", "Manage users")
        .subcommand(
            Command::new("add")
                .about("Create a user")
                .arg(Arg::new("login").required(true)),
        )
        .subcommand(Command::new("get").about("Show a user").arg(id()))
        .subcommand(Command::new("list").about("List users"))
        .subcommand(
            Command::new("update")
                .about("Change a user")
                .arg(id())
                .arg(Arg::new("login").long("login").required(true)),
        )
        .subcommand(Command::new("remove").about("Delete a user").arg(id()))
}

impl Domain for UserService {
    fn name(&self) -> &'static str {
        "user"
    }

    fn migrations(&self) -> &'static [&'static str] {
        MIGRATIONS
    }

    fn run(&self, m: &ArgMatches) -> Result<String> {
        let json = m.get_flag("json");
        match m.subcommand() {
            Some(("add", a)) => {
                kernel::one(json, &self.add(a.get_one::<String>("login").unwrap())?)
            }
            Some(("get", a)) => kernel::one(json, &self.get(*a.get_one("id").unwrap())?),
            Some(("list", _)) => kernel::many(json, &self.list()?),
            Some(("update", a)) => kernel::one(
                json,
                &self.update(
                    *a.get_one("id").unwrap(),
                    a.get_one::<String>("login").unwrap(),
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
            .route("/api/user", get(list).post(add))
            .route("/api/user/{id}", get(get_one).put(update).delete(remove))
            .with_state(self.clone())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Login {
    login: String,
}

async fn add(
    State(s): State<UserService>,
    Json(b): Json<Login>,
) -> Result<(StatusCode, Json<User>)> {
    Ok((
        StatusCode::CREATED,
        Json(blocking(move || s.add(&b.login)).await?),
    ))
}

async fn list(State(s): State<UserService>) -> Result<Json<Vec<User>>> {
    Ok(Json(blocking(move || s.list()).await?))
}

async fn get_one(State(s): State<UserService>, Path(id): Path<UserId>) -> Result<Json<User>> {
    Ok(Json(blocking(move || s.get(id)).await?))
}

async fn update(
    State(s): State<UserService>,
    Path(id): Path<UserId>,
    Json(b): Json<Login>,
) -> Result<Json<User>> {
    Ok(Json(blocking(move || s.update(id, &b.login)).await?))
}

async fn remove(State(s): State<UserService>, Path(id): Path<UserId>) -> Result<StatusCode> {
    blocking(move || s.remove(id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

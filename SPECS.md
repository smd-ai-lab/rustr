# RustR specifications

**version 0.0.0**

**Goal:** Basic git repository

> Status: on discussion

## Vocabulary

- **domain**: a functional area (`user`, `repository`, later `commit`, `team`...). A domain is a Rust crate with one owner (human or agent), its own tests and its own migrations.
- **triage**: the `rustr` binary. It parses the command line or the HTTP path and dispatches to a domain.
- **agent**: an AI coding worker that builds RustR (development time only).

A domain is a crate and an ownership boundary, not an OS process. Dispatch is in-process. The only subprocess is `git`.

## Acceptance scenario (the one thing v0.0.0 must do)

Run against a fresh data directory, with the real `git` CLI as the oracle:

1. `rustr serve` starts.
2. `rustr user add smetairie`
3. `rustr repository add test --owner smetairie`
4. `git clone http://localhost:<port>/smetairie/test.git` (empty repo, no error)
5. `git add && git commit && git push`
6. A second `git clone` returns a byte-identical history.
7. `rustr repository list` and `GET /api/repository` show the repo.
8. `rustr repository remove <ID>` deletes it, and a clone then fails with 404.

This scenario is an automated integration test. v0.0.0 is done when it passes.

v0.0.0 also records a baseline (not pass/fail) in `bench/baseline.txt`: clone and push time of a small repo, idle memory. Run it with `cargo test --release -p rustr --test baseline -- --ignored --nocapture`. Without it, "new versions must not be slower" has nothing to compare to (see Implementation Details 2).

## List of Features

### 1. Main RustR program

**Implements:** main program `rustr`

1. rustr main CLI program, it's the triage: `rustr OPTIONS`
- `OPTIONS` are `version` and `help`
- `rustr serve [--listen ADDR]` starts the HTTP server (API and git). Default `127.0.0.1:8080`.
- `--data-dir DIR` (env `RUSTR_DATA_DIR`, default `./rustr-data`) holds the database and the repositories. It applies to every command.

2. sub commands for the CLI: `rustr <domain> COMMANDS [COMMANDS_OPTIONS COMMANDS_OPTIONS ...]`

A sub command is called a `domain`

**Implements:** an API Restful for manipulating a `<domain>`: here user and repo
- /api/user
- /api/repository
- a sub CLI for all `COMMANDS`
- `COMMANDS` are `add`, `get <ID>`, `update <ID>`, `list`, `remove <ID>`
- `COMMANDS_OPTIONS` for this version only: `--json` (all commands). Command arguments (like `--owner`) are listed in the table below, they are not options.

Mapping, so that CLI and API share one implementation per domain:

| CLI | HTTP | Meaning |
|---|---|---|
| `rustr user add <login>` | `POST /api/user` | create |
| `rustr user get <ID>` | `GET /api/user/{id}` | read one |
| `rustr user list` | `GET /api/user` | read all |
| `rustr user update <ID> --login <new>` | `PUT /api/user/{id}` | update |
| `rustr user remove <ID>` | `DELETE /api/user/{id}` | delete |
| `rustr repository add <name> [--owner <login>]` | `POST /api/repository` | create, owner defaults to `default` |
| `rustr repository get <ID>` | `GET /api/repository/{id}` | read one |
| `rustr repository list` | `GET /api/repository` | read all |
| `rustr repository update <ID> [--name <new>] [--owner <login>] [--default-branch <b>]` | `PUT /api/repository/{id}` | update |
| `rustr repository remove <ID>` | `DELETE /api/repository/{id}` | delete |

Output is human text by default and JSON with `--json`.

`update` changes metadata only. With an id-based disk path (see Storage), rename user, rename repo and move repo need no disk move.

**Implements:** sub program called by `rustr` for user and repository

Data model (v0.0.0):

- `user`: `id`, `login` (unique, `[a-z0-9_-]`, 1 to 64 characters, `api` is reserved), `created_at`
- `repository`: `id`, `owner_id` (user id), `name` (same characters as `login`), `default_branch` (default `main`), `created_at`. Unique on (`owner_id`, `name`). Clone path: `/{owner login}/{name}.git`, resolved through the database.

The `default` owner is a built-in user, so `default/test.git` from the README works without creating a user. It is a row seeded by the first migration, it cannot be updated or removed. Nobody can create a second `default`.

### 2. Host a remote git repository

Git server.

**Implements:** necessary commands for git client (version?)
- Transport: git smart HTTP only (`info/refs`, `git-upload-pack`, `git-receive-pack`). SSH (`git@localhost:...` in the README) is out of scope for v0.0.0.
- Engine: spawn the system `git` (`upload-pack` and `receive-pack` with `--stateless-rpc`), streaming bodies. No pack parsing in Rust.
- Server git version: 2.32 or later. Below 2.32 the operator's `~/.gitconfig` leaks into the spawned git. The minimum is checked at startup (`rustr serve`) and reported by `rustr version`.
- Client git: any version works. Protocol v2 (git 2.26 or later) is used when the client has it. Clone of an empty repository picks the repository's default branch with a client 2.31 or later.
- Run `rustr serve` and the CLI as the same system user. Since git 2.35.2, git refuses repositories owned by another user.
- Storage: bare repositories under `<data-dir>/repos/<repo id>.git`. The filesystem is the source of truth for refs. The database holds metadata only.
- Creating a repository runs `git init --bare`. Removing one deletes the directory. A startup check reconciles database rows and directories.
- Authentication: none in v0.0.0. The server binds to `127.0.0.1` by default and refuses to bind elsewhere unless `--listen` is given explicitly. Tokens come in the next version.
- Without auth, any local process or web page can call `DELETE /api/repository/{id}`. Two cheap guards: reject a `Host` header that is not the bind address or `localhost` (DNS rebinding), and require `Content-Type: application/json` on API writes (cross-site form posts).

### 3. Container image

**Implements:** a `Dockerfile` that builds `rustr` and runs it with a recent `git`.
- Multi-stage build. Runtime image: Debian slim with the system `git`, same Debian release as the build stage.
- Runs as one non-root user. The data directory is the volume `/data` (`RUSTR_DATA_DIR`).
- The server listens on `0.0.0.0:8080` inside the container. There is no authentication: publish the port on localhost only, or put an authenticating reverse proxy in front.
- `STOPSIGNAL SIGINT`, because the server shuts down gracefully on SIGINT only.

## Architecture
- one binary, one process (`rustr serve`), one data directory
- async runtime: `tokio`, HTTP: `axum` (the git smart HTTP path needs streaming request and response bodies)
- git server: spawned system `git`, see above
- database for `domains`: one SQLite file (`<data-dir>/rustr.db`), single node, one transaction domain shared by all domains. Each domain owns its tables and migrations (table prefix per domain)
- the CLI and the server share the domain crates (one binary)
- workspace layout:

```
crates/
  kernel/        shared types, error, db handle (human-owned, small)
  user/          domain: model, store, service, CLI args, HTTP routes
  repository/    domain: same shape, plus git init/remove
  githttp/       smart HTTP bridge to spawned git
  rustr/         the binary: CLI parsing and triage
```

- a domain exposes its CLI definition (`command()`) and implements the kernel `Domain` trait (migrations, CLI run, HTTP routes). The triage only knows that list.
- a domain calls another domain only through a small trait defined in the kernel (for example `repository` asks `user` whether an owner exists). Never through the other domain's internals.

## Non-goals

- no rbac
- no web ui (`rustr ui`)
- no CI/CD
- no SSH transport
- no authentication or tokens (next version)
- no high availability, single node
- no runtime LLM agents

## Implementation Details

1. **Domain boundary:** in-process crates
2. **"Fast":** benchmark will done later, baseline will be set, and new version coming must not be slow than older ones
3. **Auth:** "no auth, localhost only" for v0.0.0?
4. **Next 15 features as verbs** rename a user, git fork, open a merge request, new branch, delete branch, move a repository, rename one, ... 

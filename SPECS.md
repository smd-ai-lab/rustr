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
3. `rustr repository add default/test --owner smetairie`
4. `git clone http://localhost:<port>/default/test.git` (empty repo, no error)
5. `git add && git commit && git push`
6. A second `git clone` returns a byte-identical history.
7. `rustr repository list` and `GET /api/repository` show the repo.
8. `rustr repository remove <ID>` deletes it, and a clone then fails with 404.

This scenario is an automated integration test. v0.0.0 is done when it passes.

## List of Features

### 1. Main RustR program

**Implements:** main program `rustr`

1. rustr main CLI program, it's the triage: `rustr OPTIONS`
- `OPTIONS` are `version` and `help`
- `rustr serve` starts the HTTP server (API and git).

1. sub commands for the CLI: `rustr <domain> COMMANDS [COMMANDS_OPTIONS COMMANDS_OPTIONS ...]`

A sub command is called a `domain`

**Implements:** an API Restful for manipulating a `<domain>`: here user and repo
- /api/user
- /api/repository
- a sub CLI for all `COMMANDS`
- `COMMANDS` are `get <ID>`, `update`, `list`, `remove <ID>`
- `COMANDS_OPTIONS` for this version only: `--json`

Mapping, so that CLI and API share one implementation per domain:

| CLI | HTTP | Meaning |
|---|---|---|
| `rustr user add <login>` | `POST /api/user` | create |
| `rustr user get <ID>` | `GET /api/user/{id}` | read one |
| `rustr user list` | `GET /api/user` | read all |
| `rustr user update <ID> ...` | `PUT /api/user/{id}` | update |
| `rustr user remove <ID>` | `DELETE /api/user/{id}` | delete |

Same shape for `repository`. `add`, `update`. Output is human text by default and JSON with `--json`.

**Implements:** sub program called by `rustr` for user and repository

Data model (v0.0.0):

- `user`: `id`, `login` (unique, `[a-z0-9_-]`), `created_at`
- `repository`: `id`, `owner` (a user login, or `default`), `name`, `default_branch`, `created_at`. Unique on (`owner`, `name`). Clone path: `/{owner}/{name}.git`.

The `default` owner is a built-in namespace, so `default/test.git` from the README works without creating a user.

### 2. Host a remote git repository

Git server.

**Implements:** necessary commands for git client (version?)
- Transport: git smart HTTP only (`info/refs`, `git-upload-pack`, `git-receive-pack`). SSH (`git@localhost:...` in the README) is out of scope for v0.0.0.
- Engine: spawn the system `git` (`upload-pack` and `receive-pack` with `--stateless-rpc`), streaming bodies. No pack parsing in Rust.
- Client and server git version: protocol v2 capable (git 2.26 or later). The exact minimum is checked at startup and reported by `rustr version`.
- Storage: bare repositories under `<data-dir>/repos/<owner>/<name>.git`. The filesystem is the source of truth for refs. The database holds metadata only.
- Creating a repository runs `git init --bare`. Removing one deletes the directory. A startup check reconciles database rows and directories.
- Authentication: none in v0.0.0. The server binds to `127.0.0.1` by default and refuses to bind elsewhere unless `--listen` is given explicitly. Tokens come in the next version.

## Architecture
- one binary, one process (`rustr serve`), one data directory
- async runtime: `tokio`, HTTP: `axum` (the git smart HTTP path needs streaming request and response bodies)
- git server: spawned system `git`, see above
- database for `domains`: one SQLite file (`<data-dir>/rustr.db`), single node, one transaction domain shared by all domains. Each domain owns its tables and migrations (table prefix per domain)
- `ruster`: One binary, the CLI and the server share the domain crates
- workspace layout:

```
crates/
  kernel/        shared types, error, db handle (human-owned, small)
  user/          domain: model, store, service, CLI args, HTTP routes
  repository/    domain: same shape, plus git init/remove
  githttp/       smart HTTP bridge to spawned git
  rustr/         the binary: CLI parsing and triage
```

- a domain exposes one registration function (CLI subcommand + HTTP routes + migrations). The triage only knows that list.
**EXPLAINED** - a domain calls another domain only through a small trait defined in the kernel (for example `repository` asks `user` whether an owner exists). Never through the other domain's internals.

## Non-goals

- no rbac
- no web ui (`ruster ui`)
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

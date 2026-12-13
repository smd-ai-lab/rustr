# RustR specifications

**version 0.0.0**

**Goal:** Basic git repository

## List of Features

### 1. Main RustR program

**Implements:** main program `rustr`

1. rustr main CLI program, it's the triage: `rustr OPTIONS`
- `OPTIONS` are `version` and `help`

2. sub commands for the CLI: `rustr <domain> COMMANDS`

A sub command is called a `domain`

**Implements:** an API Restful for manipulating a `<domain>`: here user and repo
- /api/user
- /api/repository
- a sub CLI for all `COMMANDS`
- `COMMANDS` are `get <ID>`, `set`, `list`, `remove <ID>`

**Implements:** sub program called by `rustr` for user and repository

#TODO
- ruster-use , separated program , sub program in main ?


### 2. Host a remote git repository

Git server.

**Implements:** necessary commands for git client (version?)
-  git command

## Architecture

#TODO

- use tokio for api ?
- git server ?
- database for `domains` ?


## Non-goals

- no rbac
- no web ui

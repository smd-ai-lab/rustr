# RustR

RustR is a Git with CICD features freely inspired by Gitlab

1. Serves web ui: rustr ui
2. Serves api: rustr serve
3. other features: 

```bash
# examples of commands:
rustr repository list
rustr user add "smetairie"

# for a client , a regular git clone
git clone http://localhost:8080/default/test.git

# for a client, support regular git commands
git add | commit | push
```

## Build, run, test

Needs Rust and `git` 2.32 or later. Run `rustr serve` and the CLI as the same system user, git refuses repositories owned by someone else.

```bash
cargo build                  # binary: target/debug/rustr
cargo test                   # unit tests and the acceptance scenario (about 1 s)
```

Try it by hand:

```bash
alias r='./target/debug/rustr --data-dir /tmp/rustr-demo'

r user add smetairie
r repository add test --owner smetairie
r serve                      # terminal 1, listens on 127.0.0.1:8080, no authentication

# terminal 2
git clone http://localhost:8080/smetairie/test.git /tmp/c1
cd /tmp/c1 && git checkout -B main
echo hi > README && git add . && git commit -m first && git push origin main

r repository list            # add --json for JSON
curl http://localhost:8080/api/repository
r repository remove 1        # a clone then fails with 404
```

Delete `/tmp/rustr-demo` to start fresh. If port 8080 is taken, use `r serve --listen 127.0.0.1:0` and read the port it prints.

Benchmark (not part of `cargo test`), results are kept in `bench/baseline.txt`:

```bash
cargo test --release -p rustr --test baseline -- --ignored --nocapture
```

## Docker

The image holds the `rustr` binary and a recent `git`. Data lives in the volume `/data`.

```bash
docker build -t rustr .

# Publish on localhost only: there is no authentication.
docker run -d --name rustr -p 127.0.0.1:8080:8080 -v rustr-data:/data rustr

# the CLI runs inside the container, as the same user as the server
docker exec rustr rustr user add smetairie
docker exec rustr rustr repository add test --owner smetairie

git clone http://localhost:8080/smetairie/test.git
```

Update: `docker build` or pull the new image, `docker rm -f rustr`, then `docker run` again with the same volume.

## Specification Overview

see `SPECS.md` files


## How Agents or Humans develop

see `AGENTS.md`


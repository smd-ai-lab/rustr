//! SPECS.md, "Acceptance scenario". The real `rustr` binary and the real `git` CLI are the oracle.

mod common;

use std::fs;

use common::*;
use tempfile::TempDir;

// ---- tests -----------------------------------------------------------------------------

#[test]
fn acceptance_scenario() {
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    let work = tmp.path().join("work");
    fs::create_dir(&work).unwrap();

    // 1. rustr serve starts
    let server = Server::start(&data);
    let clone_url = format!("{}/smetairie/test.git", server.url());

    // 2. user add, 3. repository add
    rustr_ok(&data, &["user", "add", "smetairie"]);
    let added = rustr_ok(
        &data,
        &[
            "repository",
            "add",
            "test",
            "--owner",
            "smetairie",
            "--json",
        ],
    );
    let id = serde_json::from_str::<serde_json::Value>(&added).unwrap()["id"]
        .as_i64()
        .unwrap();
    assert!(
        data.join(format!("repos/{id}.git/HEAD")).is_file(),
        "bare repository on disk"
    );

    // 4. clone of the empty repository
    git_ok(&work, &["clone", &clone_url, "c1"]);
    let c1 = work.join("c1");

    // 5. commit and push (a 3 MB file, so the push body is streamed)
    fs::write(c1.join("README"), "hello\n").unwrap();
    fs::write(c1.join("big.bin"), incompressible(3 * 1024 * 1024)).unwrap();
    git_ok(&c1, &["checkout", "-B", "main"]);
    git_ok(&c1, &["add", "."]);
    git_ok(&c1, &["commit", "-m", "first"]);
    git_ok(&c1, &["push", "origin", "main"]);

    // 6. a second clone has the same history and the same bytes, with protocol v2 and with v0
    git_ok(&work, &["clone", &clone_url, "c2"]);
    git_ok(
        &work,
        &["-c", "protocol.version=0", "clone", &clone_url, "c3"],
    );
    for c in ["c2", "c3"] {
        let dir = work.join(c);
        assert_eq!(
            git_ok(&dir, &["rev-list", "--all"]),
            git_ok(&c1, &["rev-list", "--all"])
        );
        assert_eq!(
            git_ok(&dir, &["rev-parse", "HEAD"]),
            git_ok(&c1, &["rev-parse", "HEAD"])
        );
        assert_eq!(
            fs::read(dir.join("big.bin")).unwrap(),
            fs::read(c1.join("big.bin")).unwrap()
        );
        git_ok(&dir, &["fsck"]);
    }

    // a second push on top, fetched incrementally
    fs::write(c1.join("README"), "hello again\n").unwrap();
    git_ok(&c1, &["commit", "-am", "second"]);
    git_ok(&c1, &["push", "origin", "main"]);
    git_ok(&work.join("c2"), &["pull", "--ff-only"]);
    assert_eq!(
        git_ok(&work.join("c2"), &["rev-parse", "HEAD"]),
        git_ok(&c1, &["rev-parse", "HEAD"])
    );

    // 7. repository list and GET /api/repository
    assert!(rustr_ok(&data, &["repository", "list"]).contains("smetairie/test"));
    let (status, body) = http(server.port, "GET", "/api/repository", &[], "");
    assert_eq!(status, 200);
    assert!(
        body.contains(r#""owner":"smetairie""#) && body.contains(r#""name":"test""#),
        "{body}"
    );

    // 8. repository remove: the clone now fails with 404
    rustr_ok(&data, &["repository", "remove", &id.to_string()]);
    assert!(
        !data.join(format!("repos/{id}.git")).exists(),
        "directory deleted"
    );
    assert!(!git(&work, &["clone", &clone_url, "c4"]).status.success());
    let (status, _) = http(
        server.port,
        "GET",
        "/smetairie/test.git/info/refs?service=git-upload-pack",
        &[],
        "",
    );
    assert_eq!(status, 404);
}

#[test]
fn http_api_and_guards() {
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    let server = Server::start(&data);
    let p = server.port;

    // create, read, update, conflict, delete
    let (s, b) = http(p, "POST", "/api/user", &[JSON], r#"{"login":"alice"}"#);
    assert_eq!(s, 201, "{b}");
    let (s, _) = http(p, "POST", "/api/user", &[JSON], r#"{"login":"alice"}"#);
    assert_eq!(s, 409);
    let (s, _) = http(p, "POST", "/api/user", &[JSON], r#"{"login":"Not Valid"}"#);
    assert_eq!(s, 400);
    let (s, b) = http(
        p,
        "POST",
        "/api/repository",
        &[JSON],
        r#"{"name":"r1","owner":"alice"}"#,
    );
    assert_eq!(s, 201, "{b}");
    let (s, b) = http(
        p,
        "PUT",
        "/api/repository/1",
        &[JSON],
        r#"{"name":"r2","default_branch":"dev"}"#,
    );
    assert_eq!(s, 200, "{b}");
    assert!(
        b.contains(r#""name":"r2""#) && b.contains(r#""default_branch":"dev""#),
        "{b}"
    );
    assert_eq!(http(p, "GET", "/api/repository/99", &[], "").0, 404);
    // a user that owns a repository cannot be deleted
    assert_eq!(http(p, "DELETE", "/api/user/2", &[], "").0, 409);
    assert_eq!(http(p, "DELETE", "/api/repository/1", &[], "").0, 204);
    assert_eq!(http(p, "DELETE", "/api/user/2", &[], "").0, 204);
    // the built-in user cannot be removed
    assert_eq!(http(p, "DELETE", "/api/user/1", &[], "").0, 400);

    // CLI and API share the same database
    assert!(rustr_ok(&data, &["user", "list"]).contains("default"));

    // writes need a JSON content type (no cross-site form posts)
    let (s, _) = http(
        p,
        "POST",
        "/api/user",
        &[("Content-Type", "text/plain")],
        r#"{"login":"eve"}"#,
    );
    assert_eq!(s, 415);

    // a foreign Host header is refused (DNS rebinding)
    let (s, _) = http(p, "GET", "/api/user", &[("Host", "evil.example")], "");
    assert_eq!(s, 403);
    let (s, _) = http(p, "GET", "/api/user", &[("Host", "localhost:1234")], "");
    assert_eq!(s, 200);

    // the dumb git protocol is not served, and an RPC needs its content type
    rustr_ok(&data, &["repository", "add", "g"]);
    assert_eq!(http(p, "GET", "/default/g.git/info/refs", &[], "").0, 403);
    assert_eq!(
        http(p, "POST", "/default/g.git/git-upload-pack", &[JSON], "x").0,
        415
    );
}

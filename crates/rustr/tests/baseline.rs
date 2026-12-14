//! Baseline for "new versions must not be slower" (SPECS.md, Implementation Details 2).
//!
//! Not part of `cargo test`. Run on a release build and keep the output in `bench/baseline.txt`:
//!
//! ```text
//! cargo test --release -p rustr --test baseline -- --ignored --nocapture
//! ```

mod common;

use std::{
    fs,
    process::Command,
    time::{Duration, Instant},
};

use common::*;
use tempfile::TempDir;

const RUNS: usize = 9;

fn median(mut v: Vec<Duration>) -> Duration {
    v.sort();
    v[v.len() / 2]
}

fn ms(d: Duration) -> String {
    format!("{:.1} ms", d.as_secs_f64() * 1000.0)
}

fn rss_mb(pid: u32) -> String {
    let out = Command::new("ps")
        .args(["-o", "rss=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    let kb: f64 = String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .unwrap_or(0.0);
    format!("{:.1} MB", kb / 1024.0)
}

fn timed<T>(f: impl FnOnce() -> T) -> (Duration, T) {
    let t = Instant::now();
    let v = f();
    (t.elapsed(), v)
}

#[test]
#[ignore = "benchmark, run on demand"]
fn baseline() {
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    let work = tmp.path().join("work");
    fs::create_dir(&work).unwrap();

    let server = Server::start(&data);
    std::thread::sleep(Duration::from_secs(1));
    println!("rustr {RUNS} runs, median");
    println!("idle rss at start        {}", rss_mb(server.pid()));

    let (d, _) = timed(|| rustr_ok(&data, &["user", "add", "bench"]));
    println!("cli user add             {}", ms(d));

    let mut empty_clone = Vec::new();
    for i in 0..RUNS {
        let name = format!("e{i}");
        rustr_ok(&data, &["repository", "add", &name, "--owner", "bench"]);
        let url = format!("{}/bench/{name}.git", server.url());
        let (d, _) = timed(|| git_ok(&work, &["clone", "--quiet", &url, &name]));
        empty_clone.push(d);
    }
    println!("clone empty repository   {}", ms(median(empty_clone)));

    // small repository: 1 MB that does not compress
    let mut push = Vec::new();
    let mut clone = Vec::new();
    for i in 0..RUNS {
        let name = format!("p{i}");
        rustr_ok(&data, &["repository", "add", &name, "--owner", "bench"]);
        let url = format!("{}/bench/{name}.git", server.url());
        git_ok(&work, &["clone", "--quiet", &url, &name]);
        let dir = work.join(&name);
        fs::write(dir.join("data.bin"), incompressible(1024 * 1024)).unwrap();
        git_ok(&dir, &["checkout", "-q", "-B", "main"]);
        git_ok(&dir, &["add", "."]);
        git_ok(&dir, &["commit", "-q", "-m", "bench"]);
        let (d, _) = timed(|| git_ok(&dir, &["push", "--quiet", "origin", "main"]));
        push.push(d);
        let copy = format!("{name}-copy");
        let (d, _) = timed(|| git_ok(&work, &["clone", "--quiet", &url, &copy]));
        clone.push(d);
    }
    println!("push 1 MB                {}", ms(median(push)));
    println!("clone 1 MB               {}", ms(median(clone)));

    let mut list = Vec::new();
    for _ in 0..RUNS {
        let (d, (status, _)) = timed(|| http(server.port, "GET", "/api/repository", &[], ""));
        assert_eq!(status, 200);
        list.push(d);
    }
    println!(
        "GET /api/repository      {} ({} repositories)",
        ms(median(list)),
        2 * RUNS
    );

    std::thread::sleep(Duration::from_secs(1));
    println!("idle rss after workload  {}", rss_mb(server.pid()));
}

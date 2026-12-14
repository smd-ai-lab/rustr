//! Git smart HTTP, served by the system `git` in stateless-rpc mode.
//!
//! ```text
//! GET  /{owner}/{name}.git/info/refs?service=git-upload-pack|git-receive-pack
//! POST /{owner}/{name}.git/git-upload-pack     (clone, fetch)
//! POST /{owner}/{name}.git/git-receive-pack    (push)
//! ```
//!
//! Request and response bodies are streamed. No pack is parsed here.

use std::{
    io,
    path::{Path, PathBuf},
    pin::Pin,
    process::Stdio,
    sync::Arc,
};

use async_compression::tokio::bufread::GzipDecoder;
use axum::{
    Router,
    body::Body,
    extract::{Path as UrlPath, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use futures::TryStreamExt;
use kernel::{Error, RepoLocator, Result, blocking};
use serde::Deserialize;
use tokio::{io::AsyncRead, process::Command};
use tokio_util::io::{ReaderStream, StreamReader};

#[derive(Clone, Copy)]
enum Service {
    UploadPack,
    ReceivePack,
}

impl Service {
    /// `git-upload-pack` in the URL, `upload-pack` for the git command.
    fn parse(s: &str) -> Option<Service> {
        match s {
            "git-upload-pack" => Some(Service::UploadPack),
            "git-receive-pack" => Some(Service::ReceivePack),
            _ => None,
        }
    }

    fn command(self) -> &'static str {
        match self {
            Service::UploadPack => "upload-pack",
            Service::ReceivePack => "receive-pack",
        }
    }
}

pub fn router(locator: Arc<dyn RepoLocator>) -> Router {
    Router::new()
        .route("/{owner}/{repo}/info/refs", get(info_refs))
        .route("/{owner}/{repo}/{service}", post(rpc))
        .with_state(locator)
}

type Locator = State<Arc<dyn RepoLocator>>;

/// `owner`, `repo.git` -> directory of the bare repository.
async fn resolve(locator: Arc<dyn RepoLocator>, owner: String, repo: String) -> Result<PathBuf> {
    let not_found = || Error::NotFound("repository not found".into());
    let name = repo.strip_suffix(".git").ok_or_else(not_found)?.to_string();
    blocking(move || locator.locate(&owner, &name))
        .await?
        .ok_or_else(not_found)
}

/// Value of the `Git-Protocol` header, if it is safe to hand to git (`version=2`).
fn protocol(headers: &HeaderMap) -> Option<String> {
    let v = headers.get("git-protocol")?.to_str().ok()?;
    let safe = v.len() <= 100
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"=:_.-".contains(&b));
    safe.then(|| v.to_string())
}

/// `git <service> --stateless-rpc [--advertise-refs] <dir>`
fn git(service: Service, advertise: bool, dir: &Path, protocol: Option<&str>) -> Command {
    let mut cmd = Command::from(kernel::git::command());
    cmd.arg(service.command()).arg("--stateless-rpc");
    if advertise {
        cmd.arg("--advertise-refs");
    }
    cmd.arg(dir);
    if let Some(p) = protocol {
        cmd.env("GIT_PROTOCOL", p);
    }
    cmd
}

#[derive(Deserialize)]
struct InfoRefsQuery {
    service: Option<String>,
}

fn no_cache(mut res: Response) -> Response {
    let h = res.headers_mut();
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache, max-age=0, must-revalidate"),
    );
    h.insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
    h.insert(
        header::EXPIRES,
        HeaderValue::from_static("Fri, 01 Jan 1980 00:00:00 GMT"),
    );
    res
}

async fn info_refs(
    State(locator): Locator,
    UrlPath((owner, repo)): UrlPath<(String, String)>,
    Query(q): Query<InfoRefsQuery>,
    headers: HeaderMap,
) -> std::result::Result<Response, Response> {
    let service = q
        .service
        .as_deref()
        .and_then(Service::parse)
        // Without `?service=` the client wants the dumb protocol, which is not supported.
        .ok_or_else(|| {
            (
                StatusCode::FORBIDDEN,
                "only the smart git protocol is supported",
            )
                .into_response()
        })?;
    let dir = resolve(locator, owner, repo)
        .await
        .map_err(IntoResponse::into_response)?;
    let proto = protocol(&headers);

    let out = git(service, true, &dir, proto.as_deref())
        .output()
        .await
        .map_err(|e| Error::Internal(format!("cannot run git: {e}")).into_response())?;
    if !out.status.success() {
        let msg = String::from_utf8_lossy(&out.stderr);
        return Err(
            Error::Internal(format!("git {} failed: {}", service.command(), msg.trim()))
                .into_response(),
        );
    }

    // Protocol v2 has no `# service=` preamble. Protocol v0 and v1 do.
    let mut body = Vec::new();
    if !proto.as_deref().is_some_and(|p| p.contains("version=2")) {
        let line = format!("# service=git-{}\n", service.command());
        body.extend_from_slice(format!("{:04x}{line}0000", line.len() + 4).as_bytes());
    }
    body.extend_from_slice(&out.stdout);

    let mut res = Response::new(Body::from(body));
    res.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&format!(
            "application/x-git-{}-advertisement",
            service.command()
        ))
        .unwrap(),
    );
    Ok(no_cache(res))
}

async fn rpc(
    State(locator): Locator,
    UrlPath((owner, repo, service)): UrlPath<(String, String, String)>,
    headers: HeaderMap,
    body: Body,
) -> std::result::Result<Response, Response> {
    let service = Service::parse(&service).ok_or_else(|| StatusCode::NOT_FOUND.into_response())?;
    let expected = format!("application/x-git-{}-request", service.command());
    if headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        != Some(expected.as_str())
    {
        return Err((
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            format!("content type must be {expected}"),
        )
            .into_response());
    }
    let dir = resolve(locator, owner, repo)
        .await
        .map_err(IntoResponse::into_response)?;

    let mut child = git(service, false, &dir, protocol(&headers).as_deref())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| Error::Internal(format!("cannot run git: {e}")).into_response())?;
    let mut stdin = child.stdin.take().expect("piped");
    let stdout = child.stdout.take().expect("piped");

    // Request body -> git stdin, while git stdout -> response body (no deadlock on big packs).
    let gzip = headers
        .get(header::CONTENT_ENCODING)
        .and_then(|v| v.to_str().ok())
        == Some("gzip");
    let reader = StreamReader::new(body.into_data_stream().map_err(io::Error::other));
    let mut reader: Pin<Box<dyn AsyncRead + Send>> = if gzip {
        Box::pin(GzipDecoder::new(reader))
    } else {
        Box::pin(reader)
    };
    tokio::spawn(async move {
        // On error (client gone, bad gzip) stdin is dropped and git ends.
        let _ = tokio::io::copy(&mut reader, &mut stdin).await;
    });

    // Reap the child and log its stderr when it fails.
    let name = service.command();
    tokio::spawn(async move {
        match child.wait_with_output().await {
            Ok(out) if !out.status.success() => tracing::warn!(
                "git {name} exited with {}: {}",
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            ),
            Err(e) => tracing::warn!("git {name} wait failed: {e}"),
            _ => {}
        }
    });

    let mut res = Response::new(Body::from_stream(ReaderStream::new(stdout)));
    res.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&format!("application/x-git-{name}-result")).unwrap(),
    );
    Ok(no_cache(res))
}

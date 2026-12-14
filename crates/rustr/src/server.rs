use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
};

use axum::{
    Router,
    extract::{Request, State},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use kernel::{Domain, RepoLocator, Result};

/// Serve every domain and git on `listen`. Prints the bound address on stdout.
pub async fn serve(
    listen: SocketAddr,
    domains: &[Arc<dyn Domain>],
    locator: Arc<dyn RepoLocator>,
) -> Result<()> {
    let mut app = Router::new();
    for d in domains {
        app = app.merge(d.routes());
    }
    let app = app
        .merge(githttp::router(locator))
        .layer(middleware::from_fn_with_state(
            Arc::new(Hosts::new(listen.ip())),
            host_guard,
        ));

    let listener = tokio::net::TcpListener::bind(listen).await?;
    println!("listening on http://{}", listener.local_addr()?);
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

/// `Host` values the server answers to. There is no authentication, so a web page must not
/// reach the server through DNS rebinding. Binding to an unspecified address (`0.0.0.0`)
/// is an explicit choice to be reachable by any name: no check then.
struct Hosts {
    any: bool,
    names: Vec<String>,
}

impl Hosts {
    fn new(listen: IpAddr) -> Self {
        Hosts {
            any: listen.is_unspecified(),
            names: ["localhost", "127.0.0.1", "::1"]
                .into_iter()
                .map(String::from)
                .chain([listen.to_string()])
                .collect(),
        }
    }

    fn permits(&self, host: Option<&str>) -> bool {
        self.any
            || host.is_some_and(|h| {
                self.names
                    .iter()
                    .any(|n| n.eq_ignore_ascii_case(strip_port(h)))
            })
    }
}

/// `localhost:8080` -> `localhost`, `[::1]:8080` -> `::1`
fn strip_port(host: &str) -> &str {
    match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(""),
        None => host.rsplit_once(':').map_or(host, |(name, _)| name),
    }
}

async fn host_guard(State(hosts): State<Arc<Hosts>>, req: Request, next: Next) -> Response {
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .or_else(|| req.uri().authority().map(|a| a.as_str()));
    if hosts.permits(host) {
        next.run(req).await
    } else {
        (StatusCode::FORBIDDEN, "forbidden host").into_response()
    }
}

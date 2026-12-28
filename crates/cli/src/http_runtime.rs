//! HTTP runtime for MCP serve: bind resolution, bearer auth, and streamable HTTP transport wiring.
//!
//! Builds the Axum router, optional bearer middleware, and streamable HTTP MCP transport used when
//! `frigg serve` runs as a loopback or remote HTTP service instead of stdio. Each invocation emits
//! a process-instance header. Clients of MCP versions with `initialize` have a session. When it is
//! missing, they get rmcp's 404 and a diagnostic reinitialization hint; this layer never revives
//! sessions or replays requests. Requests of later versions stand alone.

use std::error::Error;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use axum::Json;
use axum::Router;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::serve::ListenerExt;
use frigg::mcp::{FriggMcpServer, routing_stats};
use frigg::settings::RuntimeTransportKind;
use rmcp::transport::StreamableHttpServerConfig;
use serde::Serialize;
use tracing::{info, warn};

use crate::Cli;
use crate::cli_runtime::{CliOutput, OutputLevel, field};

#[derive(Debug, Clone)]
pub(super) struct HttpRuntimeConfig {
    pub bind_addr: SocketAddr,
    pub auth_token: Option<String>,
    pub allowed_authorities: Option<Vec<String>>,
}

#[derive(Clone)]
struct HttpAuthState {
    expected_bearer_header: Option<String>,
    allowed_authorities: Option<Vec<String>>,
}

impl HttpRuntimeConfig {
    pub(super) fn transport_kind(&self) -> RuntimeTransportKind {
        if self.bind_addr.ip().is_loopback() {
            RuntimeTransportKind::LoopbackHttp
        } else {
            RuntimeTransportKind::RemoteHttp
        }
    }
}

/// Builds the MCP HTTP client URL for the resolved serve bind address.
pub(super) fn mcp_http_endpoint_url(bind_addr: SocketAddr) -> String {
    format!("http://{bind_addr}/mcp")
}

/// Builds the live routing-stats URL for the resolved serve bind address.
pub(super) fn routing_stats_http_endpoint_url(bind_addr: SocketAddr) -> String {
    format!("http://{bind_addr}/stats/routing")
}

/// Builds the process-liveness URL for a running Frigg HTTP service.
#[cfg(test)]
pub(super) fn health_http_endpoint_url(bind_addr: SocketAddr) -> String {
    format!("http://{bind_addr}/healthz")
}

/// Builds the side-effect-free service-status URL for a running Frigg HTTP service.
#[cfg(test)]
pub(super) fn status_http_endpoint_url(bind_addr: SocketAddr) -> String {
    format!("http://{bind_addr}/status")
}

/// Resolves optional HTTP transport settings from CLI flags and serve intent.
pub(super) fn resolve_http_runtime_config(
    cli: &Cli,
    serve_requested: bool,
) -> Result<Option<HttpRuntimeConfig>, Box<dyn Error>> {
    let has_http_port = cli.mcp_http_port.is_some();
    let has_http_related_flags =
        cli.mcp_http_host.is_some() || cli.allow_remote_http || cli.mcp_http_auth_token.is_some();

    let port = if has_http_port {
        cli.mcp_http_port
            .expect("checked: mcp_http_port is set when has_http_port is true")
    } else if serve_requested {
        37_444
    } else {
        if has_http_related_flags {
            return Err(Box::new(io::Error::other(
                "HTTP transport flags require --mcp-http-port",
            )));
        }
        return Ok(None);
    };

    let host = cli.mcp_http_host.unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
    let bind_addr = SocketAddr::new(host, port);

    let auth_token = match cli.mcp_http_auth_token.as_deref() {
        Some(raw) if raw.trim().is_empty() => {
            return Err(Box::new(io::Error::other(
                "--mcp-http-auth-token must not be blank",
            )));
        }
        Some(raw) => Some(raw.trim().to_owned()),
        None => None,
    };

    if !host.is_loopback() && !cli.allow_remote_http {
        return Err(Box::new(io::Error::other(format!(
            "refusing non-loopback HTTP bind at {bind_addr}; pass --allow-remote-http and set --mcp-http-auth-token"
        ))));
    }

    if !host.is_loopback() && auth_token.is_none() {
        return Err(Box::new(io::Error::other(
            "HTTP mode requires --mcp-http-auth-token for non-loopback binds",
        )));
    }

    let allowed_authorities = allowed_authorities_for_bind(bind_addr);

    Ok(Some(HttpRuntimeConfig {
        bind_addr,
        auth_token,
        allowed_authorities,
    }))
}

pub(super) async fn serve_http(
    runtime: HttpRuntimeConfig,
    server: FriggMcpServer,
    output: CliOutput,
) -> Result<(), Box<dyn Error>> {
    // An answer leaves in several small writes. With Nagle's algorithm on, the later ones wait for
    // the client's delayed ACK, which holds every fast answer back for about 40 ms.
    let listener = tokio::net::TcpListener::bind(runtime.bind_addr)
        .await?
        .tap_io(|stream| {
            if let Err(error) = stream.set_nodelay(true) {
                warn!(%error, "failed to set TCP_NODELAY on an accepted connection");
            }
        });
    let mut config = StreamableHttpServerConfig::default();
    config.legacy_session_mode = true;
    let shutdown = config.cancellation_token.clone();
    let status_server = server.clone();
    let service = server.streamable_http_service(config);
    let instance_id = uuid::Uuid::now_v7().to_string();

    info!(
        bind_addr = %runtime.bind_addr,
        instance_id = %instance_id,
        "serving MCP over streamable HTTP at /mcp"
    );
    output.progress_event(
        OutputLevel::Info,
        "serve",
        "http",
        &[
            field("status", "listening"),
            field("addr", runtime.bind_addr),
            field("endpoint", "/mcp"),
            field("instance_id", &instance_id),
            field(
                "origin_allowlist",
                if runtime.allowed_authorities.is_some() {
                    "enabled"
                } else {
                    "disabled"
                },
            ),
            field(
                "auth",
                if runtime.auth_token.is_some() {
                    "enabled"
                } else {
                    "disabled"
                },
            ),
        ],
        None,
    )?;

    if let Some(authorities) = runtime.allowed_authorities.as_ref() {
        info!(
            ?authorities,
            "HTTP origin/host allowlist enabled for MCP endpoint"
        );
    } else {
        warn!("HTTP origin/host allowlist disabled because bind host is unspecified");
    }

    if runtime.auth_token.is_some() {
        info!("HTTP bearer token auth enabled for MCP endpoint");
    } else {
        warn!("HTTP bearer token auth disabled for loopback MCP endpoint");
    }

    let router = Router::new()
        .route("/healthz", get(health_http_handler))
        .route(
            "/status",
            get(move || status_http_handler(status_server.clone())),
        )
        .route("/stats/routing", get(routing_stats_http_handler))
        .nest_service("/mcp", service)
        .layer(middleware::from_fn_with_state(
            HttpAuthState {
                expected_bearer_header: runtime.auth_token.map(|token| format!("Bearer {token}")),
                allowed_authorities: runtime.allowed_authorities,
            },
            bearer_auth_middleware,
        ))
        .layer(middleware::from_fn_with_state(
            HeaderValue::from_str(&instance_id).expect("UUID is a valid HTTP header"),
            session_diagnostics_middleware,
        ));

    // Side effect: process shutdown signals cancel the MCP service before Axum shuts down.
    axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            wait_for_shutdown_signal().await;
            shutdown.cancel();
        })
        .await?;

    Ok(())
}

/// Adds process identity to every response and recovery guidance only to missing-session 404s.
///
/// Authentication and rmcp remain authoritative for status and body selection. The middleware
/// observes their response without logging credentials or session identifiers.
async fn session_diagnostics_middleware(
    State(instance_id): State<HeaderValue>,
    request: Request,
    next: Next,
) -> Response {
    let session_request = matches!(request.uri().path(), "/mcp" | "/mcp/")
        && request.headers().contains_key("mcp-session-id");
    let method = request.method().clone();
    let mut response = next.run(request).await;
    if session_request && response.status() == StatusCode::NOT_FOUND {
        // Keep rmcp's required 404 and body. Never revive a lost session or replay a tool call:
        // adoption, watch leases, and result handles belong to the original session.
        warn!(
            instance_id = ?instance_id,
            method = %method,
            "MCP session unavailable (expired, terminated, or from a previous process); client must initialize without Mcp-Session-Id, then reattach workspaces"
        );
        response.headers_mut().insert(
            "x-frigg-session-recovery",
            HeaderValue::from_static("initialize"),
        );
    }
    response
        .headers_mut()
        .insert("x-frigg-instance-id", instance_id);
    response
}

async fn wait_for_shutdown_signal() {
    #[cfg(unix)]
    {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut terminate) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = terminate.recv() => {}
                }
            }
            Err(err) => {
                warn!(error = %err, "failed to register SIGTERM handler; waiting for ctrl-c only");
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }

    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

async fn routing_stats_http_handler() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "application/json")],
        routing_stats::snapshot_json(),
    )
}

#[derive(Debug, Serialize)]
struct HealthResponse {
    schema_version: u32,
    status: &'static str,
    frigg_version: &'static str,
}

async fn health_http_handler() -> Json<HealthResponse> {
    Json(HealthResponse {
        schema_version: 1,
        status: "ok",
        frigg_version: env!("CARGO_PKG_VERSION"),
    })
}

async fn status_http_handler(
    server: FriggMcpServer,
) -> Json<frigg::mcp::types::ServiceStatusResponse> {
    Json(server.service_status_snapshot())
}

async fn bearer_auth_middleware(
    State(state): State<HttpAuthState>,
    request: Request,
    next: Next,
) -> Response {
    if !host_header_allowed(request.headers(), &state.allowed_authorities) {
        return typed_access_denied_response(StatusCode::FORBIDDEN, "unauthorized host header");
    }

    if !origin_header_allowed(request.headers(), &state.allowed_authorities) {
        return typed_access_denied_response(StatusCode::FORBIDDEN, "unauthorized origin header");
    }

    let Some(expected_bearer_header) = state.expected_bearer_header.as_deref() else {
        return next.run(request).await;
    };

    let provided = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    let authorized = constant_time_equals(provided, expected_bearer_header);

    if !authorized {
        return typed_access_denied_response(
            StatusCode::UNAUTHORIZED,
            "missing or invalid bearer authorization",
        )
        .into_response();
    }

    next.run(request).await
}

pub(super) fn allowed_authorities_for_bind(bind_addr: SocketAddr) -> Option<Vec<String>> {
    if bind_addr.ip().is_unspecified() {
        return None;
    }

    let mut authorities = Vec::new();
    let port = bind_addr.port();

    match bind_addr {
        SocketAddr::V4(addr) => {
            push_authority_variants(&mut authorities, &addr.ip().to_string(), port);
            if addr.ip().is_loopback() {
                push_authority_variants(&mut authorities, "localhost", port);
            }
        }
        SocketAddr::V6(addr) => {
            push_authority_variants(&mut authorities, &format!("[{}]", addr.ip()), port);
            if addr.ip().is_loopback() {
                push_authority_variants(&mut authorities, "localhost", port);
            }
        }
    }

    authorities.sort();
    authorities.dedup();
    Some(authorities)
}

fn push_authority_variants(authorities: &mut Vec<String>, host: &str, port: u16) {
    authorities.push(host.to_ascii_lowercase());
    authorities.push(format!("{host}:{port}").to_ascii_lowercase());
}

pub(super) fn host_header_allowed(
    headers: &axum::http::HeaderMap,
    allowed_authorities: &Option<Vec<String>>,
) -> bool {
    let Some(authority) = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .and_then(parse_host_authority)
    else {
        return allowed_authorities.is_none();
    };

    authority_allowed(&authority, allowed_authorities)
}

pub(super) fn origin_header_allowed(
    headers: &axum::http::HeaderMap,
    allowed_authorities: &Option<Vec<String>>,
) -> bool {
    let Some(raw_origin) = headers.get(header::ORIGIN) else {
        return true;
    };
    let Some(authority) = raw_origin.to_str().ok().and_then(parse_origin_authority) else {
        return false;
    };

    authority_allowed(&authority, allowed_authorities)
}

pub(super) fn parse_host_authority(raw: &str) -> Option<String> {
    let authority = raw.trim().trim_end_matches('.');
    if authority.is_empty() {
        return None;
    }
    Some(authority.to_ascii_lowercase())
}

pub(super) fn parse_origin_authority(raw: &str) -> Option<String> {
    let origin = raw.trim();
    if origin.is_empty() || origin.eq_ignore_ascii_case("null") {
        return None;
    }
    let (_scheme, rest) = origin.split_once("://")?;
    let authority = rest.split('/').next()?.trim().trim_end_matches('.');
    if authority.is_empty() {
        return None;
    }
    Some(authority.to_ascii_lowercase())
}

pub(super) fn authority_allowed(
    authority: &str,
    allowed_authorities: &Option<Vec<String>>,
) -> bool {
    match allowed_authorities {
        None => true,
        Some(allowlist) => allowlist
            .iter()
            .any(|candidate| constant_time_equals(candidate, authority)),
    }
}

pub(super) fn constant_time_equals(left: &str, right: &str) -> bool {
    let left_bytes = left.as_bytes();
    let right_bytes = right.as_bytes();
    let max_len = left_bytes.len().max(right_bytes.len());
    let mut diff = left_bytes.len() ^ right_bytes.len();

    for idx in 0..max_len {
        let lhs = *left_bytes.get(idx).unwrap_or(&0);
        let rhs = *right_bytes.get(idx).unwrap_or(&0);
        diff |= (lhs ^ rhs) as usize;
    }

    diff == 0
}

pub(super) fn typed_access_denied_response(status: StatusCode, message: &str) -> Response {
    let escaped_message = message
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t");
    (
        status,
        [(header::CONTENT_TYPE, "application/json")],
        format!(
            r#"{{"error_code":"access_denied","retryable":false,"message":"{escaped_message}"}}"#
        ),
    )
        .into_response()
}

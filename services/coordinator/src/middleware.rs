//! Request logging + OpenTelemetry tracing middleware for the coordinator.
//!
//! Each HTTP request gets:
//! - A UUID v4 request ID for log correlation
//! - A `tracing` span named `http.request` carrying method, path, status,
//!   and duration — forwarded to the OTel exporter when enabled
//! - Incoming `traceparent` / `tracestate` W3C headers are read so the span
//!   is correctly parented to a frontend-originated trace
//! - Structured log output (method, path, status, duration_ms, session_id)
//!
//! Request bodies are never logged (may contain sensitive game state).

use axum::{
    body::Body,
    extract::Request,
    http::{HeaderMap, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use std::collections::HashSet;
use std::time::Instant;
use tracing::Instrument;
use uuid::Uuid;

/// Extract a session/table ID from a path like `/api/table/42/...` or
/// `/api/session/some-uuid/...`.
fn extract_session_id(path: &str) -> Option<String> {
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if let Some(idx) = segments.iter().position(|&s| s == "table") {
        if let Some(id) = segments.get(idx + 1) {
            return Some(id.to_string());
        }
    }
    if let Some(idx) = segments.iter().position(|&s| s == "session") {
        if let Some(id) = segments.get(idx + 1) {
            return Some(id.to_string());
        }
    }
    None
}

pub async fn log_request(mut request: Request<Body>, next: Next) -> Response {
    let request_id = request
        .headers()
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    if request.headers().get("x-request-id").is_none() {
        if let Ok(v) = axum::http::HeaderValue::from_str(&request_id) {
            request.headers_mut().insert("x-request-id", v);
        }
    }
    let method = request.method().clone();
    let path = request.uri().path().to_string();
    let session_id = extract_session_id(&path);

    // Read incoming traceparent so the span is correctly parented.
    let traceparent =
        crate::telemetry::extract_traceparent(request.headers()).unwrap_or_else(|| "-".to_string());

    let span = tracing::info_span!(
        "http.request",
        request_id  = %request_id,
        http.method = %method,
        http.target = %path,
        traceparent = %traceparent,
        session_id  = session_id.as_deref().unwrap_or("-"),
        // These are filled in after the response is available:
        http.status_code = tracing::field::Empty,
        duration_ms      = tracing::field::Empty,
    );

    let start = Instant::now();
    let mut response = next.run(request).instrument(span.clone()).await;
    let duration_ms = start.elapsed().as_millis();
    let status = response.status();

    if let Ok(v) = axum::http::HeaderValue::from_str(&request_id) {
        response.headers_mut().insert("x-request-id", v);
    }

    span.record("http.status_code", status.as_u16());
    span.record("duration_ms", duration_ms as u64);

    let _enter = span.enter();
    match status {
        s if s.is_server_error() => {
            tracing::error!(
                request_id  = %request_id,
                method      = %method,
                path        = %path,
                status      = status.as_u16(),
                duration_ms = duration_ms,
                session_id  = session_id.as_deref().unwrap_or("-"),
                "request completed"
            );
        }
        s if s == StatusCode::BAD_REQUEST
            || s == StatusCode::UNAUTHORIZED
            || s == StatusCode::FORBIDDEN
            || s == StatusCode::NOT_FOUND
            || s == StatusCode::TOO_MANY_REQUESTS =>
        {
            tracing::warn!(
                request_id  = %request_id,
                method      = %method,
                path        = %path,
                status      = status.as_u16(),
                duration_ms = duration_ms,
                session_id  = session_id.as_deref().unwrap_or("-"),
                "request completed"
            );
        }
        _ => {
            tracing::info!(
                request_id  = %request_id,
                method      = %method,
                path        = %path,
                status      = status.as_u16(),
                duration_ms = duration_ms,
                session_id  = session_id.as_deref().unwrap_or("-"),
                "request completed"
            );
        }
    }

    response
}

/// Geo-restriction policy loaded dynamically from `GEO_RULES_FILE` (when set)
/// or environment variables (`GEO_ALLOW_LIST`, `GEO_DENY_LIST`, `GEO_FAIL_CLOSED`).
struct GeoPolicy {
    allow_list: HashSet<String>,
    deny_list: HashSet<String>,
    fail_closed: bool,
    source: &'static str,
}

fn parse_region_set(raw: &str) -> HashSet<String> {
    raw.split(',')
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| s.len() == 2 && s.chars().all(|c| c.is_ascii_alphabetic()))
        .collect()
}

fn parse_bool_flag(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

fn load_geo_policy() -> GeoPolicy {
    let mut allow_list = std::env::var("GEO_ALLOW_LIST")
        .map(|v| parse_region_set(&v))
        .unwrap_or_default();
    let mut deny_list = std::env::var("GEO_DENY_LIST")
        .map(|v| parse_region_set(&v))
        .unwrap_or_default();
    let mut fail_closed = std::env::var("GEO_FAIL_CLOSED")
        .map(|v| parse_bool_flag(&v))
        .unwrap_or(false);
    let mut source = "env";

    if let Ok(path) = std::env::var("GEO_RULES_FILE") {
        if let Ok(contents) = std::fs::read_to_string(path.trim()) {
            source = "file";
            for line in contents.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    continue;
                }
                if let Some((key, val)) = trimmed.split_once('=') {
                    match key.trim() {
                        "allow" => allow_list = parse_region_set(val),
                        "deny" => deny_list = parse_region_set(val),
                        "fail_closed" => fail_closed = parse_bool_flag(val),
                        _ => {}
                    }
                }
            }
        }
    }

    GeoPolicy {
        allow_list,
        deny_list,
        fail_closed,
        source,
    }
}

/// Only gate table join and withdrawal endpoints.
fn is_geo_gated_path(path: &str) -> bool {
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let is_table_scope = segments.iter().any(|&s| s == "table" || s == "tables");
    let is_gated_action = segments
        .iter()
        .any(|&s| s == "join" || s == "withdraw" || s == "withdrawal");
    is_table_scope && is_gated_action
}

/// Extract coarse ISO-3166-1 alpha-2 region code from trusted edge headers.
/// Never reads or logs IP addresses or precise coordinates.
fn extract_region_code(headers: &HeaderMap) -> Option<String> {
    const REGION_HEADERS: [&str; 4] = [
        "cf-ipcountry",
        "cloudfront-viewer-country",
        "x-geo-country",
        "x-vercel-ip-country",
    ];
    for header_name in REGION_HEADERS {
        if let Some(val) = headers.get(header_name).and_then(|v| v.to_str().ok()) {
            let code = val.trim().to_ascii_uppercase();
            if code.len() == 2 && code.chars().all(|c| c.is_ascii_alphabetic()) && code != "XX" {
                return Some(code);
            }
        }
    }
    None
}

fn is_region_allowed(policy: &GeoPolicy, region: Option<&str>) -> bool {
    match region {
        Some(code) => {
            if policy.deny_list.contains(code) {
                return false;
            }
            if !policy.allow_list.is_empty() && !policy.allow_list.contains(code) {
                return false;
            }
            true
        }
        None => !policy.fail_closed,
    }
}

/// Server-side jurisdiction geo-restriction middleware (Issue #973).
/// Blocks denied regions on table join and withdrawal routes and logs the
/// decision using only coarse region codes (no IP or precise location).
pub async fn geo_restriction_middleware(request: Request<Body>, next: Next) -> Response {
    let path = request.uri().path().to_string();
    if !is_geo_gated_path(&path) {
        return next.run(request).await;
    }

    let policy = load_geo_policy();
    if policy.allow_list.is_empty() && policy.deny_list.is_empty() && !policy.fail_closed {
        return next.run(request).await;
    }

    let region = extract_region_code(request.headers());
    let allowed = is_region_allowed(&policy, region.as_deref());
    let region_label = region.as_deref().unwrap_or("unknown");

    if !allowed {
        tracing::warn!(
            path = %path,
            region = %region_label,
            policy_source = %policy.source,
            decision = "blocked",
            "jurisdiction geo-restriction blocked request"
        );
        return (
            StatusCode::FORBIDDEN,
            [("content-type", "application/json")],
            r#"{"error":"jurisdiction_restricted"}"#,
        )
            .into_response();
    }

    tracing::info!(
        path = %path,
        region = %region_label,
        policy_source = %policy.source,
        decision = "allowed",
        "jurisdiction geo-restriction evaluated"
    );
    next.run(request).await
}

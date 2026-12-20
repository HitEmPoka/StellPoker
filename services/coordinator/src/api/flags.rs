//! Handlers for the feature-flag API.
//!
//! `GET  /api/flags`               — returns a JSON snapshot of all flag values.
//! `POST /api/flags/:key`          — sets a specific flag key (admin auth required).
//! `GET  /api/admin/flags/history` — paginated audit history of flag mutations.

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use utoipa::{IntoParams, ToSchema};

use crate::api::admin::{require_role, validate_admin_request, AdminRole};
use crate::feature_flags::FlagAuditRecord;
use crate::AppState;

const DEFAULT_HISTORY_LIMIT: usize = 50;
const MAX_HISTORY_LIMIT: usize = 200;

/// GET /api/flags
///
/// Returns every flag key currently held in the store, including any
/// per-table / per-player scoped overrides that were loaded from env vars
/// or set via the admin endpoint at runtime.
#[utoipa::path(
    get,
    path = "/api/flags",
    tag = "Flags",
    responses(
        (status = 200, description = "Feature flag snapshot", body = HashMap<String, bool>)
    )
)]
pub async fn list_flags(State(state): State<AppState>) -> Json<HashMap<String, bool>> {
    let snap = state.feature_flags.snapshot().await;
    Json(snap)
}

/// POST /api/flags/:key
///
/// Set or override a flag value at runtime. Requires an authenticated admin
/// with at least `Operator` role and records an audit trail entry.
#[utoipa::path(
    post,
    path = "/api/flags/{key}",
    tag = "Flags",
    params(
        ("key" = String, Path, description = "Full flag key, e.g. `solo_mode`, `chat_enabled.table.3`")
    ),
    request_body = SetFlagBody,
    responses(
        (status = 200, description = "Flag updated", body = FlagAuditRecord),
        (status = 400, description = "Invalid key"),
        (status = 401, description = "Unauthorized"),
        (status = 403, description = "Forbidden")
    )
)]
pub async fn set_flag(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(key): Path<String>,
    Json(body): Json<super::types::SetFlagBody>,
) -> Result<Json<FlagAuditRecord>, StatusCode> {
    let auth =
        validate_admin_request(&state, &headers, "set_flag", &state.admin_state).await?;
    require_role(&auth, AdminRole::Operator)?;

    let key = key.trim().to_string();
    if key.is_empty() || key.len() > 128 || key.chars().any(|c| c.is_control()) {
        return Err(StatusCode::BAD_REQUEST);
    }

    let reason = body
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(|c| c.is_control()));

    let (request_uuid, request_id) = extract_request_id(&headers);

    let record = state
        .feature_flags
        .set_flag_with_audit(&key, body.enabled, &auth.address, &request_id, reason)
        .await;

    if let Some(pool) = &state.db_pool {
        let ip = crate::audit_log::extract_ip_address(&headers);
        let action = format!(
            "feature_flag_changed:key={};prev={:?};new={}",
            record.flag_key, record.previous_value, record.new_value
        );
        let _ = crate::audit_log::log_audit_entry(
            pool,
            request_uuid,
            Some(&auth.address),
            &action,
            &format!("/api/flags/{key}"),
            &axum::http::Method::POST,
            ip.as_deref(),
            Some(200),
            None,
            None,
            None,
        )
        .await;
    }

    Ok(Json(record))
}

/// Query parameters for `GET /api/admin/flags/history`.
#[derive(Debug, Deserialize, IntoParams)]
pub struct FlagHistoryQuery {
    pub flag_key: Option<String>,
    pub offset: Option<usize>,
    pub limit: Option<usize>,
}

/// Paginated response for `GET /api/admin/flags/history`.
#[derive(Debug, Serialize, ToSchema)]
pub struct FlagHistoryResponse {
    pub records: Vec<FlagAuditRecord>,
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
}

/// GET /api/admin/flags/history
///
/// Query recent feature-flag mutations with pagination and optional key filter.
#[utoipa::path(
    get,
    path = "/api/admin/flags/history",
    tag = "Flags",
    params(FlagHistoryQuery),
    responses(
        (status = 200, description = "Paginated flag change history", body = FlagHistoryResponse),
        (status = 401, description = "Unauthorized"),
        (status = 403, description = "Forbidden")
    )
)]
pub async fn list_flag_history(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<FlagHistoryQuery>,
) -> Result<Json<FlagHistoryResponse>, StatusCode> {
    let auth =
        validate_admin_request(&state, &headers, "list_flag_history", &state.admin_state).await?;
    require_role(&auth, AdminRole::ReadOnly)?;

    let offset = query.offset.unwrap_or(0);
    let limit = query
        .limit
        .unwrap_or(DEFAULT_HISTORY_LIMIT)
        .clamp(1, MAX_HISTORY_LIMIT);
    let flag_key = query
        .flag_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let (records, total) = state
        .feature_flags
        .audit_history(flag_key, offset, limit)
        .await;

    Ok(Json(FlagHistoryResponse {
        records,
        total,
        offset,
        limit,
    }))
}

fn extract_request_id(headers: &HeaderMap) -> (uuid::Uuid, String) {
    if let Some(raw) = headers
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 128 && !s.chars().any(|c| c.is_control()))
    {
        let parsed = uuid::Uuid::parse_str(raw).unwrap_or_else(|_| uuid::Uuid::new_v4());
        return (parsed, raw.to_string());
    }
    let id = uuid::Uuid::new_v4();
    (id, id.to_string())
}

/// Request body for `POST /api/flags/:key`.
#[derive(ToSchema)]
pub struct SetFlagBody {
    pub enabled: bool,
    pub reason: Option<String>,
}

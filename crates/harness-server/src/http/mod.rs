pub mod v1;

use crate::{auth::auth_middleware, domain::DomainError, state::AppState};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::StatusCode,
    middleware::from_fn_with_state,
    response::{IntoResponse, Response},
    routing::get,
};

pub struct ApiError(pub DomainError);

impl From<DomainError> for ApiError {
    fn from(e: DomainError) -> Self {
        ApiError(e)
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        ApiError(DomainError::Db(e))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        use DomainError::*;
        let status = match &self.0 {
            MissingProject | EmptyQuery | Invalid(_) | SupersedeTargetMissing(_) => {
                StatusCode::BAD_REQUEST
            }
            NotMember(_) | EngineRefused(_) => StatusCode::FORBIDDEN,
            UnknownProject(_) | NotFound(..) => StatusCode::NOT_FOUND,
            Archived => StatusCode::GONE,
            NameExists | Stale(_) => StatusCode::CONFLICT,
            Db(e) => {
                tracing::error!(
                    kind = crate::domain::memories::db_error_kind(e),
                    "database error"
                );
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({"error": "internal error"})),
                )
                    .into_response();
            }
        };
        (
            status,
            Json(serde_json::json!({"error": self.0.to_string()})),
        )
            .into_response()
    }
}

async fn healthz(State(state): State<AppState>) -> Result<&'static str, StatusCode> {
    crate::adapters::db::ping(&state.db)
        .await
        .map(|_| "ok")
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
}

/// Parses `HARNESS_ALLOWED_HOSTS`; unset means loopback only. A set-but-empty list is an error:
/// rmcp treats an empty list as "allow every Host", which would silently disable the check.
pub fn parse_allowed_hosts(raw: Option<&str>) -> anyhow::Result<Vec<String>> {
    let Some(raw) = raw else {
        return Ok(vec!["localhost".into(), "127.0.0.1".into(), "::1".into()]);
    };
    let hosts: Vec<String> = raw
        .split(',')
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .collect();
    anyhow::ensure!(
        !hosts.is_empty(),
        "HARNESS_ALLOWED_HOSTS is set but lists no hosts; list the public hostname or unset it"
    );
    Ok(hosts)
}

pub fn router(state: AppState, allowed_hosts: Vec<String>) -> Router {
    let protected = Router::new()
        .nest("/v1", v1::routes())
        .nest_service("/mcp", crate::mcp::service(state.clone(), allowed_hosts))
        .layer(from_fn_with_state(state.clone(), auth_middleware));
    Router::new()
        .route("/healthz", get(healthz))
        .merge(protected)
        .layer(DefaultBodyLimit::max(256 * 1024))
        .with_state(state)
}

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
            NotMember(_) => StatusCode::FORBIDDEN,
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
    sqlx::query_scalar!(r#"select 1 as "one!""#)
        .fetch_one(&state.db)
        .await
        .map(|_| "ok")
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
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

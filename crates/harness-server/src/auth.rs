use crate::{domain::Actor, state::AppState};
use axum::{
    extract::{Request, State},
    http::{StatusCode, header::AUTHORIZATION},
    middleware::Next,
    response::{IntoResponse, Response},
};
use harness_core::types::Source;
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// `hk_` + 64 hex characters: two UUIDv4s, which give 244 random bits from the OS RNG.
pub fn generate_key() -> String {
    format!("hk_{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

/// A fast hash is fine: keys are high-entropy, unlike passwords.
pub fn hash_key(key: &str) -> Vec<u8> {
    Sha256::digest(key.as_bytes()).to_vec()
}

pub async fn auth_middleware(
    State(state): State<AppState>,
    mut req: Request,
    next: Next,
) -> Response {
    let token = req
        .headers()
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::to_string);
    let Some(token) = token else {
        return (StatusCode::UNAUTHORIZED, "missing bearer token").into_response();
    };
    let row = sqlx::query!(
        r#"select k.id, k.revoked_at, u.id as user_id, u.handle
           from harness.api_keys k join harness.users u on u.id = k.user_id where k.key_hash = $1"#,
        hash_key(&token)
    )
    .fetch_optional(&state.db)
    .await;
    match row {
        Ok(Some(r)) if r.revoked_at.is_some() => {
            (StatusCode::UNAUTHORIZED, "key revoked").into_response()
        }
        Ok(Some(r)) => {
            let touched = sqlx::query!(
                "update harness.api_keys set last_used_at = now() where id = $1 and (last_used_at is null or last_used_at < now() - interval '1 minute')",
                r.id
            )
            .execute(&state.db)
            .await;
            if let Err(e) = touched {
                tracing::warn!(
                    kind = crate::domain::memories::db_error_kind(&e),
                    "updating last_used_at failed"
                );
            }
            let source = match req
                .headers()
                .get("x-harness-source")
                .and_then(|v| v.to_str().ok())
            {
                Some("engine") => Source::Engine,
                _ => Source::Agent,
            };
            req.extensions_mut().insert(Actor {
                user_id: r.user_id,
                handle: r.handle,
                source,
            });
            next.run(req).await
        }
        Ok(None) => (StatusCode::UNAUTHORIZED, "unknown key").into_response(),
        Err(e) => {
            tracing::error!(
                kind = crate::domain::memories::db_error_kind(&e),
                "auth lookup failed"
            );
            (StatusCode::INTERNAL_SERVER_ERROR, "internal error").into_response()
        }
    }
}

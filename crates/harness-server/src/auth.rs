use crate::{adapters::db::auth as db, domain::Actor, state::AppState};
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

/// Anything else cannot be a key, so it is turned away without a database query.
fn is_key_shaped(token: &str) -> bool {
    token.strip_prefix("hk_").is_some_and(|hex| {
        hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// A fast hash is fine: keys are high-entropy, unlike passwords.
pub fn hash_key(key: &str) -> Vec<u8> {
    Sha256::digest(key.as_bytes()).to_vec()
}

/// The token of an `Authorization: Bearer <token>` header; the scheme is case-insensitive (RFC 9110).
fn bearer_token(header: &str) -> Option<&str> {
    let (scheme, token) = header.split_once(' ')?;
    let token = token.trim();
    (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty()).then_some(token)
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
        .and_then(bearer_token)
        .map(str::to_string);
    let Some(token) = token else {
        return (StatusCode::UNAUTHORIZED, "missing bearer token").into_response();
    };
    if !is_key_shaped(&token) {
        return (StatusCode::UNAUTHORIZED, "unknown key").into_response();
    }
    match db::find_key(&state.db, &hash_key(&token)).await {
        Ok(Some(r)) if r.revoked_at.is_some() => {
            (StatusCode::UNAUTHORIZED, "key revoked").into_response()
        }
        Ok(Some(r)) => {
            if let Err(e) = db::touch_key(&state.db, r.id).await {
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
            let engine_project = (source == Source::Engine)
                .then(|| req.headers().get("x-harness-project")?.to_str().ok())
                .flatten()
                .map(|slug| slug.trim().to_string());
            req.extensions_mut().insert(Actor {
                user_id: r.user_id,
                handle: r.handle,
                source,
                engine_project,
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

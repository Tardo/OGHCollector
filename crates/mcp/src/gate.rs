// Copyright Alexandre D. Díaz
//! API-key gate of `/mcp`. A request needs `Authorization: Bearer ogh_<id>.<mac>` (see
//! `oghutils::mcp_key`); on top of the signature, GitLab is asked whether that user id is still an
//! active member of the group (`oghutils::gitlab::Members`, cached `OGHCOLLECTOR_MCP_GITLAB_CACHE`
//! seconds, default 300): that is how a removed user loses access. Any GitLab failure denies and
//! logs an error (fail closed). Off unless the key secret is set; with the secret set the GitLab
//! settings are mandatory (a signature alone can't be revoked).
use axum::{
    extract::{Request, State},
    http::{header, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use oghutils::gitlab::Members;

pub struct Gate {
    secret: String,
    group: String,
    members: Members,
}

impl Gate {
    /// `None` = no key secret, the endpoint stays open. `Err` = secret without GitLab settings.
    pub fn from_env() -> Result<Option<Gate>, String> {
        let Some(secret) = oghutils::mcp_key::secret()? else {
            return Ok(None);
        };
        Ok(Some(Gate {
            secret,
            group: oghutils::gitlab::group_from_env()?,
            members: Members::from_env()?,
        }))
    }
}

pub async fn require_key(
    State(gate): State<std::sync::Arc<Gate>>,
    req: Request,
    next: Next,
) -> Response {
    let id = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .and_then(|key| oghutils::mcp_key::verify(&gate.secret, key.trim()));
    match id {
        Some(id) if gate.members.is_member(&gate.group, &id).await => next.run(req).await,
        _ => (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
            "Missing, invalid or revoked API key",
        )
            .into_response(),
    }
}

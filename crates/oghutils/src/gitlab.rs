// Copyright Alexandre D. Díaz
//! GitLab group membership, what keeps an API key (`mcp_key`) revocable: `is_member` asks
//! `GET /groups/:group/members/all/:id` (read-only token) whether that user id is an active
//! member, cached `ttl`. Any GitLab failure is "no", logged and not cached (fail closed). Shared
//! by mcp's `/mcp` gate and the server's `/v1` keys. Settings: `OGHCOLLECTOR_MCP_GITLAB_URL`,
//! `_TOKEN` (or Docker secret `mcp_gitlab_token`), `_CACHE` (seconds, default 300), `_GROUP`.
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

pub struct Members {
    gitlab: String,
    token: String,
    ttl: Duration,
    http: reqwest::Client,
    cache: Mutex<HashMap<(String, String), (Instant, bool)>>,
}

fn env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// `OGHCOLLECTOR_MCP_GITLAB_GROUP`: the group a key holder must belong to.
pub fn group_from_env() -> Result<String, String> {
    env("OGHCOLLECTOR_MCP_GITLAB_GROUP")
        .ok_or("OGHCOLLECTOR_MCP_GITLAB_GROUP is required with a key secret".to_string())
}

impl Members {
    pub fn new(gitlab: &str, token: &str, ttl: Duration) -> Result<Members, String> {
        Ok(Members {
            gitlab: gitlab.trim_end_matches('/').to_string(),
            token: token.to_string(),
            ttl,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(10))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|e| e.to_string())?,
            cache: Mutex::default(),
        })
    }

    pub fn from_env() -> Result<Members, String> {
        let url = env("OGHCOLLECTOR_MCP_GITLAB_URL")
            .ok_or("OGHCOLLECTOR_MCP_GITLAB_URL is required with a key secret")?;
        let token = env("OGHCOLLECTOR_MCP_GITLAB_TOKEN")
            .or_else(|| {
                std::fs::read_to_string("/run/secrets/mcp_gitlab_token")
                    .ok()
                    .map(|t| t.trim().to_string())
            })
            .filter(|t| !t.is_empty())
            .ok_or("OGHCOLLECTOR_MCP_GITLAB_TOKEN (or Docker secret mcp_gitlab_token) is required with a key secret")?;
        let ttl = env("OGHCOLLECTOR_MCP_GITLAB_CACHE")
            .and_then(|v| v.parse().ok())
            .unwrap_or(300);
        Members::new(&url, &token, Duration::from_secs(ttl))
    }

    /// Whether user `id` is an active member of `group` (its full path).
    pub async fn is_member(&self, group: &str, id: &str) -> bool {
        let key = (group.to_lowercase(), id.to_string());
        if let Some((at, ok)) = self.cache.lock().unwrap().get(&key) {
            if at.elapsed() < self.ttl {
                return *ok;
            }
        }
        let url = format!(
            "{}/api/v4/groups/{}/members/all/{id}",
            self.gitlab,
            // GitLab looks full paths up case-insensitively; the cache key is lowercase too.
            key.0.trim_matches('/').replace('/', "%2F")
        );
        let ok = match self
            .http
            .get(&url)
            .header("PRIVATE-TOKEN", &self.token)
            .send()
            .await
        {
            Ok(r) if r.status().is_success() => r
                .json::<serde_json::Value>()
                .await
                .map(|v| v["state"] == "active")
                .unwrap_or(false),
            Ok(r) if r.status() == reqwest::StatusCode::NOT_FOUND => false,
            Ok(r) => {
                log::error!(
                    "GitLab membership check of user {id} in {group}: HTTP {}",
                    r.status()
                );
                return false;
            }
            Err(e) => {
                log::error!(
                    "GitLab membership check of user {id} in {group}: {}",
                    e.without_url()
                );
                return false;
            }
        };
        self.cache.lock().unwrap().insert(key, (Instant::now(), ok));
        ok
    }

    /// The cached answer for `id` in `group`, if any (tests).
    pub fn cached(&self, group: &str, id: &str) -> Option<bool> {
        let key = (group.to_lowercase(), id.to_string());
        self.cache.lock().unwrap().get(&key).map(|(_, ok)| *ok)
    }
}

/// A fake GitLab for tests: in group `acme`, `1` is active, `4` blocked, `3` an error, the
/// rest not members; in group `acme/staff` only `1`.
#[cfg(test)]
pub(crate) async fn fake_gitlab() -> String {
    use axum::{extract::Path, http::StatusCode, routing::get, Json, Router};
    let app = Router::new().route(
        "/api/v4/groups/{g}/members/all/{id}",
        get(|Path((g, id)): Path<(String, String)>| async move {
            let state = |s: &str| (StatusCode::OK, Json(serde_json::json!({"state": s})));
            let none = (StatusCode::NOT_FOUND, Json(serde_json::json!({})));
            match (g.as_str(), id.as_str()) {
                ("acme", "1") | ("acme/staff", "1") => state("active"),
                ("acme", "4") => state("blocked"),
                ("acme", "3") => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({})),
                ),
                _ => none,
            }
        }),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await });
    format!("http://{addr}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_active_members_pass_and_errors_deny() {
        let m = Members::new(&fake_gitlab().await, "t", Duration::from_secs(60)).unwrap();
        assert!(m.is_member("acme", "1").await, "active member");
        assert!(!m.is_member("acme", "2").await, "not a member");
        assert!(!m.is_member("acme", "4").await, "blocked");
        assert!(!m.is_member("acme", "3").await, "GitLab error fails closed");
        assert_eq!(m.cached("acme", "3"), None, "errors aren't cached");
        assert!(m.is_member("ACME/Staff", "1").await, "subgroup, any case");
        assert!(!m.is_member("acme/staff", "2").await);
    }
}

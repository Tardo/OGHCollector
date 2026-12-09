// Copyright Alexandre D. Díaz
//! `/v1` API keys, with `auth_enabled`. Two kinds, `Authorization: Bearer <key>` either way:
//! - personal: the user's `/mcp` key (`ogh_<id>.<mac>`, needs the MCP key secret and the GitLab
//!   settings `oghutils::gitlab` reads). The holder must still be an active member of
//!   `OGHCOLLECTOR_MCP_GITLAB_GROUP` (that revokes it), and their groups are the `auth_groups`
//!   entries GitLab says they belong to: the same workspaces a login gives.
//! - fixed (`api_keys` in server.yaml, for CI/CD bots): only the key's SHA-256 is configured, the
//!   user is `bot:<name>` and the groups are the entry's. Revoked by removing the entry.
//!
//! A request with a Bearer header, any path, never keeps the identity headers it came with: on
//! `/v1` they come from the key or the answer is 401, elsewhere `require_auth` answers 401 (the
//! reverse proxy sends keyed calls past its login, see docs/auth.md, so a client could otherwise
//! write them itself). Auth off: nothing to do.
use std::collections::HashMap;
use std::sync::OnceLock;

use actix_web::body::MessageBody;
use actix_web::dev::{ServiceRequest, ServiceResponse};
use actix_web::http::header::{self, HeaderName, HeaderValue};
use actix_web::middleware::Next;
use actix_web::{Error, HttpResponse};
use oghutils::gitlab::Members;
use sha2::{Digest, Sha256};

use crate::config::{FixedApiKey, SERVER_CONFIG};

struct Personal {
    secret: String,
    group: String,
    members: Members,
}

#[derive(Default)]
pub struct ApiKeys {
    personal: Option<Personal>,
    fixed: Vec<FixedApiKey>,
}

static API_KEYS: OnceLock<ApiKeys> = OnceLock::new();

/// A fixed key entry's problem, if any: a name for logs and headers, a lowercase hex SHA-256.
fn invalid(key: &FixedApiKey) -> Option<String> {
    let name_ok = !key.name.is_empty()
        && key
            .name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    let hash_ok = key.sha256.len() == 64
        && key
            .sha256
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c));
    match (name_ok, hash_ok) {
        (false, _) => Some(format!(
            "api_keys: bad name {:?} ([A-Za-z0-9._-])",
            key.name
        )),
        (_, false) => Some(format!(
            "api_keys: {}: sha256 must be 64 lowercase hex chars",
            key.name
        )),
        _ => None,
    }
}

/// At startup: which keys `/v1` takes, logged. A bad `api_keys` entry stops the server.
pub fn init() {
    if !SERVER_CONFIG.get_auth_enabled() {
        if !SERVER_CONFIG.get_api_keys().is_empty() {
            log::warn!("api_keys ignored: auth_enabled is off, /v1 is open");
        }
        return;
    }
    let fixed = SERVER_CONFIG.get_api_keys().to_vec();
    if let Some(err) = fixed.iter().find_map(invalid) {
        log::error!("{err}");
        std::process::exit(1);
    }
    for key in &fixed {
        for g in &key.groups {
            if !SERVER_CONFIG
                .get_auth_groups()
                .contains_key(&g.to_lowercase())
            {
                log::warn!("api_keys: {}: group {g} isn't in auth_groups", key.name);
            }
        }
    }
    let personal = (|| -> Result<Option<Personal>, String> {
        let Some(secret) = oghutils::mcp_key::secret()? else {
            return Ok(None);
        };
        Ok(Some(Personal {
            secret,
            group: oghutils::gitlab::group_from_env()?,
            members: Members::from_env()?,
        }))
    })();
    let personal = personal.unwrap_or_else(|err| {
        log::warn!("/v1 takes no personal API keys: {err}");
        None
    });
    log::info!(
        "/v1 takes {} fixed API keys{}",
        fixed.len(),
        if personal.is_some() {
            " and personal ones"
        } else {
            ""
        }
    );
    let _ = API_KEYS.set(ApiKeys { personal, fixed });
}

/// Whether `/v1` takes personal keys (the `/mcp` page then says so).
pub fn enabled() -> bool {
    SERVER_CONFIG.get_api_enabled() && API_KEYS.get().is_some_and(|k| k.personal.is_some())
}

fn is_api(path: &str) -> bool {
    path == "/v1" || path.starts_with("/v1/")
}

/// The user and its `auth_groups` groups: a fixed key's, or a valid personal key's whose holder
/// is still a member.
async fn identify(
    keys: &ApiKeys,
    key: &str,
    auth_groups: &HashMap<String, Vec<String>>,
) -> Option<(String, Vec<String>)> {
    // Comparing hashes: a timing difference says nothing about the key itself.
    let hash = format!("{:x}", Sha256::digest(key.as_bytes()));
    if let Some(bot) = keys.fixed.iter().find(|k| k.sha256 == hash) {
        return Some((format!("bot:{}", bot.name), bot.groups.clone()));
    }
    let personal = keys.personal.as_ref()?;
    let id = oghutils::mcp_key::verify(&personal.secret, key)?;
    if !personal.members.is_member(&personal.group, &id).await {
        return None;
    }
    let mut groups = Vec::new();
    for group in auth_groups.keys() {
        if personal.members.is_member(group, &id).await {
            groups.push(group.clone());
        }
    }
    groups.sort();
    Some((id, groups))
}

pub async fn api_key(
    mut req: ServiceRequest,
    next: Next<impl MessageBody + 'static>,
) -> Result<ServiceResponse<impl MessageBody>, Error> {
    let key = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(|k| k.trim().to_string());
    let Some(key) = key.filter(|_| SERVER_CONFIG.get_auth_enabled()) else {
        return next.call(req).await;
    };
    let (user, groups) = (
        SERVER_CONFIG.get_auth_user_header(),
        SERVER_CONFIG.get_auth_groups_header(),
    );
    req.headers_mut().remove(user);
    req.headers_mut().remove(groups);
    if !is_api(req.path()) {
        return next.call(req).await;
    }
    let identity = match API_KEYS.get() {
        Some(keys) => identify(keys, &key, SERVER_CONFIG.get_auth_groups()).await,
        None => None,
    };
    let Some((id, member_of)) = identity else {
        let res = HttpResponse::Unauthorized()
            .insert_header((header::WWW_AUTHENTICATE, "Bearer"))
            .body("Missing, invalid or revoked API key");
        return Err(actix_web::error::InternalError::from_response("api key", res).into());
    };
    let name = |h: &str| HeaderName::from_bytes(h.as_bytes());
    let value = |v: String| HeaderValue::from_str(&v);
    if let (Ok(user), Ok(groups), Ok(id), Ok(member_of)) = (
        name(user),
        name(groups),
        value(id),
        value(member_of.join(",")),
    ) {
        req.headers_mut().insert(user, id);
        req.headers_mut().insert(groups, member_of);
    }
    next.call(req).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// A fake GitLab: user 1 is in `acme` and `acme/staff`, user 2 only in `acme`.
    async fn fake_gitlab() -> String {
        use actix_web::{web, App, HttpServer};
        let server = HttpServer::new(|| {
            App::new().route(
                "/api/v4/groups/{g}/members/all/{id}",
                web::get().to(|path: web::Path<(String, String)>| async move {
                    match (path.0.as_str(), path.1.as_str()) {
                        ("acme", "1") | ("acme/staff", "1") | ("acme", "2") => {
                            HttpResponse::Ok().json(serde_json::json!({"state": "active"}))
                        }
                        _ => HttpResponse::NotFound().finish(),
                    }
                }),
            )
        })
        .workers(1)
        .bind(("127.0.0.1", 0))
        .unwrap();
        let addr = server.addrs()[0];
        actix_web::rt::spawn(server.run());
        format!("http://{addr}")
    }

    #[test]
    fn bad_fixed_keys_are_refused() {
        let k = |name: &str, sha256: &str| FixedApiKey {
            name: name.into(),
            sha256: sha256.into(),
            groups: vec![],
        };
        assert_eq!(invalid(&k("ci-1.x", &"a".repeat(64))), None);
        assert!(invalid(&k("", &"a".repeat(64))).is_some());
        assert!(invalid(&k("a b", &"a".repeat(64))).is_some());
        assert!(invalid(&k("ci", &"A".repeat(64))).is_some(), "uppercase");
        assert!(invalid(&k("ci", "plain-key")).is_some(), "not a hash");
    }

    #[actix_web::test]
    async fn a_key_gives_its_holders_groups_only_while_a_member() {
        let secret = "k".repeat(32);
        let bot_key = "c".repeat(40);
        let keys = ApiKeys {
            personal: Some(Personal {
                secret: secret.clone(),
                group: "acme".into(),
                members: Members::new(&fake_gitlab().await, "t", Duration::from_secs(60)).unwrap(),
            }),
            fixed: vec![FixedApiKey {
                name: "ci".into(),
                sha256: format!("{:x}", Sha256::digest(bot_key.as_bytes())),
                groups: vec!["other".into()],
            }],
        };
        let auth_groups = HashMap::from([
            ("acme/staff".to_string(), vec!["private".to_string()]),
            ("other".to_string(), vec!["x".to_string()]),
        ]);
        let key = |id: &str| oghutils::mcp_key::mint(&secret, id).unwrap();
        assert_eq!(
            identify(&keys, &key("1"), &auth_groups).await,
            Some(("1".to_string(), vec!["acme/staff".to_string()]))
        );
        assert_eq!(
            identify(&keys, &key("2"), &auth_groups).await,
            Some(("2".to_string(), vec![]))
        );
        assert_eq!(
            identify(&keys, &key("3"), &auth_groups).await,
            None,
            "not a member"
        );
        let forged = oghutils::mcp_key::mint(&"x".repeat(32), "1").unwrap();
        assert_eq!(
            identify(&keys, &forged, &auth_groups).await,
            None,
            "other secret"
        );
        assert_eq!(
            identify(&keys, &bot_key, &auth_groups).await,
            Some(("bot:ci".to_string(), vec!["other".to_string()]))
        );
        assert_eq!(identify(&keys, "wrong", &auth_groups).await, None);
        let fixed_only = ApiKeys {
            fixed: keys.fixed.clone(),
            ..Default::default()
        };
        assert!(identify(&fixed_only, &bot_key, &auth_groups)
            .await
            .is_some());
        assert_eq!(identify(&fixed_only, &key("1"), &auth_groups).await, None);
        assert!(is_api("/v1/search") && is_api("/v1") && !is_api("/v10") && !is_api("/mcp"));
    }
}

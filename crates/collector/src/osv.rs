// Copyright Alexandre D. Díaz
//! Known vulnerabilities (PyPI/OSV) of the Python dependencies modules declare. The `osv` workflow
//! node looks up the ones a module just added; `recheck` asks again about every stored one, since
//! advisories are published long after. It covers every source, each requirement asked once, in the
//! first job (whose workflows have an `osv` node) that finds the last one older than `REFRESH`.
//! That time is claimed before asking, so a failure waits for the next turn instead of repeating
//! in every job. An advisory PyPI no longer lists (withdrawn) goes, only when it did answer with
//! a list.
use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;
use sqlitedb::models::{dependency_module, dependency_osv, workflow_action};
use sqlitedb::DbSqliteConnection as SqliteConnection;

use crate::pypi::{PypiClient, Vulnerability};

const REFRESH: chrono::Duration = chrono::Duration::hours(6);
/// Its `workflow_action` row: when it last ran.
const KEY: &str = "osv:recheck";

/// The advisories of the version a requirement pins (`==`, `<=`) or the last one below its limit
/// (`<`); `None` = nothing to ask about, or no
/// answer about it.
pub async fn vulnerabilities(
    pypi: &PypiClient,
    requirement: &str,
) -> Result<Option<Vec<Vulnerability>>, reqwest::Error> {
    static PIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([^><=]+).+?([^><=]+)$").unwrap());
    // Without its environment marker (`; python_version < '3.12'`).
    let pin = requirement.split(';').next().unwrap_or_default().trim();
    if !pin.contains("==") && !pin.contains('<') {
        return Ok(None);
    }
    let Some(caps) = PIN.captures(pin) else {
        log::warn!("Can't parse python dependency '{requirement}'. Skipping OSV check...");
        return Ok(None);
    };
    let (package, version) = (caps[1].trim(), caps[2].trim());
    if pin.contains("<=") || !pin.contains('<') {
        return pypi.vulnerabilities(package, version).await;
    }
    match pypi.get_nearest_version(package, version).await? {
        Some(nearest) => pypi.vulnerabilities(package, &nearest).await,
        None => {
            log::info!("No valid release version found for '{requirement}'. Skipping...");
            Ok(None)
        }
    }
}

pub fn store(conn: &mut SqliteConnection, dependency_module_id: i64, found: &[Vulnerability]) {
    for v in found {
        let stored =
            dependency_osv::add(conn, &dependency_module_id, &v.id, &v.details, &v.fixed_in);
        if let Err(err) = stored {
            log::error!("Can't store the advisory '{}': {err}", v.id);
        }
    }
}

fn is_due(conn: &mut SqliteConnection, now: chrono::DateTime<chrono::Utc>) -> bool {
    workflow_action::get(conn, KEY, false)
        .flatten()
        .and_then(|date| chrono::DateTime::parse_from_rfc3339(&date).ok())
        .is_none_or(|date| now.signed_duration_since(date) >= REFRESH)
}

pub async fn recheck(conn: &mut SqliteConnection, pypi: &PypiClient) {
    let now = chrono::Utc::now();
    if !is_due(conn, now) {
        return;
    }
    if let Err(err) = workflow_action::record(conn, KEY, false, Some(&now.to_rfc3339())) {
        log::error!("Can't store when the vulnerabilities were checked: {err}");
        return;
    }
    let mut users: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    for (requirement, id) in dependency_module::python_requirements(conn) {
        users.entry(requirement).or_default().push(id);
    }
    log::info!("Checking the known vulnerabilities of the stored Python dependencies...");
    for (requirement, ids) in users {
        match vulnerabilities(pypi, &requirement).await {
            Ok(Some(found)) => {
                let listed: Vec<&str> = found.iter().map(|v| v.id.as_str()).collect();
                for id in ids {
                    store(conn, id, &found);
                    if let Err(err) = dependency_osv::keep_only(conn, id, &listed) {
                        log::error!(
                            "Can't drop the withdrawn advisories of '{requirement}': {err}"
                        );
                    }
                }
            }
            Ok(None) => {}
            Err(err) => {
                log::warn!("Can't query PyPI for '{requirement}': {err}");
                // PyPI is down: every other one would wait for its timeout too.
                if err.is_connect() || err.is_timeout() {
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions_tests::serve;
    use diesel::Connection;
    use serde_json::json;
    use sqlitedb::models::{dependency_type, module};

    #[tokio::test]
    async fn stored_requirements_are_asked_again_once_each() {
        // What PyPI says of lib: nothing yet, an advisory, an error, withdrawn.
        let stage = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let now = stage.clone();
        let (base, calls) = serve(move |_, path| match path {
            "/lib/1.0/json" => match now.load(std::sync::atomic::Ordering::SeqCst) {
                1 => {
                    json!({"vulnerabilities": [{"id": "V1", "details": "d", "fixed_in": ["1.1"]}]})
                }
                2 => json!({"__status": 500, "message": "down"}),
                _ => json!({"vulnerabilities": []}),
            },
            "/other/json" => json!({"releases": {"1.0": [], "1.9": [], "2.0": []}}),
            "/other/1.9/json" => json!({"vulnerabilities": [{"id": "V2"}]}),
            _ => json!({"message": "Not Found"}),
        })
        .await;
        let pypi = PypiClient::with_base(base.trim_end_matches('/'));
        let conn = &mut SqliteConnection::establish(":memory:").unwrap();
        sqlitedb::run_migrations(conn).unwrap();
        let python = dependency_type::get_by_name(conn, "python").unwrap().id;
        for (name, requirements) in [
            ("a", &["lib==1.0 ; python_version < '3.12'", "free"][..]),
            ("b", &["lib==1.0 ; python_version < '3.12'", "other<2.0"]),
        ] {
            let info = module::ManifestInfo {
                technical_name: name.to_string(),
                version_odoo: 180,
                version_module: "1".to_string(),
                git_org: "OCA".to_string(),
                git_repo: "web".to_string(),
                ..Default::default()
            };
            let m = module::add(conn, &info).unwrap();
            for r in requirements {
                dependency_module::add(conn, &python, r, &m.id).unwrap();
            }
        }
        let found = |conn: &mut SqliteConnection| {
            let rows = dependency_osv::get_osv_info(conn).into_iter();
            let mut rows: Vec<_> = rows.map(|r| (r.osv_id, r.module_technical_name)).collect();
            rows.sort();
            rows
        };
        let pair = |id: &str, m: &str| (id.to_string(), m.to_string());

        recheck(conn, &pypi).await;
        assert_eq!(found(conn), [pair("V2", "b")]);
        // One request for the requirement both modules have, two for the open one.
        assert_eq!(calls.lock().unwrap().len(), 3);

        // Published later: not before its turn, then in both modules.
        stage.store(1, std::sync::atomic::Ordering::SeqCst);
        recheck(conn, &pypi).await;
        assert_eq!(calls.lock().unwrap().len(), 3);
        let old = (chrono::Utc::now() - REFRESH).to_rfc3339();
        workflow_action::record(conn, KEY, false, Some(&old)).unwrap();
        recheck(conn, &pypi).await;
        let all = [pair("V1", "a"), pair("V1", "b"), pair("V2", "b")];
        assert_eq!(found(conn), all);

        // An answer without the list drops nothing; one without the advisory drops it.
        for (at, expected) in [(2, &all[..]), (3, &all[2..])] {
            stage.store(at, std::sync::atomic::Ordering::SeqCst);
            workflow_action::record(conn, KEY, false, Some(&old)).unwrap();
            recheck(conn, &pypi).await;
            assert_eq!(found(conn), expected);
        }
    }
}

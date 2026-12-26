// Copyright Alexandre D. Díaz
//! `project.news` of `on: project` workflows: what a Doodba project's owner wasn't told yet, for an
//! `apprise` node. `ported` = its addons that became available at the next collected Odoo version;
//! `advisories` = known vulnerabilities (PyPI) of its pip pins and of the Python dependencies its
//! addons declare.
//!
//! News mostly come without a commit in the project, so the ledger's usual item (its head) can't
//! tell them apart: each workflow keeps, per project, what was already known (`State`, JSON in a
//! `workflow_action` row, dry-run and live apart). What's known only moves on when a notification
//! that used the news went out (`sent`); until then (a failure, a closed `if`, `NOTIFY_LIMIT`)
//! news pile up. The first time, or when the next version changes, everything is known: a silent
//! start instead of a hundred "news". One set of news per workflow: after a first notification
//! sent them, a second one in the same run that fails isn't retried.
//!
//! Limit: an addon's dependencies are only checked when they're added (`workflow::check_osv`), so
//! an advisory published later for them isn't seen; the project's own pins are asked every run.
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use sqlitedb::models::{dependency_osv, doodba_project, module, workflow_action};
use sqlitedb::DbSqliteConnection as SqliteConnection;

use oghutils::version::odoo_version_i32_to_string;
use oghworkflow::{Node, Workflow};

/// What was known when the owner was last told, kept to what still applies.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct State {
    next: Option<i32>,
    /// Addons not at `next` yet. These, not the ported ones: an addon that joins the project
    /// already ported is no news.
    pending: BTreeSet<String>,
    /// `<id> <package>`.
    advisories: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct Advisory {
    id: String,
    package: String,
    fixed_in: String,
    summary: String,
    /// The addons that declare it; none: a pip pin of the project.
    modules: Vec<String>,
}

impl Advisory {
    fn key(&self) -> String {
        format!("{} {}", self.id, self.package)
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct News {
    /// Next collected Odoo version.
    next_version: Option<String>,
    ported: Vec<String>,
    /// How many of its addons are still not there.
    pending: usize,
    advisories: Vec<Advisory>,
    #[serde(skip)]
    current: State,
    #[serde(skip)]
    key: String,
}

const VARIABLE: &str = "project.news";

/// Whether a workflow uses the news at all: only those keep a state.
pub fn used_by(wf: &Workflow) -> bool {
    wf.nodes
        .iter()
        .any(|n| told_by(n) || [&n.when, &n.message, &n.prompt].into_iter().any(mentions))
}

/// Whether a notification tells the news.
pub fn told_by(node: &Node) -> bool {
    mentions(&node.title) || mentions(&node.body)
}

fn mentions(text: &Option<String>) -> bool {
    text.as_deref().is_some_and(|t| t.contains(VARIABLE))
}

fn advisories(conn: &mut SqliteConnection, repo_id: i64, version_odoo: i32) -> Vec<Advisory> {
    let mut found: Vec<Advisory> = doodba_project::find(conn, repo_id, version_odoo)
        .and_then(|p| serde_json::from_str::<Vec<doodba_project::Advisory>>(&p.advisories).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|a| Advisory {
            id: a.id,
            package: a.package,
            fixed_in: a.fixed_in,
            summary: a.summary,
            modules: Vec::new(),
        })
        .collect();
    let pins = found.len();
    for row in doodba_project::addon_vulnerabilities(conn, repo_id, version_odoo) {
        let same = |a: &Advisory| a.id == row.osv_id && a.package == row.package;
        match found.iter().position(same) {
            // The project's own pin already says it.
            Some(at) if at < pins => {}
            Some(at) => found[at].modules.push(row.technical_name),
            None => found.push(Advisory {
                summary: dependency_osv::summary(&row.details, &row.package),
                id: row.osv_id,
                package: row.package,
                fixed_in: row.fixed_in,
                modules: vec![row.technical_name],
            }),
        }
    }
    found
}

/// `project`: `org/repo@version`.
pub fn load(
    conn: &mut SqliteConnection,
    project: &str,
    workflow: &str,
    repo_id: i64,
    version_odoo: i32,
    live: bool,
) -> News {
    let key = format!("project:{project}:{workflow}/news");
    let next = module::get_odoo_versions(conn)
        .into_iter()
        .find(|v| *v > version_odoo);
    let addons: Vec<(String, bool)> = match next {
        Some(next) => doodba_project::addons_at(conn, repo_id, version_odoo, next),
        None => Vec::new(),
    };
    let found = advisories(conn, repo_id, version_odoo);
    let current = State {
        next,
        pending: addons
            .iter()
            .filter(|(_, there)| !there)
            .map(|(name, _)| name.clone())
            .collect(),
        advisories: found.iter().map(Advisory::key).collect(),
    };

    let stored = workflow_action::get(conn, &key, !live)
        .flatten()
        .and_then(|json| serde_json::from_str::<State>(&json).ok());
    let mut known = stored.clone().unwrap_or_else(|| current.clone());
    if known.next != next {
        known.next = next;
        known.pending = current.pending.clone();
    }
    // Drop what left the project, add what's pending since: neither is news.
    known
        .pending
        .retain(|name| addons.iter().any(|(n, _)| n == name));
    known.pending.extend(current.pending.iter().cloned());
    known.advisories.retain(|a| current.advisories.contains(a));
    if stored.as_ref() != Some(&known) {
        save(conn, &key, live, &known);
    }

    News {
        next_version: next.map(odoo_version_i32_to_string),
        ported: known
            .pending
            .difference(&current.pending)
            .cloned()
            .collect(),
        pending: current.pending.len(),
        advisories: found
            .into_iter()
            .filter(|a| !known.advisories.contains(&a.key()))
            .collect(),
        current,
        key,
    }
}

fn save(conn: &mut SqliteConnection, key: &str, live: bool, state: &State) {
    let json = serde_json::to_string(state).unwrap_or_default();
    if let Err(err) = workflow_action::record(conn, key, !live, Some(&json)) {
        log::error!("Can't store what '{key}' already told: {err}");
    }
}

impl News {
    pub fn is_empty(&self) -> bool {
        self.ported.is_empty() && self.advisories.is_empty()
    }

    /// The ledger key of a notification of these news: the same ones, once.
    pub fn action_key(&self, node: &str) -> String {
        use sha2::{Digest, Sha256};
        let ids: Vec<String> = self.advisories.iter().map(Advisory::key).collect();
        let text = format!(
            "{:?}\0{}\0{}",
            self.next_version,
            self.ported.join(" "),
            ids.join("\0")
        );
        let digest: String = Sha256::digest(text)
            .iter()
            .take(8)
            .map(|b| format!("{b:02x}"))
            .collect();
        format!("{}/{node}:{digest}", self.key)
    }

    /// They were told: from now on they're known.
    pub fn sent(&self, conn: &mut SqliteConnection, live: bool) {
        save(conn, &self.key, live, &self.current);
    }
}

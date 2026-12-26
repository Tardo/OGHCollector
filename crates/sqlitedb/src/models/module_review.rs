// Copyright Alexandre D. Díaz
//! What to look at first among the modules an installation runs: grave security findings of their
//! current snapshot and known vulnerabilities of the Python dependencies they declare. Not a table;
//! for the Doodba migration plan.
use std::collections::{BTreeMap, BTreeSet};

use diesel::prelude::*;
use diesel::sql_types::{BigInt, Integer, Text};
use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Review {
    pub technical_name: String,
    pub organization: String,
    /// Grave (`error`) static findings: to be reviewed, not confirmed.
    pub grave: usize,
    /// `<package>: <advisory>`.
    pub advisories: BTreeSet<String>,
}

#[derive(QueryableByName)]
struct Row {
    #[diesel(sql_type = Text)]
    technical_name: String,
    #[diesel(sql_type = Text)]
    organization: String,
    #[diesel(sql_type = BigInt)]
    grave: i64,
    #[diesel(sql_type = Text)]
    advisory: String,
}

/// `modules`: (organization, name) at `version_odoo`. Only those with something to review, the
/// ones with vulnerabilities first.
pub fn reviews(
    conn: &mut SqliteConnection,
    modules: &[(String, String)],
    version_odoo: i32,
) -> Vec<Review> {
    let mut found: BTreeMap<(String, String), Review> = BTreeMap::new();
    for row in diesel::sql_query(
        "SELECT m.technical_name, o.name AS organization, COUNT(*) AS grave, '' AS advisory \
         FROM module_security_warning AS w \
         INNER JOIN module_version AS v ON v.id = w.module_version_id \
         INNER JOIN module AS m ON m.id = w.module_id AND m.version_module = v.version_module \
         INNER JOIN gh_repository AS r ON r.id = m.gh_repository_id \
         INNER JOIN gh_organization AS o ON o.id = r.gh_organization_id \
         WHERE w.severity = 'error' AND m.version_odoo = ?1 GROUP BY m.id \
         UNION ALL \
         SELECT DISTINCT m.technical_name, o.name, 0, d.name || ': ' || osv.osv_id \
         FROM dependency_osv AS osv \
         INNER JOIN dependency_module AS dm ON dm.id = osv.dependency_module_id \
         INNER JOIN dependency AS d ON d.id = dm.dependency_id \
         INNER JOIN module AS m ON m.id = dm.module_id \
         INNER JOIN gh_repository AS r ON r.id = m.gh_repository_id \
         INNER JOIN gh_organization AS o ON o.id = r.gh_organization_id \
         WHERE m.version_odoo = ?1",
    )
    .bind::<Integer, _>(version_odoo)
    .load::<Row>(conn)
    .expect("DB error in module_review::reviews")
    {
        let key = (row.organization, row.technical_name);
        if !modules.contains(&key) {
            continue;
        }
        let review = found.entry(key.clone()).or_insert_with(|| Review {
            technical_name: key.1,
            organization: key.0,
            grave: 0,
            advisories: BTreeSet::new(),
        });
        review.grave += row.grave as usize;
        if !row.advisory.is_empty() {
            review.advisories.insert(row.advisory);
        }
    }
    let mut found: Vec<Review> = found.into_values().collect();
    found.sort_by_key(|r| (r.advisories.is_empty(), std::cmp::Reverse(r.grave)));
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::module_security_warning::{self, SecurityWarningInfo};
    use crate::models::{
        dependency_module, dependency_osv, dependency_type, module, module_version,
    };

    #[test]
    fn only_grave_findings_and_vulnerabilities_of_the_asked_modules() {
        let conn = &mut SqliteConnection::establish(":memory:").unwrap();
        crate::run_migrations(conn).unwrap();
        let python = dependency_type::get_by_name(conn, "python").unwrap().id;
        for (name, version_odoo, severity, vulnerable) in [
            ("grave", 170, "error", false),
            ("minor", 170, "warning", false),
            ("vulnerable", 170, "warning", true),
            ("not_asked", 170, "error", true),
            ("minor", 180, "error", true),
        ] {
            let info = module::ManifestInfo {
                technical_name: name.to_string(),
                version_odoo,
                version_module: "1".to_string(),
                git_org: "OCA".to_string(),
                git_repo: "web".to_string(),
                ..Default::default()
            };
            let id = module::add(conn, &info).unwrap().id;
            let version = module_version::get_or_create(conn, &id, "1").unwrap().id;
            let warning = SecurityWarningInfo {
                severity: severity.to_string(),
                ..Default::default()
            };
            module_security_warning::replace_for_module(conn, &id, &version, &[warning]).unwrap();
            if vulnerable {
                let dep = dependency_module::add(conn, &python, "lib==1", &id).unwrap();
                dependency_osv::add(conn, &dep.id, "V1", "", "").unwrap();
            }
        }
        let asked = ["grave", "minor", "vulnerable"].map(|n| ("OCA".to_string(), n.to_string()));
        let found: Vec<_> = reviews(conn, &asked, 170)
            .into_iter()
            .map(|r| {
                (
                    r.technical_name,
                    r.grave,
                    r.advisories.into_iter().collect(),
                )
            })
            .collect();
        let expected = [
            ("vulnerable".to_string(), 0, vec!["lib==1: V1".to_string()]),
            ("grave".to_string(), 1, vec![]),
        ];
        assert_eq!(found, expected);
    }
}

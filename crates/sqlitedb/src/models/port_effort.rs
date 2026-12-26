// Copyright Alexandre D. Díaz
//! Rough size (S/M/L) of porting a module to an Odoo version it isn't at yet, with its reasons.
//! Not a table: read from the newest older version of the module, for the Doodba migration plan.
//!
//! A heuristic to sort work, not hours. It counts what the analysis stores (fields, methods and
//! views); JavaScript, reports and data aren't measured, so a module with none of the former gets
//! no size rather than a small one. The 10/40 cuts split OCA's modules in about 6/3/1 tenths, and
//! the bigger ones did change more between versions (14.0 to 19.0).
use std::collections::{BTreeSet, HashMap, HashSet};

use diesel::prelude::*;
use diesel::sql_types::{BigInt, Bool, Text};
use oghutils::version::odoo_version_i32_to_string;
use serde::Serialize;

use super::{module_migration_note, symbol_impact};
use crate::schema::{gh_organization, gh_repository, module};

/// Up to this many elements is an S.
const SMALL_MAX: i64 = 10;
/// Up to this many is an M; more is an L.
const MEDIUM_MAX: i64 = 40;
/// Breaking API changes (one per kind and file) that raise the size.
const MANY_CHANGES: usize = 3;

/// What a module builds on that Odoo's addons lack at the target.
#[derive(Debug, Clone, Default)]
pub struct CoreImpact {
    pub models: BTreeSet<String>,
    pub methods: usize,
    /// Some symbol couldn't be told.
    pub no_data: bool,
}

/// By (organization, module).
pub type CoreImpacts = HashMap<(String, String), CoreImpact>;

/// `symbol_impact` by module; `None`: it can't be told for this pair. Loads whole versions: cache it.
pub fn core_impacts(conn: &mut SqliteConnection, from: i32, to: i32) -> Option<CoreImpacts> {
    let mut impacts = CoreImpacts::new();
    for symbol in symbol_impact::missing_core_symbols(conn, from, to)? {
        for m in symbol.modules {
            if m.depends_on_core == "no" {
                continue;
            }
            let impact = impacts.entry((m.org_name, m.technical_name)).or_default();
            if symbol.status != "absent" {
                impact.no_data = true;
            } else if symbol.method.is_none() {
                impact.models.insert(symbol.model.clone());
            } else {
                impact.methods += 1;
            }
        }
    }
    Some(impacts)
}

#[derive(Debug, Clone, Serialize)]
pub struct PortEffort {
    pub technical_name: String,
    /// `S` | `M` | `L`; `None`: see `no_size`.
    pub size: Option<&'static str>,
    /// `no_older_version` | `not_analyzed` | `nothing_measured`.
    pub no_size: Option<&'static str>,
    /// `org`, `name` and Odoo version of the row it was judged by.
    pub base: Option<(String, String, String)>,
    /// Fields, methods and views.
    pub elements: i64,
    /// Breaking API changes up to the target, one per kind and file.
    pub api_changes: usize,
    pub missing_models: Vec<String>,
    pub missing_methods: usize,
    /// `false`: missing core symbols couldn't be (fully) told.
    pub core_judged: bool,
    /// It depends directly on a module whose extensions are mostly JavaScript.
    pub maybe_js: bool,
}

fn size(elements: i64, api_changes: usize, missing_models: usize) -> Option<&'static str> {
    if elements == 0 {
        return None;
    }
    let level = usize::from(elements > SMALL_MAX) + usize::from(elements > MEDIUM_MAX);
    let raise = usize::from(api_changes >= MANY_CHANGES || missing_models > 0);
    Some(["S", "M", "L"][(level + raise).min(2)])
}

#[derive(QueryableByName)]
struct FactsRow {
    #[diesel(sql_type = BigInt)]
    module_id: i64,
    #[diesel(sql_type = BigInt)]
    elements: i64,
    #[diesel(sql_type = Bool)]
    maybe_js: bool,
}

#[derive(QueryableByName)]
struct NoteRow {
    #[diesel(sql_type = BigInt)]
    module_id: i64,
    #[diesel(sql_type = Text)]
    message: String,
}

/// `modules`: (name to report, name it had before the target). `impacts` answers `core_impacts`
/// for (version, `to`), asked once per version.
pub fn estimate(
    conn: &mut SqliteConnection,
    modules: &[(String, String)],
    to: i32,
    mut impacts: impl FnMut(&mut SqliteConnection, i32) -> Option<CoreImpacts>,
) -> Vec<PortEffort> {
    let names: HashSet<&String> = modules.iter().flat_map(|(new, old)| [new, old]).collect();
    // Newest first, so the first row of a name is its base.
    let mut bases: HashMap<String, (i64, i32, i32, String)> = HashMap::new();
    for (name, id, version, analysis, org) in module::table
        .inner_join(gh_repository::table.on(gh_repository::id.eq(module::gh_repository_id)))
        .inner_join(
            gh_organization::table.on(gh_organization::id.eq(gh_repository::gh_organization_id)),
        )
        .filter(
            module::technical_name
                .eq_any(names)
                .and(module::version_odoo.lt(to))
                .and(module::installable),
        )
        .order((module::version_odoo.desc(), module::id.asc()))
        .select((
            module::technical_name,
            module::id,
            module::version_odoo,
            module::analysis_version,
            gh_organization::name,
        ))
        .load::<(String, i64, i32, i32, String)>(conn)
        .expect("DB error in port_effort::estimate")
    {
        bases.entry(name).or_insert((id, version, analysis, org));
    }

    let ids = bases
        .values()
        .map(|b| b.0.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let current = "FROM module AS m INNER JOIN module_version AS v \
                   ON v.module_id = m.id AND v.version_module = m.version_module";
    let facts: HashMap<i64, FactsRow> = diesel::sql_query(format!(
        "SELECT m.id AS module_id, \
          (SELECT COUNT(*) FROM module_model AS mm INNER JOIN module_model_field AS f \
           ON f.module_model_id = mm.id WHERE mm.module_version_id = v.id) \
          + (SELECT COUNT(*) FROM module_model AS mm INNER JOIN module_model_method AS me \
             ON me.module_model_id = mm.id WHERE mm.module_version_id = v.id) \
          + (SELECT COUNT(*) FROM module_view AS mv WHERE mv.module_version_id = v.id) AS elements, \
          EXISTS (SELECT 1 FROM dependency_module AS dm \
           INNER JOIN dependency AS d ON d.id = dm.dependency_id \
           WHERE dm.module_id = m.id AND d.name IN ('web', 'website', 'point_of_sale')) AS maybe_js \
         {current} WHERE m.id IN ({ids})"
    ))
    .load::<FactsRow>(conn)
    .expect("DB error in port_effort::estimate")
    .into_iter()
    .map(|r| (r.module_id, r))
    .collect();
    let mut api_changes: HashMap<i64, usize> = HashMap::new();
    for note in diesel::sql_query(format!(
        "SELECT m.id AS module_id, n.message {current} \
         INNER JOIN module_migration_note AS n ON n.module_version_id = v.id \
         WHERE n.severity = ? AND m.id IN ({ids})"
    ))
    .bind::<Text, _>(module_migration_note::SEVERITY_WARNING)
    .load::<NoteRow>(conn)
    .expect("DB error in port_effort::estimate")
    {
        if module_migration_note::applies_at(&note.message, to) {
            *api_changes.entry(note.module_id).or_default() += 1;
        }
    }

    let mut impacts_from: HashMap<i32, Option<CoreImpacts>> = HashMap::new();
    modules
        .iter()
        .map(|(new, old)| {
            let mut effort = PortEffort {
                technical_name: new.clone(),
                size: None,
                no_size: Some("no_older_version"),
                base: None,
                elements: 0,
                api_changes: 0,
                missing_models: Vec::new(),
                missing_methods: 0,
                core_judged: false,
                maybe_js: false,
            };
            let Some((name, (id, version, analysis, org))) = bases
                .get_key_value(new)
                .or_else(|| bases.get_key_value(old))
            else {
                return effort;
            };
            effort.base = Some((
                org.clone(),
                name.clone(),
                odoo_version_i32_to_string(*version),
            ));
            let Some(fact) = facts.get(id).filter(|_| *analysis > 0) else {
                effort.no_size = Some("not_analyzed");
                return effort;
            };
            effort.elements = fact.elements;
            effort.maybe_js = fact.maybe_js;
            effort.api_changes = api_changes.get(id).copied().unwrap_or_default();
            if let Some(all) = impacts_from
                .entry(*version)
                .or_insert_with(|| impacts(conn, *version))
            {
                let impact = all.get(&(org.clone(), name.clone())).cloned();
                let impact = impact.unwrap_or_default();
                effort.core_judged = !impact.no_data;
                effort.missing_models = impact.models.into_iter().collect();
                effort.missing_methods = impact.methods;
            }
            effort.size = size(
                effort.elements,
                effort.api_changes,
                effort.missing_models.len(),
            );
            effort.no_size = effort.size.is_none().then_some("nothing_measured");
            effort
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::module::{self, ManifestInfo};
    use crate::models::module_code_analysis::ViewAnalysisInfo;
    use crate::models::{module_version, module_view};
    use diesel_migrations::{embed_migrations, EmbeddedMigrations, MigrationHarness};

    const MIGRATIONS: EmbeddedMigrations = embed_migrations!("../../migrations");

    #[test]
    fn size_levels() {
        assert_eq!(size(0, 9, 9), None);
        assert_eq!(size(1, 0, 0), Some("S"));
        assert_eq!(size(10, 2, 0), Some("S"));
        assert_eq!(size(11, 0, 0), Some("M"));
        assert_eq!(size(40, 0, 0), Some("M"));
        assert_eq!(size(41, 0, 0), Some("L"));
        assert_eq!(size(10, 3, 0), Some("M"));
        assert_eq!(size(10, 3, 1), Some("M"));
        assert_eq!(size(40, 0, 1), Some("L"));
        assert_eq!(size(41, 3, 1), Some("L"));
    }

    fn add(conn: &mut SqliteConnection, name: &str, version_odoo: u8, views: usize) -> i64 {
        let m = module::add(
            conn,
            &ManifestInfo {
                technical_name: name.to_string(),
                source_path: name.to_string(),
                name: name.to_string(),
                version_odoo,
                version_module: "1".to_string(),
                installable: true,
                git_org: "OCA".to_string(),
                git_repo: "repo".to_string(),
                ..Default::default()
            },
        )
        .unwrap();
        let v = module_version::get_or_create(conn, &m.id, "1").unwrap();
        let views: Vec<ViewAnalysisInfo> = (0..views)
            .map(|i| ViewAnalysisInfo {
                xml_id: format!("v{i}"),
                ..Default::default()
            })
            .collect();
        module_view::replace_for_module(conn, &m.id, &v.id, &views).unwrap();
        let note = |message: &str| module_migration_note::MigrationConsiderationInfo {
            severity: module_migration_note::SEVERITY_WARNING.to_string(),
            code: "c".to_string(),
            message: message.to_string(),
            ..Default::default()
        };
        let notes = [note("Migrating to 18.0: x"), note("Migrating to 19.0: y")];
        module_migration_note::replace_for_module(conn, &m.id, &v.id, &notes).unwrap();
        module::set_analysis_version(conn, &m.id, module::ANALYSIS_VERSION).unwrap();
        m.id
    }

    #[test]
    fn estimate_judges_by_the_newest_older_version() {
        let conn = &mut SqliteConnection::establish(":memory:").unwrap();
        conn.run_pending_migrations(MIGRATIONS).unwrap();
        add(conn, "a", 160, 1);
        add(conn, "a", 170, 12);
        add(conn, "a", 190, 50); // later than the target: not its base
        add(conn, "old_name", 170, 2);
        add(conn, "only_later", 190, 5);
        add(conn, "empty", 170, 0);
        let failed = add(conn, "failed", 170, 5);
        module::set_analysis_version(conn, &failed, 0).unwrap();

        let same = |n: &str| (n.to_string(), n.to_string());
        let modules = [
            same("a"),
            ("new_name".to_string(), "old_name".to_string()),
            same("only_later"),
            same("empty"),
            same("failed"),
        ];
        let mut asked = Vec::new();
        let found = estimate(conn, &modules, 180, |_, from| {
            asked.push(from);
            let impact = CoreImpact {
                models: BTreeSet::from(["gone".to_string()]),
                ..Default::default()
            };
            let key = ("OCA".to_string(), "old_name".to_string());
            Some(CoreImpacts::from([(key, impact)]))
        });
        assert_eq!(asked, [170]);
        let sizes: Vec<_> = found.iter().map(|e| (e.size, e.no_size)).collect();
        assert_eq!(
            sizes,
            [
                (Some("M"), None),
                (Some("M"), None), // raised by the missing model
                (None, Some("no_older_version")),
                (None, Some("nothing_measured")),
                (None, Some("not_analyzed")),
            ]
        );
        assert_eq!(found[0].api_changes, 1);
        assert_eq!(found[0].elements, 12);
        assert_eq!(found[1].base.as_ref().unwrap().1, "old_name");
        assert_eq!(found[1].missing_models, ["gone"]);
        assert!(estimate(conn, &[], 180, |_, _| None).is_empty());
    }
}

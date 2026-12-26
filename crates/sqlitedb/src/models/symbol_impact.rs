// Copyright Alexandre D. Díaz
//! Core symbols a module builds on at one Odoo version that Odoo's own addons no longer have at
//! another: models it inherits, and public methods it redefines. Not a table: read from the stored
//! code analysis (current snapshot of each module), shared by the server's `/migration` and MCP's
//! `find_missing_core_symbols`.
//!
//! "Absent" is what the stored data shows, not that the module breaks: a missing `_inherit` target
//! normally stops it from loading, but a redefined method nobody calls any more may be just dead
//! code. A method still inherited (a mixin, `base`, or the ORM: `orm_method`) isn't absent. When
//! the core module that had the symbol isn't indexed at the target, not even under the name
//! OpenUpgrade gives it, the answer is `no_data`; so is a method's while the target's ORM hasn't been
//! collected, and every symbol's while some Odoo module there awaits analysis or fails it (it may be
//! the one that has it now; `pending_core_analysis` names them). A file of the
//! core module that couldn't be parsed there (`skipped_files`) only makes that module's symbols
//! `no_data`. `providers` names the other addons that create a missing model at the target,
//! whatever the status. A module that doesn't depend on any core module that had the symbol is
//! listed too, but told apart (`depends_on_core`): a mere name match, or a missing `depends`. Private
//! methods aren't collected, so not covered.
//!
//! On a workspace pool the modules listed are the workspace's; Odoo's side is read from `main.*`.
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use diesel::prelude::*;
use diesel::sql_types::{BigInt, Bool, Integer, Nullable, Text};
use serde::{Deserialize, Serialize};

use super::{module, openupgrade_rename, orm_method};

pub const CORE_ORG: &str = "odoo";

#[derive(Debug, Clone, Serialize)]
pub struct AffectedModule {
    pub technical_name: String,
    pub org_name: String,
    pub repository: String,
    /// Core methods of a missing model it redefines (empty for a missing method).
    pub methods: Vec<String>,
    /// The module exists at the target version too, under its name or the one OpenUpgrade
    /// renamed or merged it into: its port probably dealt with this.
    pub at_target: bool,
    /// It is, and its version there still builds on the symbol: ported, but not dealt with.
    pub still_used: bool,
    /// `yes` | `no` | `unknown`: it depends, directly or not, on one of the symbol's
    /// `core_modules` (`unknown`: not seen, but some dependency isn't indexed).
    pub depends_on_core: &'static str,
}

/// A Python file of an Odoo module that couldn't be read: it may define the symbol.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, QueryableByName)]
pub struct SkippedFile {
    #[diesel(sql_type = Text)]
    pub technical_name: String,
    /// Relative to the module's folder.
    #[diesel(sql_type = Text)]
    pub file: String,
}

/// An addon that isn't Odoo's and creates a model.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, QueryableByName)]
pub struct Provider {
    #[diesel(sql_type = Text)]
    pub org_name: String,
    #[diesel(sql_type = Text)]
    pub repository: String,
    #[diesel(sql_type = Text)]
    pub technical_name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct MissingSymbol {
    pub model: String,
    /// `None`: the whole model is missing.
    pub method: Option<String>,
    /// `absent` | `no_data` (a core module that had it, or for a method the ORM, isn't
    /// indexed at the target, one of its files there couldn't be parsed, or some Odoo
    /// module there awaits re-analysis).
    pub status: &'static str,
    /// Odoo's modules that had it at the base version.
    pub core_modules: Vec<String>,
    /// Other addons (any workspace) that create the missing model at the target. Empty for a method.
    pub providers: Vec<Provider>,
    /// Files of `core_modules` (by their name there) that couldn't be parsed at the target.
    pub skipped_files: Vec<SkippedFile>,
    pub modules: Vec<AffectedModule>,
}

#[derive(QueryableByName)]
struct ClassRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = Text)]
    technical_name: String,
    #[diesel(sql_type = Text)]
    org_name: String,
    #[diesel(sql_type = Text)]
    repository: String,
    #[diesel(sql_type = Text)]
    model_name: String,
    #[diesel(sql_type = Nullable<Text>)]
    inherit_from: Option<String>,
    #[diesel(sql_type = Bool)]
    is_new_model: bool,
}

impl ClassRow {
    fn parents(&self) -> impl Iterator<Item = &str> {
        self.inherit_from
            .as_deref()
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|p| !p.is_empty())
    }

    /// Models it builds on: its parents, and the one it extends.
    fn inherited(&self) -> BTreeSet<&str> {
        self.parents()
            .chain((!self.is_new_model).then_some(self.model_name.as_str()))
            .collect()
    }
}

#[derive(QueryableByName)]
struct MethodRow {
    #[diesel(sql_type = BigInt)]
    module_model_id: i64,
    #[diesel(sql_type = Text)]
    name: String,
}

#[derive(QueryableByName)]
struct NameRow {
    #[diesel(sql_type = Text)]
    technical_name: String,
}

#[derive(QueryableByName)]
struct ProviderRow {
    #[diesel(sql_type = Text)]
    model_name: String,
    #[diesel(embed)]
    provider: Provider,
}

#[derive(QueryableByName)]
struct DependsRow {
    #[diesel(sql_type = Text)]
    technical_name: String,
    #[diesel(sql_type = Nullable<Text>)]
    depends: Option<String>,
}

/// Every module at one version (any workspace) with its direct dependencies.
struct Depends(HashMap<String, Vec<String>>);

impl Depends {
    fn load(conn: &mut SqliteConnection, version_odoo: i32) -> Depends {
        let mut graph: HashMap<String, Vec<String>> = HashMap::new();
        for row in diesel::sql_query(
            "SELECT m.technical_name, d.name AS depends FROM main.module AS m \
             LEFT JOIN (dependency_module AS dm \
              INNER JOIN dependency AS d ON d.id = dm.dependency_id \
              INNER JOIN dependency_type AS dt ON dt.id = d.dependency_type_id AND dt.name = 'module') \
             ON dm.module_id = m.id WHERE m.version_odoo = ?",
        )
        .bind::<Integer, _>(version_odoo)
        .load::<DependsRow>(conn)
        .expect("DB error in symbol_impact::Depends::load")
        {
            graph
                .entry(row.technical_name)
                .or_default()
                .extend(row.depends);
        }
        Depends(graph)
    }

    /// Whether `module` depends, directly or not, on any of `targets` (`base` always: implicit).
    fn on_any(&self, module: &str, targets: &BTreeSet<String>) -> &'static str {
        let mut seen = HashSet::new();
        let mut pending = vec![module, "base"];
        let mut complete = true;
        while let Some(name) = pending.pop() {
            if !seen.insert(name) {
                continue;
            }
            if targets.contains(name) {
                return "yes";
            }
            match self.0.get(name) {
                Some(depends) => pending.extend(depends.iter().map(String::as_str)),
                None => complete = false,
            }
        }
        if complete {
            "no"
        } else {
            "unknown"
        }
    }
}

type Classes = Vec<(ClassRow, Vec<String>)>;

/// Model classes, with their public methods, of the current snapshot of every installable module
/// at a version: Odoo's (`core`, any workspace) or everyone else's (this pool's workspace).
fn load_classes(conn: &mut SqliteConnection, version_odoo: i32, core: bool) -> Classes {
    let (schema, op) = if core { ("main.", "=") } else { ("", "<>") };
    let from = format!(
        "FROM {schema}module AS m \
         INNER JOIN {schema}gh_repository AS repo ON repo.id = m.gh_repository_id \
         INNER JOIN {schema}gh_organization AS org ON org.id = repo.gh_organization_id \
         INNER JOIN module_version AS v ON v.module_id = m.id AND v.version_module = m.version_module \
         INNER JOIN module_model AS mm ON mm.module_version_id = v.id"
    );
    let filter = format!("WHERE m.version_odoo = ? AND m.installable AND org.name {op} ?");
    let mut methods: HashMap<i64, Vec<String>> = HashMap::new();
    for row in diesel::sql_query(format!(
        "SELECT me.module_model_id, me.name {from} \
         INNER JOIN module_model_method AS me ON me.module_model_id = mm.id {filter}"
    ))
    .bind::<Integer, _>(version_odoo)
    .bind::<Text, _>(CORE_ORG)
    .load::<MethodRow>(conn)
    .expect("DB error in symbol_impact::load_classes")
    {
        methods
            .entry(row.module_model_id)
            .or_default()
            .push(row.name);
    }
    diesel::sql_query(format!(
        "SELECT mm.id, m.technical_name, org.name AS org_name, repo.name AS repository, \
         mm.model_name, mm.inherit_from, mm.is_new_model {from} {filter}"
    ))
    .bind::<Integer, _>(version_odoo)
    .bind::<Text, _>(CORE_ORG)
    .load::<ClassRow>(conn)
    .expect("DB error in symbol_impact::load_classes")
    .into_iter()
    .map(|c| {
        let own = methods.remove(&c.id).unwrap_or_default();
        (c, own)
    })
    .collect()
}

#[derive(Default)]
struct CoreModel {
    /// Modules that create it, else (none seen) those that extend it.
    created_by: BTreeSet<String>,
    extended_by: BTreeSet<String>,
    parents: HashSet<String>,
    /// Method -> modules that define it.
    methods: HashMap<String, BTreeSet<String>>,
}

/// Odoo's own addons at one version.
struct Core(HashMap<String, CoreModel>);

impl Core {
    fn load(conn: &mut SqliteConnection, version_odoo: i32) -> Core {
        let mut models: HashMap<String, CoreModel> = HashMap::new();
        for (class, methods) in load_classes(conn, version_odoo, true) {
            let model = models.entry(class.model_name.clone()).or_default();
            model.parents.extend(class.parents().map(str::to_string));
            if class.is_new_model {
                model.created_by.insert(class.technical_name.clone());
            } else {
                model.extended_by.insert(class.technical_name.clone());
            }
            for method in methods {
                model
                    .methods
                    .entry(method)
                    .or_default()
                    .insert(class.technical_name.clone());
            }
        }
        Core(models)
    }

    fn model_modules(&self, model: &str) -> Option<&BTreeSet<String>> {
        self.0.get(model).map(|m| match m.created_by.is_empty() {
            true => &m.extended_by,
            false => &m.created_by,
        })
    }

    /// Modules defining `method` on `model` or on anything it inherits (`base` included: every
    /// model does). Empty = nobody.
    fn method_modules(&self, model: &str, method: &str) -> BTreeSet<String> {
        let mut found = BTreeSet::new();
        let mut seen = HashSet::new();
        let mut pending = vec![model, "base"];
        while let Some(name) = pending.pop() {
            if !seen.insert(name) {
                continue;
            }
            if let Some(m) = self.0.get(name) {
                found.extend(m.methods.get(method).into_iter().flatten().cloned());
                pending.extend(m.parents.iter().map(String::as_str));
            }
        }
        found
    }
}

/// Models the addons that aren't Odoo's create at one version, in any workspace, and which do.
fn created_elsewhere(
    conn: &mut SqliteConnection,
    version_odoo: i32,
) -> HashMap<String, BTreeSet<Provider>> {
    let mut models: HashMap<String, BTreeSet<Provider>> = HashMap::new();
    for row in diesel::sql_query(
        "SELECT DISTINCT mm.model_name, org.name AS org_name, repo.name AS repository, \
         m.technical_name FROM main.module AS m \
         INNER JOIN main.gh_repository AS repo ON repo.id = m.gh_repository_id \
         INNER JOIN main.gh_organization AS org ON org.id = repo.gh_organization_id \
         INNER JOIN module_version AS v ON v.module_id = m.id AND v.version_module = m.version_module \
         INNER JOIN module_model AS mm ON mm.module_version_id = v.id \
         WHERE m.version_odoo = ? AND m.installable AND org.name <> ? AND mm.is_new_model",
    )
    .bind::<Integer, _>(version_odoo)
    .bind::<Text, _>(CORE_ORG)
    .load::<ProviderRow>(conn)
    .expect("DB error in symbol_impact::created_elsewhere")
    {
        models
            .entry(row.model_name)
            .or_default()
            .insert(row.provider);
    }
    models
}

/// Odoo's modules at a version whose stored analysis is of older rules, or that have none (not
/// done yet, or failed): what they have may not be extracted, so nothing is `absent` meanwhile.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PendingAnalysis {
    pub count: usize,
    /// The first ones by name, `PENDING_SHOWN` at most.
    pub modules: Vec<String>,
}

/// Enough to name the ones that keep failing; during a re-analysis it's most of Odoo.
const PENDING_SHOWN: usize = 20;

pub fn pending_core_analysis(conn: &mut SqliteConnection, version_odoo: i32) -> PendingAnalysis {
    // % 1000: the collector's stamp adds 1000s for the analyses a workflow doesn't run.
    let mut modules: Vec<String> = diesel::sql_query(
        "SELECT m.technical_name FROM main.module AS m \
         INNER JOIN main.gh_repository AS repo ON repo.id = m.gh_repository_id \
         INNER JOIN main.gh_organization AS org ON org.id = repo.gh_organization_id \
         WHERE m.version_odoo = ? AND org.name = ? AND m.analysis_version % 1000 < ? \
         ORDER BY m.technical_name",
    )
    .bind::<Integer, _>(version_odoo)
    .bind::<Text, _>(CORE_ORG)
    .bind::<Integer, _>(module::ANALYSIS_VERSION)
    .load::<NameRow>(conn)
    .expect("DB error in symbol_impact::pending_core_analysis")
    .into_iter()
    .map(|r| r.technical_name)
    .collect();
    let count = modules.len();
    modules.truncate(PENDING_SHOWN);
    PendingAnalysis { count, modules }
}

fn skipped_core_files(conn: &mut SqliteConnection, version_odoo: i32) -> Vec<SkippedFile> {
    diesel::sql_query(
        "SELECT m.technical_name, s.file FROM module_skipped_file AS s \
         INNER JOIN main.module AS m ON m.id = s.module_id \
         INNER JOIN main.gh_repository AS repo ON repo.id = m.gh_repository_id \
         INNER JOIN main.gh_organization AS org ON org.id = repo.gh_organization_id \
         WHERE m.version_odoo = ? AND org.name = ? AND m.installable \
         ORDER BY m.technical_name, s.file",
    )
    .bind::<Integer, _>(version_odoo)
    .bind::<Text, _>(CORE_ORG)
    .load(conn)
    .expect("DB error in symbol_impact::skipped_core_files")
}

/// Missing core symbols of the modules at `from`, judged at `to`; most affected modules first.
/// `None` when it can't be told: not a forward pair, or no analyzed Odoo addons at either version.
pub fn missing_core_symbols(
    conn: &mut SqliteConnection,
    from: i32,
    to: i32,
) -> Option<Vec<MissingSymbol>> {
    judge(conn, from, to, false)
}

/// What the modules at `to` still build on that Odoo had at `from` and no longer has: the same
/// answer looking back. A model another addon creates now isn't missing.
pub fn leftover_core_symbols(
    conn: &mut SqliteConnection,
    from: i32,
    to: i32,
) -> Option<Vec<MissingSymbol>> {
    judge(conn, from, to, true)
}

fn judge(
    conn: &mut SqliteConnection,
    from: i32,
    to: i32,
    leftover: bool,
) -> Option<Vec<MissingSymbol>> {
    if from >= to {
        return None;
    }
    let (old, new) = (Core::load(conn, from), Core::load(conn, to));
    if old.0.is_empty() || new.0.is_empty() {
        return None;
    }
    let pending = pending_core_analysis(conn, to).count > 0;
    let skipped_at_to = skipped_core_files(conn, to);
    let orm_at_to = orm_method::names(conn, to);
    let core_at_to: HashSet<String> = diesel::sql_query(
        "SELECT m.technical_name FROM main.module AS m \
         INNER JOIN main.gh_repository AS repo ON repo.id = m.gh_repository_id \
         INNER JOIN main.gh_organization AS org ON org.id = repo.gh_organization_id \
         WHERE m.version_odoo = ? AND org.name = ? AND m.analysis_version > 0",
    )
    .bind::<Integer, _>(to)
    .bind::<Text, _>(CORE_ORG)
    .load::<NameRow>(conn)
    .expect("DB error in symbol_impact::missing_core_symbols")
    .into_iter()
    .map(|r| r.technical_name)
    .collect();
    let renames = openupgrade_rename::between(conn, from, to);
    // Indexed at `to`, under its name or the one OpenUpgrade records.
    let indexed = |name: &String| {
        core_at_to.contains(name) || core_at_to.contains(openupgrade_rename::follow(&renames, name))
    };
    let at_target: HashSet<String> = module::installable_everywhere(conn, to)
        .into_iter()
        .map(|m| m.technical_name)
        .collect();

    let names_at_to = |name: &str| {
        let new_name = openupgrade_rename::follow(&renames, name);
        [name.to_string(), new_name.to_string()]
    };

    let users_at = if leftover { to } else { from };
    let depends = Depends::load(conn, users_at);
    let created_elsewhere = created_elsewhere(conn, to);
    // What each module builds on at `to`: (module, model, method; `None` = the model itself).
    let mut used_at_to: HashSet<(String, String, Option<String>)> = HashSet::new();
    for (class, methods) in load_classes(conn, to, false) {
        let name = &class.technical_name;
        for model in class.inherited() {
            // Taken over by another addon: it's there.
            if created_elsewhere.contains_key(model) {
                continue;
            }
            used_at_to.insert((name.clone(), model.to_string(), None));
        }
        if !class.is_new_model {
            used_at_to.extend(
                methods
                    .into_iter()
                    .map(|m| (name.clone(), class.model_name.clone(), Some(m))),
            );
        }
    }

    // (model, method) -> (core modules, module (org, repository, name) -> redefined methods)
    type Users = BTreeMap<(String, String, String), BTreeSet<String>>;
    let mut found: BTreeMap<(String, Option<String>), (BTreeSet<String>, Users)> = BTreeMap::new();
    for (class, methods) in load_classes(conn, users_at, false) {
        let key = (
            class.org_name.clone(),
            class.repository.clone(),
            class.technical_name.clone(),
        );
        for model in class.inherited() {
            let Some(created_by) = old.model_modules(model) else {
                continue;
            };
            let extends = !class.is_new_model && model == class.model_name;
            let redefined = methods.iter().filter(|_| extends).filter_map(|method| {
                let defined_by = old.method_modules(model, method);
                (!defined_by.is_empty()).then_some((method, defined_by))
            });
            if !new.0.contains_key(model) {
                if leftover && created_elsewhere.contains_key(model) {
                    continue;
                }
                found
                    .entry((model.to_string(), None))
                    .or_insert_with(|| (created_by.clone(), Users::new()))
                    .1
                    .entry(key.clone())
                    .or_default()
                    .extend(redefined.map(|(method, _)| method.clone()));
                continue;
            }
            for (method, defined_by) in redefined {
                if orm_at_to.contains(method) || !new.method_modules(model, method).is_empty() {
                    continue;
                }
                found
                    .entry((model.to_string(), Some(method.clone())))
                    .or_insert_with(|| (defined_by, Users::new()))
                    .1
                    .entry(key.clone())
                    .or_default();
            }
        }
    }

    let mut symbols: Vec<MissingSymbol> = found
        .into_iter()
        .map(|((model, method), (core_modules, users))| {
            // Looking back, its dependencies carry today's names.
            let mut had_it = core_modules.clone();
            if leftover {
                had_it.extend(core_modules.iter().flat_map(|name| names_at_to(name)));
            }
            let names: BTreeSet<String> = core_modules
                .iter()
                .flat_map(|name| names_at_to(name))
                .collect();
            let skipped_files: Vec<SkippedFile> = skipped_at_to
                .iter()
                .filter(|s| names.contains(&s.technical_name))
                .cloned()
                .collect();
            MissingSymbol {
                status: match !pending
                    && skipped_files.is_empty()
                    && core_modules.iter().all(indexed)
                    && (method.is_none() || !orm_at_to.is_empty())
                {
                    true => "absent",
                    false => "no_data",
                },
                modules: users
                    .into_iter()
                    .map(
                        |((org_name, repository, technical_name), methods)| AffectedModule {
                            at_target: names_at_to(&technical_name)
                                .iter()
                                .any(|name| at_target.contains(name)),
                            still_used: names_at_to(&technical_name).iter().any(|name| {
                                used_at_to.contains(&(name.clone(), model.clone(), method.clone()))
                            }),
                            depends_on_core: depends.on_any(&technical_name, &had_it),
                            technical_name,
                            org_name,
                            repository,
                            methods: methods.into_iter().collect(),
                        },
                    )
                    .collect(),
                core_modules: core_modules.into_iter().collect(),
                providers: match method {
                    None => created_elsewhere
                        .get(&model)
                        .into_iter()
                        .flatten()
                        .cloned()
                        .collect(),
                    Some(_) => Vec::new(),
                },
                skipped_files,
                model,
                method,
            }
        })
        .collect();
    // Stable: ties stay by name.
    symbols.sort_by_key(|s| (s.status != "absent", std::cmp::Reverse(s.modules.len())));
    Some(symbols)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::module_code_analysis::{MethodAnalysisInfo, ModelAnalysisInfo};
    use crate::models::{
        dependency_module, dependency_type, module_model, module_skipped_file, module_version,
    };
    use diesel_migrations::{embed_migrations, EmbeddedMigrations, MigrationHarness};

    const MIGRATIONS: EmbeddedMigrations = embed_migrations!("../../migrations");

    /// A class: `name` created (`Some(false)` inherits), its parents, its methods.
    fn class(name: &str, new: bool, parents: &[&str], methods: &[&str]) -> ModelAnalysisInfo {
        ModelAnalysisInfo {
            model_name: name.to_string(),
            is_new_model: new,
            inherit_from: parents.iter().map(|p| p.to_string()).collect(),
            methods: methods
                .iter()
                .map(|m| MethodAnalysisInfo {
                    name: m.to_string(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    fn add(
        conn: &mut SqliteConnection,
        org: &str,
        name: &str,
        version_odoo: u8,
        version_module: &str,
        models: &[ModelAnalysisInfo],
    ) -> i64 {
        let m = module::add(
            conn,
            &module::ManifestInfo {
                technical_name: name.to_string(),
                source_path: name.to_string(),
                name: name.to_string(),
                version_odoo,
                version_module: version_module.to_string(),
                installable: true,
                git_org: org.to_string(),
                git_repo: "repo".to_string(),
                ..Default::default()
            },
        )
        .unwrap();
        let v = module_version::get_or_create(conn, &m.id, version_module).unwrap();
        module_model::replace_for_module(conn, &m.id, &v.id, models).unwrap();
        module::set_analysis_version(conn, &m.id, module::ANALYSIS_VERSION).unwrap();
        m.id
    }

    fn depend(conn: &mut SqliteConnection, module_id: i64, on: &str) {
        let kind = dependency_type::get_by_name(conn, "module").unwrap();
        dependency_module::add(conn, &kind.id, on, &module_id).unwrap();
    }

    // The cases checked by hand against Odoo 19.0's source: a model gone with
    // its module merged elsewhere, a method gone, and what isn't missing: ORM
    // methods, one moved to a mixin, one inherited from `base`.
    #[test]
    fn missing_symbols_are_told_from_inherited_ones() {
        let conn = &mut SqliteConnection::establish(":memory:").unwrap();
        conn.run_pending_migrations(MIGRATIONS).unwrap();
        add(
            conn,
            "odoo",
            "base",
            180,
            "1",
            &[class("base", true, &[], &["get_views"])],
        );
        add(
            conn,
            "odoo",
            "base",
            190,
            "1",
            &[class("base", true, &[], &["get_views"])],
        );
        add(
            conn,
            "odoo",
            "hr_contract",
            180,
            "1",
            &[class("hr.contract", true, &[], &["write"])],
        );
        add(
            conn,
            "odoo",
            "hr",
            190,
            "1",
            &[class("hr.version", true, &[], &[])],
        );
        add(
            conn,
            "odoo",
            "membership",
            180,
            "1",
            &[class("membership.line", true, &[], &[])],
        );
        let po = ["button_done", "init", "toggle_active", "moved", "get_views"];
        add(
            conn,
            "odoo",
            "purchase",
            180,
            "1",
            &[class("purchase.order", true, &[], &po)],
        );
        add(
            conn,
            "odoo",
            "purchase",
            190,
            "1",
            &[
                class("purchase.order", true, &["po.mixin"], &[]),
                class("po.mixin", true, &[], &["moved"]),
            ],
        );
        let renames = [("hr_contract".to_string(), "hr".to_string(), true)];
        openupgrade_rename::replace_for_version(conn, 190, &renames).unwrap();
        let orm = ["init", "toggle_active", "write"].map(str::to_string);
        orm_method::replace_for_version(conn, 190, &orm).unwrap();

        // Its older snapshot redefined something else: only the current one counts.
        add(
            conn,
            "OCA",
            "po_x",
            180,
            "1",
            &[class("hr.contract", false, &["hr.contract"], &[])],
        );
        let own = [&po[..], &["own_method"]].concat();
        let po_x = add(
            conn,
            "OCA",
            "po_x",
            180,
            "2",
            &[class("purchase.order", false, &["purchase.order"], &own)],
        );
        add(conn, "OCA", "po_x", 190, "1", &[]);
        let contract_x = add(
            conn,
            "OCA",
            "contract_x",
            180,
            "1",
            &[
                class("hr.contract", false, &["hr.contract"], &["write", "own"]),
                class("x.wizard", true, &["membership.line"], &["write"]),
            ],
        );

        // hr_contract through another module, never membership; po_x's one isn't indexed.
        let bridge = add(conn, "OCA", "bridge", 180, "1", &[]);
        depend(conn, contract_x, "bridge");
        depend(conn, bridge, "hr_contract");
        depend(conn, po_x, "not_indexed");

        let found: Vec<_> = missing_core_symbols(conn, 180, 190)
            .unwrap()
            .into_iter()
            .map(|s| {
                let users: Vec<_> = s
                    .modules
                    .into_iter()
                    .map(|m| {
                        (
                            m.technical_name,
                            m.methods.join(","),
                            m.at_target,
                            m.depends_on_core,
                        )
                    })
                    .collect();
                (s.model, s.method, s.status, s.core_modules.join(","), users)
            })
            .collect();
        let expected = [
            (
                "hr.contract",
                None,
                "absent",
                "hr_contract",
                ("contract_x", "write", false, "yes"),
            ),
            (
                "purchase.order",
                Some("button_done"),
                "absent",
                "purchase",
                ("po_x", "", true, "unknown"),
            ),
            (
                "membership.line",
                None,
                "no_data",
                "membership",
                ("contract_x", "", false, "no"),
            ),
        ]
        .map(
            |(model, method, status, core, (user, methods, at_target, depends))| {
                (
                    model.to_string(),
                    method.map(str::to_string),
                    status,
                    core.to_string(),
                    vec![(user.to_string(), methods.to_string(), at_target, depends)],
                )
            },
        );
        assert_eq!(found, expected);

        // Ported, but redefining it still.
        let still_used = |conn: &mut SqliteConnection| {
            let found = missing_core_symbols(conn, 180, 190).unwrap();
            let s = found.iter().find(|s| s.model == "purchase.order").unwrap();
            s.modules[0].still_used
        };
        assert!(!still_used(conn));
        let port = class(
            "purchase.order",
            false,
            &["purchase.order"],
            &["button_done"],
        );
        add(conn, "OCA", "po_x", 190, "2", &[port]);
        assert!(still_used(conn));

        // Ported under the name OpenUpgrade records.
        let contract_x = |conn: &mut SqliteConnection| {
            let found = missing_core_symbols(conn, 180, 190).unwrap();
            let s = found.iter().find(|s| s.model == "hr.contract").unwrap();
            (s.modules[0].at_target, s.modules[0].still_used)
        };
        assert_eq!(contract_x(conn), (false, false));
        let renames = [("hr_contract", "hr"), ("contract_x", "version_x")]
            .map(|(old, new)| (old.to_string(), new.to_string(), false));
        openupgrade_rename::replace_for_version(conn, 190, &renames).unwrap();
        add(conn, "OCA", "version_x", 190, "1", &[]);
        assert_eq!(contract_x(conn), (true, false));
        let port = class("hr.contract", false, &["hr.contract"], &[]);
        add(conn, "OCA", "version_x", 190, "2", &[port]);
        assert_eq!(contract_x(conn), (true, true));

        // Looking back from 19.0: both ports, by their name there.
        let leftover = |conn: &mut SqliteConnection| -> Vec<_> {
            let found = leftover_core_symbols(conn, 180, 190).unwrap();
            found
                .into_iter()
                .map(|s| (s.model, s.method, s.modules[0].technical_name.clone()))
                .collect()
        };
        let po = (
            "purchase.order".to_string(),
            Some("button_done".to_string()),
            "po_x".to_string(),
        );
        let hr = ("hr.contract".to_string(), None, "version_x".to_string());
        assert_eq!(leftover(conn), [hr, po.clone()]);
        // Another addon took the model over: not missing any more.
        let model = class("hr.contract", true, &[], &[]);
        add(conn, "OCA", "hr_contract", 190, "1", &[model]);
        assert_eq!(leftover(conn), [po]);
        assert_eq!(contract_x(conn), (true, false));

        // Who has a model now, named without changing what's known of Odoo's side.
        let model = class("membership.line", true, &[], &[]);
        add(conn, "OCA", "membership", 190, "1", &[model]);
        let found = missing_core_symbols(conn, 180, 190).unwrap();
        let now_in: Vec<_> = found
            .iter()
            .map(|s| {
                let names: Vec<_> = s.providers.iter().map(|p| &p.technical_name[..]).collect();
                (&s.model[..], s.status, names)
            })
            .collect();
        assert_eq!(
            now_in,
            [
                ("hr.contract", "absent", vec!["hr_contract"]),
                ("purchase.order", "absent", vec![]),
                ("membership.line", "no_data", vec!["membership"]),
            ]
        );

        // The rules moved on: nothing is absent until all of Odoo's modules there catch up.
        let statuses = |conn: &mut SqliteConnection| -> Vec<_> {
            let found = missing_core_symbols(conn, 180, 190).unwrap();
            found.iter().map(|s| s.status).collect()
        };
        let stamp_core = |conn: &mut SqliteConnection, name: &str, stamp: i32| {
            diesel::sql_query(
                "UPDATE module SET analysis_version = ? WHERE technical_name = ? AND version_odoo = 190",
            )
            .bind::<Integer, _>(stamp)
            .bind::<Text, _>(name)
            .execute(conn)
            .unwrap();
        };
        stamp_core(conn, "base", module::ANALYSIS_VERSION - 1);
        assert_eq!(statuses(conn), ["no_data"; 3]);
        assert_eq!(pending_core_analysis(conn, 190).modules, ["base"]);
        // Same rules, a workflow without the security analysis.
        stamp_core(conn, "base", 1000 + module::ANALYSIS_VERSION);
        assert_eq!(statuses(conn), ["absent", "absent", "no_data"]);

        // A file that couldn't be parsed: only its module's symbols are in doubt, followed
        // through the rename (hr_contract -> hr).
        let hr = module::get_by_technical_name_odoo_version(conn, &["hr".to_string()], &190)[0].id;
        module_skipped_file::replace_for_module(conn, &hr, &["models/hr.py".to_string()]).unwrap();
        for s in missing_core_symbols(conn, 180, 190).unwrap() {
            let files: Vec<_> = s.skipped_files.iter().map(|f| &f.file[..]).collect();
            match &s.model[..] {
                "hr.contract" => assert_eq!((s.status, files), ("no_data", vec!["models/hr.py"])),
                "purchase.order" => assert_eq!((s.status, files), ("absent", vec![])),
                _ => assert!(files.is_empty()),
            }
        }
        module_skipped_file::replace_for_module(conn, &hr, &[]).unwrap();

        // The ORM not collected at the target: its methods can't be told from gone ones.
        orm_method::replace_for_version(conn, 190, &[]).unwrap();
        for s in missing_core_symbols(conn, 180, 190).unwrap() {
            let known = s.model == "hr.contract";
            assert_eq!(s.status, if known { "absent" } else { "no_data" }, "{s:?}");
        }

        // No Odoo there, no answer.
        assert!(missing_core_symbols(conn, 180, 200).is_none());
        assert!(missing_core_symbols(conn, 190, 180).is_none());
    }
}

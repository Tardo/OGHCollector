// Copyright Alexandre D. Díaz
//! `OghMcp` holds the read-only `sqlitedb::Pool`, `Clone`d per session by the
//! `StreamableHttpService` factory closure. Query logic calls `sqlitedb::models::*` directly, in
//! parallel with (not layered on top of) `server`'s `routes/api/v1/*`; the query logic shared
//! between the two is `sqlitedb::models::dependency::get_full_dependency_info[_many]` (the
//! recursive dependency-graph walker, which also returns the closure's `nodes`/`edges` for
//! `license_review`) and `sqlitedb::models::module_compare`. The per-module lookups and
//! `list_repository_modules`/`list_modules_by_criteria` are wrapped in `cached` `TimedSizedCache`s
//! (same pattern as `server`'s `atlas::get_graph_data`) keyed on their parsed query params, sized
//! 500 entries, TTL from `config.rs`; `semantic_search_modules` is not (free-text queries rarely
//! repeat). Every `odoo_version` param goes through `odoo_version` first: bad input is
//! `invalid_params` (an empty answer would read as "no such module" to an LLM). The contract (tool
//! names, required params, answer fields) is pinned by `tools_tests.rs`. Two tools are off unless
//! their env flag is set, since an MCP deployment has no auth: `scan_instance`
//! (`OGHCOLLECTOR_SCAN_ENABLED`, a scanning service) and the Doodba project tools
//! (`OGHCOLLECTOR_PROJECTS_ENABLED`, client project names; `doodba_project::Summary`/`Report`, the
//! server's `/v1` answers).
use oghutils::version::odoo_version_i32_to_string;
use std::collections::HashMap;

use cached::{proc_macro::cached, stores::TimedSizedCache};
use diesel::sqlite::SqliteConnection;
use rmcp::{
    handler::server::wrapper::Parameters,
    model::{
        CallToolResult, ContentBlock, Implementation, ProtocolVersion, ServerCapabilities,
        ServerConfig,
    },
    schemars, tool, tool_handler, tool_router, ErrorData as McpError, ServerHandler,
};
use serde::{Deserialize, Serialize};

use oghutils::license::LicenseReport;
use oghutils::version::{odoo_version_u8_to_string, parse_odoo_version};
use sqlitedb::{models, Pool};

/// Params for the `scan_instance` tool.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ScanInstanceParams {
    /// Full URL of the Odoo instance to scan, e.g. "https://demo.odoo.com". A
    /// bare host ("demo.odoo.com") is accepted and probed over HTTPS.
    pub url: String,
}

/// A tool's `odoo_version` ("17.0") as stored (170). Bad input is the
/// caller's to fix, not an empty answer: "nothing at v17" reads as "no such
/// module" to an LLM.
fn odoo_version(raw: &str) -> Result<u8, McpError> {
    parse_odoo_version(raw).ok_or_else(|| {
        McpError::invalid_params(
            format!("invalid odoo_version: {raw:?} (expected e.g. \"17.0\")"),
            None,
        )
    })
}

fn env_flag(name: &str) -> bool {
    matches!(
        std::env::var(name).as_deref(),
        Ok("1" | "true" | "TRUE" | "yes" | "YES")
    )
}

const PROJECTS_DISABLED: &str = "Doodba project tools are disabled. Set OGHCOLLECTOR_PROJECTS_ENABLED=true after applying appropriate access controls: they name client projects.";

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ListDoodbaProjectsParams {
    /// Only the projects of this organization/group, e.g. "acme".
    pub org: Option<String>,
    /// Only the projects (branches) of this Odoo version, e.g. "17.0".
    pub odoo_version: Option<String>,
    /// A module's technical name: only the projects whose addons.yaml enables it.
    pub module: Option<String>,
    /// Substring of the project's repository name, case-insensitive.
    pub name: Option<String>,
    /// true: only projects behind their template (template_behind > 0).
    pub template_outdated: Option<bool>,
    /// true: only projects with PyPI advisories on their pinned pip dependencies.
    pub with_advisories: Option<bool>,
    /// true: only projects whose files hold credentials.
    pub with_exposed_credentials: Option<bool>,
    /// true: only projects with patches whose PR/MR is merged or closed (candidates to drop).
    pub with_done_patches: Option<bool>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct GetDoodbaProjectParams {
    /// Organization/group of the project's repository, from list_doodba_projects.
    pub org: String,
    /// The project's repository name.
    pub repo: String,
    /// Odoo version (branch) of the project, e.g. "17.0".
    pub odoo_version: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SearchModulesParams {
    /// Substring to match against a module's technical name.
    pub name: String,
    /// Restrict to a specific Odoo version, e.g. "17.0".
    pub odoo_version: Option<String>,
    /// Restrict to installable (true) or non-installable (false) modules.
    pub installable: Option<bool>,
}

#[derive(Debug, Serialize)]
pub struct ModuleSearchResult {
    pub technical_name: String,
    pub versions: HashMap<String, Vec<String>>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ListModulesByCriteriaParams {
    /// Odoo version, e.g. "17.0".
    pub odoo_version: String,
    /// Substring matched against technical name, display name, or
    /// description (SQL LIKE, case-sensitive).
    pub search_term: Option<String>,
    /// Exact manifest `category`, e.g. "Sales", "Accounting", "Localization".
    pub category: Option<String>,
    /// Technical name of another module; restricts results to modules that \
    /// declare it as an Odoo dependency. Reverse lookup - answers "what \
    /// depends on X" / "what would break if X were removed".
    pub depends_on: Option<String>,
    /// Max rows to return. Defaults to 50, capped at 200.
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModuleCriteriaResult {
    pub technical_name: String,
    pub name: String,
    pub odoo_version: String,
    pub category: String,
    pub installable: bool,
    pub application: bool,
    pub organization: String,
    pub repository: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SemanticSearchModulesParams {
    /// Natural-language description of the functionality you're looking for,
    /// e.g. "manage employee vacation approvals" - any language, the
    /// embedding model is multilingual.
    pub query: String,
    /// Restrict to a specific Odoo version, e.g. "17.0".
    pub odoo_version: Option<String>,
    /// Max results. Defaults to 10, capped at 50.
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SemanticSearchResult {
    pub technical_name: String,
    pub name: String,
    pub odoo_version: String,
    pub category: String,
    pub installable: bool,
    pub organization: String,
    pub repository: String,
    /// Hybrid relevance (roughly 0..1, higher is closer): cosine similarity
    /// between the query and the module's embedded name/category/description,
    /// boosted when query words appear verbatim in the module's names (how
    /// rare proper nouns like "Veri*Factu" rank despite the embedding model
    /// not knowing them).
    pub score: f32,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct GetModuleParams {
    /// Module technical name, e.g. "sale_order_type".
    pub technical_name: String,
    /// Odoo version, e.g. "17.0".
    pub odoo_version: String,
    /// Restrict to a GitHub/GitLab organization name.
    pub org: Option<String>,
    /// Restrict to a repository name.
    pub repo: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct GetModuleCodeAnalysisParams {
    /// Module technical name, e.g. "sale_order_type".
    pub technical_name: String,
    /// Odoo version, e.g. "17.0".
    pub odoo_version: String,
    /// Restrict to a GitHub/GitLab organization name.
    pub org: Option<String>,
    /// Restrict to a repository name.
    pub repo: Option<String>,
    /// Specific module version to inspect, e.g. "1.0.2" (see
    /// `list_module_versions`). Defaults to the latest known version.
    pub version_module: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ListModuleVersionsParams {
    /// Module technical name, e.g. "sale_order_type".
    pub technical_name: String,
    /// Odoo version, e.g. "17.0".
    pub odoo_version: String,
    /// Restrict to a GitHub/GitLab organization name.
    pub org: Option<String>,
    /// Restrict to a repository name.
    pub repo: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModuleVersionInfo {
    pub version_module: String,
    pub create_date: String,
    pub update_date: String,
    pub is_latest: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModuleVersionHistory {
    pub organization: String,
    pub repository: String,
    pub versions: Vec<ModuleVersionInfo>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModuleView {
    pub xml_id: String,
    pub name: String,
    pub model: String,
    pub inherit_xml_id: Option<String>,
    pub is_new: bool,
    pub view_type: Option<String>,
}

/// Any non-view record the module touches: security groups (res.groups),
/// record rules (ir.rule), cron jobs, access rights (from
/// ir.model.access.csv), demo/reference data, etc. `noupdate` tells an LLM
/// whether this is init-once data or gets overwritten on every upgrade.
#[derive(Debug, Clone, Serialize)]
pub struct ModuleRecord {
    pub xml_id: String,
    pub model: String,
    pub noupdate: bool,
    pub fields: Option<serde_json::Value>,
}

/// An HTTP endpoint the module exposes (a method decorated with http.route).
/// `auth` is the resolved value (Odoo defaults applied: "user", or "public"
/// for website routes), or None for a pure override of an inherited route.
/// `csrf: None` means the framework default (enabled). `uses_sudo` flags any
/// `.sudo()` call inside the handler - on a public/none route that means
/// privileged code reachable without login.
#[derive(Debug, Clone, Serialize)]
pub struct ModuleController {
    pub class_name: String,
    pub name: String,
    pub routes: Vec<String>,
    pub auth: Option<String>,
    pub http_type: String,
    pub methods: Vec<String>,
    pub csrf: Option<bool>,
    pub website: bool,
    pub uses_sudo: bool,
    pub signature: String,
    pub docstring: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModuleModelField {
    pub name: String,
    pub field_type: String,
    pub relation: Option<String>,
    pub attrs: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModuleModelMethod {
    pub name: String,
    pub decorators: Vec<String>,
    pub signature: String,
    pub docstring: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModuleModel {
    pub model_name: String,
    pub class_name: String,
    pub inherit_from: Vec<String>,
    pub is_new_model: bool,
    pub docstring: Option<String>,
    pub attrs: Option<serde_json::Value>,
    pub fields: Vec<ModuleModelField>,
    pub methods: Vec<ModuleModelMethod>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModuleDependencies {
    pub odoo: HashMap<String, Vec<String>>,
    pub pip: Vec<String>,
    pub bin: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModuleInfo {
    pub technical_name: String,
    pub name: String,
    pub odoo_version: String,
    pub module_version: String,
    pub description: String,
    pub authors: Vec<String>,
    pub maintainers: Vec<String>,
    pub license: String,
    pub category: String,
    pub application: bool,
    pub installable: bool,
    pub auto_install: bool,
    pub organization: String,
    pub repository: String,
    pub git: String,
    /// Date of the last git commit that touched this module, e.g.
    /// "2026-01-15 10:32:00". Combined with `last_commit_author`, use this to
    /// gauge whether a module is still actively maintained before
    /// recommending it for a pack.
    pub last_commit_date: String,
    pub last_commit_author: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModuleDocs {
    pub technical_name: String,
    pub odoo_version: String,
    pub organization: String,
    pub repository: String,
    /// Rendered `readme/INSTALL.md`, if the module has one - install-specific
    /// steps beyond `pip install`/adding to `depends` (system packages,
    /// config, etc.).
    pub installation: String,
    /// Rendered `readme/USAGE.md`, if the module has one - how to use the
    /// module once installed (menus, workflow, etc.).
    pub usage: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModuleDependencyInfo {
    pub technical_name: String,
    pub odoo_version: String,
    pub organization: String,
    pub repository: String,
    pub dependencies: ModuleDependencies,
    /// The module's license checked against its whole dependency closure
    /// (heuristic, not legal advice).
    pub license_review: LicenseReport,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ReviewModuleLicensesParams {
    /// Odoo version all modules are resolved at, e.g. "17.0".
    pub odoo_version: String,
    /// Technical names of the modules to deploy together (a pack, a \
    /// project's addons list). Max 500.
    pub technical_names: Vec<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CompareModuleVersionsParams {
    /// Module technical name, e.g. "sale_order_type".
    pub technical_name: String,
    /// Baseline Odoo version, e.g. "16.0".
    pub from_version: String,
    /// Odoo version to compare against, e.g. "17.0".
    pub to_version: String,
    /// Restrict to a GitHub/GitLab organization name.
    pub org: Option<String>,
    /// Restrict to a repository name.
    pub repo: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct FindMissingCoreSymbolsParams {
    /// Odoo version the modules are at, e.g. "18.0".
    pub from_version: String,
    /// Later Odoo version to migrate to, e.g. "19.0".
    pub to_version: String,
    /// Only this Odoo model, e.g. "purchase.order".
    pub model: Option<String>,
    /// Only what this module builds on (exact technical name).
    pub technical_name: Option<String>,
    /// Restrict the affected modules to a GitHub/GitLab organization name.
    pub org: Option<String>,
    /// Restrict the affected modules to a repository name.
    pub repo: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct MissingCoreSymbolsResult {
    pub from_version: String,
    pub to_version: String,
    /// false: Odoo's own addons aren't indexed at one of the versions, so
    /// the empty list says nothing.
    pub analysis_available: bool,
    /// Odoo's modules at `to_version` without a current analysis: while there are any, no symbol
    /// is `absent`.
    pub pending_analysis: models::symbol_impact::PendingAnalysis,
    pub symbols: Vec<models::symbol_impact::MissingSymbol>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModuleLicensesReview {
    pub odoo_version: String,
    /// Requested modules with no row at that Odoo version: not reviewed.
    pub not_found: Vec<String>,
    #[serde(flatten)]
    pub review: LicenseReport,
}

// Both severities ("warning"/"info") - unlike security warnings these aren't
// graded grave/minor, they're all meant to be read by whoever is migrating
// the module.
#[derive(Debug, Clone, Serialize)]
pub struct ModuleMigrationConsideration {
    pub severity: String,
    pub code: String,
    pub message: String,
    pub context: Option<String>,
    pub file: Option<String>,
    pub line: Option<i32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModuleCodeAnalysis {
    pub technical_name: String,
    pub odoo_version: String,
    pub module_version: String,
    pub organization: String,
    pub repository: String,
    pub views: Vec<ModuleView>,
    pub models: Vec<ModuleModel>,
    pub records: Vec<ModuleRecord>,
    pub controllers: Vec<ModuleController>,
    pub security_warnings: Vec<models::module_security_warning::SecurityWarningInfo>,
    /// What to check before/after upgrading this module to a newer Odoo
    /// version (old-API classes, hand-rolled SQL, deprecated view/QWeb
    /// syntax, ...) - found by static analysis, not a guarantee.
    pub migration_considerations: Vec<ModuleMigrationConsideration>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SearchRepositoriesParams {
    /// Substring to match against a repository's name (SQL LIKE, \
    /// case-sensitive), e.g. "spain" matches "l10n-spain".
    pub name: String,
    /// Restrict to a specific GitHub/GitLab organization, e.g. "OCA".
    pub org: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RepositorySearchResult {
    pub organization: String,
    pub repository: String,
    /// Odoo version -> number of modules recorded in this repository at that
    /// version.
    pub modules_by_odoo_version: HashMap<String, u32>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ListRepositoryModulesParams {
    /// Organization name exactly as returned by search_repositories, e.g. "OCA".
    pub org: String,
    /// Repository name exactly as returned by search_repositories, e.g. "l10n-spain".
    pub repo: String,
    /// Restrict to a specific Odoo version, e.g. "17.0". Recommended: a \
    /// repository can carry many versions (one per branch), so omitting this \
    /// returns every version's modules at once.
    pub odoo_version: Option<String>,
    /// Restrict to installable (true) or non-installable (false) modules.
    pub installable: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModuleSummary {
    pub technical_name: String,
    pub name: String,
    pub odoo_version: String,
    pub module_version: String,
    pub description: String,
    pub category: String,
    pub application: bool,
    pub installable: bool,
    pub auto_install: bool,
    pub authors: Vec<String>,
    pub maintainers: Vec<String>,
    pub committers: Vec<String>,
    pub last_commit_date: String,
    pub last_commit_author: String,
    /// Direct (one level) dependencies only, unlike get_module's transitive
    /// closure - cheap to compute in bulk for every module in a repository.
    /// The `odoo` map is keyed by "organization/repository" since a
    /// dependency can live in a different repository than the module itself.
    pub depends: ModuleDependencies,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct GetCommitterActivityParams {
    /// Exact committer (git author) name, e.g. "Jane Doe". This project only
    /// tracks git commit author names, not emails or GitHub logins - get real
    /// names from the `committers` field of list_repository_modules.
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CommitterActivityEntry {
    pub technical_name: String,
    pub name: String,
    pub odoo_version: String,
    pub organization: String,
    pub repository: String,
    pub commits: i32,
    pub insertions: i32,
    pub deletions: i32,
}

/// Rows a name search answers with at most (`list_modules_by_criteria`'s cap too).
const MAX_SEARCH_RESULTS: usize = 200;

fn build_search_results(rows: Vec<models::module::ModuleGenericInfo>) -> Vec<ModuleSearchResult> {
    rows.into_iter()
        .map(|row| {
            let versions = row
                .versions
                .split(',')
                .filter_map(|v| v.trim().parse::<u8>().ok())
                .map(|v| odoo_version_u8_to_string(&v))
                .collect::<Vec<String>>();
            let mut by_src = HashMap::new();
            by_src.insert(row.src, versions);
            ModuleSearchResult {
                technical_name: row.technical_name,
                versions: by_src,
            }
        })
        .collect()
}

fn get_module_views(conn: &mut SqliteConnection, module_version_id: &i64) -> Vec<ModuleView> {
    models::module_view::get_by_module_version_id(conn, module_version_id)
        .into_iter()
        .map(|v| ModuleView {
            is_new: v.inherit_xml_id.is_none(),
            xml_id: v.xml_id,
            name: v.name.unwrap_or_default(),
            model: v.model.unwrap_or_default(),
            inherit_xml_id: v.inherit_xml_id,
            view_type: v.view_type,
        })
        .collect()
}

fn get_module_records(conn: &mut SqliteConnection, module_version_id: &i64) -> Vec<ModuleRecord> {
    models::module_record::get_by_module_version_id(conn, module_version_id)
        .into_iter()
        .map(|r| {
            let fields = r.fields_value();
            ModuleRecord {
                xml_id: r.xml_id,
                model: r.model,
                noupdate: r.noupdate,
                fields,
            }
        })
        .collect()
}

fn get_module_controllers(
    conn: &mut SqliteConnection,
    module_version_id: &i64,
) -> Vec<ModuleController> {
    models::module_controller::get_by_module_version_id(conn, module_version_id)
        .into_iter()
        .map(|c| ModuleController {
            routes: c.routes_vec(),
            methods: c.methods_vec(),
            class_name: c.class_name,
            name: c.name,
            auth: c.auth,
            http_type: c.http_type,
            csrf: c.csrf,
            website: c.website,
            uses_sudo: c.uses_sudo,
            signature: c.signature,
            docstring: c.docstring,
        })
        .collect()
}

fn get_module_migration_considerations(
    conn: &mut SqliteConnection,
    module_version_id: &i64,
) -> Vec<ModuleMigrationConsideration> {
    models::module_migration_note::get_by_module_version_id(conn, module_version_id)
        .into_iter()
        .map(|n| ModuleMigrationConsideration {
            severity: n.severity,
            code: n.code,
            message: n.message,
            context: n.context,
            file: n.file,
            line: n.line,
        })
        .collect()
}

fn get_module_models(conn: &mut SqliteConnection, module_version_id: &i64) -> Vec<ModuleModel> {
    models::module_model::get_by_module_version_id(conn, module_version_id)
        .into_iter()
        .map(|m| {
            let fields = models::module_model_field::get_by_module_model_id(conn, &m.id)
                .into_iter()
                .map(|f| ModuleModelField {
                    attrs: f.attrs_value(),
                    name: f.name,
                    field_type: f.field_type,
                    relation: f.relation,
                })
                .collect();
            let methods = models::module_model_method::get_by_module_model_id(conn, &m.id)
                .into_iter()
                .map(|meth| ModuleModelMethod {
                    decorators: meth.decorators_vec(),
                    name: meth.name,
                    signature: meth.signature,
                    docstring: meth.docstring,
                })
                .collect();
            let attrs = m.attrs_value();
            ModuleModel {
                model_name: m.model_name,
                class_name: m.class_name,
                inherit_from: m
                    .inherit_from
                    .map(|s| s.split(',').map(|x| x.to_string()).collect())
                    .unwrap_or_default(),
                is_new_model: m.is_new_model,
                docstring: m.docstring,
                attrs,
                fields,
                methods,
            }
        })
        .collect()
}

fn get_org_repo(
    conn: &mut SqliteConnection,
    module: &models::module::Model,
) -> (models::gh_organization::Model, models::gh_repository::Model) {
    let repo = models::gh_repository::get_by_id(conn, &module.gh_repository_id)
        .expect("module references a gh_repository row that does not exist");
    let org = models::gh_organization::get_by_id(conn, &repo.gh_organization_id)
        .expect("gh_repository references a gh_organization row that does not exist");
    (org, repo)
}

fn build_module_info(conn: &mut SqliteConnection, module: &models::module::Model) -> ModuleInfo {
    let (org, repo) = get_org_repo(conn, module);
    ModuleInfo {
        technical_name: module.technical_name.clone(),
        name: module.name.clone(),
        odoo_version: odoo_version_i32_to_string(module.version_odoo),
        module_version: module.version_module.clone(),
        description: module.description.clone().unwrap_or_default(),
        authors: models::module_author::get_names_by_module_id(conn, &module.id),
        maintainers: models::module_maintainer::get_names_by_module_id(conn, &module.id),
        license: module.license.clone().unwrap_or_default(),
        category: module.category.clone().unwrap_or_default(),
        application: module.application,
        installable: module.installable,
        auto_install: module.auto_install,
        git: oghutils::git::clone_url(repo.url.as_deref(), &org.name, &repo.name),
        organization: org.name,
        repository: repo.name,
        last_commit_date: module.last_commit_date.clone(),
        last_commit_author: module.last_commit_author.clone(),
    }
}

fn build_module_docs(conn: &mut SqliteConnection, module: &models::module::Model) -> ModuleDocs {
    let (org, repo) = get_org_repo(conn, module);
    ModuleDocs {
        technical_name: module.technical_name.clone(),
        odoo_version: odoo_version_i32_to_string(module.version_odoo),
        organization: org.name,
        repository: repo.name,
        installation: module.installation.clone().unwrap_or_default(),
        usage: module.usage.clone().unwrap_or_default(),
    }
}

fn build_module_dependency_info(
    conn: &mut SqliteConnection,
    module: &models::module::Model,
) -> ModuleDependencyInfo {
    let (org, repo) = get_org_repo(conn, module);
    let full_deps = models::dependency::get_full_dependency_info(conn, module);
    let license_review = full_deps.license_review(&[module.id]);
    ModuleDependencyInfo {
        technical_name: module.technical_name.clone(),
        odoo_version: odoo_version_i32_to_string(module.version_odoo),
        organization: org.name,
        repository: repo.name,
        dependencies: ModuleDependencies {
            odoo: full_deps.odoo,
            pip: full_deps.pip,
            bin: full_deps.bin,
        },
        license_review,
    }
}

fn review_module_licenses(
    conn: &mut SqliteConnection,
    technical_names: &[String],
    version_odoo: u8,
) -> ModuleLicensesReview {
    let modules =
        models::module::get_by_technical_name_odoo_version(conn, technical_names, &version_odoo);
    let not_found = technical_names
        .iter()
        .filter(|name| !modules.iter().any(|m| &m.technical_name == *name))
        .cloned()
        .collect();
    let root_ids: Vec<i64> = modules.iter().map(|m| m.id).collect();
    let review =
        models::dependency::get_full_dependency_info_many(conn, &modules).license_review(&root_ids);
    ModuleLicensesReview {
        odoo_version: odoo_version_u8_to_string(&version_odoo),
        not_found,
        review,
    }
}

fn build_module_code_analysis(
    conn: &mut SqliteConnection,
    module: &models::module::Model,
    version_module: Option<&str>,
) -> ModuleCodeAnalysis {
    let (org, repo) = get_org_repo(conn, module);
    // None (default) resolves to the latest version; an explicit request that
    // doesn't match any known version comes back with empty views/models
    // rather than silently falling back to "latest".
    let resolved_version = match version_module {
        Some(v) => models::module_version::get_by_module_id_version_module(conn, &module.id, v),
        None => models::module_version::resolve_current(conn, module),
    };
    let (
        views,
        module_models,
        module_records,
        module_controllers,
        migration_considerations,
        module_version,
    ) = match &resolved_version {
        Some(mv) => (
            get_module_views(conn, &mv.id),
            get_module_models(conn, &mv.id),
            get_module_records(conn, &mv.id),
            get_module_controllers(conn, &mv.id),
            get_module_migration_considerations(conn, &mv.id),
            mv.version_module.clone(),
        ),
        None => (
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            version_module
                .map(|v| v.to_string())
                .unwrap_or_else(|| module.version_module.clone()),
        ),
    };
    ModuleCodeAnalysis {
        technical_name: module.technical_name.clone(),
        odoo_version: odoo_version_i32_to_string(module.version_odoo),
        module_version,
        organization: org.name,
        repository: repo.name,
        views,
        models: module_models,
        records: module_records,
        controllers: module_controllers,
        security_warnings: resolved_version
            .as_ref()
            .map(|mv| {
                models::module_security_warning::get_by_module_version_id(conn, &mv.id)
                    .into_iter()
                    .map(|w| models::module_security_warning::SecurityWarningInfo {
                        severity: w.severity,
                        code: w.code,
                        message: w.message,
                        xml_id: w.xml_id,
                        file: w.file,
                        line: w.line,
                    })
                    .collect()
            })
            .unwrap_or_default(),
        migration_considerations,
    }
}

fn find_modules(
    conn: &mut SqliteConnection,
    technical_name: &str,
    version_odoo: &u8,
    org: &Option<String>,
    repo: &Option<String>,
) -> Vec<models::module::Model> {
    match (org, repo) {
        (Some(org), Some(repo)) => {
            models::module::get_by_technical_name_odoo_version_organization_name_repository_name(
                conn,
                technical_name,
                version_odoo,
                org,
                repo,
            )
        }
        (Some(org), None) => models::module::get_by_technical_name_odoo_version_organization_name(
            conn,
            technical_name,
            version_odoo,
            org,
        ),
        (None, Some(repo)) => models::module::get_by_technical_name_odoo_version_repository_name(
            conn,
            technical_name,
            version_odoo,
            repo,
        ),
        (None, None) => {
            let names = [technical_name.to_string()];
            models::module::get_by_technical_name_odoo_version(conn, &names, version_odoo)
        }
    }
}

fn build_repository_search_results(
    rows: Vec<models::gh_repository::RepositoryInfo>,
    org_filter: Option<&str>,
) -> Vec<RepositorySearchResult> {
    let mut by_repo: HashMap<(String, String), HashMap<String, u32>> = HashMap::new();
    for row in rows {
        if org_filter.is_some_and(|org| org != row.organization) {
            continue;
        }
        by_repo
            .entry((row.organization, row.name))
            .or_default()
            .insert(
                odoo_version_i32_to_string(row.version_odoo),
                row.num_modules as u32,
            );
    }
    let mut results: Vec<RepositorySearchResult> = by_repo
        .into_iter()
        .map(
            |((organization, repository), modules_by_odoo_version)| RepositorySearchResult {
                organization,
                repository,
                modules_by_odoo_version,
            },
        )
        .collect();
    results.sort_by(|a, b| (&a.organization, &a.repository).cmp(&(&b.organization, &b.repository)));
    results
}

fn build_module_direct_dependencies(
    conn: &mut SqliteConnection,
    module_id: &i64,
) -> ModuleDependencies {
    let mut odoo: HashMap<String, Vec<String>> = HashMap::new();
    for dep in models::dependency::get_module_dependency_info(conn, module_id) {
        odoo.entry(format!("{}/{}", dep.org, dep.repo))
            .or_default()
            .push(dep.module_name);
    }
    ModuleDependencies {
        odoo,
        pip: models::dependency::get_module_external_dependency_names(conn, module_id, "python"),
        bin: models::dependency::get_module_external_dependency_names(conn, module_id, "bin"),
    }
}

fn build_module_summary(
    conn: &mut SqliteConnection,
    module: &models::module::Model,
) -> ModuleSummary {
    ModuleSummary {
        technical_name: module.technical_name.clone(),
        name: module.name.clone(),
        odoo_version: odoo_version_i32_to_string(module.version_odoo),
        module_version: module.version_module.clone(),
        description: module.description.clone().unwrap_or_default(),
        category: module.category.clone().unwrap_or_default(),
        application: module.application,
        installable: module.installable,
        auto_install: module.auto_install,
        authors: models::module_author::get_names_by_module_id(conn, &module.id),
        maintainers: models::module_maintainer::get_names_by_module_id(conn, &module.id),
        committers: models::module_committer::get_names_by_module_id(conn, &module.id),
        last_commit_date: module.last_commit_date.clone(),
        last_commit_author: module.last_commit_author.clone(),
        depends: build_module_direct_dependencies(conn, &module.id),
    }
}

#[cached(
    ty = "TimedSizedCache<String, Vec<ModuleSummary>>",
    key = "String",
    create = r#"
        {
            let ttl_secs = *crate::config::MCP_CONFIG.get_cache_ttl();
            TimedSizedCache::with_size_and_lifespan_and_refresh(500, std::time::Duration::from_secs(ttl_secs), false)
        }
    "#,
    convert = r#"{ format!("{org}|{repo}|{version_odoo:?}|{installable:?}") }"#
)]
fn list_repository_modules_cached(
    pool: Pool,
    org: String,
    repo: String,
    version_odoo: Option<u8>,
    installable: Option<bool>,
) -> Vec<ModuleSummary> {
    let mut conn = pool
        .get()
        .expect("failed to get a DB connection from the pool");
    let modules = models::module::get_by_organization_repository_name(&mut conn, &org, &repo);
    modules
        .iter()
        .filter(|m| version_odoo.is_none_or(|v| m.version_odoo as u8 == v))
        .filter(|m| installable.is_none_or(|i| m.installable == i))
        .map(|m| build_module_summary(&mut conn, m))
        .collect::<Vec<_>>()
}

#[cached(
    ty = "TimedSizedCache<String, Vec<ModuleInfo>>",
    key = "String",
    create = r#"
        {
            let ttl_secs = *crate::config::MCP_CONFIG.get_cache_ttl();
            TimedSizedCache::with_size_and_lifespan_and_refresh(500, std::time::Duration::from_secs(ttl_secs), false)
        }
    "#,
    convert = r#"{ format!("{technical_name}|{version_odoo}|{org:?}|{repo:?}") }"#
)]
fn get_module_cached(
    pool: Pool,
    technical_name: String,
    version_odoo: u8,
    org: Option<String>,
    repo: Option<String>,
) -> Vec<ModuleInfo> {
    let mut conn = pool
        .get()
        .expect("failed to get a DB connection from the pool");
    let modules = find_modules(&mut conn, &technical_name, &version_odoo, &org, &repo);
    modules
        .iter()
        .map(|m| build_module_info(&mut conn, m))
        .collect::<Vec<_>>()
}

#[cached(
    ty = "TimedSizedCache<String, Vec<ModuleDocs>>",
    key = "String",
    create = r#"
        {
            let ttl_secs = *crate::config::MCP_CONFIG.get_cache_ttl();
            TimedSizedCache::with_size_and_lifespan_and_refresh(500, std::time::Duration::from_secs(ttl_secs), false)
        }
    "#,
    convert = r#"{ format!("{technical_name}|{version_odoo}|{org:?}|{repo:?}") }"#
)]
fn get_module_docs_cached(
    pool: Pool,
    technical_name: String,
    version_odoo: u8,
    org: Option<String>,
    repo: Option<String>,
) -> Vec<ModuleDocs> {
    let mut conn = pool
        .get()
        .expect("failed to get a DB connection from the pool");
    let modules = find_modules(&mut conn, &technical_name, &version_odoo, &org, &repo);
    modules
        .iter()
        .map(|m| build_module_docs(&mut conn, m))
        .collect::<Vec<_>>()
}

#[cached(
    ty = "TimedSizedCache<String, Vec<ModuleDependencyInfo>>",
    key = "String",
    create = r#"
        {
            let ttl_secs = *crate::config::MCP_CONFIG.get_cache_ttl();
            TimedSizedCache::with_size_and_lifespan_and_refresh(500, std::time::Duration::from_secs(ttl_secs), false)
        }
    "#,
    convert = r#"{ format!("{technical_name}|{version_odoo}|{org:?}|{repo:?}") }"#
)]
fn get_module_dependencies_cached(
    pool: Pool,
    technical_name: String,
    version_odoo: u8,
    org: Option<String>,
    repo: Option<String>,
) -> Vec<ModuleDependencyInfo> {
    let mut conn = pool
        .get()
        .expect("failed to get a DB connection from the pool");
    let modules = find_modules(&mut conn, &technical_name, &version_odoo, &org, &repo);
    modules
        .iter()
        .map(|m| build_module_dependency_info(&mut conn, m))
        .collect::<Vec<_>>()
}

#[cached(
    ty = "TimedSizedCache<String, Vec<ModuleCodeAnalysis>>",
    key = "String",
    create = r#"
        {
            let ttl_secs = *crate::config::MCP_CONFIG.get_cache_ttl();
            TimedSizedCache::with_size_and_lifespan_and_refresh(500, std::time::Duration::from_secs(ttl_secs), false)
        }
    "#,
    convert = r#"{ format!("{technical_name}|{version_odoo}|{org:?}|{repo:?}|{version_module:?}") }"#
)]
fn get_module_code_analysis_cached(
    pool: Pool,
    technical_name: String,
    version_odoo: u8,
    org: Option<String>,
    repo: Option<String>,
    version_module: Option<String>,
) -> Vec<ModuleCodeAnalysis> {
    let mut conn = pool
        .get()
        .expect("failed to get a DB connection from the pool");
    let modules = find_modules(&mut conn, &technical_name, &version_odoo, &org, &repo);
    modules
        .iter()
        .map(|m| build_module_code_analysis(&mut conn, m, version_module.as_deref()))
        .collect::<Vec<_>>()
}

#[cached(
    ty = "TimedSizedCache<String, Vec<ModuleCriteriaResult>>",
    key = "String",
    create = r#"
        {
            let ttl_secs = *crate::config::MCP_CONFIG.get_cache_ttl();
            TimedSizedCache::with_size_and_lifespan_and_refresh(500, std::time::Duration::from_secs(ttl_secs), false)
        }
    "#,
    convert = r#"{ format!("{version_odoo}|{search_term:?}|{category:?}|{depends_on:?}|{limit}") }"#
)]
fn list_modules_by_criteria_cached(
    pool: Pool,
    version_odoo: u8,
    search_term: Option<String>,
    category: Option<String>,
    depends_on: Option<String>,
    limit: i64,
) -> Vec<ModuleCriteriaResult> {
    let mut conn = pool
        .get()
        .expect("failed to get a DB connection from the pool");
    models::module::search_by_criteria(
        &mut conn,
        &version_odoo,
        search_term.as_deref(),
        category.as_deref(),
        depends_on.as_deref(),
        limit,
    )
    .into_iter()
    .map(|m| ModuleCriteriaResult {
        technical_name: m.technical_name,
        name: m.name,
        odoo_version: odoo_version_u8_to_string(&version_odoo),
        category: m.category.unwrap_or_default(),
        installable: m.installable,
        application: m.application,
        organization: m.organization,
        repository: m.repository,
    })
    .collect()
}

/// Embeds the query and brute-force ranks it against every stored module
/// vector (built by the collector from name/category/description), blended
/// with an IDF-weighted verbatim-keyword boost (see
/// module_embedding::lexical_scores) so rare product names still hit.
/// No cache: free-text queries rarely repeat, and a scan over the whole
/// corpus is already just a few ms at this scale.
fn semantic_search(
    pool: Pool,
    query: &str,
    version_filter: Option<u8>,
    limit: usize,
) -> Result<Vec<SemanticSearchResult>, String> {
    let query_vec = oghembed::embed_texts(&[query])
        .map_err(|e| format!("embedding model unavailable: {e}"))?
        .pop()
        .ok_or("embedding model returned no vector")?;
    let mut conn = pool
        .get()
        .expect("failed to get a DB connection from the pool");
    let rows = models::module_embedding::get_vectors(&mut conn, version_filter.as_ref());
    let lexical =
        models::module_embedding::lexical_scores(&mut conn, query, version_filter.as_ref());
    let scored = oghembed::top_k(
        &query_vec,
        rows.iter().map(|r| (r.module_id, r.embedding.as_slice())),
        &lexical,
        limit,
    );
    Ok(scored
        .into_iter()
        .filter_map(|(module_id, score)| {
            let module = models::module::get_by_id(&mut conn, &module_id)?;
            let (org, repo) = get_org_repo(&mut conn, &module);
            Some(SemanticSearchResult {
                technical_name: module.technical_name,
                name: module.name,
                odoo_version: odoo_version_i32_to_string(module.version_odoo),
                category: module.category.unwrap_or_default(),
                installable: module.installable,
                organization: org.name,
                repository: repo.name,
                score,
            })
        })
        .collect())
}

fn json_result<T: Serialize>(value: &T) -> Result<CallToolResult, McpError> {
    let text = serde_json::to_string_pretty(value)
        .map_err(|e| McpError::internal_error(format!("failed to serialize result: {e}"), None))?;
    Ok(CallToolResult::success(vec![ContentBlock::text(text)]))
}

#[derive(Clone)]
pub struct OghMcp {
    pool: Pool,
    /// `OGHCOLLECTOR_PROJECTS_ENABLED`.
    projects: bool,
}

#[tool_router]
impl OghMcp {
    pub fn new(pool: Pool) -> Self {
        Self {
            pool,
            projects: env_flag("OGHCOLLECTOR_PROJECTS_ENABLED"),
        }
    }

    #[tool(
        description = "Search Odoo modules by technical name substring, optionally filtered by \
                        Odoo version and/or installable flag. Returns, per matching repository, \
                        the Odoo versions in which the module was found. Good when you already \
                        know (part of) a module's technical name; if instead you're building a \
                        module pack for a country/topic and don't know exact names, use \
                        search_repositories + list_repository_modules instead, since not every \
                        module in a repository follows a naming convention (e.g. \
                        delivery_dhl_parcel lives in OCA/l10n-spain). Follow up with get_module \
                        for manifest metadata on a specific match."
    )]
    async fn search_modules(
        &self,
        Parameters(params): Parameters<SearchModulesParams>,
    ) -> Result<CallToolResult, McpError> {
        // An empty or one-letter substring matches (nearly) every module: one huge answer.
        if params.name.trim().chars().count() < 2 {
            return Err(McpError::invalid_params(
                "name must have at least 2 characters".to_string(),
                None,
            ));
        }
        let version_odoo = params
            .odoo_version
            .as_deref()
            .map(odoo_version)
            .transpose()?;
        let pool = self.pool.clone();
        let rows = tokio::task::spawn_blocking(move || {
            let mut conn = pool
                .get()
                .expect("failed to get a DB connection from the pool");
            match (version_odoo, params.installable) {
                (Some(v), Some(installable)) => {
                    models::module::get_generic_info_by_odoo_version_installable(
                        &mut conn,
                        &params.name,
                        &v,
                        &installable,
                    )
                }
                (Some(v), None) => {
                    models::module::get_generic_info_by_odoo_version(&mut conn, &params.name, &v)
                }
                (None, Some(installable)) => models::module::get_generic_info_by_installable(
                    &mut conn,
                    &params.name,
                    &installable,
                ),
                (None, None) => models::module::get_generic_info(&mut conn, &params.name),
            }
        })
        .await
        .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        json_result(&build_search_results(
            rows.into_iter().take(MAX_SEARCH_RESULTS).collect(),
        ))
    }

    #[tool(
        description = "Discover modules across every repository by category, a free-text term \
                        (matched against technical name, display name, and description), and/or \
                        reverse Odoo dependency (which modules depend on a given module - \
                        useful for \"what would break if I removed X\"). Unlike search_modules \
                        (technical_name substring only) or list_repository_modules (needs a known \
                        repository first), this is the entry point when you know a topic/category \
                        or a dependency but not which repository carries the modules. All filters \
                        are optional and ANDed together; at least one should be set or you'll get \
                        an unfiltered (but still limited) listing. Returns lightweight rows - call \
                        get_module for full manifest detail on matches of interest."
    )]
    async fn list_modules_by_criteria(
        &self,
        Parameters(params): Parameters<ListModulesByCriteriaParams>,
    ) -> Result<CallToolResult, McpError> {
        let version_odoo = odoo_version(&params.odoo_version)?;
        let pool = self.pool.clone();
        let limit = params.limit.unwrap_or(50).min(200) as i64;
        let results = tokio::task::spawn_blocking(move || {
            list_modules_by_criteria_cached(
                pool,
                version_odoo,
                params.search_term,
                params.category,
                params.depends_on,
                limit,
            )
        })
        .await
        .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        json_result(&results)
    }

    #[tool(
        description = "Semantic (embedding-based) module search: describe the functionality you \
                        need in natural language - any language - and get the closest modules by \
                        meaning (with a boost when query words appear verbatim in module names, \
                        so exact product names like \"Veri*Factu\" also rank). Unlike search_modules (technical \
                        name substring) and list_modules_by_criteria (SQL LIKE term), this finds \
                        modules whose description matches the *concept* even when no keyword \
                        overlaps (e.g. \"send invoices to the tax agency\" finds SII/e-invoicing \
                        modules). Prefer it when keyword searches come back empty or you don't \
                        know the domain vocabulary; follow up with get_module on interesting \
                        matches. Scores are relative - compare within one result list, not \
                        across queries."
    )]
    async fn semantic_search_modules(
        &self,
        Parameters(params): Parameters<SemanticSearchModulesParams>,
    ) -> Result<CallToolResult, McpError> {
        let version_odoo = params
            .odoo_version
            .as_deref()
            .map(odoo_version)
            .transpose()?;
        let pool = self.pool.clone();
        let limit = params.limit.unwrap_or(10).min(50) as usize;
        let results = tokio::task::spawn_blocking(move || {
            semantic_search(pool, &params.query, version_odoo, limit)
        })
        .await
        .map_err(|e| McpError::internal_error(e.to_string(), None))?
        .map_err(|e| McpError::internal_error(e, None))?;
        json_result(&results)
    }

    #[tool(
        description = "Get manifest metadata for one module at one Odoo version: description, \
                        authors/maintainers, license/category/application/installable flags, and \
                        which organization/repository carries it. This is the \
                        lightweight entry point for one module - call get_module_docs for \
                        install/usage instructions, get_module_dependencies for the dependency \
                        closure, or get_module_code_analysis for its views/models/fields/methods/ \
                        records (access groups, rules, permissions, ...), only when you actually \
                        need that detail."
    )]
    async fn get_module(
        &self,
        Parameters(params): Parameters<GetModuleParams>,
    ) -> Result<CallToolResult, McpError> {
        let version_odoo = odoo_version(&params.odoo_version)?;
        let pool = self.pool.clone();
        let infos = tokio::task::spawn_blocking(move || {
            get_module_cached(
                pool,
                params.technical_name,
                version_odoo,
                params.org,
                params.repo,
            )
        })
        .await
        .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        json_result(&infos)
    }

    #[tool(
        description = "Get rendered readme/INSTALL.md and readme/USAGE.md for one module at one \
                        Odoo version - install-specific steps beyond adding it to `depends` \
                        (system packages, config, etc.), and how to use it once installed (menus, \
                        workflow, etc.). Empty strings if the module doesn't have these files. \
                        Call get_module first to confirm the module exists."
    )]
    async fn get_module_docs(
        &self,
        Parameters(params): Parameters<GetModuleParams>,
    ) -> Result<CallToolResult, McpError> {
        let version_odoo = odoo_version(&params.odoo_version)?;
        let pool = self.pool.clone();
        let docs = tokio::task::spawn_blocking(move || {
            get_module_docs_cached(
                pool,
                params.technical_name,
                version_odoo,
                params.org,
                params.repo,
            )
        })
        .await
        .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        json_result(&docs)
    }

    #[tool(
        description = "Get the transitive Odoo/pip/bin dependency closure for one module at one \
                        Odoo version. The `odoo` map is keyed by \"organization/repository\" \
                        since a dependency can live in a different repository than the module \
                        itself. Also returns `license_review`: the module's license checked \
                        against the whole closure (effective license of the combined work, \
                        proprietary modules pulled in, conflicts such as proprietary code on \
                        GPL/AGPL). For direct (one-level) dependencies of every module in a \
                        repository at once, use list_repository_modules instead."
    )]
    async fn get_module_dependencies(
        &self,
        Parameters(params): Parameters<GetModuleParams>,
    ) -> Result<CallToolResult, McpError> {
        let version_odoo = odoo_version(&params.odoo_version)?;
        let pool = self.pool.clone();
        let deps = tokio::task::spawn_blocking(move || {
            get_module_dependencies_cached(
                pool,
                params.technical_name,
                version_odoo,
                params.org,
                params.repo,
            )
        })
        .await
        .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        json_result(&deps)
    }

    #[tool(
        description = "License review of a set of modules deployed together (a pack, a \
                        project's addons list) at one Odoo version, including everything they \
                        depend on: the effective license the combined work must be \
                        distributed under (strongest copyleft, e.g. AGPL-3 and the source \
                        offer it implies for hosted instances), proprietary modules pulled in, \
                        and findings graded error (e.g. a proprietary module on GPL/AGPL code, \
                        GPL-2-only mixed with v3), warning or info. A heuristic based on \
                        manifest licenses, not legal advice. Use it before recommending a \
                        module pack."
    )]
    async fn review_module_licenses(
        &self,
        Parameters(params): Parameters<ReviewModuleLicensesParams>,
    ) -> Result<CallToolResult, McpError> {
        if params.technical_names.len() > 500 {
            return Err(McpError::invalid_params(
                "too many modules (max 500)".to_string(),
                None,
            ));
        }
        let version_odoo = odoo_version(&params.odoo_version)?;
        let pool = self.pool.clone();
        let review = tokio::task::spawn_blocking(move || {
            let mut conn = pool
                .get()
                .expect("failed to get a DB connection from the pool");
            review_module_licenses(&mut conn, &params.technical_names, version_odoo)
        })
        .await
        .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        json_result(&review)
    }

    #[tool(
        description = "What changed in one module between two Odoo versions: manifest values \
                        (license, category, flags, maintainers), direct Odoo/pip/bin \
                        dependencies added or removed, models added/removed/changed with \
                        their fields (type/comodel) and public methods (signatures), views \
                        and HTTP routes (auth/type) added/removed/changed, and grave/minor \
                        security finding counts on each side. Much smaller than calling \
                        get_module_code_analysis twice - use it to plan or review a \
                        migration, or to spot behavior changes before upgrading. Returns \
                        null when the module doesn't exist at one of the versions; \
                        `analysis_available: false` means one side has no stored code \
                        analysis, so only manifest/dependencies were compared."
    )]
    async fn compare_module_versions(
        &self,
        Parameters(params): Parameters<CompareModuleVersionsParams>,
    ) -> Result<CallToolResult, McpError> {
        let (from, to) = (
            odoo_version(&params.from_version)?,
            odoo_version(&params.to_version)?,
        );
        let pool = self.pool.clone();
        let diff = tokio::task::spawn_blocking(move || {
            let mut conn = pool
                .get()
                .expect("failed to get a DB connection from the pool");
            let mut pick = |version: &u8| {
                find_modules(
                    &mut conn,
                    &params.technical_name,
                    version,
                    &params.org,
                    &params.repo,
                )
                .into_iter()
                .next()
            };
            let (old, new) = (pick(&from)?, pick(&to)?);
            Some(models::module_compare::compare(&mut conn, &old, &new))
        })
        .await
        .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        json_result(&diff)
    }

    #[tool(
        description = "Which modules build on something Odoo's own addons no longer have at a \
                        later version: models they inherit that are gone (`method` null, with \
                        the core `methods` each module redefines) and public methods they \
                        redefine that are gone, e.g. from 18.0 to 19.0. Filter by `model` for \
                        the impact of one model, or by `technical_name`/`org`/`repo` for what \
                        those modules have to review. `status` absent means the symbol isn't in \
                        the indexed code, NOT that the module is proven to break: inheriting a \
                        missing model normally prevents loading, but a redefined method may be \
                        dead code. `no_data` means a core module that had it (or, for a \
                        method, the ORM) isn't indexed at the target, or some of Odoo's modules \
                        there have no current analysis (`pending_analysis` names them), \
                        or a file of that core module there couldn't be parsed (`skipped_files`). `providers`: other addons (e.g. OCA's) that \
                        create the missing model at the target, a likely new dependency. \
                        `at_target`: the module already exists there, \
                        under its name or the one OpenUpgrade renamed or merged it into; \
                        `still_used`: and its version there still uses the symbol. \
                        `depends_on_core` no: it doesn't depend on any of `core_modules`, so \
                        the name may match by chance or its manifest lacks a dependency \
                        (unknown: some dependency isn't indexed). Private \
                        (`_x`) methods, fields and views aren't covered, so an empty answer \
                        isn't a clean bill; renames aren't suggested."
    )]
    async fn find_missing_core_symbols(
        &self,
        Parameters(params): Parameters<FindMissingCoreSymbolsParams>,
    ) -> Result<CallToolResult, McpError> {
        let (from, to) = (
            odoo_version(&params.from_version)?,
            odoo_version(&params.to_version)?,
        );
        if from >= to {
            return Err(McpError::invalid_params(
                "to_version must be later than from_version".to_string(),
                None,
            ));
        }
        let pool = self.pool.clone();
        let (found, pending_analysis) = tokio::task::spawn_blocking(move || {
            let mut conn = pool
                .get()
                .expect("failed to get a DB connection from the pool");
            let mut found = models::symbol_impact::missing_core_symbols(
                &mut conn,
                i32::from(from),
                i32::from(to),
            );
            let is =
                |filter: &Option<String>, value: &str| filter.as_deref().is_none_or(|f| f == value);
            for symbol in found.iter_mut().flatten() {
                symbol.modules.retain(|m| {
                    is(&params.technical_name, &m.technical_name)
                        && is(&params.org, &m.org_name)
                        && is(&params.repo, &m.repository)
                });
            }
            if let Some(symbols) = &mut found {
                symbols.retain(|s| is(&params.model, &s.model) && !s.modules.is_empty());
            }
            let pending = models::symbol_impact::pending_core_analysis(&mut conn, i32::from(to));
            (found, pending)
        })
        .await
        .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        json_result(&MissingCoreSymbolsResult {
            from_version: odoo_version_u8_to_string(&from),
            to_version: odoo_version_u8_to_string(&to),
            analysis_available: found.is_some(),
            pending_analysis,
            symbols: found.unwrap_or_default(),
        })
    }

    #[tool(
        description = "Get the code analysis for one module at one Odoo version: XML views it \
                        defines or inherits, the Odoo models it defines or extends with their \
                        fields and methods (including docstrings and signatures), and every \
                        other record it touches - security groups (res.groups), record rules \
                        (ir.rule), cron jobs, access rights (from ir.model.access.csv), demo/ \
                        reference data, etc. Each record carries `noupdate`, so you can tell \
                        data that only loads once from data overwritten on every module upgrade \
                        - filter `records` by `model` to answer things like \"does this add a \
                        new access group\" (model == \"res.groups\") or \"does this change \
                        permissions\" (model == \"ir.model.access\"). Also lists `controllers`: \
                        every HTTP endpoint the module exposes (route paths, resolved auth, \
                        http/json type, allowed methods, csrf, whether the handler calls \
                        .sudo()) - useful for both API discovery and security review (e.g. \
                         public routes calling sudo). `security_warnings` includes review \
                         priorities with severity, rule code (CWE in the message for code-level \
                         ones: SQL injection, mass assignment, eval, unsafe deserialization, \
                         shell, disabled TLS checks) and source file/line, not confirmed \
                         exploits; \"error\" is reserved for high-precision cases. Also lists \
                         `migration_considerations`: static-analysis findings worth checking \
                        before/after upgrading this module to a newer Odoo version - old-API \
                        code, removed/renamed APIs (api.multi, fields_view_get, name_get, \
                        user_has_groups, _sql_constraints, ...), hand-rolled SQL (e.g. a \
                        `_auto = False` model whose init() creates a real TABLE the ORM never \
                        migrates), deprecated view/QWeb syntax (attrs=/states=, t-raw, <tree>), \
                         etc., with source file/line where available. Each message names the \
                         Odoo version of the change: \"Migrating to X.0\" when this module's \
                         version is below it, \"Since X.0\" when its own version already \
                         ignores or rejects that code. This is the heaviest tool \
                        in this server - only call it when you actually need view/model/field/ \
                        method/record/migration detail, not just to check what a module does or \
                        what it depends on. Defaults to the latest known module version; pass \
                        version_module (see list_module_versions) to inspect an older one."
    )]
    async fn get_module_code_analysis(
        &self,
        Parameters(params): Parameters<GetModuleCodeAnalysisParams>,
    ) -> Result<CallToolResult, McpError> {
        let version_odoo = odoo_version(&params.odoo_version)?;
        let pool = self.pool.clone();
        let analyses = tokio::task::spawn_blocking(move || {
            get_module_code_analysis_cached(
                pool,
                params.technical_name,
                version_odoo,
                params.org,
                params.repo,
                params.version_module,
            )
        })
        .await
        .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        json_result(&analyses)
    }

    #[tool(
        description = "List every module version ever recorded for one module at one Odoo \
                        version (per matching repository), each with its first/last-seen dates \
                        and whether it's the latest. Use this to discover which version_module \
                        values can be passed to get_module."
    )]
    async fn list_module_versions(
        &self,
        Parameters(params): Parameters<ListModuleVersionsParams>,
    ) -> Result<CallToolResult, McpError> {
        let version_odoo = odoo_version(&params.odoo_version)?;
        let pool = self.pool.clone();
        let history = tokio::task::spawn_blocking(move || {
            let mut conn = pool
                .get()
                .expect("failed to get a DB connection from the pool");
            let modules = find_modules(
                &mut conn,
                &params.technical_name,
                &version_odoo,
                &params.org,
                &params.repo,
            );
            modules
                .iter()
                .map(|m| {
                    let repo = models::gh_repository::get_by_id(&mut conn, &m.gh_repository_id)
                        .expect("module references a gh_repository row that does not exist");
                    let org =
                        models::gh_organization::get_by_id(&mut conn, &repo.gh_organization_id)
                            .expect(
                            "gh_repository references a gh_organization row that does not exist",
                        );
                    let versions = models::module_version::get_by_module_id(&mut conn, &m.id)
                        .into_iter()
                        .map(|v| ModuleVersionInfo {
                            is_latest: v.version_module == m.version_module,
                            version_module: v.version_module,
                            create_date: v.create_date,
                            update_date: v.update_date,
                        })
                        .collect();
                    ModuleVersionHistory {
                        organization: org.name,
                        repository: repo.name,
                        versions,
                    }
                })
                .collect::<Vec<_>>()
        })
        .await
        .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        json_result(&history)
    }

    #[tool(
        description = "Search GitHub/GitLab repositories by name substring (optionally scoped to \
                        one organization), e.g. name=\"spain\" finds organization \"OCA\" \
                        repository \"l10n-spain\". Returns, per matching repository, how many \
                        modules it carries at each Odoo version. Repositories on OCA are \
                        organized per country/topic (l10n-france, l10n-mexico, pos, \
                        account-invoicing, ...), so this is the entry point for building a \
                        module pack for a country or topic: find the repository here, then call \
                        list_repository_modules on it."
    )]
    async fn search_repositories(
        &self,
        Parameters(params): Parameters<SearchRepositoriesParams>,
    ) -> Result<CallToolResult, McpError> {
        let pool = self.pool.clone();
        let rows = tokio::task::spawn_blocking(move || {
            let mut conn = pool
                .get()
                .expect("failed to get a DB connection from the pool");
            models::gh_repository::search_by_name(&mut conn, &params.name)
        })
        .await
        .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        let mut found = build_repository_search_results(rows, params.org.as_deref());
        found.truncate(MAX_SEARCH_RESULTS);
        json_result(&found)
    }

    #[tool(
        description = "List every module recorded in one repository (as found via \
                        search_repositories), optionally filtered by Odoo version and/or \
                        installable flag. This is the core tool to assemble a module pack: it \
                        returns every module a repository carries - not just ones matching a \
                        naming pattern - with manifest metadata, authors/maintainers/committers, \
                        last-commit date/author (to judge whether it's still maintained), and \
                        each module's direct (one level) Odoo/pip/bin dependencies (the Odoo ones \
                        grouped by which organization/repository carries them, since a dependency \
                        can live outside this repository). Dependencies here are direct, not the \
                        full transitive closure, and there's no views/models code analysis - call \
                        get_module_dependencies or get_module_code_analysis on individual modules \
                        of interest for that level of detail."
    )]
    async fn list_repository_modules(
        &self,
        Parameters(params): Parameters<ListRepositoryModulesParams>,
    ) -> Result<CallToolResult, McpError> {
        let version_odoo = params
            .odoo_version
            .as_deref()
            .map(odoo_version)
            .transpose()?;
        let pool = self.pool.clone();
        let summaries = tokio::task::spawn_blocking(move || {
            list_repository_modules_cached(
                pool,
                params.org,
                params.repo,
                version_odoo,
                params.installable,
            )
        })
        .await
        .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        json_result(&summaries)
    }

    #[tool(
        description = "Given an exact committer (git author) name, list every module they've \
                        committed to across all Odoo versions and repositories, with commit \
                        counts and lines inserted/deleted, ordered by Odoo version then commit \
                        count. Use this to check who \
                        is actually maintaining a module in practice (as opposed to the nominal \
                        manifest authors/maintainers) - e.g. before recommending a module for a \
                        pack, confirm its top committer is still active elsewhere. Get real names \
                        from the committers field of list_repository_modules; this is an exact \
                        match, not a substring search."
    )]
    async fn get_committer_activity(
        &self,
        Parameters(params): Parameters<GetCommitterActivityParams>,
    ) -> Result<CallToolResult, McpError> {
        let pool = self.pool.clone();
        let entries = tokio::task::spawn_blocking(move || {
            let mut conn = pool
                .get()
                .expect("failed to get a DB connection from the pool");
            models::module_committer::get_activity_by_committer_name(&mut conn, &params.name)
                .into_iter()
                .map(|a| CommitterActivityEntry {
                    technical_name: a.technical_name,
                    name: a.name,
                    odoo_version: odoo_version_i32_to_string(a.version_odoo),
                    organization: a.organization,
                    repository: a.repository,
                    commits: a.commits,
                    insertions: a.insertions,
                    deletions: a.deletions,
                })
                .collect::<Vec<_>>()
        })
        .await
        .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        json_result(&entries)
    }

    #[tool(
        description = "Live scan of a running Odoo *instance* given its URL (not the metadata \
                        database). Probes the well-known endpoints as an anonymous HTTP client \
                        - the /web entry point, /web/database/info, /web/database/manager, \
                        /web/session and /web/modules - and reads the response headers, cookies \
                        and bodies to build a report: Odoo version, discovered modules, TLS \
                        certificate status, HTTPS vs HTTP, debug mode, session-cookie flags, and \
                        whether database manager/info endpoints are publicly reachable. The \
                         `findings` array gives review priorities with stable codes; `endpoints` \
                         carries the observed statuses and sanitized headers. `checks[].passed` \
                         is null when inconclusive. There is no numeric security score. A visible \
                         database manager does not prove permission to delete databases; developer \
                         mode is not an authentication bypass. No authenticated exploit testing is performed. \
                      Disabled unless OGHCOLLECTOR_SCAN_ENABLED=true to prevent an MCP deployment \
                      becoming a public scanning service. Use it to assess an instance before a migration or a security review; follow \
                      up with get_module on any module the scan lists to inspect its metadata."
    )]
    async fn scan_instance(
        &self,
        Parameters(params): Parameters<ScanInstanceParams>,
    ) -> Result<CallToolResult, McpError> {
        if !env_flag("OGHCOLLECTOR_SCAN_ENABLED") {
            return json_result(&serde_json::json!({
                "error": "Live scanning is disabled. Set OGHCOLLECTOR_SCAN_ENABLED=true after applying appropriate access controls."
            }));
        }
        let report = oghscan::scan_instance(&params.url).await;
        json_result(&report)
    }

    #[tool(
        description = "List the Doodba projects collected (repositories generated from a \
                        doodba-copier-template, one entry per repository and Odoo version / \
                        branch), optionally only those of an organization, an Odoo version, or \
                        that enable a given module in addons.yaml (\"which projects use \
                        account_banking_mandate?\"), whose repository name contains a text, or \
                        that need attention (template_outdated, with_advisories, \
                        with_exposed_credentials, with_done_patches). Each entry: how many template commits the \
                        project is behind (template_behind; null = unknown), addons enabled, \
                        patches merged in repos.yaml and how many of their PRs/MRs are merged \
                        or closed upstream (patches_done: candidates to drop), PyPI advisories \
                        on its pinned pip dependencies, and how many places in its files hold \
                        credentials (exposed_credentials: should be 0). Follow up with \
                        get_doodba_project for one project's detail. Disabled unless \
                        OGHCOLLECTOR_PROJECTS_ENABLED=true."
    )]
    async fn list_doodba_projects(
        &self,
        Parameters(params): Parameters<ListDoodbaProjectsParams>,
    ) -> Result<CallToolResult, McpError> {
        if !self.projects {
            return json_result(&serde_json::json!({"error": PROJECTS_DISABLED}));
        }
        let version_odoo = params
            .odoo_version
            .as_deref()
            .map(odoo_version)
            .transpose()?;
        let pool = self.pool.clone();
        let summaries = tokio::task::spawn_blocking(move || {
            let mut conn = pool
                .get()
                .expect("failed to get a DB connection from the pool");
            let rows = match &params.module {
                Some(module) => models::doodba_project::using_module(&mut conn, module, None),
                None => models::doodba_project::list(&mut conn),
            };
            rows.iter()
                .filter(|r| params.org.as_ref().is_none_or(|org| *org == r.org_name))
                .filter(|r| version_odoo.is_none_or(|v| v as i32 == r.project.version_odoo))
                .map(|r| r.summary())
                .filter(|s| {
                    params
                        .name
                        .as_ref()
                        .is_none_or(|n| s.repository.to_lowercase().contains(&n.to_lowercase()))
                })
                .filter(|s| {
                    params
                        .template_outdated
                        .is_none_or(|b| b == (s.template_behind.unwrap_or(0) > 0))
                })
                .filter(|s| {
                    params
                        .with_advisories
                        .is_none_or(|b| b == (s.advisories > 0))
                })
                .filter(|s| {
                    params
                        .with_exposed_credentials
                        .is_none_or(|b| b == (s.exposed_credentials > 0))
                })
                .filter(|s| {
                    params
                        .with_done_patches
                        .is_none_or(|b| b == (s.patches_done > 0))
                })
                .collect::<Vec<_>>()
        })
        .await
        .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        json_result(&summaries)
    }

    #[tool(
        description = "One Doodba project (as listed by list_doodba_projects) whole: template \
                        source, commit and drift with the pending template commits (what a \
                        `copier update` brings), repos.yaml repositories with their remotes and \
                        patches (each PR/MR patch with its upstream state: open, closed or \
                        merged), addons.yaml addons with the organization each resolves to \
                        (null = not collected) and whether it exists in the next Odoo version \
                        (by name or an OpenUpgrade rename) - a migration readiness check -, \
                        pre-commit hook revisions, system dependencies (apt, pip, ...), PyPI \
                        advisories of the exact pip pins, the files holding credentials (file \
                        and host only), base image and allowlisted copier answers. Null when \
                        there's no such project. Disabled unless \
                        OGHCOLLECTOR_PROJECTS_ENABLED=true."
    )]
    async fn get_doodba_project(
        &self,
        Parameters(params): Parameters<GetDoodbaProjectParams>,
    ) -> Result<CallToolResult, McpError> {
        if !self.projects {
            return json_result(&serde_json::json!({"error": PROJECTS_DISABLED}));
        }
        let version_odoo = odoo_version(&params.odoo_version)? as i32;
        let pool = self.pool.clone();
        let report = tokio::task::spawn_blocking(move || {
            let mut conn = pool
                .get()
                .expect("failed to get a DB connection from the pool");
            let row =
                models::doodba_project::get(&mut conn, &params.org, &params.repo, version_odoo)?;
            Some(models::doodba_project::report(&mut conn, &row))
        })
        .await
        .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        json_result(&report)
    }
}

#[tool_handler]
impl ServerHandler for OghMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                "oghcollector-mcp",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_protocol_version(ProtocolVersion::V_2024_11_05)
            .with_instructions(
                "Read-only access to the OGHCollector Odoo module metadata database. Three \
                 discovery paths: (1) know (part of) a module's technical name? Use \
                 search_modules, then get_module for its manifest metadata. (2) building a \
                 module pack for a country or topic (e.g. \"what does a Spain localization \
                 need\")? Use search_repositories to find the relevant repository (OCA organizes \
                 these per country/topic), then list_repository_modules to bulk-list every \
                 module it carries with direct dependencies and maintenance signals (last \
                 commit, committers). (3) know a category or a dependency but not which \
                 repository carries the modules (e.g. \"what depends on account_move_line \
                 anywhere\")? Use list_modules_by_criteria. (4) can only describe the needed \
                 functionality in natural language, or keyword searches came back empty? Use \
                 semantic_search_modules. Either way, get_module's response is \
                 intentionally light - \
                 call get_module_docs (install/usage instructions), get_module_dependencies \
                 (full transitive closure) or get_module_code_analysis (views/models/fields/\
                 methods) on individual modules only when you actually need that detail, since \
                 code analysis in particular can be large. Use list_module_versions to see a \
                 module's recorded version history, compare_module_versions to see what changed \
                 in a module between two Odoo versions, find_missing_core_symbols for the core \
                 models and public methods modules build on that a later version no longer has, \
                 review_module_licenses before \
                 recommending a set of modules (effective license, proprietary dependencies, \
                 conflicts), and get_committer_activity to check what else a specific person \
                 has committed to, e.g. to gauge whether they're still active. Where enabled, \
                 list_doodba_projects and get_doodba_project answer about the Doodba projects \
                 (deployments) collected: template drift, patches, addons, advisories."
                    .to_string(),
            )
    }
}

#[cfg(test)]
#[path = "tools_tests.rs"]
mod tests;

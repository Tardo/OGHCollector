// Copyright Alexandre D. Díaz
//! Parses CLI args into `OGHCollectorConfig` (source, Odoo version, git type `GH`/`GL`).
//! `load_jobs` expands `collector.yaml` (`templates: {name: [paths]}`, `sources: [{source,
//! versions, template, paths, git, base_url}]`; `deny_unknown_fields`, everything validated up
//! front — it's meant to be machine-generated too, JSON/TOML work via the `config` crate) into
//! those CLI arg lists. `pull_requests: migration|full` → 5th job arg (see `pull_requests.rs`);
//! `workflows: [..]` → 6th (see `workflow.rs`); `actions: [..]` → 7th (see `actions.rs`); `doodba_project_scan: true` → 8th, `scan` or `-`
//! (see `instance.rs`; its credentials come from the environment, checked here); `trusted: true` →
//! 9th, `trusted` or `-` (Odoo < 11.0 manifests `literal_eval` refuses are `eval`ed, see
//! `analyzer.rs::read_manifest`). Run with
//! no args (or `--config <file>`, `--check` = validate + print jobs), `main.rs::run_config` runs
//! each job as its own child processes (`current_exe()`), so a panic/busy lock only skips that job,
//! and runs the embeddings pass once at the end (`OGHCOLLECTOR_SKIP_EMBEDDINGS` on the children).
//! The image ships `collector.yaml`. `read_secret` (Docker secret file, else env var) backs both
//! the API tokens and the webhook secrets. One job per source, its versions joined by `,` in the
//! 2nd arg (`main::run_and_record` fetches once, then runs each version as its own child); a test
//! pins the shipped file's 3 jobs. `workspaces: [..]` per source → 4th job arg (`a,b`, or `all` = every workspace;
//! same-`source` entries get the union): each job rewrites `gh_repository_workspace` for the repos
//! it collected; a run without a 4th arg leaves them alone. No rows = repo in every workspace.
use config::Config;
use serde::Deserialize;
use std::collections::{BTreeSet, HashMap};
use std::env;
use std::fs;

use oghutils::version::{odoo_version_string_to_u8, parse_odoo_version};

use crate::instance;
use crate::workflow::{self, Workflow};

// `deny_unknown_fields`: a typo (`path:`, `version:`) in a hand-written or
// generated config must fail, not silently fall back to a default.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CollectorFile {
    /// Named module-folder lists, so a layout shared by many sources is
    /// written once and referenced by name (`template:`).
    #[serde(default)]
    templates: HashMap<String, Vec<String>>,
    /// Named workflows (see `workflow`), on top of the built-in ones.
    #[serde(default)]
    workflows: HashMap<String, Workflow>,
    /// Read OCA's "Must Have" module lists too (see `must_have.rs`).
    #[serde(default)]
    #[allow(dead_code)] // read by `oca_must_have`, in the job child
    oca_must_have: bool,
    sources: Vec<CollectorSource>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CollectorSource {
    source: String,
    // f64, not String: YAML reads an unquoted `18.0` as a float, which the
    // config crate would stringify as "18" (not a branch).
    versions: Vec<f64>,
    template: Option<String>,
    #[serde(default)]
    paths: Vec<String>,
    #[serde(default = "default_git")]
    git: String,
    #[serde(default)]
    base_url: String,
    /// Portal workspaces its repos are shown in (default: all of them).
    #[serde(default)]
    workspaces: Vec<String>,
    /// `migration` (default): only OCA-named port branches, no analysis.
    /// `full`: every PR/MR, mapped to its modules and analyzed.
    #[serde(default = "default_pull_requests")]
    pull_requests: String,
    /// What runs on each module it walks (default: `default`, what the
    /// collector always did; `[]`: nothing, only the walk).
    workflows: Option<Vec<String>>,
    /// Outward workflow nodes allowed to act for real here (`ai`,
    /// `pr_comment`, `pr_edit`, `pr_open`); the rest are dry-run.
    #[serde(default)]
    actions: Vec<String>,
    /// Ask the real instances (prod/demo) of the Doodba projects it finds
    /// (see `instance.rs`).
    #[serde(default)]
    doodba_project_scan: bool,
    /// Whoever can push to its repos may run code in the collector: Odoo < 11.0 manifests
    /// `literal_eval` refuses are `eval`ed (default: never).
    #[serde(default)]
    trusted: bool,
}

/// The 9th job argument of a `trusted: true` source.
pub const TRUSTED: &str = "trusted";

/// The 6th/7th job argument when a source runs no workflow / allows no action.
pub const NO_WORKFLOWS: &str = "-";

/// Values of a source's `pull_requests` (the 5th job argument).
pub const PULL_REQUEST_MODES: [&str; 2] = ["migration", "full"];

fn default_pull_requests() -> String {
    PULL_REQUEST_MODES[0].to_string()
}

/// The 4th job argument meaning "shown in every workspace" (it can't be a
/// workspace name). Without a 4th argument a job leaves workspaces untouched.
pub const ALL_WORKSPACES: &str = "all";

fn is_valid_workspace(ws: &str) -> bool {
    // Goes into a cookie and a SQL literal on the portal side.
    ws != ALL_WORKSPACES
        && !ws.is_empty()
        && ws
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn default_git() -> String {
    "GH".to_string()
}

/// Expands a collector config (see the shipped `collector.yaml`) into the
/// `<source>[:<paths>] <version> <git> <workspaces> <pull_requests> <workflows> <actions>` argument lists of the
/// single-run CLI, in file order. Everything is validated here, before any
/// job runs.
pub fn load_jobs(path: &str) -> Result<Vec<Vec<String>>, String> {
    let CollectorFile {
        templates,
        workflows,
        sources,
        ..
    } = Config::builder()
        .add_source(config::File::with_name(path))
        .build()
        .and_then(|c| c.try_deserialize())
        .map_err(|err| format!("Can't load the collector config '{path}': {err}"))?;
    // Each job rewrites the workspaces of the repos it collects, so entries
    // with the same `source` (e.g. odoo/odoo per template) get the union, or
    // they'd overwrite each other; any entry without `workspaces` = all.
    // ponytail: an org and one of its repos (`OCA` + `OCA/web`) are different
    // sources, the last job to collect the repo wins; merge by repo if needed.
    let mut source_workspaces: HashMap<&str, Option<BTreeSet<&str>>> = HashMap::new();
    for (idx, src) in sources.iter().enumerate() {
        if let Some(ws) = src.workspaces.iter().find(|ws| !is_valid_workspace(ws)) {
            return Err(format!(
                "sources[{idx}] ({}): invalid workspace '{ws}' (letters, digits, '-' or '_'; \
                 not '{ALL_WORKSPACES}')",
                src.source
            ));
        }
        let entry = source_workspaces
            .entry(&src.source)
            .or_insert_with(|| Some(BTreeSet::new()));
        match (entry.as_mut(), src.workspaces.is_empty()) {
            (Some(_), true) => *entry = None,
            (Some(set), false) => set.extend(src.workspaces.iter().map(String::as_str)),
            (None, _) => {}
        }
    }
    let source_workspaces: HashMap<String, String> = source_workspaces
        .into_iter()
        .map(|(src, ws)| {
            let ws = ws.map_or(ALL_WORKSPACES.to_string(), |ws| {
                ws.into_iter().collect::<Vec<_>>().join(",")
            });
            (src.to_string(), ws)
        })
        .collect();
    let workflows = oghworkflow::layered(path, &workflows)?;
    let mut names: Vec<&String> = workflows.keys().collect();
    names.sort();
    for name in names {
        workflow::validate(name, &workflows[name])?;
    }
    let mut jobs = Vec::new();
    for (idx, src) in sources.into_iter().enumerate() {
        let name = format!("sources[{idx}] ({})", src.source);
        // ':' and ',' separate the source and its paths in the CLI argument.
        if src.source.is_empty() || src.source.contains([':', ',']) {
            return Err(format!("{name}: invalid source"));
        }
        let git = src.git.to_uppercase();
        if git != "GH" && git != "GL" {
            return Err(format!("{name}: unknown git '{}' (GH or GL)", src.git));
        }
        // The GitHub client always talks to github.com.
        if git == "GH" && !src.base_url.is_empty() {
            return Err(format!("{name}: base_url is only for GitLab (git: GL)"));
        }
        if src.versions.is_empty() {
            return Err(format!("{name}: no versions"));
        }
        let source_workflows = src
            .workflows
            .clone()
            .unwrap_or_else(|| vec![workflow::DEFAULT.to_string()]);
        workflow::Engine::new(&source_workflows, &workflows)
            .map_err(|err| format!("{name}: {err}"))?;
        let source_workflows = match source_workflows.is_empty() {
            true => NO_WORKFLOWS.to_string(),
            false => source_workflows.join(","),
        };
        if let Some(bad) = src
            .actions
            .iter()
            .find(|a| !workflow::ACTIONS.contains(&a.as_str()))
        {
            return Err(format!(
                "{name}: unknown action '{bad}' ({})",
                workflow::ACTIONS.join(", ")
            ));
        }
        let source_actions = match src.actions.is_empty() {
            true => NO_WORKFLOWS.to_string(),
            false => src.actions.join(","),
        };
        if !PULL_REQUEST_MODES.contains(&src.pull_requests.as_str()) {
            return Err(format!(
                "{name}: unknown pull_requests '{}' ({})",
                src.pull_requests,
                PULL_REQUEST_MODES.join(" or ")
            ));
        }
        let source_instance = if src.doodba_project_scan {
            instance::Config::from_env().map_err(|e| format!("{name}: {e}"))?;
            instance::SCAN.to_string()
        } else {
            instance::NONE.to_string()
        };
        let mut paths = match &src.template {
            Some(tmpl) => templates
                .get(tmpl)
                .cloned()
                .ok_or_else(|| format!("{name}: unknown template '{tmpl}'"))?,
            None => Vec::new(),
        };
        paths.extend(src.paths);
        let mut origin = src.source.clone();
        if !paths.is_empty() {
            let mut normalized = Vec::with_capacity(paths.len());
            for p in &paths {
                if p.contains([':', ',']) {
                    return Err(format!("{name}: invalid path '{p}'"));
                }
                normalized.push(match p.trim_matches('/') {
                    "" | "." => String::new(),
                    p => format!("/{p}"),
                });
            }
            origin = format!("{origin}:{}", normalized.join(","));
        }
        let git = if src.base_url.is_empty() {
            git
        } else {
            format!("{git}:{}", src.base_url)
        };
        let mut versions: Vec<String> = Vec::with_capacity(src.versions.len());
        for ver in &src.versions {
            let ver = format!("{ver:.1}");
            if parse_odoo_version(&ver).is_none() {
                return Err(format!("{name}: invalid Odoo version '{ver}'"));
            }
            if !versions.contains(&ver) {
                versions.push(ver);
            }
        }
        jobs.push(vec![
            origin,
            versions.join(","),
            git,
            source_workspaces[&src.source].clone(),
            src.pull_requests.clone(),
            source_workflows,
            source_actions,
            source_instance,
            match src.trusted {
                true => TRUSTED.to_string(),
                false => NO_WORKFLOWS.to_string(),
            },
        ]);
    }
    Ok(jobs)
}

/// What `oghcollector --workspaces` writes, from `load_jobs`' arg lists: per source, its org,
/// repo (`None` = all of the org's) and workspaces (empty = all). Org sources come first so a
/// repo source (`OCA/web`), the more specific one, wins.
pub fn workspace_assignments(jobs: &[Vec<String>]) -> Vec<(String, Option<String>, Vec<String>)> {
    let mut out: Vec<(String, Option<String>, Vec<String>)> = jobs
        .iter()
        .map(|job| {
            let source = job[0].split(':').next().unwrap_or_default();
            let (org, repo) = match source.split_once('/') {
                Some((org, repo)) => (org.to_string(), Some(repo.to_string())),
                None => (source.to_string(), None),
            };
            let ws = match job[3].as_str() {
                ALL_WORKSPACES => Vec::new(),
                ws => ws.split(',').map(str::to_string).collect(),
            };
            (org, repo, ws)
        })
        .collect();
    out.sort_by_key(|(_, repo, _)| repo.is_some());
    out.dedup();
    out
}

/// A nonempty Docker secret `/run/secrets/<file>`, else the env var, trimmed.
pub fn read_secret(file: &str, env_var: &str) -> Option<String> {
    let secret = fs::read_to_string(format!("/run/secrets/{file}")).unwrap_or_default();
    let secret = match secret.trim() {
        "" => env::var(env_var).unwrap_or_default().trim().to_string(),
        secret => secret.to_string(),
    };
    (!secret.is_empty()).then_some(secret)
}

/// The workflows a job can run: `workflows.yaml` plus the config file's
/// (`workflows.yaml` is required, nothing is built in; the config file
/// itself is optional here: a single run with CLI arguments needs none).
/// `load_jobs` already validated the file; a job re-reads it when it starts.
pub fn load_workflows(path: &str) -> Result<HashMap<String, Workflow>, String> {
    oghworkflow::layered(path, &oghworkflow::file_workflows(path)?)
}

/// `oca_must_have: true` in the collector config (see `must_have.rs`). No
/// config file, or an unreadable one, = off: `load_jobs` already validated it.
pub fn oca_must_have(path: &str) -> bool {
    Config::builder()
        .add_source(config::File::with_name(path).required(false))
        .build()
        .and_then(|c| c.get_bool("oca_must_have"))
        .unwrap_or(false)
}

#[derive(Debug)]
pub enum GitType {
    Github,
    Gitlab,
}

#[derive(Debug)]
pub struct OGHCollectorConfig {
    src: String,
    token: String,
    branch: String,
    branches: Vec<String>,
    repos_path: String,
    base_url: String,
    git_type: GitType,
    version_odoo: u8,
    read_paths: Vec<String>,
    workspaces: Option<Vec<String>>,
    full_pull_requests: bool,
    workflows: Vec<String>,
    actions: Vec<String>,
    instance: Option<instance::Config>,
    trusted: bool,
}

impl OGHCollectorConfig {
    pub fn new(args: &[String]) -> OGHCollectorConfig {
        let raw_src = args[1].clone();
        // `16.0,17.0`: one job over several versions (`main::run_and_record`).
        let branches: Vec<String> = args[2].split(',').map(str::to_string).collect();
        let branch = branches[0].clone();
        let raw_git_type = args.get(3).map_or("GH", |s| s.as_str());
        let git_type_str: String;
        let base_url: String;
        if let Some((gtyp, burl)) = raw_git_type.split_once(':') {
            git_type_str = gtyp.to_uppercase();
            base_url = burl.to_string();
        } else {
            git_type_str = raw_git_type.to_uppercase();
            base_url = String::new();
        }
        let git_type = match git_type_str.as_str() {
            "GL" => GitType::Gitlab,
            _ => GitType::Github,
        };
        let token = OGHCollectorConfig::read_token(git_type_str.as_str());
        let current_path = env::current_dir().unwrap();
        let repos_path = format!("{}/data/repos", current_path.display());
        let branch_parts = branch.split(".").collect::<Vec<&str>>();
        let version_odoo: u8 = if branch_parts.len() == 1 {
            odoo_version_string_to_u8(branch_parts[0])
        } else {
            odoo_version_string_to_u8(&branch_parts[..2].join("."))
        };
        let raw_src_parts = raw_src.split(":").collect::<Vec<&str>>();
        let src = raw_src_parts[0];

        let mut read_paths: Vec<String>;
        if raw_src_parts.len() == 2 {
            read_paths = Vec::new();
            let read_paths_str = raw_src_parts[1].split(",").collect::<Vec<&str>>();
            for path_str in read_paths_str {
                read_paths.push(path_str.to_string());
            }
        } else {
            read_paths = vec!["".to_string()];
        }

        // `None`: no 4th argument, leave the repos' workspaces as they are.
        let workspaces = args.get(4).map(|arg| match arg.as_str() {
            ALL_WORKSPACES => Vec::new(),
            arg => {
                let ws: Vec<String> = arg.split(',').map(str::to_string).collect();
                if let Some(bad) = ws.iter().find(|ws| !is_valid_workspace(ws)) {
                    panic!("Invalid workspace '{bad}'");
                }
                ws
            }
        });

        // No 5th argument: `migration`, the cheap one.
        let full_pull_requests = match args.get(5).map(String::as_str) {
            None | Some("migration") => false,
            Some("full") => true,
            Some(bad) => panic!("Invalid pull_requests '{bad}' (migration or full)"),
        };

        // No 6th argument: `default`, what the collector always did.
        let workflows = match args.get(6).map(String::as_str) {
            None => vec![workflow::DEFAULT.to_string()],
            Some(NO_WORKFLOWS) => Vec::new(),
            Some(names) => names.split(',').map(str::to_string).collect(),
        };

        // No 7th argument: every outward action is dry-run.
        let actions: Vec<String> = match args.get(7).map(String::as_str) {
            None | Some(NO_WORKFLOWS) => Vec::new(),
            Some(names) => names.split(',').map(str::to_string).collect(),
        };
        if let Some(bad) = actions
            .iter()
            .find(|a| !workflow::ACTIONS.contains(&a.as_str()))
        {
            panic!("Invalid action '{bad}' ({})", workflow::ACTIONS.join(", "));
        }

        // No 8th argument: the real instances aren't asked.
        let instance = args
            .get(8)
            .map(|arg| instance::Config::parse(arg).unwrap_or_else(|e| panic!("{e}")))
            .unwrap_or_default();

        // No 9th argument: untrusted, no manifest is ever `eval`ed.
        let trusted = match args.get(9).map(String::as_str) {
            None | Some(NO_WORKFLOWS) => false,
            Some(TRUSTED) => true,
            Some(bad) => panic!("Invalid trust '{bad}' ({TRUSTED} or {NO_WORKFLOWS})"),
        };

        OGHCollectorConfig {
            src: src.to_string(),
            token,
            branch,
            branches,
            repos_path,
            base_url,
            git_type,
            version_odoo,
            read_paths,
            workspaces,
            full_pull_requests,
            workflows,
            actions,
            instance,
            trusted,
        }
    }

    fn read_token(git_orig: &str) -> String {
        let file = format!("{}_token", git_orig.to_lowercase());
        let env_var = format!("OGHCOLLECTOR_TOKEN_{git_orig}");
        read_secret(&file, &env_var)
            .unwrap_or_else(|| panic!("No API token: set /run/secrets/{file} or {env_var}"))
    }

    pub fn get_source(&self) -> &String {
        &self.src
    }

    pub fn get_token(&self) -> &String {
        &self.token
    }

    pub fn get_branch(&self) -> &String {
        &self.branch
    }

    pub fn get_repos_path(&self) -> &String {
        &self.repos_path
    }

    pub fn get_base_url(&self) -> &String {
        &self.base_url
    }

    pub fn get_version_odoo(&self) -> &u8 {
        &self.version_odoo
    }

    pub fn get_read_paths(&self) -> &Vec<String> {
        &self.read_paths
    }

    pub fn get_git_type(&self) -> &GitType {
        &self.git_type
    }

    pub fn get_workspaces(&self) -> Option<&Vec<String>> {
        self.workspaces.as_ref()
    }

    pub fn get_workflows(&self) -> &[String] {
        &self.workflows
    }

    pub fn get_actions(&self) -> &[String] {
        &self.actions
    }

    /// Every version of the job (`16.0,17.0`); one for a single-version job.
    pub fn get_branches(&self) -> &[String] {
        &self.branches
    }

    pub fn get_instance(&self) -> Option<&instance::Config> {
        self.instance.as_ref()
    }

    pub fn get_trusted(&self) -> bool {
        self.trusted
    }

    /// Every PR/MR analyzed (`full`), not only migration branches tracked.
    pub fn get_full_pull_requests(&self) -> bool {
        self.full_pull_requests
    }
}

/// `collector.yaml` and `workflows.yaml` are git-ignored copies of their
/// `.example.yaml`, and some tests read them: create the missing ones (never
/// overwrite) so `cargo test` runs on a fresh checkout or in CI.
#[cfg(test)]
pub(crate) fn ensure_example_configs() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for name in ["collector", "workflows"] {
            let real = root.join(format!("{name}.yaml"));
            if !real.exists() {
                // Copy + rename: a parallel test run never reads a half-written file.
                let tmp = root.join(format!("{name}.yaml.{}.tmp", std::process::id()));
                std::fs::copy(root.join(format!("{name}.example.yaml")), &tmp).unwrap();
                std::fs::rename(&tmp, &real).unwrap();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn shipped_collector_yaml_has_one_job_per_source() {
        super::ensure_example_configs();
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../collector.yaml");
        let job = |src: &str, versions: &[&str]| {
            vec![
                src.to_string(),
                versions.join(","),
                "GH".to_string(),
                "all".to_string(),
                "migration".to_string(),
                "default".to_string(),
                "-".to_string(),
                "-".to_string(),
                "-".to_string(),
            ]
        };
        let new_versions = [
            "10.0", "11.0", "12.0", "13.0", "14.0", "15.0", "16.0", "17.0", "18.0", "19.0", "20.0",
        ];
        let old_versions = ["6.1", "7.0", "8.0", "9.0"];
        let expected = vec![
            job("odoo/odoo:/addons,/openerp/addons", &old_versions),
            job("odoo/odoo:/addons,/odoo/addons", &new_versions),
            job("OCA", &[&old_versions[..], &new_versions[..]].concat()),
        ];
        assert_eq!(super::load_jobs(path).unwrap(), expected);
    }

    #[test]
    fn workspace_assignments_put_repo_sources_last() {
        let job = |origin: &str, ws: &str| [origin, "18.0", "GH", ws].map(str::to_string).to_vec();
        let jobs = [
            job("OCA/web", "b"),
            job("odoo/odoo:/addons", "a"),
            job("odoo/odoo:/odoo/addons", "a"),
            job("OCA", "all"),
        ];
        let out = |org: &str, repo: Option<&str>, ws: &[&str]| {
            let ws = ws.iter().map(|w| w.to_string()).collect();
            (org.to_string(), repo.map(str::to_string), ws)
        };
        assert_eq!(
            super::workspace_assignments(&jobs),
            [
                out("OCA", None, &[]),
                out("OCA", Some("web"), &["b"]),
                out("odoo", Some("odoo"), &["a"]),
            ]
        );
    }

    #[test]
    fn workspaces_are_merged_per_source() {
        let dir = std::env::temp_dir().join(format!("ogh-ws-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("collector.yaml");
        std::fs::write(
            dir.join("workflows.yaml"),
            include_str!("../../../workflows.example.yaml"),
        )
        .unwrap();
        let load = |yaml: &str| {
            std::fs::write(&path, yaml).unwrap();
            super::load_jobs(path.to_str().unwrap())
        };
        let ws_of =
            |jobs: Vec<Vec<String>>| jobs.into_iter().map(|j| j[3].clone()).collect::<Vec<_>>();
        let jobs = load(
            "sources:\n\
             - {source: A, versions: [18.0], workspaces: [y, x]}\n\
             - {source: A, versions: [17.0], workspaces: [z]}\n\
             - {source: B, versions: [18.0], workspaces: [x]}\n\
             - {source: B, versions: [17.0]}\n",
        );
        assert_eq!(ws_of(jobs.unwrap()), ["x,y,z", "x,y,z", "all", "all"]);
        // Workflows: default when unset, `-` for none, defined ones by name.
        let jobs = load(
            "workflows:\n  logged:\n    on: module\n    nodes: [{id: l, type: log, message: hi}]\n\
             sources:\n- {source: A, versions: [18.0]}\n- {source: B, versions: [18.0], workflows: []}\n\
             - {source: C, versions: [18.0], workflows: [default, logged]}\n",
        );
        let wf_of =
            |jobs: Vec<Vec<String>>| jobs.into_iter().map(|j| j[5].clone()).collect::<Vec<_>>();
        assert_eq!(wf_of(jobs.unwrap()), ["default", "-", "default,logged"]);
        // What a job loads: workflows.yaml's plus the config file's.
        let defs = super::load_workflows(dir.join("collector").to_str().unwrap()).unwrap();
        assert!(defs.contains_key("logged") && defs.contains_key("default"));
        // No config file: fine for a single run (workflows.yaml still read).
        assert!(super::load_workflows(dir.join("collector").to_str().unwrap()).is_ok());
        // Batch mode reads it, and complains when it's missing.
        std::fs::remove_file(&path).unwrap();
        assert!(super::load_jobs(path.to_str().unwrap()).is_err());
        let defs = super::load_workflows(path.to_str().unwrap()).unwrap();
        assert!(defs.contains_key("default"));
        for bad in ["[nope]", "[default, default]"] {
            let yaml = format!("sources:\n- {{source: A, versions: [18.0], workflows: {bad}}}\n");
            assert!(load(&yaml).is_err(), "{bad}");
        }
        let broken = "workflows:\n  w: {on: module, nodes: [{id: a, type: nope}]}\nsources: []\n";
        assert!(load(broken).unwrap_err().contains("unknown type"));
        let jobs = load("sources:\n- {source: A, versions: [18.0], trusted: true}\n");
        assert_eq!(jobs.unwrap()[0][8], "trusted");
        let jobs = load("sources:\n- {source: A, versions: [18.0], pull_requests: full}\n");
        assert_eq!(jobs.unwrap()[0][4], "full");
        assert!(load("sources:\n- {source: A, versions: [18.0], pull_requests: deep}\n").is_err());
        for bad in ["all", "a b", "a'b", "''"] {
            let yaml =
                format!("sources:\n- {{source: A, versions: [18.0], workspaces: [{bad}]}}\n");
            assert!(load(&yaml).is_err(), "{bad}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

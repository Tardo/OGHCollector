// Copyright Alexandre D. Díaz
//! Workflow definitions and their rules: what `collector.yaml` `workflows:`
//! may say. Shared by the collector (which runs them) and the server (whose
//! editor builds and validates them), so both apply the same rules.
//!
//! The workflow model and rules, shared by collector (runs them) and server (editor):
//! `Workflow`/`Node` (serde both ways; unset fields skipped when serialized), `NODE_TYPES` (type,
//! fields, triggers), `validate`, `shipped(config)` (the `workflows.yaml` beside the config: required,
//! nothing is built into the binary; the whole list) / `layered` (+ the config's own `workflows:`),
//! `built_in()`/`with_built_in` (test fixtures: the repo's `workflows.example.yaml` read at runtime), `parse_workflows(yaml)` (`config` crate from a string — the same
//! parse the collector does) and `file_workflows(path)`. `metadata()` = the editor's view of the
//! same tables (`NODE_DOCS`, `FIELDS` kind/description/enum values, `REQUIRED`, variables per
//! trigger); `the_editor_metadata_covers_every_rule` fails if a rule field has no spec.
//! `secret_ref`/`url_parts`: the secrets a node names (`api_key_env`, `${...}` in `url` after the
//! host), the one parser of validation and the collector's `secrets` (which resolves them). Its own
//! crate (not oghutils) so minijinja/config don't reach sqlitedb. `stamp()` and everything
//! analyzer-bound stay in collector.
use std::collections::{HashMap, HashSet};

use minijinja::Environment;
use serde::{Deserialize, Serialize};

/// What a source without `workflows:` runs.
pub const DEFAULT: &str = "default";

#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Workflow {
    /// What runs it: `module` (each module folder a job walks) or
    /// `pull_request` (each PR/MR it tracks).
    pub on: String,
    /// `false`: it doesn't run, even where a source names it (a demo, a
    /// draft). It's still checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Workflows (same trigger, run by the same source) it runs after, on
    /// each module or PR: only once all of them finished (reached an end
    /// without a node failing), and starting from what they computed (the
    /// first listed wins where two computed the same).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Vec<String>>,
    /// The first node is where it starts.
    pub nodes: Vec<Node>,
}

impl Workflow {
    pub fn is_enabled(&self) -> bool {
        self.enabled != Some(false)
    }
}

#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    /// Node to run after this one (none: the workflow ends here).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    /// `if`: the condition and the node to go to when it's true / false.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub then: Option<String>,
    #[serde(rename = "else", skip_serializing_if = "Option::is_none")]
    pub otherwise: Option<String>,
    /// `log`: event type, severity and message template of the event.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub severity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// `ai`: `openai` (any compatible API) or `anthropic`, the model, prompt
    /// and system templates, base URL, secret holding the key (`secret_ref`),
    /// answer size and seconds to wait.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key_env: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u64>,
    /// `pr_comment`/`pr_edit`/`pr_open`: templates of the comment or
    /// description, the PR title and the patch it commits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub patch: Option<String>,
    /// `project_pr`: set the PR/MR to merge when its pipeline/checks pass.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_merge: Option<bool>,
    /// Where the editor draws it, `[x, y]`, so a shared workflow keeps its
    /// layout. Any node may have it; the collector ignores it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pos: Option<[f64; 2]>,
}

impl Node {
    fn fields(&self) -> impl Iterator<Item = &'static str> + '_ {
        [
            ("next", self.next.is_some()),
            ("when", self.when.is_some()),
            ("then", self.then.is_some()),
            ("else", self.otherwise.is_some()),
            ("event", self.event.is_some()),
            ("severity", self.severity.is_some()),
            ("message", self.message.is_some()),
            ("provider", self.provider.is_some()),
            ("model", self.model.is_some()),
            ("prompt", self.prompt.is_some()),
            ("system", self.system.is_some()),
            ("url", self.url.is_some()),
            ("api_key_env", self.api_key_env.is_some()),
            ("max_tokens", self.max_tokens.is_some()),
            ("timeout", self.timeout.is_some()),
            ("body", self.body.is_some()),
            ("title", self.title.is_some()),
            ("patch", self.patch.is_some()),
            ("auto_merge", self.auto_merge.is_some()),
        ]
        .into_iter()
        .filter_map(|(field, set)| set.then_some(field))
    }

    fn targets(&self) -> impl Iterator<Item = &str> {
        [&self.next, &self.then, &self.otherwise]
            .into_iter()
            .filter_map(|t| t.as_deref())
    }
}

const MODULE: &[&str] = &["module"];
const PULL_REQUEST: &[&str] = &["pull_request"];
const PROJECT: &[&str] = &["project"];
const ANY: &[&str] = &["module", "pull_request", "project"];
const AI_FIELDS: &[&str] = &[
    "next",
    "provider",
    "model",
    "prompt",
    "system",
    "url",
    "api_key_env",
    "max_tokens",
    "timeout",
];

/// Node types, the fields each takes besides `id`/`type`, and the triggers
/// it can run on.
const NODE_TYPES: [(&str, &[&str], &[&str]); 19] = [
    ("if", &["when", "then", "else"], ANY),
    ("read_manifest", &["next"], MODULE),
    ("git_stats", &["next"], MODULE),
    ("analyze_code", &["next"], MODULE),
    ("security", &["next"], MODULE),
    ("migration_notes", &["next"], MODULE),
    ("store_module", &["next"], MODULE),
    ("osv", &["next"], MODULE),
    ("log", &["next", "event", "severity", "message"], ANY),
    ("ai", AI_FIELDS, ANY),
    ("pr_comment", &["next", "body"], PULL_REQUEST),
    ("pr_edit", &["next", "body"], PULL_REQUEST),
    ("pr_review", &["next", "body", "patch"], PULL_REQUEST),
    ("pr_open", &["next", "title", "body", "patch"], MODULE),
    (
        "apprise",
        &["next", "url", "api_key_env", "severity", "title", "body"],
        ANY,
    ),
    ("drop_missing_addons", &["next", "title"], PROJECT),
    ("update_linters", &["next", "title"], PROJECT),
    ("pre_commit", &["next", "title"], PROJECT),
    (
        "project_pr",
        &["next", "title", "body", "auto_merge"],
        PROJECT,
    ),
];

/// The outward node types a source can let act for real (`actions`).
pub const ACTIONS: [&str; 7] = [
    "ai",
    "pr_comment",
    "pr_edit",
    "pr_review",
    "pr_open",
    "apprise",
    "project_pr",
];
const PROVIDERS: [&str; 2] = ["openai", "anthropic"];
/// `ai.timeout` at most: with `OGHCOLLECTOR_AI_LIMIT` calls per job it must
/// stay well within the job timeout.
const MAX_AI_TIMEOUT: u64 = 600;

const SEVERITIES: [&str; 4] = ["info", "success", "warning", "error"];

/// What each node type does, for people (the editor's palette).
const NODE_DOCS: [(&str, &str); 19] = [
    (
        "if",
        "Goes to `then` when the condition holds, else to `else` (none: the flow stops there, a filter)",
    ),
    ("read_manifest", "Reads the module's manifest"),
    ("git_stats", "Committers and folder size, from git"),
    ("analyze_code", "Analyzes the .py/.xml/.csv files"),
    ("security", "Security rules over the analysis"),
    (
        "migration_notes",
        "Migration notes for the collected version",
    ),
    (
        "store_module",
        "Stores the module and what the workflow computed",
    ),
    (
        "osv",
        "Known vulnerabilities of the pinned Python dependencies just added",
    ),
    ("log", "An event in /logs"),
    ("ai", "Asks an AI; the answer is ai.<node id> (outward)"),
    ("pr_comment", "Comments on the PR/MR (outward)"),
    ("pr_edit", "Replaces the PR/MR description (outward)"),
    (
        "pr_review",
        "Reviews the PR/MR: a diff's changes as suggestions its author applies in one click (outward)",
    ),
    (
        "pr_open",
        "Opens a PR/MR with a patch on the module (outward)",
    ),
    (
        "apprise",
        "Sends a notification through an Apprise API server (outward)",
    ),
    (
        "drop_missing_addons",
        "Removes from addons.yaml the addons the collected repos no longer have at this version, in a commit of its own (local: nothing leaves the collector until project_pr)",
    ),
    (
        "update_linters",
        "Moves the pre-commit hooks to the newest rev the fleet runs for this version, in a commit of its own (local until project_pr)",
    ),
    (
        "pre_commit",
        "Runs the project's pre-commit over the earlier steps' tree and commits what its hooks fixed (two passes: the second must be clean, else the run stops and nothing is opened). Runs foreign hook code: only when project_pr is live; does nothing without commits or a .pre-commit-config.yaml",
    ),
    (
        "project_pr",
        "Pushes the commits the earlier steps made and opens one PR/MR with them; does nothing if there are none (outward)",
    ),
];

/// How each field is edited (`edge`: a link to another node; `condition`:
/// a Jinja expression; `template`: Jinja text) and what it's for.
const FIELDS: [(&str, &str, &str); 19] = [
    ("next", "edge", "Node to run after this one"),
    (
        "when",
        "condition",
        "Jinja condition: true goes to `then`, false to `else`",
    ),
    ("then", "edge", "Node when the condition holds"),
    (
        "else",
        "edge",
        "Node when it doesn't (none: the workflow ends)",
    ),
    ("event", "text", "Event type in /logs (default: workflow)"),
    (
        "severity",
        "enum",
        "Event or notification severity (default: info)",
    ),
    ("message", "template", "Event text"),
    (
        "provider",
        "enum",
        "openai (any compatible API: Ollama, LM Studio, vLLM...) or anthropic",
    ),
    ("model", "text", "Model name"),
    ("prompt", "template", "What to ask"),
    ("system", "template", "System prompt"),
    (
        "url",
        "text",
        "ai: base URL (default: the provider's); apprise: the endpoint, e.g. http://apprise:8000/notify/<key>. A ${secret} after the host (like api_key_env's) is filled in when it runs: /notify/${APPRISE_KEY}",
    ),
    (
        "api_key_env",
        "text",
        "The secret holding the API key (ai) or the Apprise URLs to send to (apprise): an env var or Docker secret name, or vault:<path>#<key> (HashiCorp Vault)",
    ),
    (
        "max_tokens",
        "number",
        "Answer size at most (default: 16000)",
    ),
    (
        "timeout",
        "number",
        "Seconds to wait, 1 to 600 (default: 300)",
    ),
    (
        "body",
        "template",
        "Comment, description or notification text",
    ),
    (
        "title",
        "template",
        "PR/MR or notification title; for a project fix, its commit message",
    ),
    (
        "patch",
        "template",
        "Unified diff, e.g. {{ ai.fix }}: committed (pr_open) or suggested on the PR's head (pr_review)",
    ),
    (
        "auto_merge",
        "bool",
        "Merge the PR/MR when its pipeline/checks pass; never at once (GitLab waits for a pipeline, GitHub needs auto-merge and required checks)",
    ),
];

/// The fields `validate` requires, per node type.
const REQUIRED: [(&str, &[&str]); 9] = [
    ("if", &["when", "then"]),
    ("log", &["message"]),
    ("ai", &["provider", "model", "prompt"]),
    ("pr_comment", &["body"]),
    ("pr_edit", &["body"]),
    ("pr_review", &["patch"]),
    ("pr_open", &["title", "patch"]),
    ("apprise", &["url", "body"]),
    ("project_pr", &["title"]),
];

/// Everything an editor needs to build valid workflows, from the same
/// tables `validate` uses.
pub fn metadata() -> serde_json::Value {
    let node_types: Vec<serde_json::Value> = NODE_TYPES
        .iter()
        .map(|(kind, fields, triggers)| {
            let doc = NODE_DOCS
                .iter()
                .find(|(k, _)| k == kind)
                .map_or("", |(_, d)| d);
            let required = REQUIRED
                .iter()
                .find(|(k, _)| k == kind)
                .map_or(&[][..], |(_, r)| r);
            let outputs: Vec<&str> = fields
                .iter()
                .copied()
                .filter(|f| FIELDS.iter().any(|(n, k, _)| n == f && *k == "edge"))
                .collect();
            serde_json::json!({
                "type": kind,
                "description": doc,
                "fields": fields,
                "required": required,
                "triggers": triggers,
                "outputs": outputs,
            })
        })
        .collect();
    let fields: serde_json::Map<String, serde_json::Value> = FIELDS
        .iter()
        .map(|(name, kind, doc)| {
            let values: &[&str] = match *name {
                "provider" => &PROVIDERS,
                "severity" => &SEVERITIES,
                _ => &[],
            };
            let spec = serde_json::json!({"kind": kind, "description": doc, "values": values});
            (name.to_string(), spec)
        })
        .collect();
    serde_json::json!({
        "triggers": ANY,
        "actions": ACTIONS,
        "node_types": node_types,
        "fields": fields,
        "variables": {
            "project": [
                "org", "repo", "odoo_version", "project.answers", "project.base_image",
                "project.template_behind", "project.addons", "project.repos",
                "project.linters", "project.exposed", "project.missing_addons",
                "project.lint_updates", "project.news.ported", "project.news.pending",
                "project.news.next_version", "project.news.advisories", "changes", "pr.url", "ai.<node id>",
            ],
            "module": [
                "technical_name", "path", "source_path", "org", "repo", "odoo_version", "is_new",
                "unchanged", "last_commit.hash", "last_commit.author", "last_commit.date",
                "last_commit.name", "manifest.name", "manifest.version", "manifest.license",
                "manifest.category", "manifest.author", "manifest.installable", "manifest.depends",
                "security.grave", "security.minor", "security.findings", "migration.count",
                "migration.notes", "ai.<node id>", "file('rel/path')",
            ],
            "pull_request": [
                "org", "repo", "odoo_version", "pr.number", "pr.title", "pr.author", "pr.labels",
                "pr.draft", "pr.ci_status", "pr.head_sha", "pr.head_ref", "pr.url",
                "pr.description", "pr.is_new", "pr.head_changed", "pr.ci_changed", "pr.is_ours",
                "pr.analyzed",
                "modules[].name", "modules[].port", "modules[].analysis", "security.grave",
                "security.minor", "security.findings", "migration.count", "migration.notes",
                "ai.<node id>", "diff()",
            ],
        },
    })
}

/// Rejects what a YAML document from an untrusted sender could use to make
/// parsing blow up: aliases (a few KB of nested `&a [*b, *b, ...]` expand to
/// billions of nodes, and the allocation failure aborts the process) and
/// deep nesting. Reading the events expands nothing, so this is cheap. The
/// editor never sends either; the collector config (trusted) skips this.
pub fn check_untrusted_yaml(yaml: &str) -> Result<(), String> {
    use yaml_rust2::parser::{Event, Parser};
    const MAX_DEPTH: usize = 64;
    let mut parser = Parser::new_from_str(yaml);
    let mut depth = 0usize;
    loop {
        let (event, _) = parser.next_token().map_err(|err| err.to_string())?;
        match event {
            Event::StreamEnd => return Ok(()),
            Event::Alias(_) => return Err("YAML aliases (*name) aren't accepted here".to_string()),
            Event::SequenceStart(..) | Event::MappingStart(..) => {
                depth += 1;
                if depth > MAX_DEPTH {
                    return Err(format!("nested deeper than {MAX_DEPTH} levels"));
                }
            }
            Event::SequenceEnd | Event::MappingEnd => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
}

/// The `workflows:` of a YAML document (a whole `collector.yaml` works: the
/// rest is ignored), read the way the collector reads it.
pub fn parse_workflows(yaml: &str) -> Result<HashMap<String, Workflow>, String> {
    #[derive(Deserialize)]
    struct Doc {
        #[serde(default)]
        workflows: HashMap<String, Workflow>,
    }
    config::Config::builder()
        .add_source(config::File::from_str(yaml, config::FileFormat::Yaml))
        .build()
        .and_then(|c| c.try_deserialize::<Doc>())
        .map(|doc| doc.workflows)
        .map_err(|err| err.to_string())
}

/// The workflows file of a collector config: `workflows.yaml` in its folder.
pub fn workflows_file(config: &str) -> std::path::PathBuf {
    std::path::Path::new(config).with_file_name("workflows.yaml")
}

/// The workflows a collector config starts from: its `workflows_file`,
/// which is required (nothing is built into the binary): what the file
/// leaves out doesn't exist.
pub fn shipped(config: &str) -> Result<HashMap<String, Workflow>, String> {
    let path = workflows_file(config);
    let failed = |err: String| format!("Can't load '{}': {err}", path.display());
    let text = std::fs::read_to_string(&path).map_err(|e| failed(e.to_string()))?;
    parse_workflows(&text).map_err(failed)
}

/// What a collector config can run: `shipped`, then its own `workflows:`
/// (`own`), which replace any of the same name.
pub fn layered(
    config: &str,
    own: &HashMap<String, Workflow>,
) -> Result<HashMap<String, Workflow>, String> {
    let mut all = shipped(config)?;
    all.extend(own.iter().map(|(name, wf)| (name.clone(), wf.clone())));
    Ok(all)
}

/// The `workflows:` of a collector config (`config` crate: `path` with or
/// without its .yaml/.json/.toml extension). No file: none (a single run with CLI arguments needs no config; `load_jobs` is the one that requires it).
pub fn file_workflows(path: &str) -> Result<HashMap<String, Workflow>, String> {
    #[derive(Deserialize)]
    struct Doc {
        #[serde(default)]
        workflows: HashMap<String, Workflow>,
    }
    config::Config::builder()
        .add_source(config::File::with_name(path).required(false))
        .build()
        .and_then(|c| c.try_deserialize::<Doc>())
        .map(|doc| doc.workflows)
        .map_err(|err| format!("Can't load the workflows of '{path}': {err}"))
}

/// Workflow names, node ids and event types: lowercase (the `config` crate
/// lowercases map keys), digits, `-` and `_`.
fn is_valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// The collector's own secrets (forge tokens, webhook secrets, Vault
/// credentials), by env var or Docker secret name.
fn is_collector_secret(name: &str) -> bool {
    let name = name.to_lowercase();
    name.starts_with("oghcollector_")
        || name.starts_with("vault_")
        || ["gh", "gl"].iter().any(|forge| {
            ["token", "write_token", "webhook_secret"]
                .iter()
                .any(|kind| name == format!("{forge}_{kind}"))
        })
}

/// A secret a workflow names (`api_key_env`, `${...}` in a `url`).
#[derive(Debug, PartialEq)]
pub enum SecretRef<'a> {
    /// The Docker secret `/run/secrets/<name in lowercase>`, else the env var.
    Env(&'a str),
    /// `vault:<path>#<key>`: `key` of what HashiCorp Vault answers at
    /// `/v1/<path>` (the API path: KV v2 has `data/` after the mount).
    Vault { path: &'a str, key: &'a str },
}

/// What a secret reference names. Never one of the collector's own secrets:
/// with any `url`, that would send them away.
pub fn secret_ref(reference: &str) -> Result<SecretRef<'_>, String> {
    if let Some(rest) = reference.strip_prefix("vault:") {
        let (path, key) = rest.split_once('#').unwrap_or((rest, ""));
        let segment = |s: &str| {
            !matches!(s, "" | "." | "..")
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        };
        if key.is_empty() || !path.split('/').all(segment) {
            return Err(format!(
                "bad Vault reference '{reference}' (vault:<path>#<key>, e.g. vault:secret/data/ogh#api_key)"
            ));
        }
        return Ok(SecretRef::Vault { path, key });
    }
    let name_char = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    if reference.is_empty() || !reference.chars().all(name_char) {
        return Err(format!(
            "bad secret '{reference}' (an env var or Docker secret name: letters, digits, '_', '-'; or vault:<path>#<key>)"
        ));
    }
    if is_collector_secret(reference) {
        return Err(format!(
            "'{reference}' is one of the collector's own secrets"
        ));
    }
    Ok(SecretRef::Env(reference))
}

/// A piece of a `url`: its text, or a `${...}` secret reference.
#[derive(Debug, PartialEq)]
pub enum UrlPart<'a> {
    Text(&'a str),
    Secret(&'a str),
}

/// A `url` cut into its text and `${...}` secrets, which may only come after
/// the host (`scheme://host/`): logs name the host.
pub fn url_parts(url: &str) -> Result<Vec<UrlPart<'_>>, String> {
    let path_at = url
        .find("://")
        .and_then(|at| url[at + 3..].find('/').map(|slash| at + 3 + slash));
    let mut parts = Vec::new();
    let mut done = 0;
    while let Some(at) = url[done..].find("${").map(|at| done + at) {
        if path_at.is_none_or(|path| at < path) {
            return Err("a ${secret} can only come after the host (scheme://host/...)".to_string());
        }
        let Some(len) = url[at + 2..].find('}') else {
            return Err("unclosed ${ in the url".to_string());
        };
        parts.push(UrlPart::Text(&url[done..at]));
        parts.push(UrlPart::Secret(&url[at + 2..at + 2 + len]));
        done = at + 3 + len;
    }
    parts.push(UrlPart::Text(&url[done..]));
    Ok(parts)
}

/// The secrets a node names, each checked (`secret_ref`).
fn node_secrets(node: &Node) -> Result<(), String> {
    let mut refs: Vec<&str> = node.api_key_env.iter().map(String::as_str).collect();
    for part in node
        .url
        .as_deref()
        .map(url_parts)
        .transpose()?
        .into_iter()
        .flatten()
    {
        if let UrlPart::Secret(reference) = part {
            refs.push(reference);
        }
    }
    refs.into_iter().try_for_each(|r| secret_ref(r).map(drop))
}

/// Everything a workflow can get wrong, checked before any job runs.
pub fn validate(name: &str, wf: &Workflow) -> Result<(), String> {
    problems(name, wf).into_iter().next().map_or(Ok(()), Err)
}

/// Every problem of a workflow: the first of each node (the editor marks
/// each one), then a cycle if there's nothing else. `validate` = the first.
pub fn problems(name: &str, wf: &Workflow) -> Vec<String> {
    let fail = |msg: String| Err(format!("workflow '{name}': {msg}"));
    let whole = |msg: String| vec![format!("workflow '{name}': {msg}")];
    if !is_valid_name(name) {
        return whole("invalid name (lowercase letters, digits, '-' or '_')".to_string());
    }
    if !ANY.contains(&wf.on.as_str()) {
        return whole(format!(
            "unknown trigger '{}' (module, pull_request or project)",
            wf.on
        ));
    }
    if wf.nodes.is_empty() {
        return whole("no nodes".to_string());
    }
    let mut found = Vec::new();
    let mut after = HashSet::new();
    for dep in wf.after.iter().flatten() {
        let problem = match () {
            _ if !is_valid_name(dep) => format!("invalid `after` name '{dep}'"),
            _ if dep == name => "can't run after itself".to_string(),
            _ if !after.insert(dep) => format!("'{dep}' is in `after` twice"),
            _ => continue,
        };
        found.push(format!("workflow '{name}': {problem}"));
    }
    let mut ids = HashSet::new();
    for node in &wf.nodes {
        if !is_valid_name(&node.id) || !ids.insert(node.id.as_str()) {
            found.push(format!(
                "workflow '{name}': invalid or repeated node id '{}'",
                node.id
            ));
        }
    }
    let env = Environment::new();
    let bad_severity = |node: &Node| match node.severity.as_deref() {
        Some(s) if !SEVERITIES.contains(&s) => Err(format!(
            "node '{}': severity is one of {}",
            node.id,
            SEVERITIES.join(", ")
        )),
        _ => Ok(()),
    };
    let check = |node: &Node| -> Result<(), String> {
        let at = format!("node '{}'", node.id);
        let Some((_, allowed, triggers)) = NODE_TYPES.iter().find(|(kind, ..)| *kind == node.kind)
        else {
            let kinds: Vec<&str> = NODE_TYPES.iter().map(|(kind, ..)| *kind).collect();
            return fail(format!(
                "{at}: unknown type '{}' ({})",
                node.kind,
                kinds.join(", ")
            ));
        };
        if !triggers.contains(&wf.on.as_str()) {
            return fail(format!("{at}: '{}' can't run `on: {}`", node.kind, wf.on));
        }
        if let Some(field) = node.fields().find(|f| !allowed.contains(f)) {
            return fail(format!("{at}: '{field}' isn't a field of '{}'", node.kind));
        }
        let template = |field: &str, src: &Option<String>, required: bool| match src {
            None if required => Err(format!("{at}: `{}` needs `{field}`", node.kind)),
            None => Ok(()),
            Some(src) => env
                .template_from_str(src)
                .map(drop)
                .map_err(|err| format!("{at}: bad {field}: {err}")),
        };
        if let Some(target) = node.targets().find(|t| !ids.contains(t)) {
            return fail(format!("{at}: unknown node '{target}'"));
        }
        if let Err(err) = node_secrets(node) {
            return fail(format!("{at}: {err}"));
        }
        match node.kind.as_str() {
            "if" => {
                let (Some(when), Some(_)) = (&node.when, &node.then) else {
                    return fail(format!("{at}: `if` needs `when` and `then`"));
                };
                if let Err(err) = env.compile_expression(when) {
                    return fail(format!("{at}: bad condition: {err}"));
                }
            }
            "log" => {
                let Some(message) = &node.message else {
                    return fail(format!("{at}: `log` needs a `message`"));
                };
                if let Err(err) = env.template_from_str(message) {
                    return fail(format!("{at}: bad message: {err}"));
                }
                bad_severity(node).or_else(fail)?;
                if node.event.as_deref().is_some_and(|e| !is_valid_name(e)) {
                    return fail(format!("{at}: invalid event type"));
                }
            }
            "ai" => {
                if !node
                    .provider
                    .as_deref()
                    .is_some_and(|p| PROVIDERS.contains(&p))
                {
                    return fail(format!("{at}: provider is one of {}", PROVIDERS.join(", ")));
                }
                if node.model.is_none() {
                    return fail(format!("{at}: `ai` needs `model`"));
                }
                if node.timeout.is_some_and(|t| t == 0 || t > MAX_AI_TIMEOUT) {
                    return fail(format!("{at}: timeout is 1 to {MAX_AI_TIMEOUT} seconds"));
                }
                if node.max_tokens == Some(0) {
                    return fail(format!("{at}: max_tokens must be positive"));
                }
                template("prompt", &node.prompt, true).or_else(fail)?;
                template("system", &node.system, false).or_else(fail)?;
            }
            "pr_comment" | "pr_edit" => template("body", &node.body, true).or_else(fail)?,
            "pr_review" => {
                template("patch", &node.patch, true).or_else(fail)?;
                template("body", &node.body, false).or_else(fail)?;
            }
            "pr_open" => {
                template("title", &node.title, true).or_else(fail)?;
                template("patch", &node.patch, true).or_else(fail)?;
                template("body", &node.body, false).or_else(fail)?;
            }
            "drop_missing_addons" | "update_linters" => {
                template("title", &node.title, false).or_else(fail)?
            }
            "project_pr" => {
                template("title", &node.title, true).or_else(fail)?;
                template("body", &node.body, false).or_else(fail)?;
            }
            "apprise" => {
                if !node
                    .url
                    .as_deref()
                    .is_some_and(|u| u.starts_with("http://") || u.starts_with("https://"))
                {
                    return fail(format!("{at}: `apprise` needs an http(s) `url`"));
                }
                bad_severity(node).or_else(fail)?;
                template("body", &node.body, true).or_else(fail)?;
                template("title", &node.title, false).or_else(fail)?;
            }
            _ => {}
        }
        Ok(())
    };
    found.extend(wf.nodes.iter().filter_map(|node| check(node).err()));
    if !found.is_empty() {
        // The walk below needs every link to exist.
        return found;
    }
    // A cycle would run forever: every path must end.
    fn visit<'a>(
        wf: &'a Workflow,
        id: &'a str,
        path: &mut Vec<&'a str>,
        done: &mut HashSet<&'a str>,
    ) -> Result<(), String> {
        if path.contains(&id) {
            return Err(format!("cycle through node '{id}'"));
        }
        if !done.insert(id) {
            return Ok(());
        }
        path.push(id);
        let node = wf
            .nodes
            .iter()
            .find(|n| n.id == id)
            .expect("targets were checked");
        for target in node.targets() {
            visit(wf, target, path, done)?;
        }
        path.pop();
        Ok(())
    }
    let mut done = HashSet::new();
    wf.nodes
        .iter()
        .find_map(|node| visit(wf, &node.id, &mut Vec::new(), &mut done).err())
        .map(whole)
        .unwrap_or_default()
}

/// Test fixture: `built_in()`, then `file` (same name: the file's).
#[doc(hidden)]
pub fn with_built_in(file: &HashMap<String, Workflow>) -> HashMap<String, Workflow> {
    let mut all = built_in();
    all.extend(file.iter().map(|(name, wf)| (name.clone(), wf.clone())));
    all
}

/// Test fixture: the repository's `workflows.example.yaml`, read from the
/// source tree (never part of a binary's behavior).
#[doc(hidden)]
pub fn built_in() -> HashMap<String, Workflow> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../workflows.example.yaml");
    let text = std::fs::read_to_string(path).expect("workflows.example.yaml is readable");
    parse_workflows(&text).expect("workflows.example.yaml parses")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(yaml: &str) -> Workflow {
        config::Config::builder()
            .add_source(config::File::from_str(yaml, config::FileFormat::Yaml))
            .build()
            .and_then(|c| c.try_deserialize())
            .unwrap()
    }

    #[test]
    fn every_bad_node_is_reported() {
        let wf = parse(
            "on: module\nnodes: [{id: a, type: log}, {id: b, type: pr_comment, body: x}, {id: c, type: osv}]",
        );
        let found = problems("w", &wf);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].contains("node 'a'"), "{found:?}");
        assert!(found[1].contains("node 'b'"), "{found:?}");
        assert_eq!(validate("w", &wf), Err(found[0].clone()));
    }

    /// The editor's condition rules (`workflows.mjs` `ruleExpr`) write these
    /// forms: they must mean the same to the collector's minijinja.
    #[test]
    fn the_editor_condition_rules_evaluate() {
        let view = minijinja::Value::from_serialize(serde_json::json!({
            "repo": "l10n-spain",
            "technical_name": "l10n_es_account",
            "odoo_version": "18.0",
            "is_new": true,
            "unchanged": false,
            "manifest": {"depends": ["account", "base"]},
            "pr": {"number": 12},
            "title": r#"say "hi""#,
        }));
        let env = minijinja::Environment::new();
        let eval = |expr: &str| {
            env.compile_expression(expr)
                .and_then(|e| e.eval(view.clone()))
                .unwrap_or_else(|err| panic!("{expr}: {err}"))
                .is_true()
        };
        for (expr, holds) in [
            (r#"repo == "l10n-spain""#, true),
            (r#"repo != "l10n-spain""#, false),
            (r#"odoo_version == "18.0""#, true),
            (r#""account" in technical_name"#, true),
            (r#""test" not in technical_name"#, true),
            (r#""account" in manifest.depends"#, true),
            (r#""acc" in manifest.depends"#, false),
            (r#"technical_name is startingwith("l10n_")"#, true),
            (r#"technical_name is endingwith("_es")"#, false),
            ("pr.number > 3", true),
            ("pr.number == 12", true),
            ("is_new and not unchanged", true),
            (r#"repo == "x" or "es_" in technical_name"#, true),
            // JSON.stringify's escapes, as minijinja reads them.
            (r#""\"hi\"" in title"#, true),
        ] {
            assert_eq!(eval(expr), holds, "{expr}");
        }
    }

    #[test]
    fn the_editor_metadata_covers_every_rule() {
        for (kind, fields, _) in NODE_TYPES {
            assert!(
                NODE_DOCS.iter().any(|(k, _)| *k == kind),
                "no description for {kind}"
            );
            for field in fields {
                assert!(
                    FIELDS.iter().any(|(f, ..)| f == field),
                    "no spec for {kind}.{field}"
                );
            }
        }
        for (kind, required) in REQUIRED {
            let (_, fields, _) = NODE_TYPES.iter().find(|(k, ..)| *k == kind).unwrap();
            assert!(required.iter().all(|r| fields.contains(r)), "{kind}");
        }
        let meta = metadata();
        let if_node = &meta["node_types"][0];
        assert_eq!(
            (&if_node["type"], &if_node["outputs"]),
            (
                &serde_json::json!("if"),
                &serde_json::json!(["then", "else"])
            )
        );
        assert_eq!(
            meta["fields"]["provider"]["values"],
            serde_json::json!(PROVIDERS)
        );
    }

    #[test]
    fn project_nodes_only_run_on_projects() {
        let ok = parse(
            "on: project\nnodes: [{id: a, type: drop_missing_addons, next: b}, {id: b, type: project_pr, title: t}]",
        );
        assert!(problems("w", &ok).is_empty(), "{:?}", problems("w", &ok));
        let bad = parse("on: module\nnodes: [{id: a, type: update_linters}]");
        assert!(validate("w", &bad)
            .unwrap_err()
            .contains("can't run `on: module`"));
        let no_title = parse("on: project\nnodes: [{id: a, type: project_pr}]");
        assert!(validate("w", &no_title)
            .unwrap_err()
            .contains("needs `title`"));
    }

    #[test]
    fn hostile_yaml_is_turned_down_before_parsing() {
        let mut bomb = String::from("a0: &a0 [x, x, x, x, x, x, x, x, x, x]\n");
        for i in 1..9 {
            let refs = vec![format!("*a{}", i - 1); 10].join(", ");
            bomb += &format!("a{i}: &a{i} [{refs}]\n");
        }
        assert!(check_untrusted_yaml(&bomb).unwrap_err().contains("aliases"));
        assert!(check_untrusted_yaml(&"[".repeat(200_000)).is_err());
        assert!(check_untrusted_yaml(&format!("{}x{}", "[".repeat(65), "]".repeat(65))).is_err());
        let ok = "workflows:\n  w: {on: module, nodes: [{id: l, type: log, message: hi}]}\n";
        assert!(check_untrusted_yaml(ok).is_ok());
    }

    #[test]
    fn workflows_parse_like_the_collector_reads_them() {
        let yaml = "sources: [{source: A, versions: [18.0]}]\nworkflows:\n  w: {on: module, nodes: [{id: l, type: log, message: hi}]}\n";
        let parsed = parse_workflows(yaml).unwrap();
        assert_eq!(parsed["w"].nodes[0].message.as_deref(), Some("hi"));
        // Serialized for the editor without the unset fields.
        let node = serde_json::to_value(&parsed["w"].nodes[0]).unwrap();
        assert_eq!(
            node,
            serde_json::json!({"id": "l", "type": "log", "message": "hi"})
        );
        assert!(
            parse_workflows("workflows: {w: {on: module, nodes: [{id: l, typo: x}]}}").is_err()
        );
        // Its dependencies: well named, not itself, once each.
        let after = |list: &str| {
            let yaml = format!(
                "workflows: {{w: {{on: module, after: {list}, nodes: [{{id: o, type: osv}}]}}}}"
            );
            problems("w", &parse_workflows(&yaml).unwrap()["w"])
        };
        assert!(after("[default]").is_empty());
        assert!(after("[w]")[0].contains("itself"));
        assert!(after("[a, a]")[0].contains("twice"));
        assert!(after("['Bad name']")[0].contains("invalid"));
        // Off, and said so when serialized; on is the default, left out.
        let off = &parse_workflows(
            "workflows: {w: {on: module, enabled: false, nodes: [{id: o, type: osv}]}}",
        )
        .unwrap()["w"];
        assert!(!off.is_enabled());
        assert_eq!(serde_json::to_value(off).unwrap()["enabled"], false);
        assert!(parsed["w"].is_enabled());
        assert!(serde_json::to_value(&parsed["w"])
            .unwrap()
            .get("enabled")
            .is_none());
        // The editor's layout travels with it, and doesn't count as a field.
        let laid_out =
            "workflows: {w: {on: module, nodes: [{id: l, type: osv, pos: [120, 40.5]}]}}";
        let wf = &parse_workflows(laid_out).unwrap()["w"];
        assert_eq!(wf.nodes[0].pos, Some([120.0, 40.5]));
        assert_eq!(validate("w", wf), Ok(()));
        let node = serde_json::to_value(&wf.nodes[0]).unwrap();
        assert_eq!(node["pos"], serde_json::json!([120.0, 40.5]));
    }

    #[test]
    fn the_workflows_file_sits_beside_the_config_and_its_own_win() {
        let file = |config: &str| workflows_file(config).to_string_lossy().into_owned();
        assert_eq!(file("collector"), "workflows.yaml");
        assert_eq!(file("/app/collector.yaml"), "/app/workflows.yaml");
        let dir = std::env::temp_dir().join(format!("ogh-layers-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("workflows.yaml"),
            "workflows:\n  a: {on: module, nodes: [{id: l, type: log, message: file}]}\n  b: {on: module, nodes: [{id: l, type: log, message: file}]}\n",
        )
        .unwrap();
        let config = dir.join("collector");
        let own = parse_workflows(
            "workflows: {b: {on: module, nodes: [{id: l, type: log, message: own}]}}",
        )
        .unwrap();
        let all = layered(config.to_str().unwrap(), &own).unwrap();
        let message = |name: &str| all[name].nodes[0].message.clone().unwrap();
        assert_eq!((message("a"), message("b")), ("file".into(), "own".into()));
        // Only what the file lists: no `default` here.
        assert!(!all.contains_key(DEFAULT));
        // No file there: an error, nothing built in.
        std::fs::remove_file(dir.join("workflows.yaml")).unwrap();
        assert!(shipped(config.to_str().unwrap())
            .unwrap_err()
            .contains("Can't load"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn secrets_are_named_never_written() {
        assert_eq!(
            secret_ref("ANTHROPIC_API_KEY"),
            Ok(SecretRef::Env("ANTHROPIC_API_KEY"))
        );
        assert_eq!(
            secret_ref("vault:secret/data/ogh#api_key"),
            Ok(SecretRef::Vault {
                path: "secret/data/ogh",
                key: "api_key"
            })
        );
        for bad in [
            "",
            "a/b",
            "vault:secret/data/ogh",
            "vault:/secret#k",
            "vault:secret//x#k",
            "vault:secret/x?y#k",
            "gl_write_token",
            "Vault_Addr",
        ] {
            assert!(secret_ref(bad).is_err(), "{bad}");
        }
        use UrlPart::{Secret, Text};
        assert_eq!(
            url_parts("http://apprise:8000/notify/${vault:kv/ogh#key}?x=${K}"),
            Ok(vec![
                Text("http://apprise:8000/notify/"),
                Secret("vault:kv/ogh#key"),
                Text("?x="),
                Secret("K"),
                Text(""),
            ])
        );
        assert_eq!(url_parts("http://a/b"), Ok(vec![Text("http://a/b")]));
        assert!(url_parts("http://${K}@a/").is_err());
        assert!(url_parts("${K}").is_err());
        // Written in a block, a `${...}` needs no quotes.
        let wf = &parse_workflows(
            "workflows:\n  w:\n    on: module\n    nodes:\n      - id: a\n        type: apprise\n        url: http://apprise:8000/notify/${APPRISE_KEY}\n        body: x\n",
        )
        .unwrap()["w"];
        assert_eq!(validate("w", wf), Ok(()));
    }

    #[test]
    fn workflows_are_validated_up_front() {
        let built_in = with_built_in(&HashMap::new());
        for (name, wf) in &built_in {
            assert_eq!(validate(name, wf), Ok(()), "{name}");
        }
        let bad = [
            (
                "on: push\nnodes: [{id: a, type: log, message: x}]",
                "unknown trigger",
            ),
            (
                "on: module\nnodes: [{id: a, type: pr_comment, body: x}]",
                "can't run `on: module`",
            ),
            (
                "on: pull_request\nnodes: [{id: a, type: security}]",
                "can't run `on: pull_request`",
            ),
            (
                "on: module\nnodes: [{id: a, type: ai, provider: openai, prompt: x}]",
                "needs `model`",
            ),
            (
                "on: module\nnodes: [{id: a, type: ai, provider: gemini, model: m, prompt: x}]",
                "provider is one of",
            ),
            (
                "on: module\nnodes: [{id: a, type: ai, provider: openai, model: m, prompt: x, timeout: 3600}]",
                "timeout is 1 to",
            ),
            (
                "on: module\nnodes: [{id: a, type: pr_open, title: t}]",
                "needs `patch`",
            ),
            (
                "on: module\nnodes: [{id: a, type: ai, provider: openai, model: m, prompt: x, api_key_env: OGHCOLLECTOR_WRITE_TOKEN_GH}]",
                "collector's own secrets",
            ),
            (
                "on: module\nnodes: [{id: a, type: ai, provider: openai, model: m, prompt: x, api_key_env: GH_TOKEN}]",
                "collector's own secrets",
            ),
            (
                "on: module\nnodes: [{id: a, type: apprise, body: x}]",
                "needs an http(s) `url`",
            ),
            (
                "on: pull_request\nnodes: [{id: a, type: apprise, url: 'http://apprise:8000/notify/ogh'}]",
                "needs `body`",
            ),
            (
                "on: module\nnodes: [{id: a, type: apprise, url: 'http://a/notify/', body: x, api_key_env: OGHCOLLECTOR_WRITE_TOKEN_GL}]",
                "collector's own secrets",
            ),
            (
                "on: module\nnodes: [{id: a, type: apprise, url: 'http://a/notify/', body: x, severity: failure}]",
                "severity",
            ),
            (
                "on: module\nnodes: [{id: a, type: apprise, url: 'http://a/notify/${OGHCOLLECTOR_WRITE_TOKEN_GH}', body: x}]",
                "collector's own secrets",
            ),
            (
                "on: module\nnodes: [{id: a, type: ai, provider: openai, model: m, prompt: x, api_key_env: VAULT_TOKEN}]",
                "collector's own secrets",
            ),
            (
                "on: module\nnodes: [{id: a, type: ai, provider: openai, model: m, prompt: x, api_key_env: ../../etc/passwd}]",
                "bad secret",
            ),
            (
                "on: module\nnodes: [{id: a, type: ai, provider: openai, model: m, prompt: x, api_key_env: 'vault:secret/../sys#k'}]",
                "bad Vault reference",
            ),
            (
                "on: module\nnodes: [{id: a, type: ai, provider: openai, model: m, prompt: x, url: 'https://${HOST}/v1'}]",
                "after the host",
            ),
            (
                "on: module\nnodes: [{id: a, type: apprise, url: 'http://a/notify/${KEY', body: x}]",
                "unclosed",
            ),
            ("on: module\nnodes: [{id: a, type: nope}]", "unknown type"),
            (
                "on: module\nnodes: [{id: a, type: osv, when: x}]",
                "isn't a field",
            ),
            (
                "on: module\nnodes: [{id: a, type: osv, next: b}]",
                "unknown node",
            ),
            (
                "on: module\nnodes: [{id: a, type: if, then: a, when: is_new}]",
                "cycle",
            ),
            (
                "on: module\nnodes: [{id: a, type: if, when: '(('}]",
                "needs `when` and `then`",
            ),
            (
                "on: module\nnodes: [{id: a, type: if, when: '((', then: b}, {id: b, type: osv}]",
                "bad condition",
            ),
            (
                "on: module\nnodes: [{id: a, type: log, message: '{{'}]",
                "bad message",
            ),
            (
                "on: module\nnodes: [{id: a, type: log, message: x, severity: loud}]",
                "severity",
            ),
            (
                "on: module\nnodes: [{id: a, type: osv}, {id: a, type: osv}]",
                "repeated",
            ),
        ];
        for (yaml, expected) in bad {
            let err = validate("w", &parse(yaml)).unwrap_err();
            assert!(err.contains(expected), "{yaml}: {err}");
        }
    }
}

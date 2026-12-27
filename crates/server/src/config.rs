// Copyright Alexandre D. Díaz
use config::Config;
use ipnet::IpNet;
use lazy_static::lazy_static;
use std::collections::HashMap;
use std::net::IpAddr;
use url::Url;

/// A fixed `/v1` API key (`api_keys` in server.yaml), for bots: only the SHA-256 (hex) of the key
/// is configured; `groups` are `auth_groups` keys, as if the bot belonged to them.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct FixedApiKey {
    pub name: String,
    pub sha256: String,
    #[serde(default)]
    pub groups: Vec<String>,
}

#[derive(Debug)]
pub struct OGHServerConfig {
    bind_address: String,
    port: u16,
    workers: usize,
    template_autoreload: bool,
    allowed_origins: Vec<Url>,
    upload_limit: usize,
    cache_ttl: u64,
    db_pool_max_size: u32,
    doodba_max_modules: usize,
    mcp_info_enabled: bool,
    workflow_editor_enabled: bool,
    collector_config: String,
    scan_enabled: bool,
    mcp_url: String,
    trusted_proxies: Vec<IpNet>,
    seo_enabled: bool,
    api_enabled: bool,
    semantic_search_enabled: bool,
    health_score_enabled: bool,
    projects_enabled: bool,
    oca_must_have_enabled: bool,
    landing_enabled: bool,
    cache_warmup: bool,
    auth_enabled: bool,
    auth_user_header: String,
    auth_groups_header: String,
    auth_groups: HashMap<String, Vec<String>>,
    default_workspace: String,
    api_keys: Vec<FixedApiKey>,
}

/// `api_keys`: none when absent; a malformed list stops the server.
fn api_keys(settings: &Config) -> Vec<FixedApiKey> {
    match settings.get::<Vec<FixedApiKey>>("api_keys") {
        Ok(keys) => keys,
        Err(config::ConfigError::NotFound(_)) => Vec::new(),
        Err(e) => panic!("api_keys: {e}"),
    }
}

impl OGHServerConfig {
    pub fn new() -> OGHServerConfig {
        let settings = Config::builder()
            .add_source(config::File::with_name("./server").required(false))
            .add_source(config::Environment::with_prefix("OGHCOLLECTOR_"))
            .build()
            .unwrap();

        let bind_address = settings
            .get_string("bind_address")
            .unwrap_or("0.0.0.0".to_string());
        let port = settings.get_int("port").unwrap_or(8080) as u16;
        let workers = settings.get_int("workers").unwrap_or(2) as usize;
        let template_autoreload = settings.get_bool("template_autoreload").unwrap_or(false);
        let allowed_origins = settings
            .get_array("allowed_origins")
            .unwrap_or_else(|_| Vec::new())
            .iter()
            .map(|x| Url::parse(&x.to_string()).unwrap())
            .collect::<Vec<Url>>();
        let upload_limit = settings.get_int("upload_limit").unwrap_or(2 * 1024 * 1024) as usize;
        let cache_ttl = settings.get_int("cache_ttl").unwrap_or(3600) as u64;
        let db_pool_max_size = settings.get_int("db_pool_max_size").unwrap_or(15) as u32;
        let doodba_max_modules = settings.get_int("doodba_max_modules").unwrap_or(500) as usize;
        let mcp_info_enabled = settings.get_bool("mcp_info_enabled").unwrap_or(false);
        let workflow_editor_enabled = settings
            .get_bool("workflow_editor_enabled")
            .unwrap_or(false);
        let collector_config = settings
            .get_string("collector_config")
            .unwrap_or("collector".to_string());
        let scan_enabled = settings.get_bool("scan_enabled").unwrap_or(false);
        let mcp_url = settings
            .get_string("mcp_url")
            .unwrap_or("http://localhost:8081/mcp".to_string());
        let trusted_proxies = settings
            .get_array("trusted_proxies")
            .unwrap_or_else(|_| Vec::new())
            .iter()
            .filter_map(|x| {
                let raw = x.to_string();
                raw.parse::<IpNet>()
                    .or_else(|_| raw.parse::<IpAddr>().map(IpNet::from))
                    .inspect_err(|_| log::warn!("ignoring invalid trusted_proxies entry: {raw}"))
                    .ok()
            })
            .collect::<Vec<IpNet>>();
        let seo_enabled = settings.get_bool("seo_enabled").unwrap_or(false);
        let api_enabled = settings.get_bool("api_enabled").unwrap_or(true);
        // The UI's semantic search calls /v1/semantic-search: no API, no semantic search.
        let semantic_search_enabled =
            api_enabled && settings.get_bool("semantic_search_enabled").unwrap_or(true);
        let health_score_enabled = settings.get_bool("health_score_enabled").unwrap_or(true);
        let projects_enabled = settings.get_bool("projects_enabled").unwrap_or(false);
        let oca_must_have_enabled = settings.get_bool("oca_must_have_enabled").unwrap_or(false);
        let landing_enabled = settings.get_bool("landing_enabled").unwrap_or(false);
        let cache_warmup = settings.get_bool("cache_warmup").unwrap_or(true);
        let auth_enabled = settings.get_bool("auth_enabled").unwrap_or(false);
        let auth_user_header = settings
            .get_string("auth_user_header")
            .unwrap_or("X-Auth-Request-User".to_string());
        let auth_groups_header = settings
            .get_string("auth_groups_header")
            .unwrap_or("X-Auth-Request-Groups".to_string());
        // The config crate lowercases map keys: groups are compared lowercased.
        let auth_groups = settings
            .get_table("auth_groups")
            .unwrap_or_default()
            .into_iter()
            .map(|(group, ws)| {
                let ws = ws
                    .into_array()
                    .map(|a| a.into_iter().filter_map(|v| v.into_string().ok()).collect())
                    .unwrap_or_default();
                (group.to_lowercase(), ws)
            })
            .collect();
        let default_workspace = settings
            .get_string("default_workspace")
            .unwrap_or("default".to_string());
        let api_keys = api_keys(&settings);
        OGHServerConfig {
            bind_address,
            port,
            workers,
            template_autoreload,
            allowed_origins,
            upload_limit,
            cache_ttl,
            db_pool_max_size,
            doodba_max_modules,
            mcp_info_enabled,
            workflow_editor_enabled,
            collector_config,
            scan_enabled,
            mcp_url,
            trusted_proxies,
            seo_enabled,
            api_enabled,
            semantic_search_enabled,
            health_score_enabled,
            projects_enabled,
            oca_must_have_enabled,
            landing_enabled,
            cache_warmup,
            auth_enabled,
            auth_user_header,
            auth_groups_header,
            auth_groups,
            default_workspace,
            api_keys,
        }
    }

    pub fn get_bind_address(&self) -> &String {
        &self.bind_address
    }

    pub fn get_port(&self) -> &u16 {
        &self.port
    }

    pub fn get_workers(&self) -> &usize {
        &self.workers
    }

    pub fn get_template_autoreload(&self) -> bool {
        self.template_autoreload
    }

    pub fn get_allowed_origins(&self) -> &Vec<Url> {
        &self.allowed_origins
    }
    pub fn is_allowed_origin(&self, origin: &str) -> bool {
        if self.get_allowed_origins().is_empty() {
            return false;
        }
        let Ok(url) = Url::parse(origin) else {
            return false;
        };
        for origin_url in self.get_allowed_origins() {
            if origin_url.scheme() == url.scheme()
                && origin_url.domain() == url.domain()
                && origin_url.port() == url.port()
            {
                return true;
            }
        }
        false
    }

    pub fn get_upload_limit(&self) -> &usize {
        &self.upload_limit
    }

    pub fn get_cache_ttl(&self) -> &u64 {
        &self.cache_ttl
    }

    pub fn get_db_pool_max_size(&self) -> &u32 {
        &self.db_pool_max_size
    }

    pub fn get_doodba_max_modules(&self) -> &usize {
        &self.doodba_max_modules
    }

    pub fn get_mcp_info_enabled(&self) -> bool {
        self.mcp_info_enabled
    }

    pub fn get_workflow_editor_enabled(&self) -> bool {
        self.workflow_editor_enabled
    }

    pub fn get_collector_config(&self) -> &str {
        &self.collector_config
    }

    pub fn get_scan_enabled(&self) -> bool {
        self.scan_enabled
    }

    pub fn get_cache_warmup(&self) -> bool {
        self.cache_warmup
    }

    pub fn get_projects_enabled(&self) -> bool {
        self.projects_enabled
    }

    pub fn get_oca_must_have_enabled(&self) -> bool {
        self.oca_must_have_enabled
    }

    pub fn get_landing_enabled(&self) -> bool {
        self.landing_enabled
    }

    pub fn get_mcp_url(&self) -> &String {
        &self.mcp_url
    }

    pub fn get_trusted_proxies(&self) -> &Vec<IpNet> {
        &self.trusted_proxies
    }

    pub fn is_trusted_proxy(&self, addr: IpAddr) -> bool {
        self.trusted_proxies.iter().any(|net| net.contains(&addr))
    }

    pub fn get_auth_enabled(&self) -> bool {
        self.auth_enabled
    }

    pub fn get_auth_user_header(&self) -> &str {
        &self.auth_user_header
    }

    pub fn get_auth_groups_header(&self) -> &str {
        &self.auth_groups_header
    }

    pub fn get_auth_groups(&self) -> &HashMap<String, Vec<String>> {
        &self.auth_groups
    }

    pub fn get_api_keys(&self) -> &[FixedApiKey] {
        &self.api_keys
    }

    pub fn get_default_workspace(&self) -> &str {
        &self.default_workspace
    }

    pub fn get_seo_enabled(&self) -> bool {
        self.seo_enabled
    }

    pub fn get_api_enabled(&self) -> bool {
        self.api_enabled
    }

    pub fn get_semantic_search_enabled(&self) -> bool {
        self.semantic_search_enabled
    }

    pub fn get_health_score_enabled(&self) -> bool {
        self.health_score_enabled
    }
}

lazy_static! {
    pub static ref SERVER_CONFIG: OGHServerConfig = OGHServerConfig::new();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_keys_parse_from_yaml() {
        let yaml = |text: &str| {
            Config::builder()
                .add_source(config::File::from_str(text, config::FileFormat::Yaml))
                .build()
                .unwrap()
        };
        let keys = api_keys(&yaml(
            "api_keys:\n  - {name: ci, sha256: ab, groups: [Acme/CI]}\n  - {name: x, sha256: cd}\n",
        ));
        assert_eq!(keys.len(), 2);
        assert_eq!(
            (keys[0].name.as_str(), keys[0].groups.clone()),
            ("ci", vec!["Acme/CI".to_string()])
        );
        assert!(keys[1].groups.is_empty());
        assert!(api_keys(&yaml("port: 1\n")).is_empty());
    }
}

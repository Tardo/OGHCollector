// Copyright Alexandre D. Díaz
//! Data of the search palette (`web/js/components/*-search.mjs`): whole record
//! lists the browser filters locally, plus Odoo versions and module icons.
//! The lists are cached per workspace already serialized (a hit is a refcount,
//! not a re-encode) and warmed by `warmup.rs`. Module descriptions (most of the
//! list's weight) are a separate list, fetched only when searched.
use std::collections::HashMap;

use actix_web::{
    get,
    web::{self, Bytes},
    Error as AWError, HttpResponse, Result,
};
use base64::Engine;
use cached::{proc_macro::cached, stores::TimedSizedCache};
use diesel::sqlite::SqliteConnection;
use oghutils::version::odoo_version_i32_to_string;
use serde::{Deserialize, Serialize};

use sqlitedb::{models, Pool};

use crate::config::SERVER_CONFIG;
use crate::workspace::AreaPool;

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct OdooVersionInfo {
    pub key: i32,
    pub value: String,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct ModuleListInfo {
    pub versions: Vec<String>,
    pub technical_name: String,
    pub name: String,
    pub category: Option<String>,
    pub org_name: String,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct CommitterListInfo {
    pub name: String,
    pub total_commits: i64,
    pub modules_touched: i64,
}

fn get_odoo_versions(conn: &mut SqliteConnection) -> Vec<OdooVersionInfo> {
    models::module::get_odoo_versions(conn)
        .into_iter()
        .map(|x| OdooVersionInfo {
            key: x,
            value: odoo_version_i32_to_string(x),
        })
        .collect()
}

fn get_odoo_module_list(conn: &mut SqliteConnection) -> Vec<ModuleListInfo> {
    models::module::list(conn)
        .into_iter()
        .map(|x| ModuleListInfo {
            versions: x
                .versions_odoo
                .iter()
                .map(|v| odoo_version_i32_to_string(*v))
                .collect(),
            technical_name: x.technical_name,
            name: x.name,
            category: x.category,
            org_name: x.org_name,
        })
        .collect()
}

/// `org/technical_name` -> description, only modules that have one.
fn get_odoo_module_descriptions(conn: &mut SqliteConnection) -> HashMap<String, String> {
    models::module::list(conn)
        .into_iter()
        .filter_map(|x| {
            let desc = x.description.filter(|d| !d.trim().is_empty())?;
            Some((format!("{}/{}", x.org_name, x.technical_name), desc))
        })
        .collect()
}

fn get_odoo_committer_list(conn: &mut SqliteConnection) -> Vec<CommitterListInfo> {
    models::committer::list(conn)
        .into_iter()
        .map(|x| CommitterListInfo {
            name: x.name,
            total_commits: x.total_commits,
            modules_touched: x.modules_touched,
        })
        .collect()
}

#[get("/common/odoo/versions")]
pub async fn route_odoo_versions(pool: AreaPool) -> Result<HttpResponse, AWError> {
    let result = web::block(move || {
        let mut conn = pool.get().unwrap();
        get_odoo_versions(&mut conn)
    })
    .await?;
    Ok(HttpResponse::Ok().json(result))
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum SearchList {
    Modules,
    ModuleDescriptions,
    Committers,
    Projects,
}

const SEARCH_LISTS: [SearchList; 4] = [
    SearchList::Modules,
    SearchList::ModuleDescriptions,
    SearchList::Committers,
    SearchList::Projects,
];

#[cached(
    ty = "TimedSizedCache<(SearchList, String), Bytes>",
    create = r#"
        {
            let ttl_secs = *SERVER_CONFIG.get_cache_ttl();
            TimedSizedCache::with_size_and_lifespan_and_refresh(64, std::time::Duration::from_secs(ttl_secs), false)
        }
    "#,
    convert = r#"{ (list, _workspace.to_string()) }"#
)]
fn search_list_json(
    conn: &mut SqliteConnection,
    list: SearchList,
    _workspace: &str, // cache key only
) -> Bytes {
    let json = match list {
        SearchList::Modules => serde_json::to_vec(&get_odoo_module_list(conn)),
        SearchList::ModuleDescriptions => serde_json::to_vec(&get_odoo_module_descriptions(conn)),
        SearchList::Committers => serde_json::to_vec(&get_odoo_committer_list(conn)),
        SearchList::Projects => serde_json::to_vec(&models::doodba_project::search_list(conn)),
    };
    Bytes::from(json.expect("search list serializes"))
}

async fn search_list_response(pool: AreaPool, list: SearchList) -> Result<HttpResponse, AWError> {
    let body = web::block(move || {
        let mut conn = pool.get().unwrap();
        search_list_json(&mut conn, list, pool.key())
    })
    .await?;
    Ok(HttpResponse::Ok()
        .content_type("application/json")
        .body(body))
}

/// Cache warm-up (`warmup.rs`).
pub(crate) fn warm(conn: &mut SqliteConnection, key: &str) {
    for list in SEARCH_LISTS {
        if list != SearchList::Projects || SERVER_CONFIG.get_projects_enabled() {
            search_list_json_prime_cache(conn, list, key);
        }
    }
}

#[get("/common/odoo/module/list")]
pub async fn route_odoo_module_list(pool: AreaPool) -> Result<HttpResponse, AWError> {
    search_list_response(pool, SearchList::Modules).await
}

#[get("/common/odoo/module/descriptions")]
pub async fn route_odoo_module_descriptions(pool: AreaPool) -> Result<HttpResponse, AWError> {
    search_list_response(pool, SearchList::ModuleDescriptions).await
}

/// Registered only with `projects_enabled` (client project names).
#[get("/common/doodba/project/list")]
pub async fn route_doodba_project_list(pool: AreaPool) -> Result<HttpResponse, AWError> {
    search_list_response(pool, SearchList::Projects).await
}

// Served as an actual image, not embedded as base64 in the bulk module list
// above - that list can hold thousands of entries, and only the handful of
// results rendered in the search dropdown ever need their icon loaded.
#[get("/common/odoo/module/{org_name}/{technical_name}/icon")]
pub async fn route_odoo_module_icon(
    path: web::Path<(String, String)>,
    pool: web::Data<Pool>,
) -> Result<HttpResponse, AWError> {
    let (org_name, technical_name) = path.into_inner();
    let icon_b64 = web::block(move || {
        let mut conn = pool.get().unwrap();
        models::module::get_icon(&mut conn, &org_name, &technical_name)
    })
    .await?;
    let icon_bytes =
        icon_b64.and_then(|b64| base64::engine::general_purpose::STANDARD.decode(b64).ok());
    match icon_bytes {
        Some(bytes) => Ok(HttpResponse::Ok().content_type("image/png").body(bytes)),
        None => Ok(HttpResponse::NotFound().finish()),
    }
}

#[get("/common/odoo/committer/list")]
pub async fn route_odoo_committer_list(pool: AreaPool) -> Result<HttpResponse, AWError> {
    search_list_response(pool, SearchList::Committers).await
}

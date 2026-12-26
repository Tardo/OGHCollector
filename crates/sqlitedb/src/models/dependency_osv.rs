// Copyright Alexandre D. Díaz
use diesel::prelude::*;
use oghutils::version::odoo_version_i32_to_string;
use serde::{Deserialize, Serialize};

use crate::schema::dependency_osv;

use super::{dependency, dependency_module, module, system_event};

#[derive(QueryableByName, Debug, Deserialize, Serialize, Clone)]
pub struct Model {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    pub id: i64,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    pub dependency_module_id: i64,
    #[diesel(sql_type = diesel::sql_types::Text)]
    pub dependency_name: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    pub osv_id: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    pub details: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    pub fixed_in: String,
}

#[derive(QueryableByName, Debug, Deserialize, Serialize, Clone)]
pub struct DependencyModuleOSVInfo {
    #[diesel(sql_type = diesel::sql_types::Integer)]
    pub version_odoo: i32,
    #[diesel(sql_type = diesel::sql_types::Text)]
    pub module_name: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    pub module_technical_name: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    pub org_name: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    pub name: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    pub osv_id: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    pub details: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    pub fixed_in: String,
}

#[derive(Insertable)]
#[diesel(table_name = dependency_osv)]
struct NewDependencyOsv<'a> {
    dependency_module_id: i64,
    osv_id: &'a str,
    details: &'a str,
    fixed_in: &'a str,
}

/// First line of prose of the Markdown details: GHSA texts open with a
/// `### Summary`-style heading, some with a code fence; NVD-derived (PYSEC)
/// ones with a "<package> is a ..." sentence, skipped.
pub fn summary(details: &str, package: &str) -> String {
    let mut in_fence = false;
    let line = details
        .lines()
        .map(str::trim)
        .find(|l| {
            if l.starts_with("```") {
                in_fence = !in_fence;
                return false;
            }
            !in_fence && !l.is_empty() && !l.starts_with(['#', '|'])
        })
        .unwrap_or_default();
    let intro = format!("{} is a", package.to_lowercase());
    let line = match line.to_lowercase().starts_with(&intro) {
        true => line.split_once(". ").map_or(line, |(_, rest)| rest),
        false => line,
    };
    line.replace(['`', '*'], "")
}

fn get_by_dep_mod_id_osv_id_impl(
    conn: &mut SqliteConnection,
    dep_mod_id: &i64,
    osv_id: &str,
) -> Option<Model> {
    diesel::sql_query(
        "SELECT dep_o.id, dep_o.dependency_module_id, dep.name as dependency_name, \
         dep_o.osv_id, dep_o.details, dep_o.fixed_in \
         FROM dependency_osv as dep_o \
         INNER JOIN dependency_module as dep_mod ON dep_mod.id = dep_o.dependency_module_id \
         INNER JOIN dependency as dep ON dep.id = dep_mod.dependency_id \
         WHERE dep_mod.id = ? AND dep_o.osv_id = ? LIMIT 1",
    )
    .bind::<diesel::sql_types::BigInt, _>(dep_mod_id)
    .bind::<diesel::sql_types::Text, _>(osv_id)
    .get_result::<Model>(conn)
    .optional()
    .expect("DB error in dependency_osv::get_by_dep_mod_id_osv_id")
}

pub fn get_osv_info(conn: &mut SqliteConnection) -> Vec<DependencyModuleOSVInfo> {
    diesel::sql_query(
        "SELECT mod.version_odoo, mod.name as module_name, mod.technical_name as module_technical_name, \
         org.name as org_name, dep.name, dep_o.osv_id, dep_o.details, dep_o.fixed_in \
         FROM dependency_osv as dep_o \
         INNER JOIN dependency_module as dep_mod ON dep_mod.id = dep_o.dependency_module_id \
         INNER JOIN dependency as dep ON dep.id = dep_mod.dependency_id \
         INNER JOIN module as mod ON mod.id = dep_mod.module_id \
         INNER JOIN gh_repository as repo ON repo.id = mod.gh_repository_id \
         INNER JOIN gh_organization as org ON org.id = repo.gh_organization_id",
    )
    .load::<DependencyModuleOSVInfo>(conn)
    .expect("DB error in dependency_osv::get_osv_info")
}

/// Drops the advisories of a module's dependency that aren't in `osv_ids`.
pub fn keep_only(
    conn: &mut SqliteConnection,
    dep_mod_id: i64,
    osv_ids: &[&str],
) -> QueryResult<usize> {
    diesel::delete(
        dependency_osv::table
            .filter(dependency_osv::dependency_module_id.eq(dep_mod_id))
            .filter(dependency_osv::osv_id.ne_all(osv_ids)),
    )
    .execute(conn)
}

pub fn add(
    conn: &mut SqliteConnection,
    dep_mod_id: &i64,
    osv_id: &str,
    details: &str,
    fixed_in: &str,
) -> QueryResult<Model> {
    if let Some(existing) = get_by_dep_mod_id_osv_id_impl(conn, dep_mod_id, osv_id) {
        return Ok(existing);
    }

    let dep_mod = dependency_module::get_by_id(conn, dep_mod_id).unwrap();
    let dep = dependency::get_by_id(conn, &dep_mod.dependency_id).unwrap();

    diesel::insert_into(dependency_osv::table)
        .values(NewDependencyOsv {
            dependency_module_id: *dep_mod_id,
            osv_id,
            details,
            fixed_in,
        })
        .execute(conn)?;
    let new_id = crate::models::last_insert_rowid(conn);

    if let Some(mod_info) = module::get_by_id(conn, &dep_mod.module_id) {
        let _ = system_event::register_new_osv_vulnerability(
            conn,
            &dep.name,
            osv_id,
            &mod_info.technical_name,
            &mod_info.name,
            odoo_version_i32_to_string(mod_info.version_odoo).as_str(),
        );
    }

    Ok(Model {
        id: new_id,
        dependency_module_id: *dep_mod_id,
        dependency_name: dep.name,
        osv_id: osv_id.to_string(),
        details: details.to_string(),
        fixed_in: fixed_in.to_string(),
    })
}

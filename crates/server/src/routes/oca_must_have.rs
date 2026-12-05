// Copyright Alexandre D. Díaz
//! OCA "Must Have" (`/oca-must-have`, behind `oca_must_have_enabled`): the
//! module lists OCA publishes at `oca_must_have::SOURCE_URL`, as the collector
//! last read them (`oca_must_have: true` in collector.yaml), one section per
//! list with its source page linked, each module with the links the list gives
//! (OCA app store, GitHub) and the Odoo versions collected for it. Upstream
//! reference data: `web::Data<Pool>`, so a module of another workspace still
//! shows as collected and its page opens.
use actix_web::{get, web, HttpRequest, HttpResponse, Result};
use minijinja::context;
use oghutils::version::odoo_version_i32_to_string;
use serde::Serialize;

use crate::minijinja_renderer::MiniJinjaRenderer;
use crate::utils::get_minijinja_context;

use sqlitedb::models::oca_must_have::{self, Entry, SOURCE_URL};
use sqlitedb::Pool;

#[derive(Serialize)]
struct MustHaveModule {
    #[serde(flatten)]
    entry: Entry,
    versions: Vec<String>,
}

#[derive(Serialize)]
struct MustHaveList {
    name: String,
    url: String,
    modules: Vec<MustHaveModule>,
}

/// The rows (already in the source's order) grouped by list.
fn group(entries: Vec<Entry>) -> Vec<MustHaveList> {
    let mut lists: Vec<MustHaveList> = Vec::new();
    for entry in entries {
        let versions = entry
            .versions
            .as_deref()
            .unwrap_or_default()
            .split(',')
            .filter_map(|v| v.parse().ok())
            .map(odoo_version_i32_to_string)
            .collect();
        if lists.last().is_none_or(|l| l.url != entry.list_url) {
            lists.push(MustHaveList {
                name: entry.list_name.clone(),
                url: entry.list_url.clone(),
                modules: Vec::new(),
            });
        }
        lists
            .last_mut()
            .unwrap()
            .modules
            .push(MustHaveModule { entry, versions });
    }
    lists
}

#[get("/oca-must-have")]
pub async fn route(
    pool: web::Data<Pool>,
    tmpl_env: MiniJinjaRenderer,
    req: HttpRequest,
) -> Result<HttpResponse> {
    let (entries, last_update) = web::block(move || {
        let mut conn = pool.get().unwrap();
        (
            oca_must_have::all_with_modules(&mut conn),
            oca_must_have::last_update(&mut conn),
        )
    })
    .await?;
    let rendered = tmpl_env.render(
        "pages/oca_must_have.html",
        context!(
            ..get_minijinja_context(&req),
            ..context!(
                page_name => "oca_must_have",
                must_have_lists => group(entries),
                must_have_source_url => SOURCE_URL,
                must_have_last_update => last_update,
            )
        ),
    )?;
    Ok(HttpResponse::Ok()
        .content_type("text/html; charset=utf-8")
        .body(rendered.0))
}

#[cfg(test)]
mod tests {
    use sqlitedb::fixture::demo;
    use sqlitedb::models::oca_must_have::{self, NewEntry};

    fn entry(list: &str, name: &str) -> NewEntry {
        NewEntry {
            list_name: format!("{list} modules"),
            list_url: format!("https://www.odoo-community.org/list-of-must-have-{list}"),
            technical_name: name.to_string(),
            description: String::new(),
            apps_url: None,
            repository_url: None,
        }
    }

    #[test]
    fn lists_keep_their_order_and_say_what_was_collected() {
        let (db, pool) = demo("oca-must-have");
        let mut write = sqlitedb::new_write_pool(&db.path).get().unwrap();
        let rows = [
            entry("base", "web_widget_demo"),
            entry("base", "not_collected"),
            entry("accounting", "sale"),
        ];
        oca_must_have::replace_all(&mut write, &rows).unwrap();
        // Read again: the old rows go.
        oca_must_have::replace_all(&mut write, &rows).unwrap();

        let mut conn = pool.get().unwrap();
        assert!(oca_must_have::last_update(&mut conn).is_some());
        let lists = super::group(oca_must_have::all_with_modules(&mut conn));
        let names: Vec<_> = lists.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["base modules", "accounting modules"]);
        let base = &lists[0].modules;
        assert_eq!(base[0].entry.org_name.as_deref(), Some("OCA"));
        assert_eq!(base[0].versions, ["17.0", "18.0"]);
        assert_eq!(base[1].entry.org_name, None);
        assert!(base[1].versions.is_empty());
        assert_eq!(lists[1].modules[0].entry.org_name.as_deref(), Some("odoo"));
        // The module page's badge.
        let of = oca_must_have::lists_of(&mut conn, "web_widget_demo");
        assert_eq!(of.len(), 1);
        assert_eq!(of[0].list_name, "base modules");
        assert!(oca_must_have::lists_of(&mut conn, "unknown").is_empty());
    }
}

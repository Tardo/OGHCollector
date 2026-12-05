// Copyright Alexandre D. Díaz
//! OCA's "Must Have" module lists, as published on odoo-community.org (the
//! collector's `must_have.rs` fills it from [`SOURCE_URL`]). One row per module
//! of each list, with the links the list gives for it. Not filtered by
//! workspace: it's upstream knowledge, joined by module name (`main.module`) to
//! say which versions were collected. Read by the server's `/oca-must-have`.
use diesel::prelude::*;
use diesel::sql_types::{Integer, Nullable, Text};
use serde::Serialize;

use crate::schema::oca_must_have;

/// The page that links every list: where the rows come from.
pub const SOURCE_URL: &str = "https://www.odoo-community.org/resources/documentation";

/// One module of one list, as read from the list's page. `position` orders
/// the whole set: the lists in the source page's order, then their modules.
#[derive(Debug, Clone, PartialEq)]
pub struct NewEntry {
    pub list_name: String,
    pub list_url: String,
    pub technical_name: String,
    pub description: String,
    pub apps_url: Option<String>,
    pub repository_url: Option<String>,
}

/// Replaces every stored row with `entries` (in their order), stamped now.
pub fn replace_all(conn: &mut SqliteConnection, entries: &[NewEntry]) -> QueryResult<()> {
    use oca_must_have::dsl;
    let now = crate::utils::date::get_sqlite_utc_now();
    conn.transaction(|conn| {
        diesel::delete(dsl::oca_must_have).execute(conn)?;
        for (position, e) in entries.iter().enumerate() {
            diesel::insert_or_ignore_into(dsl::oca_must_have)
                .values((
                    dsl::list_name.eq(&e.list_name),
                    dsl::list_url.eq(&e.list_url),
                    dsl::position.eq(position as i32),
                    dsl::technical_name.eq(&e.technical_name),
                    dsl::description.eq(&e.description),
                    dsl::apps_url.eq(&e.apps_url),
                    dsl::repository_url.eq(&e.repository_url),
                    dsl::update_date.eq(&now),
                ))
                .execute(conn)?;
        }
        Ok(())
    })
}

/// When the lists were last read (UTC, `YYYY-MM-DD HH:MM:SS`), `None` = never.
pub fn last_update(conn: &mut SqliteConnection) -> Option<String> {
    use oca_must_have::dsl;
    dsl::oca_must_have
        .select(diesel::dsl::max(dsl::update_date))
        .first::<Option<String>>(conn)
        .expect("DB error in oca_must_have::last_update")
}

#[derive(QueryableByName, Debug, Clone, Serialize)]
pub struct Entry {
    #[diesel(sql_type = Text)]
    pub list_name: String,
    #[diesel(sql_type = Text)]
    pub list_url: String,
    #[diesel(sql_type = Text)]
    pub technical_name: String,
    #[diesel(sql_type = Text)]
    pub description: String,
    #[diesel(sql_type = Nullable<Text>)]
    pub apps_url: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub repository_url: Option<String>,
    /// Where its module page is: OCA if collected there, else the first org
    /// that has it; `None` = not collected.
    #[diesel(sql_type = Nullable<Text>)]
    pub org_name: Option<String>,
    /// Odoo versions collected for that name, any org (`180,190`).
    #[diesel(sql_type = Nullable<Text>)]
    pub versions: Option<String>,
    #[diesel(sql_type = Integer)]
    pub position: i32,
}

/// Every stored row, in the source's order, with what was collected for it.
pub fn all_with_modules(conn: &mut SqliteConnection) -> Vec<Entry> {
    diesel::sql_query(
        "SELECT o.list_name, o.list_url, o.technical_name, o.description, o.apps_url, \
         o.repository_url, o.position, \
         (SELECT org.name FROM main.module AS m \
          INNER JOIN main.gh_repository AS r ON r.id = m.gh_repository_id \
          INNER JOIN main.gh_organization AS org ON org.id = r.gh_organization_id \
          WHERE m.technical_name = o.technical_name \
          ORDER BY org.name <> 'OCA', org.name LIMIT 1) AS org_name, \
         (SELECT group_concat(v, ',') FROM (SELECT DISTINCT m.version_odoo AS v \
          FROM main.module AS m WHERE m.technical_name = o.technical_name ORDER BY v)) AS versions \
         FROM oca_must_have AS o ORDER BY o.position",
    )
    .load(conn)
    .expect("DB error in oca_must_have::all_with_modules")
}

#[derive(Queryable, Debug, Clone, Serialize)]
pub struct ListRef {
    pub list_name: String,
    pub list_url: String,
}

/// The lists that name `technical_name`, in the source's order.
pub fn lists_of(conn: &mut SqliteConnection, technical_name: &str) -> Vec<ListRef> {
    use oca_must_have::dsl;
    dsl::oca_must_have
        .filter(dsl::technical_name.eq(technical_name))
        .order(dsl::position)
        .select((dsl::list_name, dsl::list_url))
        .load(conn)
        .expect("DB error in oca_must_have::lists_of")
}

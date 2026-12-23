// Copyright Alexandre D. Díaz
//! Public methods of Odoo's `BaseModel` per version (the collector's `orm.rs`
//! fills it): what every model has without any addon defining it. Not filtered
//! by workspace. Read by `symbol_impact`; no rows = that version isn't known.
use std::collections::HashSet;

use diesel::prelude::*;

use crate::schema::orm_method;

pub fn replace_for_version(
    conn: &mut SqliteConnection,
    version_odoo: i32,
    names: &[String],
) -> QueryResult<()> {
    use orm_method::dsl;
    conn.transaction(|conn| {
        diesel::delete(dsl::orm_method.filter(dsl::version_odoo.eq(version_odoo))).execute(conn)?;
        for name in names {
            diesel::insert_or_ignore_into(dsl::orm_method)
                .values((dsl::version_odoo.eq(version_odoo), dsl::name.eq(name)))
                .execute(conn)?;
        }
        Ok(())
    })
}

pub fn names(conn: &mut SqliteConnection, version_odoo: i32) -> HashSet<String> {
    orm_method::table
        .filter(orm_method::version_odoo.eq(version_odoo))
        .select(orm_method::name)
        .load(conn)
        .expect("DB error in orm_method::names")
        .into_iter()
        .collect()
}

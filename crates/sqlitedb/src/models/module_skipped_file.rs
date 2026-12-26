// Copyright Alexandre D. Díaz
//! Python files of a module its last code analysis couldn't read, relative to the module's folder:
//! what they define is unknown, not missing. Read by `symbol_impact`. No rows = none skipped, or
//! analyzed before this was recorded.
use diesel::prelude::*;

use crate::schema::module_skipped_file;

pub fn replace_for_module(
    conn: &mut SqliteConnection,
    module_id: &i64,
    files: &[String],
) -> QueryResult<()> {
    use module_skipped_file::dsl;
    conn.transaction(|conn| {
        diesel::delete(dsl::module_skipped_file.filter(dsl::module_id.eq(module_id)))
            .execute(conn)?;
        for file in files {
            diesel::insert_into(dsl::module_skipped_file)
                .values((dsl::module_id.eq(module_id), dsl::file.eq(file)))
                .execute(conn)?;
        }
        Ok(())
    })
}

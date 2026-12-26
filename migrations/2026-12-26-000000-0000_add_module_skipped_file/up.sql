-- Python files of a module its last code analysis couldn't read (e.g. Python 2
-- syntax): their models are unknown, not missing.
CREATE TABLE IF NOT EXISTS module_skipped_file (
    module_id integer not null references module(id) on delete cascade,
    file text not null,
    primary key (module_id, file)
);

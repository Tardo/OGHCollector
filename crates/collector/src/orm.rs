// Copyright Alexandre D. Díaz
//! The public methods of Odoo's ORM (`BaseModel`), read from the checkout of
//! odoo/odoo in every job that collects it and stored in `orm_method`. They
//! live outside the addons, so the analyzer never sees them, and without them
//! an override of `write` would look like a method Odoo dropped. The class is
//! searched for, not read from a fixed path: it has moved between versions
//! (`openerp/osv/orm.py`, `openerp/models.py`, `odoo/models.py`,
//! `odoo/orm/models.py`). The source is only parsed, never run. Not finding it
//! is an error (the job is reported as failed) and keeps the stored rows.
use pyo3::prelude::*;
use sqlitedb::DbSqliteConnection as SqliteConnection;

use crate::gitclient::RepoInfo;
use sqlitedb::models;

/// 6.1's ORM is Python 2 only syntax, and as the oldest version nothing migrates to it.
const FIRST_VERSION: u8 = 70;

fn base_model_methods(root: &str) -> Result<Vec<String>, String> {
    const SRC: &std::ffi::CStr = c"import ast, os, re, warnings
def load(root):
    names = set()
    for package in ('odoo', 'openerp'):
        for folder, dirs, files in os.walk(os.path.join(root, package)):
            dirs[:] = [d for d in dirs if d != 'addons']
            for file in files:
                if not file.endswith('.py'):
                    continue
                with open(os.path.join(folder, file), encoding='utf-8', errors='replace') as f:
                    src = f.read()
                if not re.search(r'^class BaseModel\\b', src, re.M):
                    continue
                with warnings.catch_warnings():
                    warnings.simplefilter('ignore')
                    try:
                        tree = ast.parse(src)
                    except SyntaxError:
                        # Up to 10.0 it has Python 2's `except X, e:` (a syntax error before Python 3.14)
                        tree = ast.parse(re.sub(r'(?m)^(\\s*except\\b.+?),\\s*(\\w+)\\s*:', r'\\1 as \\2:', src))
                names.update(
                    stmt.name
                    for node in tree.body
                    if isinstance(node, ast.ClassDef) and node.name == 'BaseModel'
                    for stmt in node.body
                    if isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef))
                    and not stmt.name.startswith('_')
                )
    return sorted(names)
";
    let names: Vec<String> = Python::attach(|py| -> PyResult<_> {
        let module = PyModule::from_code(py, SRC, c"ogh_orm.py", c"ogh_orm")?;
        module.getattr("load")?.call1((root,))?.extract()
    })
    .map_err(|err| err.to_string())?;
    // Any ORM has it: without it, what was found isn't the ORM.
    match names.iter().any(|name| name == "write") {
        true => Ok(names),
        false => Err("no BaseModel class with a write() method".to_string()),
    }
}

pub fn sync(conn: &mut SqliteConnection, repos: &[RepoInfo], version_odoo: u8) {
    let Some(repo) = repos
        .iter()
        .find(|r| r.get_org() == "odoo" && r.get_name() == "odoo")
        .filter(|_| version_odoo >= FIRST_VERSION)
    else {
        return;
    };
    let names = match base_model_methods(repo.get_clone_path()) {
        Ok(names) => names,
        Err(err) => {
            log::error!("Can't read the methods of Odoo's ORM, keeping the stored ones: {err}");
            return;
        }
    };
    log::info!("Odoo's ORM: {} public methods", names.len());
    if let Err(err) = models::orm_method::replace_for_version(conn, i32::from(version_odoo), &names)
    {
        log::error!("Can't store the methods of Odoo's ORM: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_model_is_found_wherever_it_lives_but_not_in_addons() {
        let root = std::env::temp_dir().join(format!("oghcollector-orm-{}", std::process::id()));
        let write = |path: &str, src: &str| {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, src).unwrap();
        };
        write(
            "odoo/addons/x/models.py",
            "class BaseModel:\n    def write(self): pass\n",
        );
        let missing = base_model_methods(root.to_str().unwrap());
        write(
            "odoo/orm/anywhere.py",
            "raise SystemExit  # parsed, not run\n\
             class BaseModel(metaclass=MetaModel):\n    \
                 _name = None\n    \
                 @api.model\n    \
                 def write(self, vals):\n        \
                     try: pass\n        \
                     except (KeyError, ValueError), e: pass\n    \
                 def _write(self): pass\n    \
                 def browse(self): pass\n\
             class Model(BaseModel):\n    \
                 def other(self): pass\n",
        );
        let found = base_model_methods(root.to_str().unwrap());
        std::fs::remove_dir_all(&root).unwrap();
        assert!(missing.is_err());
        assert_eq!(found.unwrap(), ["browse", "write"]);
    }
}

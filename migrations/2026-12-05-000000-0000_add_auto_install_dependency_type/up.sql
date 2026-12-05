-- A manifest's `auto_install` given as a list: the dependencies that trigger it (Odoo's
-- `auto_install_required`). `auto_install: True` stores none: then every module dependency does.
INSERT OR IGNORE INTO dependency_type(name) VALUES ('auto_install');

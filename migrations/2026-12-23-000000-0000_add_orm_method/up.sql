-- Public methods of the ORM's `BaseModel` per Odoo version. They live outside
-- the addons, so no module has them: the collector replaces a version's rows
-- whenever it collects odoo/odoo at that version.
CREATE TABLE IF NOT EXISTS orm_method (
    version_odoo integer not null,
    name text not null,
    primary key (version_odoo, name)
);

-- OCA's "Must Have" module lists, read from the page that links them
-- (https://www.odoo-community.org/resources/documentation): one row per module
-- of each list, `position` its place in the list, and the links the list
-- gives for it (OCA app store, GitHub repository) kept as published.
-- Upstream knowledge, not per organization: the collector replaces every row
-- whenever it reads the lists again (`oca_must_have: true` in collector.yaml).
CREATE TABLE IF NOT EXISTS oca_must_have (
    list_name text not null,
    list_url text not null,
    position integer not null,
    technical_name text not null,
    description text not null,
    apps_url text,
    repository_url text,
    update_date text not null,
    primary key (list_url, technical_name)
);

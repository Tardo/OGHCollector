# Reports, license review, feeds and badges

- Static findings are review priorities, not confirmed vulnerabilities. "Grave" (`error`) is
  reserved for high-precision cases: SQL built by string formatting from caller-controlled input
  (an RPC-callable method's parameters, the request payload or the context; CWE-89), routes
  writing the raw request payload into `write()`/`create()` without access checks (CWE-915),
  write/unlink ACLs open to every user or to portal/public, always-true portal/public record
  rules, CSRF disabled on authenticated state-changing routes, and write access to security
  models. Other SQL formatting, `eval`/`exec`, pickle/unsafe YAML, `shell=True`,
  `verify=False` and user-writable `Html(sanitize=False)` fields are minor review items.
- Noise control: `test_*` / "Tests"-category modules (never installed in production) are not
  scanned, intentional broad-access naming (`public`, `all`, portal ACLs named after their
  group) and create-only grants are not grave, an always-true portal rule over the module's own
  deny-all ACL is ignored, and the markers OCA uses for reviewed hits
  (`# pylint: disable=sql-injection`, `# noqa`, `# nosec`) are honored. MCP
  `get_module_code_analysis` includes `security_warnings` and migration notes with source
  file/line where available.
- Migration notes know which Odoo version each API change happened in (checked against Odoo's
  source): "Migrating to X.0: ..." for a module still below it, "Since X.0: ..." when the
  module's own version already ignores or rejects that code. Repeats of one note within a file
  are folded into one line.
- Live scans return `findings`, endpoint evidence and `checks` (`passed: null` means inconclusive).
  The arbitrary numeric `score` has been removed from the JSON response and dashboard. HTTP 200
  alone does not establish sensitive-file or database exposure, and module names are not used to
  guess a running Odoo version.

Each module stores the `ANALYSIS_VERSION` (`crates/sqlitedb/src/models/module.rs`) its findings were
computed with (and which analyses ran, see [Workflows](workflows.md)); bump it whenever the extractor
or the security/migration rules change, and the next collector run re-analyzes every module, even
those whose branch gets no new commits. To force a
full re-analysis regardless, set `OGHCOLLECTOR_FORCE_REANALYZE=1`:

```sh
OGHCOLLECTOR_FORCE_REANALYZE=1 cargo run --bin collector -- OCA 18.0
```

## License review, feeds, badges and version comparison

- **License review**: every module page, the dependency resolver, shared packs, MCP
  (`get_module_dependencies`, `review_module_licenses`) and `GET /v1/license-check` check the
  manifest licenses of the modules *and their whole dependency closure*: the license the combined
  work must be distributed under (e.g. an LGPL-3 module on an AGPL-3 dependency is effectively
  AGPL-3), proprietary modules pulled in, and conflicts (proprietary code on GPL/AGPL, GPL-2-only
  mixed with v3). It's a heuristic to catch problems early, not legal advice. In CI:

  ```sh
  curl -s "https://ommd.example/v1/license-check?odoo_version=18.0&modules=sale_order_type,web_responsive" \
    | jq -e '[.findings[] | select(.severity == "error")] | length == 0'
  ```

- **Atom feeds**: `/feed.atom` (new/updated modules, migration PRs, vulnerabilities; filter with
  `type`, `odoo_version`, `q`) and `/module/{org}/{technical_name}/feed.atom` to follow one
  module. Works with any feed reader or Slack/Teams RSS integration.
- **README badges**: `/badge/{org}/{technical_name}/{versions|status|license|security}.svg`; module
  pages have copy-ready Markdown/reStructuredText/HTML snippets under "Embed badges".
- **Version comparison**: "Compare" on a module page (or `GET /v1/compare/{module}?from=&to=`, MCP
  `compare_module_versions`) shows what changed between two Odoo versions: manifest, dependencies,
  models/fields/methods, views and HTTP routes.
- **Migration plan**: `/doodba/migration` takes a Doodba project or a pack
  (`/favorites`, with your installed modules, pasted or loaded from an `addons.yaml`, kept in the
  browser only) and classifies them at every version up to the target. The ones left
  to port get a rough size (S/M/L) with its reasons; criteria in `/about#migration`.
  It also lists what to review first today: modules with known vulnerabilities in their Python
  dependencies or grave security findings. Odoo's own modules
  are left out of the generated files.
- **Missing core symbols**: `/migration`, the module page's Migration findings, `/v1/module` (both
  against the next indexed version) and MCP `find_missing_core_symbols` list the models that
  modules inherit, and the public methods they redefine, that Odoo's own addons no longer have at the
  target version. "Missing" is not "breaks": a redefined method may be dead code. Methods inherited
  from a mixin or the ORM don't count; "no data" means the Odoo module that had it, or the ORM,
  isn't indexed at the target, or that some Odoo module there has no current analysis (pending after an
  `ANALYSIS_VERSION` bump, or it fails): `pending_analysis` counts and names them.
  A Python file that can't be parsed (Python 2 syntax in Odoo 10.0 and older) is recorded, and only
  the symbols of its module become "no data" (`skipped_files`). A missing model that another addon creates at the target links to it
  (`providers`, e.g. OCA's `membership` in 19.0). The ORM's methods are read from odoo/odoo in every collector job, so a
  new Odoo version needs no manual update. A module that depends on none of the Odoo modules that had the symbol is flagged (a name
  match by chance, or a missing `depends`). Private methods, fields and views aren't covered.
  The module page also warns when a version still uses what Odoo dropped since the previous one
  (`leftover_core_symbols` in `/v1/module`).
  `/migration` leaves out modules whose version at the target (under its name or the one
  OpenUpgrade renamed or merged it into) no longer uses the symbol.

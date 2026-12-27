# OGHServer

## Configuration

Mount a volume to `/app/server.yaml` (JSON is also supported) to override the defaults:

| Name | Type | Description | Default |
| --- | --- | --- | --- |
| `bind_address` | string | Address to bind the server on | `0.0.0.0` |
| `port` | int | Port to bind the server on | `8080` |
| `workers` | int | Number of worker processes | `2` |
| `template_autoreload` | bool | Reload templates automatically when they change | `false` |
| `allowed_origins` | list of strings | Allowed cross-origin CORS origins. Empty denies cross-origin browser access. | `[]` |
| `upload_limit` | int | Maximum upload size, in bytes | `2097152` |
| `cache_ttl` | int | Seconds a cache entry stays valid | `3600` |
| `db_pool_max_size` | int | Maximum number of pooled DB connections | `15` |
| `doodba_max_modules` | int | Maximum number of modules accepted per Doodba tool request (converter/dependency-resolver/migration-plan); larger requests are rejected with `400` | `500` |
| `mcp_info_enabled` | bool | Show the `/mcp` page explaining how to connect popular LLM clients to the MCP endpoint, and its nav link | `false` |
| `workflow_editor_enabled` | bool | Show the `/workflows` editor (see [Workflows](workflows.md)) and its nav link. **It publishes the `workflows:` section of the collector config** (prompts, AI hosts, `api_key_env` names, Apprise `url`s: write their keys as `${...}` [secrets](workflows.md#workflow-secrets)), never its sources or actions, nor any secret's value | `false` |
| `collector_config` | string | Collector config the editor reads the workflows from (`config` crate path, extension optional) | `collector` |
| `scan_enabled` | bool | Enable the live instance scanner (public addresses only, ports 80, 443, 8069, 8080, 8443). Disabled by default because it creates outbound requests; enable it only behind the access controls appropriate for your deployment. | `false` |
| `projects_enabled` | bool | Enable the Doodba projects pages (`/projects`), their `/v1/projects` and `/v1/project/{org}/{repo}/{version}` API and the "Used by N Doodba projects" line on module pages: the template drift, aggregated repos, patches (with their PR/MR state upstream), addons, linters, dependencies, PyPI advisories of the pip pins and credentials found in the files of every collected Doodba project. Disabled by default: it describes your private deployments, enable it only behind access controls (MCP: `OGHCOLLECTOR_PROJECTS_ENABLED`). | `false` |
| `oca_must_have_enabled` | bool | Enable the OCA "Must Have" page (`/oca-must-have`): the module lists OCA recommends, as the collector last read them from <https://www.odoo-community.org/resources/documentation> (collector: `oca_must_have: true`), each list and module linked to its source (list page, OCA app store, GitHub) with the Odoo versions collected for it. | `false` |
| `landing_enabled` | bool | Serve a landing page at `/` that tells newcomers what the site is for; the Overview is then at `/overview` (it always answers there). Meant for public instances. | `false` |
| `mcp_url` | string | Public URL of the MCP endpoint, displayed on that page | `http://localhost:8081/mcp` |
| `trusted_proxies` | list of strings | IPs/CIDRs (e.g. your reverse proxy's address, or the Docker network subnet) allowed to set `X-Forwarded-For`/`Forwarded`; honored only when the request's direct TCP peer matches one of these, otherwise the headers are stripped and the real peer address is used instead. Needed for correct client IPs in access logs (and `REQ_BASE_URL` scheme/host) behind Traefik/nginx/etc. | `[]` |
| `auth_enabled` | bool | Require a login: every request needs the user header set by the auth proxy (else `401`) and workspaces follow the user's groups. See [Login with OIDC](auth.md#login-with-oidc). Startup fails without `trusted_proxies`. | `false` |
| `auth_user_header` | string | Header carrying the user id | `X-Auth-Request-User` |
| `auth_groups_header` | string | Header carrying the user's groups, comma separated | `X-Auth-Request-Groups` |
| `auth_groups` | map | Group (lowercase) → list of workspaces it may use | `{}` |
| `api_keys` | list | Fixed `/v1` keys for bots (CI/CD), with `auth_enabled`: `{name, sha256, groups}` per key, `sha256` = lowercase hex SHA-256 of the key, `groups` = `auth_groups` keys. See [auth](auth.md) | `[]` |
| `default_workspace` | string | Workspace everyone gets, and the one used when the cookie names a workspace the user may not use | `default` |
| `seo_enabled` | bool | Allow search engines/social previews to index and share the site: `/robots.txt` returns `Allow: /` instead of `Disallow: /`, and pages get a canonical link plus Open Graph/Twitter Card meta tags. Off by default so nothing is shared/indexed until explicitly opted in. | `false` |
| `api_enabled` | bool | Serve the REST API: every `/v1` route and the `/api` page (plus its links). Off = all of them answer 404, and semantic search is off too (the UI calls `/v1/semantic-search`). Does not affect MCP, feeds or badges. | `true` |
| `semantic_search_enabled` | bool | Enable embedding-based "Semantic" search (the `/v1/semantic-search` endpoint, the "Semantic" option in the search dropdowns, and its entry on the `/api` page). When off, the option is hidden, the route is not served and the embedding model is never downloaded or loaded in memory. Also off when `api_enabled` is off. On by default so the feature keeps working unless explicitly disabled. | `true` |
| `health_score_enabled` | bool | Show the synthetic "Health" card (0-100 over security findings, human commit activity, "Required by" and Odoo series) on the module page. The detail cards stay either way; the `health` field is always in `/v1/module/*`. | `true` |

```yaml
# docker-compose.override.yaml
services:
  server:
    volumes:
      - ./server.yaml:/app/server.yaml
```

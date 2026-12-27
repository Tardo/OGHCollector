// Copyright Alexandre D. Díaz
//! DB pool is diesel's r2d2 integration with `PRAGMA query_only = ON` applied per-connection
//! (`sqlitedb::new_read_pool`). `main.rs`'s `resolve_db_path()` (CLI-arg-free; env var only, unlike
//! mcp) requires the DB file to already exist — it canonicalizes the path and panics with a clear
//! message instead of silently opening/creating an empty one, since an IDE run config's default cwd
//! (the crate directory, not the workspace root) previously made a bare relative default silently
//! create a phantom empty DB there.
mod config;
mod i18n;
mod middlewares;
mod minijinja_renderer;
mod routes;
mod utils;
mod warmup;
mod workspace;

#[cfg(test)]
mod api_tests;

use actix_cors::Cors;
use actix_files as afs;
use actix_multipart::form::MultipartFormConfig;
use actix_web::{
    http::{header, StatusCode},
    middleware::{self, DefaultHeaders, ErrorHandlers, Logger},
    web, App, HttpServer,
};
use minijinja::path_loader;
use minijinja_autoreload::AutoReloader;
use std::path::PathBuf;

use config::SERVER_CONFIG;
use middlewares::api_key::api_key;
use middlewares::head::head_as_get;
use middlewares::not_found;
use middlewares::trusted_proxy::{require_auth, strip_untrusted_forwarded_headers};
use sqlitedb::Pool;

fn is_same_origin(origin: &header::HeaderValue, req: &actix_web::dev::RequestHead) -> bool {
    let host = req
        .headers
        .get(header::X_FORWARDED_HOST)
        .or_else(|| req.headers.get(header::HOST))
        .and_then(|value| value.to_str().ok());
    let scheme = req
        .headers
        .get(header::X_FORWARDED_PROTO)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("http");

    host.is_some_and(|host| origin.as_bytes() == format!("{scheme}://{host}").as_bytes())
}

/// IDE run configs (e.g. rust-analyzer's codelens) commonly launch this binary
/// with cwd set to `crates/server` rather than the workspace root - a bare
/// relative default then silently opened (and, before this check, created) an
/// empty DB in the wrong place, which only surfaced later as a confusing "no
/// such table" panic on the first query. Fail loudly instead, same pattern as
/// `mcp::resolve_db_path`.
fn resolve_db_path() -> PathBuf {
    let raw = std::env::var("OGHCOLLECTOR_DB_PATH").unwrap_or_else(|_| "data/data.db".to_string());
    std::fs::canonicalize(&raw).unwrap_or_else(|e| {
        let cwd = std::env::current_dir()
            .map(|d| d.display().to_string())
            .unwrap_or_default();
        panic!(
            "cannot find SQLite DB at '{raw}' (resolved relative to cwd '{cwd}'): {e}. Run from \
             the repo root, or set OGHCOLLECTOR_DB_PATH to an absolute path. Run `cargo run -p \
             sqlitedb --bin migrate` first if the DB doesn't exist yet."
        );
    })
}

fn configure_v1(
    cfg: &mut web::ServiceConfig,
    semantic_search_enabled: bool,
    projects_enabled: bool,
) {
    cfg.service(
        web::scope(routes::api::v1::PATH)
            .service(routes::api::v1::module::route)
            .service(routes::api::v1::module::route_odoo_version)
            .service(routes::api::v1::module::route_versions)
            .service(routes::api::v1::module::route_compare)
            .service(routes::api::v1::repository::route)
            .service(routes::api::v1::license::route)
            .service(routes::api::v1::search::route_criteria)
            .service(routes::api::v1::search::route)
            .configure(|scope_cfg| {
                if semantic_search_enabled {
                    scope_cfg.service(routes::api::v1::search::route_semantic);
                }
                if projects_enabled {
                    scope_cfg
                        .service(routes::api::v1::project::route)
                        .service(routes::api::v1::project::route_project);
                }
            }),
    );
}

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    env_logger::init_from_env(env_logger::Env::new().default_filter_or("info"));

    // Load/download the embedding model off the startup path so the first
    // /v1/search/semantic call doesn't pay the cost. Skipped entirely when the
    // feature is disabled, so no model is downloaded or kept in memory.
    if SERVER_CONFIG.get_semantic_search_enabled() {
        std::thread::spawn(oghembed::warmup);
    } else {
        log::info!(
            "semantic search disabled; the embedding model will not be loaded and \
             /v1/semantic-search is not served"
        );
    }

    // MiniJinja
    if SERVER_CONFIG.get_template_autoreload() {
        log::info!("template auto-reloading is enabled");
    } else {
        log::info!(
            "template auto-reloading is disabled; run with TEMPLATE_AUTORELOAD=true to enable"
        );
    }

    // The closure is invoked every time the environment is outdated to recreate it.
    let tmpl_reloader = AutoReloader::new(move |notifier| {
        let mut env: minijinja::Environment<'static> = minijinja::Environment::new();
        let tmpl_path = PathBuf::from("./web/templates");
        if SERVER_CONFIG.get_template_autoreload() {
            notifier.watch_path(&tmpl_path, true);
        }
        env.set_loader(path_loader(tmpl_path));
        // minijinja 1.x has no built-in `split` filter (arrives in 2.x)
        env.add_filter("split", |value: String, sep: String| -> Vec<String> {
            value.split(&sep).map(str::to_string).collect()
        });
        // minijinja 1.x has no built-in `truncate` filter; used to keep meta
        // description tags (README-length module descriptions) SEO-sized.
        env.add_filter("truncate", |value: String, len: usize| -> String {
            if value.chars().count() <= len {
                return value;
            }
            format!(
                "{}…",
                value.chars().take(len).collect::<String>().trim_end()
            )
        });
        env.add_filter("markdown", utils::markdown);
        env.add_filter("safe_url", utils::safe_url);
        env.add_filter("repo_files", |git: String| oghutils::git::files_url(&git));
        env.add_filter("num", utils::num);
        env.add_filter("avatar", utils::avatar);
        env.add_filter("t", i18n::t);
        env.add_function("i18n_js", i18n::i18n_js);
        env.add_function("build_id", utils::build_id);
        Ok(env)
    });
    let tmpl_reloader = web::Data::new(tmpl_reloader);

    // connect to SQLite DB (read-only)
    let db_path = resolve_db_path();
    log::info!("using SQLite DB at {}", db_path.display());
    let pool: Pool = sqlitedb::new_read_pool(
        &db_path.to_string_lossy(),
        *SERVER_CONFIG.get_db_pool_max_size(),
    );
    let workspaces = web::Data::new(workspace::Workspaces::new(
        db_path.to_string_lossy().into_owned(),
        pool.clone(),
    ));
    warmup::spawn(workspaces.clone(), pool.clone());

    log::info!(
        "starting HTTP server at http://{}:{}",
        SERVER_CONFIG.get_bind_address(),
        SERVER_CONFIG.get_port()
    );

    if SERVER_CONFIG.get_auth_enabled()
        && (SERVER_CONFIG.get_trusted_proxies().is_empty()
            || SERVER_CONFIG.get_default_workspace().is_empty())
    {
        // Without trusted_proxies every identity header is stripped: nobody could log in.
        log::error!(
            "auth_enabled needs trusted_proxies (the auth proxy's IP/CIDR) and a default_workspace"
        );
        std::process::exit(1);
    }
    if let Err(err) = oghutils::mcp_key::secret() {
        log::error!("{err}");
        std::process::exit(1);
    }
    middlewares::api_key::init();
    if SERVER_CONFIG.get_auth_enabled() {
        // Any trusted peer can send any identity: a subnet trusts every container on it and,
        // with a published port, every connection Docker's userland proxy relays.
        for net in SERVER_CONFIG
            .get_trusted_proxies()
            .iter()
            .filter(|net| net.prefix_len() < net.max_prefix_len())
        {
            log::warn!(
                "trusted_proxies entry {net} is wider than one address: every peer in it can log \
                 in as anyone. List only the reverse proxy's own address (docs/auth.md)"
            );
        }
    }
    if SERVER_CONFIG.get_trusted_proxies().is_empty() {
        log::info!(
            "trusted_proxies is empty; access logs use the direct TCP peer address. Set it to \
             your reverse proxy's IP/CIDR (e.g. the Docker network subnet) to log real client IPs"
        );
    } else {
        log::info!(
            "trusted_proxies: {:?}; X-Forwarded-For/Forwarded are honored only from these",
            SERVER_CONFIG.get_trusted_proxies()
        );
    }

    // start HTTP server
    HttpServer::new(move || {
        let cors = Cors::default()
            .allowed_origin_fn(|origin, req_head| {
                SERVER_CONFIG.is_allowed_origin(origin.to_str().unwrap_or(""))
                    || is_same_origin(origin, req_head)
            })
            .allowed_methods(vec!["GET", "POST"])
            .allowed_headers(vec![header::CONTENT_TYPE, header::ACCEPT])
            .max_age(3600);

        App::new()
            .app_data(web::Data::new(pool.clone()))
            .app_data(workspaces.clone())
            .app_data(tmpl_reloader.clone())
            .app_data(MultipartFormConfig::default().total_limit(*SERVER_CONFIG.get_upload_limit()))
            .service(
                // content-hashed bundle chunks (filename changes when content
                // does) can be cached forever; must be registered before the
                // general /static scope below to take precedence.
                web::scope("/static/auto/chunks")
                    .wrap(
                        DefaultHeaders::new()
                            .add(("Cache-Control", "public, max-age=31536000, immutable")),
                    )
                    .service(afs::Files::new("/", "./static/auto/chunks")),
            )
            .service(
                // self-hosted fonts carry their version in the file name (web/scss/_fonts.scss)
                web::scope("/static/fonts")
                    .wrap(
                        DefaultHeaders::new()
                            .add(("Cache-Control", "public, max-age=31536000, immutable")),
                    )
                    .service(afs::Files::new("/", "./static/fonts")),
            )
            .service(
                // everything else here (entry bundles, mirlo.mjs/module-search.mjs,
                // page CSS, favicon) keeps the same filename across deploys, so it
                // must always revalidate rather than being cached as immutable;
                // actix-files' built-in ETag/Last-Modified makes that a cheap 304
                // when unchanged.
                web::scope("/static")
                    .wrap(DefaultHeaders::new().add(("Cache-Control", "no-cache")))
                    .service(afs::Files::new("/", "./static").show_files_listing()),
            )
            .service(routes::robots::route)
            .service(routes::sitemap::route)
            .service(routes::common::route_odoo_versions)
            .service(routes::common::route_odoo_module_list)
            .service(routes::common::route_odoo_module_descriptions)
            .service(routes::common::route_odoo_module_icon)
            .service(routes::common::route_odoo_committer_list)
            // Before the Overview, which also answers `/`: the first match wins.
            .configure(|cfg| {
                if SERVER_CONFIG.get_landing_enabled() {
                    cfg.service(routes::landing::route);
                }
            })
            .service(routes::dashboard::route)
            .service(routes::localization::route)
            .service(routes::localization::route_modules)
            .service(routes::localization::route_index)
            .service(routes::migration::route)
            .service(routes::modules::route)
            .service(routes::modules::route_tab)
            .service(routes::module::route)
            .service(routes::module::route_tab)
            .service(routes::module::route_pull_requests)
            .service(routes::module::route_compare)
            .service(routes::favorites::route)
            .service(routes::committer::route)
            .service(routes::committers::route)
            .service(routes::about::route)
            .service(routes::badge::route)
            .service(routes::feed::route)
            .service(routes::feed::route_module)
            .service(routes::logs::route)
            .service(routes::logs::route_data)
            .service(routes::osv::route)
            .service(routes::osv::route_tab)
            .service(routes::pack::route)
            .service(routes::pack::route_info)
            .service(routes::doodba_tools::route_doodba_converter)
            .service(routes::doodba_tools::route_doodba_converter_addons)
            .service(routes::doodba_tools::route_doodba_dependency_resolver)
            .service(routes::doodba_tools::route_doodba_dependency_resolver_addons)
            .service(routes::doodba_tools::route_doodba_migration_plan)
            .service(routes::doodba_tools::route_doodba_migration_plan_addons)
            .service(routes::atlas::route)
            .service(routes::atlas::route_atlas_data)
            .configure(|cfg| {
                if SERVER_CONFIG.get_mcp_info_enabled() {
                    cfg.service(routes::mcp_info::route);
                }
            })
            .configure(|cfg| {
                if SERVER_CONFIG.get_workflow_editor_enabled() {
                    cfg.service(routes::workflows::route)
                        .service(routes::workflows::route_data)
                        .service(routes::workflows::route_parse);
                }
            })
            .configure(|cfg| {
                if SERVER_CONFIG.get_projects_enabled() {
                    cfg.service(routes::projects::route)
                        .service(routes::common::route_doodba_project_list)
                        .service(routes::projects::route_csv)
                        .service(routes::projects::route_project_addons)
                        .service(routes::projects::route_project);
                }
            })
            .configure(|cfg| {
                if SERVER_CONFIG.get_oca_must_have_enabled() {
                    cfg.service(routes::oca_must_have::route);
                }
            })
            .configure(|cfg| {
                if SERVER_CONFIG.get_scan_enabled() {
                    cfg.service(routes::scan::route)
                        .service(routes::scan::route_run);
                }
            })
            .configure(|cfg| {
                if SERVER_CONFIG.get_api_enabled() {
                    cfg.service(routes::api_doc::route);
                    configure_v1(
                        cfg,
                        SERVER_CONFIG.get_semantic_search_enabled(),
                        SERVER_CONFIG.get_projects_enabled(),
                    )
                }
            })
            // Innermost: the access log still shows HEAD.
            .wrap(middleware::from_fn(head_as_get))
            .wrap(
                DefaultHeaders::new()
                    .add((
                        "Cache-Control",
                        // Per-user pages behind auth must not sit in a shared cache.
                        format!(
                            "{}, max-age={}",
                            if SERVER_CONFIG.get_auth_enabled() {
                                "private"
                            } else {
                                "public"
                            },
                            *SERVER_CONFIG.get_cache_ttl()
                        ),
                    ))
                    // Pages differ per `workspace`/`lang` cookie and browser language.
                    .add(("Vary", "Cookie, Accept-Language"))
                    // Pages show third-party text (module names, READMEs, git authors): no
                    // inline script runs even if some escaping is missed. Images: data: icons,
                    // README images on any https host. Workers: the atlas' ForceAtlas2 layout
                    // runs in a worker built from a blob: URL by our own bundle.
                    .add((
                        "Content-Security-Policy",
                        "default-src 'self'; script-src 'self'; worker-src 'self' blob:; \
                         style-src 'self' 'unsafe-inline'; \
                         img-src 'self' data: https:; object-src 'none'; base-uri 'self'; \
                         form-action 'self'; frame-ancestors 'self'",
                    ))
                    .add(("X-Content-Type-Options", "nosniff")),
            )
            .wrap(cors)
            .wrap(ErrorHandlers::new().handler(StatusCode::NOT_FOUND, not_found::handler_fn))
            .wrap(Logger::new(
                r#"%{r}a "%r" %s %b "%{Referer}i" "%{User-Agent}i" %T"#,
            ))
            .wrap(middleware::from_fn(require_auth))
            // After the untrusted identity headers are gone, before they're required.
            .wrap(middleware::from_fn(api_key))
            .wrap(middleware::from_fn(strip_untrusted_forwarded_headers))
            .wrap(middleware::Compress::default())
    })
    .bind((
        SERVER_CONFIG.get_bind_address().clone(),
        *SERVER_CONFIG.get_port(),
    ))?
    .workers(*SERVER_CONFIG.get_workers())
    .run()
    .await
}

#[cfg(test)]
mod tests {
    use super::{configure_v1, is_same_origin};
    use actix_web::{http::header, test as awtest, test::TestRequest, App};

    #[actix_web::test]
    async fn optional_v1_routes_are_served_only_when_enabled() {
        let enabled =
            awtest::init_service(App::new().configure(|cfg| configure_v1(cfg, true, false))).await;
        // Missing q is rejected by the handler's query extractor before it needs a DB/model.
        let request = TestRequest::get().uri("/v1/semantic-search").to_request();
        let response = awtest::call_service(&enabled, request).await;
        assert_eq!(
            response.status(),
            actix_web::http::StatusCode::INTERNAL_SERVER_ERROR
        );
        let request = TestRequest::get().uri("/semantic-search").to_request();
        let response = awtest::call_service(&enabled, request).await;
        assert_eq!(response.status(), actix_web::http::StatusCode::NOT_FOUND);

        let disabled =
            awtest::init_service(App::new().configure(|cfg| configure_v1(cfg, false, false))).await;
        // Client project names: `projects_enabled` only.
        for uri in [
            "/v1/semantic-search",
            "/v1/projects",
            "/v1/project/a/b/18.0",
        ] {
            let request = TestRequest::get().uri(uri).to_request();
            let response = awtest::call_service(&disabled, request).await;
            assert_eq!(
                response.status(),
                actix_web::http::StatusCode::NOT_FOUND,
                "{uri}"
            );
        }
    }

    #[test]
    fn same_origin_uses_the_request_host() {
        let req = TestRequest::default()
            .insert_header((header::HOST, "localhost:8085"))
            .to_srv_request();

        assert!(is_same_origin(
            &header::HeaderValue::from_static("http://localhost:8085"),
            req.head(),
        ));
        assert!(!is_same_origin(
            &header::HeaderValue::from_static("https://example.com"),
            req.head(),
        ));
    }
}

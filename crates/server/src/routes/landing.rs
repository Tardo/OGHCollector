// Copyright Alexandre D. Díaz
//! Landing page (`/` with `landing_enabled`; the Overview is then at `/overview` only): what the
//! site is for and where to start, for someone who has never seen it.
use actix_web::{get, web, HttpRequest, Responder, Result};
use minijinja::context;

use crate::minijinja_renderer::MiniJinjaRenderer;
use crate::routes::dashboard::compute_dashboard_data;
use crate::utils::get_minijinja_context;
use crate::workspace::OwnAreaPool;
use sqlitedb::Pool;

#[get("/")]
pub async fn route(
    pool: OwnAreaPool,
    all: web::Data<Pool>,
    tmpl_env: MiniJinjaRenderer,
    req: HttpRequest,
) -> Result<impl Responder> {
    // The Overview's own figures: same cache, already warmed up.
    let data = web::block(move || {
        let mut conn = pool.get().unwrap();
        let mut all = all.get().unwrap();
        compute_dashboard_data(&mut conn, &mut all, pool.key())
    })
    .await?;
    tmpl_env.render(
        "pages/landing.html",
        context!(
            ..get_minijinja_context(&req),
            ..context!(page_name => "landing", d => data)
        ),
    )
}

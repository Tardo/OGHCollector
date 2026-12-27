// Copyright Alexandre D. Díaz
//! Landing page (`/` with `landing_enabled`; the Overview is then at `/overview` only): what the
//! site is for and where to start, for someone who has never seen it.
use actix_web::{get, web, HttpRequest, Responder, Result};
use minijinja::context;
use serde::Serialize;

use crate::minijinja_renderer::MiniJinjaRenderer;
use crate::routes::dashboard::{compute_dashboard_data, VersionRow};
use crate::utils::get_minijinja_context;
use crate::workspace::OwnAreaPool;
use sqlitedb::Pool;

/// One Odoo version in the chart, as percentages of the tallest column: its modules (`kept` from
/// the previous version, `new`) and, on top, those of the previous one that aren't in it.
#[derive(Debug, Serialize, PartialEq)]
struct Jump<'a> {
    row: &'a VersionRow,
    kept: f64,
    new: f64,
    pr: f64,
    left: f64,
}

/// Modules in the tallest column.
fn tallest(versions: &[VersionRow]) -> i64 {
    let total = |v: &VersionRow| v.modules + v.in_progress + v.not_started;
    versions.iter().map(total).max().unwrap_or(0).max(1)
}

/// The scale's lines: (modules, percentage of `tallest`), at most five, every 1, 2 or 5 × 10ⁿ.
fn ticks(tallest: i64) -> Vec<(i64, f64)> {
    let step = (0..18)
        .flat_map(|exp| [1, 2, 5].map(|n| n * 10_i64.pow(exp)))
        .find(|step| tallest / step <= 5)
        .unwrap_or(tallest);
    (1..=tallest / step)
        .map(|n| (n * step, (n * step) as f64 * 100.0 / tallest as f64))
        .collect()
}

/// Oldest first.
fn jumps(versions: &[VersionRow]) -> Vec<Jump<'_>> {
    let tallest = tallest(versions);
    let share = |count: i64| count as f64 * 100.0 / tallest as f64;
    versions
        .iter()
        .rev()
        .map(|row| Jump {
            row,
            kept: share(row.modules - row.new_modules),
            new: share(row.new_modules),
            pr: share(row.in_progress),
            left: share(row.not_started),
        })
        .collect()
}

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
            ..context!(page_name => "landing", jumps => jumps(&data.versions),
                ticks => ticks(tallest(&data.versions)), d => data)
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jumps_go_oldest_first_and_fit_the_tallest() {
        let row = |modules, new_modules, in_progress, not_started| VersionRow {
            modules,
            new_modules,
            in_progress,
            not_started,
            ..Default::default()
        };
        let versions = [row(30, 10, 20, 150), row(50, 50, 0, 0)];
        let shares: Vec<_> = jumps(&versions)
            .iter()
            .map(|j| (j.kept, j.new, j.pr, j.left))
            .collect();
        assert_eq!(shares, [(0.0, 25.0, 0.0, 0.0), (10.0, 5.0, 10.0, 75.0)]);
        assert!(jumps(&[]).is_empty());
    }

    #[test]
    fn the_scale_has_few_round_lines() {
        let lines = |tallest| ticks(tallest).iter().map(|t| t.0).collect::<Vec<_>>();
        assert_eq!(lines(4474), [1000, 2000, 3000, 4000]);
        assert_eq!(lines(130), [50, 100]);
        assert_eq!(lines(1), [1]);
        assert_eq!(ticks(200)[1], (100, 50.0));
    }
}

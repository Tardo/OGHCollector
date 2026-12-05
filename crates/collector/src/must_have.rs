// Copyright Alexandre D. Díaz
//! OCA's "Must Have" module lists (Base, Accounting, Sales, ...): the page
//! `oca_must_have::SOURCE_URL` links one page per list, each a table of
//! module (link to the OCA app store), description and GitHub repository.
//! Read when `collector.yaml` says `oca_must_have: true`, by the first job
//! child that finds the stored copy older than `REFRESH` (so a batch reads
//! them once, whatever job runs first), and stored whole in `oca_must_have`.
//! `oghcollector --oca-must-have` reads them right away (`refresh`).
//! The HTML is parsed with Python's `html.parser` (no scripts run); only
//! links to the expected hosts are kept (list pages on odoo-community.org,
//! apps.odoo-community.org, github.com). A failure, or a list that comes back
//! empty (the page layout changed), only warns and keeps the stored rows: the
//! modules were still collected.
use pyo3::prelude::*;
use sqlitedb::DbSqliteConnection as SqliteConnection;

use sqlitedb::models::oca_must_have::{self, NewEntry, SOURCE_URL};

/// How old the stored lists may be before a job reads them again.
const REFRESH: chrono::Duration = chrono::Duration::hours(6);

const EXTRACTOR: &std::ffi::CStr = c"import json, re
from html.parser import HTMLParser
from urllib.parse import urljoin

LIST = 'https://www.odoo-community.org/list-of-must-have'
APPS = re.compile(r'^https?://apps\\.odoo-community\\.org/(?:apps/)?modules/([A-Za-z0-9_]+)')
REPO = re.compile(r'^https?://github\\.com/[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+')
NAME = re.compile(r'^[a-z0-9_]+$')
BLOCK = ('p', 'br', 'li', 'div')

def clean(parts):
    return ' '.join(''.join(parts).split())

class Lists(HTMLParser):
    # Each list link follows its section heading (`Base modules`).
    def __init__(self, base):
        super().__init__()
        self.base, self.lists, self.heading, self.text = base, [], None, None
    def handle_starttag(self, tag, attrs):
        if tag in ('h1', 'h2', 'h3'):
            self.text = []
        href = dict(attrs).get('href') if tag == 'a' else None
        if href and self.heading:
            url = urljoin(self.base, href).split('#')[0]
            if url.startswith(LIST) and url not in [u for _, u in self.lists]:
                self.lists.append((self.heading, url))
    def handle_endtag(self, tag):
        if tag in ('h1', 'h2', 'h3') and self.text is not None:
            text = clean(self.text)
            if text and 'must have' not in text.lower():
                self.heading = text
            self.text = None
    def handle_data(self, data):
        if self.text is not None:
            self.text.append(data)

class Rows(HTMLParser):
    # Table rows whose first cell is a module: its app store link, else a technical name.
    def __init__(self):
        super().__init__()
        self.rows, self.row, self.cell = [], None, None
    def handle_starttag(self, tag, attrs):
        if tag == 'tr':
            self.row = []
        elif tag in ('td', 'th') and self.row is not None:
            self.cell = {'text': [], 'links': []}
            self.row.append(self.cell)
        elif self.cell is not None:
            if tag in BLOCK:
                self.cell['text'].append(' ')
            href = dict(attrs).get('href') if tag == 'a' else None
            if href:
                self.cell['links'].append(href.strip())
    def handle_endtag(self, tag):
        if tag in ('td', 'th'):
            self.cell = None
        elif tag == 'tr' and self.row is not None:
            self.add(self.row)
            self.row = None
    def handle_data(self, data):
        if self.cell is not None:
            self.cell['text'].append(data)
    def add(self, cells):
        if len(cells) < 2:
            return
        text = [clean(c['text']) for c in cells]
        apps = next(((l, m.group(1)) for l in cells[0]['links'] if (m := APPS.match(l))), None)
        name = apps[1] if apps else (text[0] if NAME.match(text[0]) else None)
        if name is None or name in [r[0] for r in self.rows]:
            return
        repo = next((l for c in cells[1:] for l in c['links'] if REPO.match(l)), None)
        self.rows.append([name, text[1], apps[0] if apps else None, repo])

def lists(src, base):
    p = Lists(base)
    p.feed(src)
    return json.dumps(p.lists)

def modules(src):
    p = Rows()
    p.feed(src)
    return json.dumps(p.rows)
";

fn extract<T: serde::de::DeserializeOwned>(func: &str, args: Vec<&str>) -> Result<T, String> {
    let json: String = Python::attach(|py| -> PyResult<String> {
        let module = PyModule::from_code(py, EXTRACTOR, c"ogh_must_have.py", c"ogh_must_have")?;
        module
            .getattr(func)?
            .call1(pyo3::types::PyTuple::new(py, args)?)?
            .extract()
    })
    .map_err(|err| err.to_string())?;
    serde_json::from_str(&json).map_err(|err| err.to_string())
}

/// (list name, list page URL) of each list the source page links.
pub(crate) fn parse_lists(src: &str, base: &str) -> Result<Vec<(String, String)>, String> {
    extract("lists", vec![src, base])
}

/// (technical name, description, app store URL, repository URL) per module.
type Row = (String, String, Option<String>, Option<String>);

pub(crate) fn parse_modules(src: &str) -> Result<Vec<Row>, String> {
    extract("modules", vec![src])
}

async fn get(url: &str) -> Result<String, String> {
    crate::gitclient::http_client()
        .get(url)
        .header(reqwest::header::USER_AGENT, "OGHCollector")
        .send()
        .await
        .and_then(|res| res.error_for_status())
        .map_err(|err| err.to_string())?
        .text()
        .await
        .map_err(|err| err.to_string())
}

async fn read_lists() -> Result<Vec<NewEntry>, String> {
    let lists = parse_lists(&get(SOURCE_URL).await?, SOURCE_URL)?;
    if lists.is_empty() {
        return Err(format!("no list linked from {SOURCE_URL}"));
    }
    let mut entries = Vec::new();
    for (list_name, list_url) in lists {
        let rows = get(&list_url)
            .await
            .and_then(|src| parse_modules(&src))
            .map_err(|err| format!("{list_url}: {err}"))?;
        if rows.is_empty() {
            return Err(format!("{list_url}: no module found"));
        }
        log::info!("OCA Must Have: '{list_name}' lists {} modules", rows.len());
        entries.extend(rows.into_iter().map(
            |(technical_name, description, apps_url, repository_url)| NewEntry {
                list_name: list_name.clone(),
                list_url: list_url.clone(),
                technical_name,
                description,
                apps_url,
                repository_url,
            },
        ));
    }
    Ok(entries)
}

fn is_fresh(last_update: Option<&str>, now: chrono::NaiveDateTime) -> bool {
    last_update
        .and_then(|d| chrono::NaiveDateTime::parse_from_str(d, "%Y-%m-%d %H:%M:%S").ok())
        .is_some_and(|d| now - d < REFRESH)
}

pub async fn sync(conn: &mut SqliteConnection) {
    if is_fresh(
        oca_must_have::last_update(conn).as_deref(),
        chrono::Utc::now().naive_utc(),
    ) {
        return;
    }
    refresh(conn).await;
}

/// Reads the lists now, however recent the stored copy.
pub async fn refresh(conn: &mut SqliteConnection) {
    match read_lists().await {
        Ok(entries) => {
            if let Err(err) = oca_must_have::replace_all(conn, &entries) {
                log::error!("Can't store OCA's Must Have lists: {err}");
            }
        }
        Err(err) => {
            log::warn!(
                "Can't read OCA's Must Have lists ({SOURCE_URL}), keeping the stored ones: {err}"
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_lists_and_their_modules() {
        let index = r#"<h2>OCA <i>"Must Have"</i></h2><h2><font>Base</font> modules</h2>
            <a href="/list-of-must-have-oca-modules#scrollTop=0">Discover the list</a>
            <h2>Stock modules</h2><a href="/list-of-must-have-oca-stock-modules">Discover</a>
            <a href="https://evil.example/list-of-must-have-x">elsewhere</a>
            <a href="/list-of-must-have-oca-modules">again</a>"#;
        assert_eq!(
            parse_lists(index, SOURCE_URL).unwrap(),
            [
                (
                    "Base modules".into(),
                    "https://www.odoo-community.org/list-of-must-have-oca-modules".into()
                ),
                (
                    "Stock modules".into(),
                    "https://www.odoo-community.org/list-of-must-have-oca-stock-modules".into()
                ),
            ]
        );
        let list = r#"<table>
            <tr><td>Module Technical Name</td><td>Description</td><td>GitHub Repository</td></tr>
            <tr><td><p><a href="https://apps.odoo-community.org/modules/queue_job">queue_job</a></p></td>
                <td><p>Jobs:</p><p>in the  background</p></td>
                <td><a href="https://github.com/OCA/queue/tree/18.0/queue_job">queue</a></td></tr>
            <tr><td>stock_move_line_dates</td><td>Dates</td><td>-</td></tr>
            <tr><td><a href="javascript:alert(1)">bad</a></td><td>x</td>
                <td><a href="javascript:alert(1)">repo</a></td></tr>
            <tr><td>queue_job</td><td>duplicate</td></tr>
        </table>"#;
        assert_eq!(
            parse_modules(list).unwrap(),
            [
                (
                    "queue_job".into(),
                    "Jobs: in the background".into(),
                    Some("https://apps.odoo-community.org/modules/queue_job".into()),
                    Some("https://github.com/OCA/queue/tree/18.0/queue_job".into()),
                ),
                ("stock_move_line_dates".into(), "Dates".into(), None, None),
                // Links to other hosts/schemes are dropped, never stored.
                ("bad".into(), "x".into(), None, None),
            ]
        );
    }

    #[test]
    fn stored_lists_are_read_again_after_refresh() {
        let now = chrono::NaiveDateTime::parse_from_str("2026-12-05 12:00:00", "%Y-%m-%d %H:%M:%S")
            .unwrap();
        assert!(!is_fresh(None, now));
        assert!(is_fresh(Some("2026-12-05 07:00:00"), now));
        assert!(!is_fresh(Some("2026-12-05 05:59:59"), now));
    }
}

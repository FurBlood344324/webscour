//! The web backend: a local SearXNG first, then the keyless fallbacks, and the pacing around them.
//!
//! SearXNG is one loopback call, so it is cheap and it is first. When the query names a subject a
//! specialist source answers, that source is asked beside it in the same second. When the answer
//! is down or thin, the fallbacks run in a fixed order - Mwmbl, Purili, DDG lite, DDG html, Bing -
//! and the chain stops as soon as the answer is no longer thin. `--broad` is the opt-in route that
//! also spends a GitHub search, in parallel. A circuit that silently skipped a backend would
//! report an empty web instead of a closed door, so each failure is one line on stderr.

use std::collections::HashMap;
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::cache;
use crate::html;
use crate::net::{self, FetchError, Response, UA, ARCHIVE_UA};
use crate::row::Row;
use crate::sources;
use crate::util;

/// Local SearXNG: the first web backend. A loopback call, so it is cheap; the upstream engines
/// are what would notice a hammering client, and they sit behind one process, not us.
pub fn searx_base() -> String {
    std::env::var("WEBSEARCH_SEARXNG")
        .unwrap_or_else(|_| "http://127.0.0.1:8888".to_string())
        .trim_end_matches('/')
        .to_string()
}

pub const SEARX_UNIT: &str = "searxng-local";
/// > the server-side 6 s cap, so a slow answer is not read as a dead port.
pub const SEARX_TIMEOUT: u64 = 15;
pub const SEARX_START_WAIT: f64 = 8.0;
/// Fewer merged rows than this means an upstream flapped, not that the web is empty.
pub const SEARX_RETRY_BELOW: usize = 5;

/// A searxng answer thinner than this is a quality signal, not an answer: the scraper chain is
/// asked as well. Three rows is the floor, because hit@3 with two rows has no room under it.
pub const SEARX_FALLBACK_BELOW: usize = 3;

/// SearXNG JSON -> (rows, unresponsive engine names). Pure, so `--self-test` can use it.
pub fn parse_searxng(doc: &Value) -> (Vec<Row>, Vec<String>) {
    let mut got = Vec::new();
    if let Some(results) = doc.get("results").and_then(|v| v.as_array()) {
        for r in results {
            let mut url = r
                .get("url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if url.is_empty() {
                continue;
            }
            let primary = r
                .get("engine")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let mut names: Vec<String> = r
                .get("engines")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|e| e.as_str())
                        .filter(|e| !e.is_empty())
                        .map(|e| e.to_string())
                        .collect()
                })
                .unwrap_or_default();
            if names.is_empty() && !primary.is_empty() {
                names.push(primary.clone());
            }
            if url.starts_with("https://www.google.com/url") || url.starts_with("http://www.google.com/url")
            {
                url = net::unwrap_url(&url);
                if url.is_empty() {
                    continue; // an opaque redirect shell: drop the row rather than print junk
                }
            }
            let title = r
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let title = if title.is_empty() { url.clone() } else { title };
            let snippet = r
                .get("content")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            got.push(Row::raw(&title, &url, &snippet).with_engines(names));
        }
    }
    let dead: Vec<String> = doc
        .get("unresponsive_engines")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .map(|e| match e {
                    Value::Array(pair) => pair
                        .first()
                        .map(|n| match n {
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        })
                        .unwrap_or_default(),
                    other => other.to_string(),
                })
                .collect()
        })
        .unwrap_or_default();
    (got, dead)
}

fn searx_netloc() -> (String, u16) {
    let base = searx_base();
    let rest = base.split("://").nth(1).unwrap_or(&base);
    let authority = rest.split('/').next().unwrap_or(rest);
    match authority.rsplit_once(':') {
        Some((host, port)) => (host.to_string(), port.parse().unwrap_or(8888)),
        None => (authority.to_string(), 8888),
    }
}

fn port_open(host: &str, port: u16) -> bool {
    let addrs = match (host, port).to_socket_addrs() {
        Ok(a) => a.collect::<Vec<_>>(),
        Err(_) => return false,
    };
    addrs
        .into_iter()
        .any(|addr| TcpStream::connect_timeout(&addr, Duration::from_millis(500)).is_ok())
}

/// The port may refuse because the user unit is stopped: start it once, wait, re-check.
pub fn searx_start() -> bool {
    let (host, port) = searx_netloc();
    if port_open(&host, port) {
        return true;
    }
    let started = std::process::Command::new("systemctl")
        .args(["--user", "start", SEARX_UNIT])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    if started.is_err() {
        return false;
    }
    let deadline = Instant::now() + Duration::from_secs_f64(SEARX_START_WAIT);
    while Instant::now() < deadline {
        if port_open(&host, port) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    false
}

fn searx_ask(params: &str, verbose: bool) -> Result<(Vec<Row>, Vec<String>), FetchError> {
    let path = format!("{}/search?{}", searx_base(), params);
    let ask = |live: bool| -> Result<Value, FetchError> {
        if live {
            util::pace(verbose);
        }
        let resp = net::http(&path, None, Some("application/json"), SEARX_TIMEOUT)?;
        serde_json::from_str(&resp.body)
            .map_err(|e| FetchError::new(format!("local SearXNG returned invalid JSON ({})", e)))
    };
    let data = match ask(true) {
        Ok(v) => v,
        Err(first) => {
            if !searx_start() {
                return Err(FetchError::new(format!(
                    "local SearXNG {} not answering ({}) and {} did not start",
                    searx_base(),
                    first,
                    SEARX_UNIT
                )));
            }
            ask(true)?
        }
    };
    let (mut rows, dead) = parse_searxng(&data);
    for r in &mut rows {
        r.url = net::unwrap_url(&r.url);
    }
    rows.retain(|r| !r.url.is_empty());
    Ok((rows, dead))
}

/// The SearXNG query string for one look at a question. A `category` is passed through as
/// `--category` and nothing else, because DuckDuckGo lite cannot be asked for `it` or `news`.
fn searx_params(query: &str, category: &str) -> String {
    let mut params = vec![
        format!("q={}", util::quote_plus(query)),
        "format=json".to_string(),
        "safesearch=0".to_string(),
        "timeout_limit=6".to_string(),
    ];
    if !category.is_empty() {
        params.push(format!("categories={}", util::quote_plus(category)));
    }
    params.join("&")
}

/// The query a second draw asks, when the first one was thin or unrelated.
///
/// A CLI incantation is one of the most common things a reader pastes into a search box, and its
/// flag tokens are search syntax to an engine that never had a shell: `-euo` is read as "and not
/// euo", and an engine that honours that returns the opposite of the question. Dropping the
/// leading hyphens and the operator punctuation (`:` `;` `"` `(` `)`) turns the command back
/// into words while keeping every word. `None` when there is nothing to remove, so the caller
/// sends the same question rather than an invented one.
pub fn relax_query(query: &str) -> Option<String> {
    fn noisy(ch: char) -> bool {
        // A hyphen is only noise at the start of a token, where it spells a flag.
        matches!(ch, ':' | ';' | '"' | '(' | ')')
    }
    let mut changed = false;
    let mut words: Vec<String> = Vec::new();
    let cleaned: String = query
        .chars()
        .map(|ch| {
            if noisy(ch) {
                changed = true;
                ' '
            } else {
                ch
            }
        })
        .collect();
    for token in cleaned.split_whitespace() {
        let unflag = token.trim_start_matches('-');
        if unflag.len() != token.len() {
            changed = true;
        }
        if !unflag.is_empty() {
            words.push(unflag.to_string());
        }
    }
    if !changed {
        return None;
    }
    let relaxed = words.join(" ");
    if relaxed.is_empty() || relaxed == query {
        None
    } else {
        Some(relaxed)
    }
}

/// Filter, rank and validate a completed SearXNG pool against `eval_query`.
///
/// `eval_query` is the query that draw was actually sent with. The relaxed spelling is never the
/// evaluation query of a raw draw: a row that answers the raw question would then be deleted for
/// not carrying a word the relaxed draw invented, which is how a rank-1 manpage came to be lost
/// out of a pool of twenty good rows.
fn finish_searx_draw(
    eval_query: &str,
    got: Vec<Row>,
    limit: usize,
    dead_count: usize,
) -> Result<Vec<Row>, FetchError> {
    let pool = util::pick_on_topic(eval_query, got);
    finish_searx_pool(eval_query, pool, limit, dead_count)
}

/// The same finishing pass over a pool that was already filtered, each part of it by the query it
/// came back from. The rank is the raw question's, because that is the question that was asked.
fn finish_searx_pool(
    eval_query: &str,
    pool: Vec<Row>,
    limit: usize,
    dead_count: usize,
) -> Result<Vec<Row>, FetchError> {
    let got = util::refine(eval_query, pool, limit);
    if got.is_empty() {
        return Err(FetchError::new(format!(
            "no results ({} engines down)",
            dead_count
        )));
    }
    if !util::related(eval_query, &got) {
        return Err(FetchError::new("results unrelated to the query"));
    }
    Ok(got)
}

/// Two draws of one question as a single pool, each kept on the evidence of the query it was sent
/// with.
///
/// Both draws are kept, because a second draw is another look at the same question rather than a
/// replacement for the first. What is not shared is the judgement: the raw draw is filtered by
/// the raw question and the relaxed draw by the relaxed spelling, so neither can delete a row the
/// other one earned. With no relaxation the two draws are the same question and the pool is
/// filtered once.
fn fuse_draws(raw_query: &str, raw: Vec<Row>, relaxed: Option<&str>, again: Vec<Row>) -> Vec<Row> {
    match relaxed {
        None => util::pick_on_topic(raw_query, merge_draws(raw, again)),
        Some(relaxed_query) => merge_draws(
            util::pick_on_topic(raw_query, raw),
            util::pick_on_topic(relaxed_query, again),
        ),
    }
}

/// The SearXNG query for `--source web`.
pub fn searx_web(query: &str, limit: usize, category: &str, verbose: bool) -> Result<Vec<Row>, FetchError> {
    let (got, mut dead) = searx_ask(&searx_params(query, category), verbose)?;
    if !dead.is_empty() && verbose {
        eprintln!(
            "searxng: {} engine(s) down: {}",
            dead.len(),
            dead.iter().take(8).cloned().collect::<Vec<_>>().join(", ")
        );
    }
    // The raw draw is judged by its own query first. An engine that timed out at that instant
    // does not mean the web is empty, and it does not mean the answer is unrelated either, so a
    // thin draw still gets the second look. One retry only: a loop here is the scraper behaviour
    // this tool exists to avoid.
    let first_pick = util::prefer_on_topic(query, got.clone(), limit);
    if got.len() >= SEARX_RETRY_BELOW && !first_pick.is_empty() && util::related(query, &first_pick) {
        return finish_searx_draw(query, got, limit, dead.len());
    }
    let relaxed = relax_query(query);
    let second = relaxed.as_deref().unwrap_or(query);
    let (again, dead2) = searx_ask(&searx_params(second, category), verbose)?;
    union_dead(&mut dead, dead2);
    let pool = fuse_draws(query, got, relaxed.as_deref(), again);
    finish_searx_pool(query, pool, limit, dead.len())
}

/// Two draws of the same question as one list: the first draw keeps its order and its rows, the
/// second contributes what the first did not carry, and a repeated url is kept once with the
/// provenance of both. A clone of a url the first draw already had is deduped by the same rule,
/// because the canonical key is what decides it, not the spelling.
pub fn merge_draws(first: Vec<Row>, second: Vec<Row>) -> Vec<Row> {
    let mut both = first;
    both.extend(second);
    util::dedupe(both)
}

/// The dead-engine list is the union of both draws: an engine that was down in either look
/// is reported down once, in the order it was first seen.
pub fn union_dead(dead: &mut Vec<String>, extra: Vec<String>) {
    for name in extra {
        if !dead.contains(&name) {
            dead.push(name);
        }
    }
}

/// The SearXNG `news` category, tolerant: no local SearXNG is not an error for `--fresh`.
pub fn searx_news(query: &str, limit: usize, verbose: bool) -> Vec<Row> {
    match searx_web(query, limit, "news", verbose) {
        Ok(rows) => rows
            .into_iter()
            .map(|mut r| {
                if r.published.is_none() {
                    r.published = Some(String::new());
                }
                r
            })
            .collect(),
        Err(e) => {
            if verbose {
                eprintln!("fresh: searxng news: {}", e);
            }
            Vec::new()
        }
    }
}

/// Per-row acceptance for a scraped draw.
///
/// A page mixes the answer with cached noise, and the set-level test used to throw the whole
/// page away on one unrelated row, including the answer standing next to it. A row that carries
/// a query term is kept on its own evidence; the set is refused only when not one row does,
/// which is the cached-page and bot-check case.
fn accept_draw(query: &str, rows: Vec<Row>) -> Result<Vec<Row>, FetchError> {
    if rows.is_empty() {
        return Ok(rows);
    }
    let kept = util::keep_on_topic(query, rows);
    if kept.is_empty() {
        return Err(FetchError::new("results unrelated to the query"));
    }
    Ok(kept)
}

fn scrape(name: &str, query: &str, limit: usize, verbose: bool) -> Result<Vec<Row>, FetchError> {
    // The scrapers are live web queries like any other, and this path used to skip the pace.
    util::pace(verbose);
    let got = match name {
        "ddg-lite" => {
            let body = format!("q={}", util::quote_plus(query));
            let resp = net::http("https://lite.duckduckgo.com/lite/", Some(&body), None, net::TIMEOUT)?;
            check_blocked(&resp.body)?;
            html::parse_ddg_lite(&resp.body)
        }
        "ddg-html" => {
            let url = format!(
                "https://html.duckduckgo.com/html/?q={}",
                util::quote_plus(query)
            );
            let resp = net::http(&url, None, None, net::TIMEOUT)?;
            check_blocked(&resp.body)?;
            html::parse_ddg_html(&resp.body)
        }
        _ => {
            let url = format!(
                "https://www.bing.com/search?q={}&count={}",
                util::quote_plus(query),
                limit.max(10)
            );
            let resp = net::http(&url, None, None, net::TIMEOUT)?;
            check_blocked(&resp.body)?;
            let rows = html::parse_bing(&resp.body);
            if rows.is_empty() && resp.body.contains("There are no results for") {
                return Err(FetchError::new("the engine returned an empty result page"));
            }
            rows
        }
    };
    // The same finishing pass as the searxng path, so both routes sort alike: one row per page,
    // one per clone family, then the rank and the cut, so a documentation row that sat below the
    // cut can still reach the output.
    let kept = accept_draw(query, got)?;
    Ok(util::refine(query, kept, limit))
}

fn check_blocked(page: &str) -> Result<(), FetchError> {
    if util::blocked(page) {
        return Err(FetchError::new("blocked by bot check"));
    }
    Ok(())
}

/// The whole thin-answer rule, which is what `--source web` acts on: too few rows, or too few
/// rows that could answer. A row answers when it is a deep page whose script matches the query,
/// so three bare roots and a Hangul page under a Latin query count as nothing: a short answer is
/// a quality signal, not an answer.
///
/// The floor is the caller's own `limit` capped at [`SEARX_FALLBACK_BELOW`], because the rule is
/// about the answer being short for what was asked: one row for `--limit 1` is the whole answer,
/// not a deficit, and `--limit 0` asks for nothing at all. A category rules the scrapers out,
/// because DuckDuckGo lite and bing cannot be asked for `it` or `news`.
pub fn thin_answer(query: &str, rows: &[Row], limit: usize, category: &str) -> bool {
    if !category.is_empty() || limit == 0 {
        return false;
    }
    let floor = limit.min(SEARX_FALLBACK_BELOW);
    rows.len() < floor || util::clean_rows(query, rows) < floor
}

/// The keyless fallbacks for a thin answer, in the order they are asked: two JSON indexes that
/// answer in about a second each, then the three page scrapers.
pub const WEB_FALLBACKS: [&str; 5] = ["mwmbl", "purili", "ddg-lite", "ddg-html", "bing"];

/// The narrow intent table: one whole word of the query is enough to ask a specialist source.
/// First match wins, so an added source never costs more than one request. The RFC row is last:
/// a question that already names a paper, a CSS property or an Arch Wiki page is answered by
/// that source, and only a question whose subject really is a wire protocol lands here.
const INTENT: [(&str, &[&str]); 4] = [
    ("arxiv", &["paper", "arxiv"]),
    (
        "mdn",
        &["css", "html", "dom", "flexbox", "webgl", "webassembly", "aria", "mdn"],
    ),
    (
        "archwiki",
        &[
            "systemd",
            "journalctl",
            "pacman",
            "archwiki",
            "fstab",
            "iptables",
            "nftables",
            "wireguard",
            "openssh",
            "proxyjump",
        ],
    ),
    ("rfc", &["rfc", "ietf", "quic", "bgp", "tls", "http2", "http3", "tcp"]),
];

/// A query's whole words, lowercased: `scss` is not `css` and `domain` is not `dom`.
fn whole_words(query: &str) -> Vec<String> {
    query
        .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}

fn intent_source(query: &str) -> Option<&'static str> {
    let words = whole_words(query);
    for (source, keys) in INTENT {
        if keys
            .iter()
            .any(|key| words.iter().any(|word| word.as_str() == *key))
        {
            return Some(source);
        }
    }
    // Wikipedia is the last and narrowest row in the table: a natural question that names a fact
    // to look up. A keyword query, a developer question and a CLI incantation never land here,
    // so the encyclopedia endpoint is not spent on every second query.
    if util::cli_shape(query).is_none()
        && util::is_natural_question(query)
        && WIKIPEDIA_TRIGGERS
            .iter()
            .any(|key| words.iter().any(|word| word.as_str() == *key))
    {
        return Some("wikipedia");
    }
    None
}

/// Whole-word factual triggers: a question about a person, a place, an event or a work, which an
/// encyclopedia answers from one article and a web index scatters over ten. Narrow on purpose:
/// every one of these is a fact a page can carry in its first line.
const WIKIPEDIA_TRIGGERS: [&str; 15] = [
    "born",
    "died",
    "capital",
    "nobel",
    "founded",
    "invented",
    "president",
    "author",
    "discovered",
    "battle",
    "treaty",
    "empire",
    "population",
    "currency",
    "director",
];

/// Which source `--source web` asks beside SearXNG.
///
/// Without `--broad` it is at most one source, and only on a whole-word intent token: a wide
/// trigger table would spend other people's endpoints on every second query, and the narrow one
/// never touches GitHub's ten-calls-a-minute search. With `--broad` it is always GitHub plus one
/// more: the intent source when the query names one, else Hacker News.
pub fn augment_sources(query: &str, broad: bool) -> Vec<&'static str> {
    let intent = intent_source(query);
    if broad {
        vec!["github", intent.unwrap_or("hn")]
    } else {
        intent.map(|name| vec![name]).unwrap_or_default()
    }
}

/// The query a named source is asked. arXiv is the one source whose search matches every token
/// against a paper, so a sentence is asked with its meta words removed: "lora low-rank adaptation
/// original paper" would otherwise hunt for "original" in an abstract. The manual index gets the
/// question with its flags gone, because `--vacuum-time` is a shell spelling and not a word
/// Mankier has ever indexed.
pub fn source_query(name: &str, query: &str) -> String {
    match name {
        "arxiv" => sources::clean_arxiv_query(query),
        "man" => match util::cli_shape(query) {
            Some(shape) if !shape.sanitized.trim().is_empty() => shape.sanitized,
            _ => relax_query(query).unwrap_or_else(|| query.to_string()),
        },
        _ => query.to_string(),
    }
}

/// One named source as a draw: rows plus the one footer that source really carries. GitHub is
/// the only one with a footer, and it is worded here so both routes say it the same way.
type Draw = Result<(Vec<Row>, Option<String>), FetchError>;

fn named_draw(name: &str, query: &str, limit: usize) -> Draw {
    match name {
        "github" => crate::search::gh_repos(query, limit).map(|(rows, left)| {
            (
                rows,
                Some(format!(
                    "github rate limit remaining: {}",
                    left.unwrap_or_else(|| "None".into())
                )),
            )
        }),
        "hn" => crate::search::hn_search(query, limit).map(|rows| (rows, None)),
        // `so` is a live source, but it lives in `search.rs` rather than in the keyless fetch
        // table, so without this arm a name that reached the intent table would compile and then
        // fail at runtime with `unknown source "so"`.
        "so" => crate::search::so_search(query, limit).map(|rows| (rows, None)),
        "arxiv" => crate::search::arxiv_search(query, limit).map(|rows| (rows, None)),
        other => match sources::fetch(other, query, limit) {
            Some(Ok(rows)) => Ok((rows, None)),
            Some(Err(e)) => Err(e),
            None => Err(FetchError::new(format!("unknown source {:?}", other))),
        },
    }
}

/// SearXNG and one specialist source, asked at the same moment, so the added source costs the
/// answer no latency. A source that fails is named and dropped; SearXNG's rows still answer.
fn searx_with<W: FnMut(&str)>(
    query: &str,
    limit: usize,
    category: &str,
    name: &'static str,
    verbose: bool,
    warn: &mut W,
) -> Vec<Row> {
    let ask_query = source_query(name, query);
    let rows = std::thread::scope(|scope| {
        let h_searx = scope.spawn(|| searx_web(query, limit, category, verbose));
        let h_extra = scope.spawn(|| named_draw(name, &ask_query, limit));
        let mut rows = match h_searx.join() {
            Ok(Ok(rows)) => rows,
            Ok(Err(e)) => {
                warn(&format!("backend searxng: {}", e));
                Vec::new()
            }
            Err(_) => {
                warn("backend searxng: worker thread panicked");
                Vec::new()
            }
        };
        match h_extra.join() {
            Ok(Ok((extra, _))) => rows = merge_draws(rows, sources::tag_source(extra, name)),
            Ok(Err(e)) => warn(&format!("backend {}: {}", name, e)),
            Err(_) => warn(&format!("backend {}: worker thread panicked", name)),
        }
        rows
    });
    util::refine_no_prior(query, rows, limit)
}

/// One fallback draw. Mwmbl and Purili answer JSON, so there is no page and no bot check; the
/// drift filter still applies, and so does the pacing every live web query pays.
fn fallback_draw(
    name: &str,
    query: &str,
    limit: usize,
    verbose: bool,
) -> Result<Vec<Row>, FetchError> {
    if name != "mwmbl" && name != "purili" {
        return scrape(name, query, limit, verbose);
    }
    util::pace(verbose);
    let fetch_limit = limit.max(10);
    let rows = if name == "mwmbl" {
        sources::mwmbl(query, fetch_limit)?
    } else {
        sources::purili(query, fetch_limit)?
    };
    accept_draw(query, sources::tag_source(rows, name))
}

/// The question the fallbacks are asked: the relaxed spelling when the query has one.
///
/// They run only when the first draws were thin, and a flag-heavy query is exactly the case
/// where the raw spelling guarantees thin: an engine reads `--files-with-matches` as a negation
/// plus a word it never saw. Asking the relaxed spelling and validating against it is what keeps
/// the pages that spell the option without its hyphens.
fn fallback_query(query: &str) -> String {
    relax_query(query).unwrap_or_else(|| query.to_string())
}

/// The hosts a command's own manual is read from: a row on one of these is the documentation of
/// the command, not an article about it.
pub const MANUAL_HOSTS: [&str; 5] = [
    "mankier.com",
    "man7.org",
    "man.archlinux.org",
    "freedesktop.org",
    "curl.se",
];

/// True when the row is a manual page on a manual host, a subdomain included.
pub fn manual_row(row: &Row) -> bool {
    let host = util::host_of(&row.url);
    let host = host.strip_prefix("www.").unwrap_or(&host);
    MANUAL_HOSTS.iter().any(|domain| {
        host == *domain
            || host
                .strip_suffix(domain)
                .is_some_and(|prefix| prefix.ends_with('.'))
    })
}

/// True when the row names `command` as a whole word in its title or its url: a `rg(1)` title and
/// `mankier.com/1/rg` do, and `mankier.com/1/grep` does not.
fn names_command(row: &Row, command: &str) -> bool {
    let command = command.to_ascii_lowercase();
    whole_words(&row.title).iter().any(|w| w == &command)
        || whole_words(&row.url).iter().any(|w| w == &command)
}

/// Lane B for a CLI-shaped query: the manual for the command the query names, at most two
/// requests.
///
/// The candidates are the ones [`util::cli_shape`] hands over: the command the first flag hangs
/// off, then the query's first word. The lane stops at the first draw that puts the command's own
/// manual on a manual host, because a second request buys nothing once the first one answered. A
/// draw that came back without that page is still kept as the lane's rows: a manual for a near
/// command is better evidence than nothing.
fn man_lane(shape: &util::CliShape, limit: usize) -> (Vec<Row>, Vec<String>) {
    let mut notes: Vec<String> = Vec::new();
    let mut best: Vec<Row> = Vec::new();
    let asks: Vec<String> = if shape.commands.is_empty() {
        // No command word to hang the flags off: ask the question with the flags removed, which
        // is the spelling a manual index wants anyway.
        vec![source_query("man", &shape.raw)]
    } else {
        shape.commands.clone()
    };
    for ask in asks.iter().take(2) {
        if ask.trim().is_empty() {
            continue;
        }
        match named_draw("man", ask, limit) {
            Ok((rows, _)) if !rows.is_empty() => {
                let rows = sources::tag_source(rows, "man");
                if rows
                    .iter()
                    .any(|row| manual_row(row) && names_command(row, ask))
                {
                    return (rows, notes);
                }
                if best.is_empty() {
                    best = rows;
                }
            }
            Ok(_) => notes.push(format!("backend man: 0 results for {:?}", ask)),
            Err(e) => notes.push(format!("backend man: {}", e)),
        }
    }
    (best, notes)
}

/// Lane A and Lane B at the same moment: the web draw for the question, and the manual for the
/// command it names.
///
/// Returns the fused answer and whether Lane B carried a manual page, which is what keeps the
/// five-scraper fallback chain off a question a manpage has already answered.
fn web_with_man_lane<W: FnMut(&str)>(
    query: &str,
    limit: usize,
    category: &str,
    extra: Option<&'static str>,
    shape: &util::CliShape,
    verbose: bool,
    warn: &mut W,
) -> (Vec<Row>, bool) {
    let (lane_a, man_rows, notes) = std::thread::scope(|scope| {
        let h_a = scope.spawn(|| {
            let mut buffer: Vec<String> = Vec::new();
            let mut note = |text: &str| buffer.push(text.to_string());
            let rows = match extra {
                Some(name) => searx_with(query, limit, category, name, verbose, &mut note),
                None => match searx_web(query, limit, category, verbose) {
                    Ok(rows) => rows,
                    Err(e) => {
                        note(&format!("backend searxng: {}", e));
                        Vec::new()
                    }
                },
            };
            (rows, buffer)
        });
        let h_b = scope.spawn(|| man_lane(shape, limit));
        let (lane_a, mut notes) = match h_a.join() {
            Ok(pair) => pair,
            Err(_) => (
                Vec::new(),
                vec!["backend searxng: worker thread panicked".to_string()],
            ),
        };
        let (man_rows, man_notes) = match h_b.join() {
            Ok(pair) => pair,
            Err(_) => (
                Vec::new(),
                vec!["backend man: worker thread panicked".to_string()],
            ),
        };
        notes.extend(man_notes);
        (lane_a, man_rows, notes)
    });
    for note in &notes {
        warn(note);
    }
    let hit = man_rows.iter().any(manual_row);
    let fused = if man_rows.is_empty() {
        lane_a
    } else {
        // Fusion, not substitution: the manual's first place is one voice in the fused ranking,
        // so a rank-1 manpage survives a twenty-row web draw and does not bury an answer that
        // the web draw had found.
        rrf_merge(query, vec![lane_a, man_rows], limit)
    };
    (fused, hit)
}

/// The two angles the automatic route draws: the question as written, then the first angle
/// [`decompose_query`] reads out of it that is not the question again.
///
/// Two is the whole budget. The compressed core is the angle a long sentence does not get as
/// written, and a third draw would spend another second of the shared pace window on a question
/// whose first two looks have already seen the same index.
fn auto_two_angles(query: &str) -> Option<Vec<String>> {
    let raw = query.trim();
    let second = decompose_query(query)
        .into_iter()
        .skip(1)
        .find(|angle| !same_angle(angle, raw))?;
    Some(vec![raw.to_string(), second])
}

/// The automatic two-angle draw: the question and its compressed core, asked at the same moment
/// and fused by reciprocal rank.
///
/// Both draws are the plain SearXNG question, because the point of the lane is a second reading of
/// the same question and not a second source: the intent source, when there is one, still answers
/// the raw question through the fallbacks below. The two threads share [`util::pace`]'s clock, so
/// the pair still puts one live query a second upstream. A draw that fails is named and dropped,
/// and the other angle still answers.
fn auto_draw<W: FnMut(&str)>(
    query: &str,
    angles: &[String],
    limit: usize,
    category: &str,
    verbose: bool,
    warn: &mut W,
) -> Vec<Row> {
    let joins: Vec<_> = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(angles.len());
        for angle in angles {
            handles.push(scope.spawn(move || searx_web(angle, limit, category, verbose)));
        }
        handles.into_iter().map(|handle| handle.join()).collect()
    });
    let mut draws: Vec<Vec<Row>> = Vec::with_capacity(angles.len());
    for (angle, joined) in angles.iter().zip(joins) {
        match joined {
            Ok(Ok(rows)) => draws.push(rows),
            Ok(Err(e)) => {
                warn(&format!("backend searxng: {} (angle {:?})", e, angle));
                draws.push(Vec::new());
            }
            Err(_) => {
                warn("backend searxng: worker thread panicked");
                draws.push(Vec::new());
            }
        }
    }
    rrf_merge(query, draws, limit)
}

/// `--source web` without `--broad`: SearXNG, one intent source beside it when the query names a
/// subject that source answers, then the keyless fallbacks while the answer is still thin.
///
/// A long or multi-clause natural question is asked from two angles here, by [`auto_draw`]. Every
/// other query, and every categorised one, stays a single request: nothing below the length and
/// clause marks in [`util::should_auto_decompose`] pays for this.
fn plain_web<W: FnMut(&str)>(
    query: &str,
    limit: usize,
    category: &str,
    verbose: bool,
    warn: &mut W,
) -> Vec<Row> {
    plain_web_with(query, limit, category, verbose, warn, true)
}

/// [`plain_web`] with the automatic two-angle draw as the caller's choice.
///
/// `--deep` sets it false: it has already decomposed the question into angles, and running the
/// automatic draw inside each of them would ask the same sentence twice per angle.
fn plain_web_with<W: FnMut(&str)>(
    query: &str,
    limit: usize,
    category: &str,
    verbose: bool,
    warn: &mut W,
    auto: bool,
) -> Vec<Row> {
    // A category is a SearXNG parameter and nothing else, so a categorised query asks no other
    // source: the intent table would answer a different question than the one asked.
    let extra = if category.is_empty() {
        augment_sources(query, false)
    } else {
        Vec::new()
    };
    // A CLI incantation names a command, and that command's manual is the page the question is
    // asking for. The shape is read once, here, and both lanes hang off it.
    let shape = if category.is_empty() {
        util::cli_shape(query)
    } else {
        None
    };
    let (mut results, man_hit) = match &shape {
        Some(shape) => web_with_man_lane(
            query,
            limit,
            category,
            extra.first().copied(),
            shape,
            verbose,
            warn,
        ),
        None => {
            let angles = if auto && category.is_empty() && util::should_auto_decompose(query) {
                auto_two_angles(query)
            } else {
                None
            };
            match angles {
                Some(angles) => (auto_draw(query, &angles, limit, category, verbose, warn), false),
                None => {
                    let rows = match extra.first().copied() {
                        Some(name) => searx_with(query, limit, category, name, verbose, warn),
                        None => match searx_web(query, limit, category, verbose) {
                            Ok(rows) => rows,
                            Err(e) => {
                                warn(&format!("backend searxng: {}", e));
                                Vec::new()
                            }
                        },
                    };
                    (rows, false)
                }
            }
        }
    };
    // A manual page under the command's own flags is the answer, so the five-scraper chain that
    // used to follow it is pure cost: `rg --files-with-matches` spent 40 s there and came back
    // with nothing the manpage had not already said.
    if thin_answer(query, &results, limit, category) && !man_hit {
        // The fallbacks are asked the relaxed question, and validated against it, for the same
        // reason the SearXNG retry is. Under the raw query they would find nothing and then
        // throw the nothing away as unrelated.
        let probe = fallback_query(query);
        for name in WEB_FALLBACKS {
            match fallback_draw(name, &probe, limit, verbose) {
                Ok(rows) if !rows.is_empty() => {
                    // A thin SearXNG answer is a look at the question, not a deficit the fallback
                    // has to beat: both draws are kept and the finishing pass decides, so a row
                    // only one of them found is not lost.
                    results = util::refine(&probe, merge_draws(results, rows), limit);
                    if !thin_answer(&probe, &results, limit, category) {
                        break;
                    }
                }
                Ok(_) => warn(&format!("backend {}: 0 results", name)),
                Err(e) => warn(&format!("backend {}: {}", name, e)),
            }
        }
    }
    results
}

/// `--broad`: SearXNG, GitHub repositories and one more source, one thread each, fused into the
/// same ranked answer and failing open one source at a time.
///
/// This is the only route that spends a GitHub search without `--source github` being asked for,
/// and it is opt-in for that reason: unauthenticated search allows ten calls a minute. The
/// GitHub footer is kept when that call answered, because a broad answer that spent quota should
/// say so.
fn broad_search<W: FnMut(&str)>(
    query: &str,
    limit: usize,
    verbose: bool,
    warn: &mut W,
) -> (Vec<Row>, Option<String>) {
    let depth = limit.clamp(5, 10);
    let extras = augment_sources(query, true);
    let extra = extras.get(1).copied().unwrap_or("hn");
    let extra_query = source_query(extra, query);
    let (rows, note) = std::thread::scope(|scope| {
        let h_searx = scope.spawn(|| searx_web(query, depth, "", verbose));
        let h_github = scope.spawn(|| named_draw("github", query, depth));
        let h_extra = scope.spawn(|| named_draw(extra, &extra_query, depth));
        let mut rows = match h_searx.join() {
            Ok(Ok(rows)) => rows,
            Ok(Err(e)) => {
                warn(&format!("backend searxng: {}", e));
                Vec::new()
            }
            Err(_) => {
                warn("backend searxng: worker thread panicked");
                Vec::new()
            }
        };
        let mut note = None;
        match h_github.join() {
            Ok(Ok((github, footer))) => {
                rows = merge_draws(rows, sources::tag_source(github, "github"));
                note = footer;
            }
            Ok(Err(e)) => warn(&format!("backend github: {}", e)),
            Err(_) => warn("backend github: worker thread panicked"),
        }
        match h_extra.join() {
            Ok(Ok((found, _))) => {
                rows = merge_draws(rows, sources::tag_source(found, extra));
            }
            Ok(Err(e)) => warn(&format!("backend {}: {}", extra, e)),
            Err(_) => warn(&format!("backend {}: worker thread panicked", extra)),
        }
        (rows, note)
    });
    (util::refine_no_prior(query, rows, limit), note)
}

/// The two subjects of `X vs Y`: up to three words on each side of the marker, so a long tail
/// (`sqlite vs duckdb analytics benchmark 2026`) does not turn the second angle into a paragraph.
/// `None` when the query has no marker or one side is empty: a comparison angle invented from
/// nothing is a different question, not another look at this one.
fn vs_subjects(query: &str) -> Option<(String, String)> {
    let words: Vec<&str> = query.split_whitespace().collect();
    let marker = words.iter().position(|w| {
        let bare = w
            .trim_matches(|c: char| !c.is_ascii_alphanumeric())
            .to_ascii_lowercase();
        bare == "vs" || bare == "versus"
    })?;
    let left: Vec<&str> = words[..marker].iter().rev().take(3).rev().copied().collect();
    let right: Vec<&str> = words[marker + 1..].iter().take(3).copied().collect();
    if left.is_empty() || right.is_empty() {
        return None;
    }
    Some((left.join(" "), right.join(" ")))
}

/// The length at which a question is asked from its compressed core instead of as written. A
/// sentence of fifteen words is already more grammar than subject, and the draws it dilutes are
/// the ones that come back with nothing on topic.
const LONG_QUESTION_WORDS: usize = 15;

/// The length at which even a single-clause question earns a third angle: at 24 words the subject
/// has moved far enough into the sentence that a second look at one of its clauses is worth a draw.
const THIRD_ANGLE_WORDS: usize = 24;

/// Whether a question is long or multi-clause enough to be asked from its core.
///
/// Both halves matter: a keyword query is a subject and one look answers it, while a sentence
/// that wraps its subject in a premise and a constraint, or asks two things in one line, is a
/// question no single draw reads whole.
fn is_sentence_question(query: &str) -> bool {
    if !util::is_natural_question(query) {
        return false;
    }
    let shape = util::question_shape(query);
    shape.words >= LONG_QUESTION_WORDS || shape.clauses >= 2
}

/// What a clause is worth as a standalone question: three points per entity it names, two per
/// four-digit year. A clause of pure grammar scores zero and is never chosen while another clause
/// names something.
fn clause_weight(clause: &str) -> i32 {
    let entities = util::query_entities(clause).len() as i32;
    let years = clause
        .split(|c: char| !c.is_ascii_digit())
        .filter(|run| run.len() == 4)
        .count() as i32;
    entities * 3 + years * 2
}

/// Whether two angles ask the same words, whitespace and case aside: the reading
/// [`dedupe_angles`] applies, available to the caller that has to pick one before it is pushed.
fn same_angle(left: &str, right: &str) -> bool {
    fn normalise(text: &str) -> String {
        text.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    }
    normalise(left) == normalise(right)
}

/// The clause of a multi-clause question that names the most: the part that can be asked on its
/// own as the third angle.
///
/// `avoid` holds the angles already in hand, so the answer is a genuinely different look at the
/// question rather than the same words with different punctuation around them.
fn focused_clause(query: &str, avoid: &[String]) -> Option<String> {
    let mut clauses: Vec<(i32, String)> = util::question_clauses(query)
        .iter()
        .filter_map(|clause| {
            util::compressed_query(clause).map(|core| (clause_weight(clause), core))
        })
        .collect();
    // Stable, so two clauses of equal weight keep the order they were written in.
    clauses.sort_by_key(|(weight, _)| std::cmp::Reverse(*weight));
    clauses
        .into_iter()
        .map(|(_, core)| core)
        .find(|core| !avoid.iter().any(|angle| same_angle(angle, core)))
}

/// The angle a question that needs no compression is asked from: the four longest words that carry
/// its subject, in the order it wrote them.
///
/// The longest terms are the ones that carry the subject: grammar words and the short glue around
/// them are what a long question has too many of. Tokenized on Unicode word boundaries so Turkish
/// and other non-ASCII words stay intact. `None` when fewer than two words survive, because a
/// one-word angle is the question's subject already.
fn longest_terms_angle(query: &str) -> Option<String> {
    if query.split_whitespace().count() < 5 {
        return None;
    }
    let mut words: Vec<String> = Vec::new();
    for raw in query.split_whitespace() {
        let w = raw.trim_matches(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '+' | '-')));
        if w.chars().count() >= 3 {
            let lower = w.to_lowercase();
            if !words.iter().any(|seen| seen.to_lowercase() == lower) {
                words.push(w.to_string());
            }
        }
    }
    let mut longest = words.clone();
    longest.sort_by_key(|t| std::cmp::Reverse(t.chars().count()));
    longest.truncate(4);
    let keep: Vec<String> = words.into_iter().filter(|t| longest.contains(t)).collect();
    if keep.len() < 2 {
        return None;
    }
    Some(keep.join(" "))
}

/// The fallback angle for a question with no core of its own: the longest terms, or the
/// documentation marker when even those do not survive. Same reading `--deep` had before the
/// sentence shapes existed, kept for the questions it still fits.
fn push_generic_angle(angles: &mut Vec<String>, query: &str) {
    if let Some(angle) = longest_terms_angle(query) {
        angles.push(angle);
    }
    if angles.len() < 2 {
        angles.push(format!("{} documentation reference", query));
    }
}

/// The angles one `--deep` question is asked from, always the question itself first.
///
/// Decomposition adds a look, never a replacement: the first angle is the words as written, so
/// the answer a caller would have got without `--deep` is always among the draws that are fused.
/// The other angles are the shapes a question really takes - two subjects being compared, an
/// incantation whose flags are search syntax, a long sentence whose words dilute each other, or a
/// short term that wants the page documenting it. A sentence long enough or multi-clause enough
/// gets the shape it actually has: the entities and content words it names, without the premise
/// and the date anchor around them, and then the one clause that names the most. Pure and
/// deterministic, so the same question asks the same three things every time, and the cache file
/// for it means the same answer.
pub fn decompose_query(query: &str) -> Vec<String> {
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }
    let mut angles = vec![query.to_string()];
    if let Some((left, right)) = vs_subjects(query) {
        angles.push(format!("{} {} comparison benchmark", left, right));
        angles.push(format!("{} {} tradeoff", left, right));
    } else if is_sentence_question(query) {
        match util::compressed_query(query) {
            Some(core) => {
                angles.push(core);
                let shape = util::question_shape(query);
                if shape.clauses >= 2 || shape.words >= THIRD_ANGLE_WORDS {
                    if let Some(clause) = focused_clause(query, &angles) {
                        angles.push(clause);
                    }
                }
            }
            // A question that is already only its own subject has no core to ask, so the
            // generic reading below is what it gets, exactly as it did before.
            None => push_generic_angle(&mut angles, query),
        }
    } else if let Some(relaxed) = relax_query(query) {
        angles.push(relaxed.clone());
        angles.push(format!("{} documentation manual", relaxed));
    } else {
        push_generic_angle(&mut angles, query);
    }
    dedupe_angles(angles)
}

/// Drop a repeated angle, compare case-insensitively, and keep at most three: two draws that ask
/// the same words are one draw in the fusion, and a fourth angle is another request for nothing.
fn dedupe_angles(angles: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for angle in angles {
        let angle = angle.split_whitespace().collect::<Vec<_>>().join(" ");
        if angle.is_empty() {
            continue;
        }
        let lower = angle.to_lowercase();
        if out.iter().any(|kept| kept.to_lowercase() == lower) {
            continue;
        }
        out.push(angle);
        if out.len() == 3 {
            break;
        }
    }
    out
}

/// The canonical reciprocal-rank constant. A large k makes the fusion about agreement between
/// angles rather than about one angle's own order, which is the point of asking several.
pub const RRF_K: f64 = 60.0;

/// The scale that turns an RRF sum into the band [`util::rank_with`] adds to the hybrid score.
///
/// With k = 60 the raw sum spans a few hundredths (a first place in one angle is 1/61, a page
/// three angles found is about 3/61), so on its own it would be a tiebreak and the fusion would
/// be the original ranking plus extra rows. Scaled by this, agreement between angles is the
/// primary band, a row only one angle found still keeps its own rank inside the draw, and
/// [`util::row_score`] separates the rows of one band.
pub const RRF_BAND: f64 = 1000.0;

/// Reciprocal Rank Fusion over the draws of several angles of one question.
///
/// One row per page ([`util::canonical_key`]), provenance is the union of every angle that found
/// it, and the score is `sum(1 / (k + rank + 1))` over the angles, which is what RRF is: a page
/// two angles agree on beats a page one angle liked, without either angle's own score being
/// comparable to the other's. The fused set then goes through the same finishing rules the plain
/// route uses - collapse the locale and version clones, then [`util::rank_with`], so a platform
/// bare root and a row in another script are demoted and no host holds more than
/// [`util::DIVERSITY_PER_HOST`] of the primary slots.
pub fn rrf_merge(query: &str, angle_draws: Vec<Vec<Row>>, limit: usize) -> Vec<Row> {
    let mut merged: Vec<Row> = Vec::new();
    for draw in &angle_draws {
        for row in draw {
            if !row.url.is_empty() && !util::canonical_key(&row.url).is_empty() {
                merged.push(row.clone());
            }
        }
    }
    if merged.is_empty() {
        return Vec::new();
    }
    // One row per page (dedupe), then one row per locale/version clone family, keeping the
    // mapping from every input canonical URL to its surviving family index so RRF scores sum
    // across collapsed clones and each draw contributes at most once per family.
    let rows = util::dedupe(merged);
    let (rows, group_of) = util::collapse_clones_groups(query, rows);
    let mut family_scores = vec![0.0_f64; rows.len()];
    for draw in &angle_draws {
        let mut seen_in_draw: std::collections::HashSet<usize> = std::collections::HashSet::new();
        for (rank, row) in draw.iter().enumerate() {
            let key = util::canonical_key(&row.url);
            if let Some(&g) = group_of.get(&key) {
                if seen_in_draw.insert(g) {
                    family_scores[g] += 1.0 / (RRF_K + (rank as f64 + 1.0));
                }
            }
        }
    }
    let band: HashMap<String, i32> = rows
        .iter()
        .enumerate()
        .map(|(g, row)| {
            (
                util::canonical_key(&row.url),
                (family_scores[g] * RRF_BAND).round() as i32,
            )
        })
        .collect();
    let rows = util::rank_with(query, rows, |row| {
        band.get(&util::canonical_key(&row.url))
            .copied()
            .unwrap_or(0)
    });
    rows.into_iter().take(limit).collect()
}

/// `--deep`: the same question asked from two or three angles and fused by reciprocal rank.
///
/// Each angle runs the whole web chain - SearXNG, its intent source, then the keyless fallbacks
/// while the answer is still thin - in its own thread, because the angles are independent
/// questions and asking them one after another would pay the one-second pace window once per
/// angle. They share one clock: [`util::pace`] holds a lock around its read, its sleep and its
/// stamp, so three threads still put one live query a second upstream. A lost backend is reported
/// once per angle, in angle order, so the warning stream is the same on every run.
pub fn deep_search<W: FnMut(&str)>(
    query: &str,
    limit: usize,
    verbose: bool,
    warn: &mut W,
) -> (Vec<Row>, Option<String>) {
    let angles = decompose_query(query);
    let depth = limit.clamp(5, 10);
    let mut lines: Vec<Vec<String>> = vec![Vec::new(); angles.len()];
    let draws: Vec<Vec<Row>> = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(angles.len());
        for (angle, buffer) in angles.iter().zip(lines.iter_mut()) {
            handles.push(scope.spawn(move || {
                let mut warn = |text: &str| buffer.push(text.to_string());
                plain_web_with(angle, depth, "", verbose, &mut warn, false)
            }));
        }
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap_or_default())
            .collect()
    });
    for buffer in lines {
        for line in buffer {
            warn(&line);
        }
    }
    (rrf_merge(query, draws, limit), None)
}

/// The shape of a plain web answer: the SearXNG category, and whether the broad bundle or the
/// multi-angle fusion is asked instead of the one look.
///
/// Three fields that each change what is sent upstream, so they travel together: the cache key is
/// built from them, and a route that is not the plain one can never answer the plain question.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Route<'a> {
    pub category: &'a str,
    pub broad: bool,
    pub deep: bool,
    pub cache_ttl: Option<u64>,
}

/// The whole web chain: the cache, then SearXNG (or the broad bundle, or the deep fusion), then
/// the fallbacks while the answer is thin. `warn` is where each lost backend is reported.
pub fn web_search<W: FnMut(&str)>(
    query: &str,
    limit: usize,
    route: Route<'_>,
    no_cache: bool,
    verbose: bool,
    warn: &mut W,
) -> (Vec<Row>, Option<String>) {
    let Route {
        category,
        broad,
        deep,
        cache_ttl,
    } = route;
    let key = cache::Key {
        source: "web",
        category,
        broad,
        deep,
        query,
    };
    let ttl_env = std::env::var("WSC_CACHE_TTL").ok();
    let ttl = cache::resolve_ttl(cache_ttl, ttl_env.as_deref(), "web", category);
    let cached = if cache::off(no_cache) {
        None
    } else {
        cache::get_with_ttl(&key, limit, ttl)
    };
    if let Some(hit) = cached {
        return (hit.rows, None);
    }
    let (results, note) = if deep {
        deep_search(query, limit, verbose, warn)
    } else if broad {
        broad_search(query, limit, verbose, warn)
    } else {
        (plain_web(query, limit, category, verbose, warn), None)
    };
    // An empty answer is not cached: a closed door is worth retrying, and caching it would make
    // the tool report a dead web for its whole TTL after one bad minute. The live GitHub
    // rate-limit footer is never stored either: a cache hit spends no quota, and GitHub's search
    // window resets every 60 seconds, so a cached remaining count would be stale.
    if !results.is_empty() && !cache::off(no_cache) {
        cache::put_with_ttl(
            &key,
            &cache::Entry::new(limit, results.clone(), None),
            ttl,
        );
    }
    (results, note)
}

/// The archive's own UA, for the one host that refuses a browser's.
pub fn archive_get(url: &str, timeout: u64) -> Result<Response, FetchError> {
    net::http_as(url, None, Some("application/json"), timeout, ARCHIVE_UA)
}

/// Kept so the UA constant is exercised: a caller reading this file should find the reason the
/// archive is special without leaving the module.
pub fn archive_ua() -> &'static str {
    ARCHIVE_UA
}

/// The browser UA every other request here sends.
pub fn ua() -> &'static str {
    UA
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_row_count_floor_is_the_limit_or_three() {
        // The floor still means what it meant at the default limit...
        assert!(thin_answer("django migrations squash", &deep_rows(0), 8, ""));
        assert!(!thin_answer("django migrations squash", &deep_rows(3), 8, ""));
        // ...and a caller that asked for less than three rows is judged against what it asked
        // for, because one row for `--limit 1` is the whole answer, not a deficit.
        assert!(!thin_answer("django migrations squash", &deep_rows(1), 1, ""));
        assert!(!thin_answer("django migrations squash", &deep_rows(2), 2, ""));
        // Two bare roots are still not two answers at that limit, so the scrapers are asked.
        let roots = vec![
            Row::raw("Velog", "https://velog.io/", ""),
            Row::raw("GitHub", "https://github.com/", ""),
        ];
        assert!(thin_answer("django migrations squash", &roots, 2, ""));
        // A caller that asked for nothing is not told it got too little.
        assert!(!thin_answer("django migrations squash", &[], 0, ""));
    }

    fn deep_rows(n: usize) -> Vec<Row> {
        (0..n)
            .map(|i| {
                Row::raw(
                    "Django migrations",
                    &format!("https://docs.example.org/en/6.1/topics/migrations/{}", i),
                    "squash them",
                )
            })
            .collect()
    }

    #[test]
    fn a_thin_answer_is_short_or_unclean() {
        let q = "django migrations squash";
        assert!(thin_answer(q, &[], 8, ""));
        assert!(thin_answer(q, &deep_rows(2), 8, ""));
        assert!(!thin_answer(q, &deep_rows(3), 8, ""));
        // three rows, but only one of them could answer: a bare root and a Hangul page are not
        // index coverage, and the scrapers are asked as well
        let thin = vec![
            deep_rows(1)[0].clone(),
            Row::raw("Velog", "https://velog.io/", ""),
            Row::raw("장고 마이그레이션", "https://velog.io/@me/1", "django"),
        ];
        assert!(thin_answer(q, &thin, 8, ""));
        // a category is a route the scrapers cannot take, thin or not
        assert!(!thin_answer(q, &[], 8, "it"));
        // a limit under three asks for less, and three clean rows are enough for one
        assert!(!thin_answer(q, &deep_rows(3), 1, ""));
    }

    #[test]
    fn the_fallback_draw_is_merged_not_swapped() {
        // Two different searxng rows, one of them a bare root, and a scraper that found the
        // same docs page again plus one page searxng never had.
        let searx = vec![
            Row::raw(
                "Migrations",
                "https://docs.djangoproject.com/en/6.1/topics/migrations/",
                "squash",
            )
            .with_engines(vec!["brave".into()]),
            Row::raw("Velog", "https://velog.io/", ""),
        ];
        let scraper = vec![
            Row::raw(
                "Migrations again",
                "https://docs.djangoproject.com/en/6.1/topics/migrations/#squash",
                "squash them",
            )
            .with_engines(vec!["bing".into()]),
            Row::raw(
                "Stack Overflow: squash",
                "https://stackoverflow.com/q/7",
                "django migrations squash",
            ),
        ];
        let merged = merge_draws(searx, scraper);
        let got: Vec<&str> = merged.iter().map(|r| r.url.as_str()).collect();
        assert_eq!(
            got,
            vec![
                "https://docs.djangoproject.com/en/6.1/topics/migrations/",
                "https://velog.io/",
                "https://stackoverflow.com/q/7",
            ]
        );
        // the row both draws carried says so, and the anchor spelling did not make a second row
        assert_eq!(merged[0].engines, vec!["brave", "bing"]);
        // the finishing pass keeps the docs page on top of the bare root
        let refined = util::refine("django migrations squash", merged, 8);
        assert_eq!(refined[0].url, "https://docs.djangoproject.com/en/6.1/topics/migrations/");
        assert_eq!(refined.len(), 3);
    }

    #[test]
    fn a_relaxed_retry_never_scores_the_raw_draw() {
        let raw_query = "rg --files-with-matches";
        let relaxed = relax_query(raw_query);
        assert_eq!(relaxed.as_deref(), Some("rg files-with-matches"));
        // The draw SearXNG gave for the raw question: its manpage first, then two pages about
        // the same option written by people.
        let raw = vec![
            Row::raw(
                "rg(1)",
                "https://www.mankier.com/1/rg",
                "Search files for lines that match a pattern",
            ),
            Row::raw(
                "rg: print only filenames",
                "https://unix.stackexchange.com/questions/453183/ripgrep-print-only-filenames",
                "rg --files-with-matches",
            ),
        ];
        // The second look found the one page that spells the flag without its hyphens.
        let again = vec![Row::raw(
            "TIL: ripgrep files-with-matches",
            "https://jakeworth.com/tils/ripgrep-files-with-matches/",
            "",
        )];
        // What the removed `eval = relaxed` substitution did to the merged pool: the relaxed
        // term set kept the one page that spells the flag and deleted the manpage.
        let old_eval = util::pick_on_topic(
            relaxed.as_deref().unwrap(),
            merge_draws(raw.clone(), again.clone()),
        );
        assert_eq!(old_eval.len(), 1, "{:?}", old_eval.iter().map(|r| &r.url).collect::<Vec<_>>());
        assert_eq!(old_eval[0].url, "https://jakeworth.com/tils/ripgrep-files-with-matches/");
        // Each draw is now judged by the query it was sent with, so the rank-1 raw hit survives
        // beside the row the relaxed look found.
        let fused = fuse_draws(raw_query, raw, relaxed.as_deref(), again);
        let got: Vec<&str> = fused.iter().map(|r| r.url.as_str()).collect();
        assert!(got.contains(&"https://www.mankier.com/1/rg"), "{:?}", got);
        assert!(got.contains(&"https://jakeworth.com/tils/ripgrep-files-with-matches/"));
    }

    #[test]
    fn a_manpage_at_lane_b_rank_one_survives_a_twenty_row_web_draw() {
        let query = "rg --files-with-matches";
        let lane_a: Vec<Row> = (0..20)
            .map(|i| {
                Row::raw(
                    &format!("ripgrep files-with-matches {}", i),
                    &format!("https://blog.example.com/ripgrep/files-with-matches/{}/", i),
                    "rg files-with-matches",
                )
            })
            .collect();
        let lane_b = vec![Row::raw(
            "rg(1)",
            "https://www.mankier.com/1/rg",
            "Search files for lines that match a pattern",
        )];
        let fused = rrf_merge(query, vec![lane_a, lane_b], 8);
        let got: Vec<&str> = fused.iter().map(|r| r.url.as_str()).collect();
        assert!(got.contains(&"https://www.mankier.com/1/rg"), "{:?}", got);
    }

    #[test]
    fn only_a_manual_host_counts_as_the_manual_lane_hitting() {
        let manual = [
            "https://www.mankier.com/1/rg",
            "https://man7.org/linux/man-pages/man1/journalctl.1.html",
            "https://man.archlinux.org/man/rg.1.en",
            "https://www.freedesktop.org/software/systemd/man/latest/journalctl.html",
            "https://curl.se/docs/manpage.html",
        ];
        for url in manual {
            assert!(manual_row(&Row::raw("x", url, "")), "{}", url);
        }
        for url in [
            "https://blog.example.com/rg-flags/",
            "https://notmankier.com/1/rg",
            "https://man7.org.example.com/1/rg",
        ] {
            assert!(!manual_row(&Row::raw("x", url, "")), "{}", url);
        }
        // The command has to be the row's own, as a whole word: `grep` is not `rg`.
        assert!(names_command(
            &Row::raw("rg(1)", "https://www.mankier.com/1/rg", ""),
            "rg"
        ));
        assert!(!names_command(
            &Row::raw("grep(1)", "https://www.mankier.com/1/grep", ""),
            "rg"
        ));
    }

    #[test]
    fn the_manual_is_asked_the_question_without_its_flags() {
        assert_eq!(
            source_query("man", "systemd journalctl --vacuum-time"),
            "systemd journalctl"
        );
        assert_eq!(source_query("man", "rg --files-with-matches"), "rg");
        // No flag token: the question is asked as written.
        assert_eq!(source_query("man", "journalctl vacuum-time"), "journalctl vacuum-time");
        // With no flag but operator punctuation, the relaxation is the only rewrite.
        assert_eq!(source_query("man", "python: asyncio"), "python asyncio");
    }

    #[test]
    fn wikipedia_is_the_last_and_narrowest_intent() {
        // A natural question that names a fact to look up.
        assert_eq!(
            intent_source("who was marie curie and when was she born?"),
            Some("wikipedia")
        );
        assert_eq!(
            intent_source("when did the ottoman empire fall and who signed the treaty?"),
            Some("wikipedia")
        );
        // A keyword query is not a question, however many triggers it spells.
        assert_eq!(intent_source("capital gains tax calculator"), None);
        assert_eq!(intent_source("rust async runtime"), None);
        // A specialist that matches earlier keeps its row.
        assert_eq!(intent_source("css battle of the week"), Some("mdn"));
        assert_eq!(intent_source("systemd journalctl --vacuum-time"), Some("archwiki"));
        // A CLI incantation never lands on the encyclopedia, even with a trigger in it.
        assert_eq!(intent_source("--vacuum-time born"), None);
    }

    #[test]
    fn a_flag_negated_query_is_relaxed_for_the_second_draw() {
        assert_eq!(
            relax_query("bash set -euo pipefail").as_deref(),
            Some("bash set euo pipefail")
        );
        // a long flag loses its leading hyphens and keeps the hyphens inside the word
        assert_eq!(
            relax_query("rg --files-with-matches").as_deref(),
            Some("rg files-with-matches")
        );
        // operator punctuation becomes a break, not a character
        assert_eq!(
            relax_query("python: (asyncio)").as_deref(),
            Some("python asyncio")
        );
        assert_eq!(relax_query("printf \"%s\" x;").as_deref(), Some("printf %s x"));
        // nothing to relax: the first draw's question goes out again, not a different one
        assert_eq!(relax_query("django migrations squash"), None);
        // extra whitespace alone is not a relaxation
        assert_eq!(relax_query("django  migrations"), None);
        // a query of nothing but flags keeps its words, without the hyphens
        assert_eq!(relax_query("-euo --flag").as_deref(), Some("euo flag"));
        // operator punctuation becomes a break before leading hyphens are stripped
        assert_eq!(relax_query("\"-euo\"").as_deref(), Some("euo"));
        assert_eq!(relax_query("(-euo)").as_deref(), Some("euo"));
        // and one with no words at all is not a query
        assert_eq!(relax_query("- --"), None);
    }

    #[test]
    fn a_relaxed_draw_is_validated_against_the_relaxed_terms() {
        let query = "rg --files-with-matches";
        let relaxed = relax_query(query).expect("long flag relaxes");
        let rows = vec![Row::raw(
            "ripgrep files-with-matches option",
            "https://docs.example/ripgrep/files-with-matches",
            "print only the paths with at least one match",
        )];
        // The raw term set drops the flag's leading hyphens now, so the page that spells the
        // option without them is evidence for the raw draw as well as for the relaxed one.
        let raw_kept = finish_searx_draw(query, rows.clone(), 5, 0).expect("raw row passes");
        assert_eq!(raw_kept.len(), 1);
        let kept = finish_searx_draw(&relaxed, rows, 5, 0).expect("relaxed row passes");
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].url, "https://docs.example/ripgrep/files-with-matches");
        // And a row that carries the command alone is the reason the raw draw is never finished
        // with the relaxed string: only the raw query has `rg` as a term.
        let manual = vec![Row::raw("rg(1)", "https://www.mankier.com/1/rg", "")];
        assert!(finish_searx_draw(query, manual.clone(), 5, 0).is_ok());
        assert!(finish_searx_draw(&relaxed, manual, 5, 0).is_err());
    }

    #[test]
    fn the_second_draw_asks_the_relaxed_query_and_keeps_the_first_draw() {
        let strict = searx_params("bash set -euo pipefail", "");
        assert!(
            strict.contains("q=bash+set+-euo+pipefail"),
            "the first draw did not ask the query as given: {}",
            strict
        );
        let relaxed = relax_query("bash set -euo pipefail").expect("a flag query is relaxable");
        let second = searx_params(&relaxed, "");
        assert!(second.contains("q=bash+set+euo+pipefail"), "{}", second);
        assert_ne!(strict, second, "the retry repeated the first draw");
        // the category travels with both draws
        assert!(searx_params(&relaxed, "it").contains("categories=it"));
    }

    #[test]
    fn a_relaxed_retry_merges_both_draws() {
        // The strict draw found the manual page and noise; the relaxed draw found the page
        // again under an anchor plus one page the strict query could never reach.
        let strict = vec![
            Row::raw("bash manual", "https://man.example/bash", "set")
                .with_engines(vec!["brave".into()]),
            Row::raw("Velog", "https://velog.io/", ""),
        ];
        let relaxed = vec![
            Row::raw("pipefail", "https://mywiki.example/pipefail", "bash"),
            Row::raw(
                "bash manual again",
                "https://man.example/bash#set",
                "set -euo",
            ),
        ];
        let merged = merge_draws(strict, relaxed);
        let urls: Vec<&str> = merged.iter().map(|r| r.url.as_str()).collect();
        assert_eq!(
            urls,
            vec![
                "https://man.example/bash",
                "https://velog.io/",
                "https://mywiki.example/pipefail",
            ]
        );
        assert_eq!(merged[0].engines, vec!["brave"]);
        // and the finishing pass can put the page only the relaxed draw found on top
        let refined = util::refine("bash set euo pipefail", merged, 8);
        assert!(refined.iter().any(|r| r.url.contains("mywiki.example")));
    }

    #[test]
    fn the_intent_table_is_one_source_and_whole_words_only() {
        // a shell incantation names no subject, so it costs one request, not two
        assert!(augment_sources("bash set -euo pipefail", false).is_empty());
        assert_eq!(augment_sources("a paper about attention", false), vec!["arxiv"]);
        assert_eq!(augment_sources("CSS grid layout", false), vec!["mdn"]);
        assert_eq!(augment_sources("webassembly threads", false), vec!["mdn"]);
        assert_eq!(augment_sources("systemd unit", false), vec!["archwiki"]);
        assert_eq!(augment_sources("wireguard proxyjump", false), vec!["archwiki"]);
        // whole words: not a substring of a longer word
        assert!(augment_sources("scss nesting", false).is_empty());
        assert!(augment_sources("domain names", false).is_empty());
        assert!(augment_sources("papers about cssx", false).is_empty());
        // at most one extra source, and the table decides which
        assert_eq!(augment_sources("paper css systemd", false), vec!["arxiv"]);
        assert_eq!(augment_sources("css systemd", false), vec!["mdn"]);
    }

    #[test]
    fn broad_always_adds_github_plus_one_source() {
        assert_eq!(augment_sources("css grid", true), vec!["github", "mdn"]);
        assert_eq!(augment_sources("systemd unit", true), vec!["github", "archwiki"]);
        assert_eq!(augment_sources("a paper", true), vec!["github", "arxiv"]);
        assert_eq!(augment_sources("how to cook rice", true), vec!["github", "hn"]);
        // every broad answer starts with the one source that can answer a code question
        assert_eq!(augment_sources("anything at all", true)[0], "github");
    }

    #[test]
    fn the_json_fallbacks_are_asked_before_any_page_is_scraped() {
        assert_eq!(
            WEB_FALLBACKS,
            ["mwmbl", "purili", "ddg-lite", "ddg-html", "bing"]
        );
    }

    #[test]
    fn the_dead_list_is_the_union_of_both_draws() {
        let mut dead = vec!["qwant".to_string()];
        union_dead(&mut dead, vec!["qwant".to_string(), "mojeek".to_string()]);
        union_dead(&mut dead, vec!["brave".to_string()]);
        assert_eq!(dead, vec!["qwant", "mojeek", "brave"]);
    }

    const FIX: &str = r#"{
      "query": "asyncio cancellation",
      "results": [
        {"url": "https://example.org/asyncio", "title": "Asyncio task cancellation",
         "content": "How cancellation propagates.", "engine": "brave", "engines": ["brave", "naver"]},
        {"url": "https://example.net/b", "title": "Second hit", "content": "Other text.",
         "engine": "bing", "engines": ["bing"]},
        {"url": "", "title": "no url, dropped", "content": "x", "engine": "bing", "engines": ["bing"]}
      ],
      "answers": [], "corrections": [], "infoboxes": [], "suggestions": [],
      "unresponsive_engines": [["qwant", "Suspended: access denied"], ["mojeek", "CAPTCHA"]]
    }"#;

    #[test]
    fn searxng_rows_keep_their_engine_provenance_and_the_dead_list() {
        let (rows, dead) = parse_searxng(&serde_json::from_str(FIX).unwrap());
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].title, "Asyncio task cancellation");
        assert_eq!(rows[0].engines, vec!["brave", "naver"]);
        assert_eq!(rows[0].snippet, "How cancellation propagates.");
        assert_eq!(rows[1].engines, vec!["bing"]);
        assert_eq!(dead, vec!["qwant", "mojeek"]);
        assert!(util::related("asyncio cancellation", &rows[..1]));
        assert!(!util::related("deepstream nvstreammux live-source", &rows[..1]));
    }

    #[test]
    fn a_google_redirect_shell_is_unwrapped_or_dropped() {
        let doc: Value = serde_json::from_str(FIX).unwrap();
        let (mut rows, _) = parse_searxng(&doc);
        let real = Row::raw(
            "x",
            "https://www.google.com/url?opi=1&q=https%3A%2F%2Fexample.com%2Freal&uoh=3",
            "",
        );
        let opaque = Row::raw("y", "https://www.google.com/url?opi=1&uoh=3", "");
        rows.push(real);
        rows.push(opaque);
        let fixed: Vec<Row> = rows
            .into_iter()
            .map(|mut r| {
                r.url = net::unwrap_url(&r.url);
                r
            })
            .filter(|r| !r.url.is_empty())
            .collect();
        assert_eq!(fixed[0].url, "https://example.org/asyncio");
        assert_eq!(fixed[2].url, "https://example.com/real");
        assert_eq!(fixed.len(), 3);
    }

    #[test]
    fn the_drift_filter_keeps_only_the_on_topic_row() {
        let rows = vec![
            Row::raw("About Get Help", "https://support.microsoft.com/x", ""),
            Row::raw("nvv4l2decoder drop-frame-interval", "https://example.com/a", ""),
            Row::raw("Interval to drop frames", "https://docs.nvidia.com/b", "drop-frame-interval=5"),
            Row::raw("unrelated", "https://example.org/c", "nvv4l2decoder note"),
        ];
        let got = util::prefer_on_topic("nvv4l2decoder drop-frame-interval", rows.clone(), 8);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].url, "https://example.com/a");
        // nothing on topic: hand the rows back and let related() judge the set
        let nothing = vec![rows[0].clone(), rows[3].clone()];
        assert_eq!(util::prefer_on_topic("nvv4l2decoder drop-frame-interval", nothing, 8).len(), 2);
        // a duplicate url is one row
        let mut dup = rows.clone();
        dup.push(rows[1].clone());
        assert_eq!(util::dedupe(dup).len(), rows.len());
    }

    #[test]
    fn a_retry_merges_both_draws_and_keeps_the_first_order() {
        let first = vec![
            Row::raw("a", "https://a.example/1", "").with_engines(vec!["brave".into()]),
            Row::raw("b", "https://b.example/2", ""),
        ];
        let second = vec![
            Row::raw("c", "https://c.example/3", ""),
            Row::raw("b again", "https://b.example/2", ""),
            Row::raw("d", "https://d.example/4", ""),
        ];
        let merged = merge_draws(first, second);
        let urls: Vec<String> = merged.iter().map(|r| r.url.clone()).collect();
        assert_eq!(
            urls,
            vec!["https://a.example/1", "https://b.example/2", "https://c.example/3", "https://d.example/4"]
        );
        // the first draw's row is the one that stays, provenance and all
        assert_eq!(merged[1].title, "b");
        assert_eq!(merged[0].engines, vec!["brave"]);
        // ranking after the merge is stable, so a draw with no evidence keeps this order
        let ranked = util::rank("nothing here", merged);
        let ranked_urls: Vec<String> = ranked.iter().map(|r| r.url.clone()).collect();
        assert_eq!(ranked_urls, urls);
    }

    #[test]
    fn a_scraped_draw_is_accepted_row_by_row() {
        // a bing page: the answer at four with noise above and below it
        let page = vec![
            Row::raw("Sign in", "https://example.org/login", ""),
            Row::raw("Rate limits", "https://example.net/notes", "unrelated text"),
            Row::raw("OpenCV: Reading and writing images", "https://example.com/a", ""),
            Row::raw("C++ interface", "https://docs.opencv.org/4.x/d8/dfe/classcv_1_1VideoCapture.html", "read a frame here"),
            Row::raw("Cookie policy", "https://example.org/cookies", ""),
        ];
        let kept = accept_draw("opencv read video frame", page).expect("a mixed draw must survive");
        let urls: Vec<&str> = kept.iter().map(|r| r.url.as_str()).collect();
        // the row whose only match is in the snippet survives too
        assert_eq!(urls.len(), 2);
        assert_eq!(urls[0], "https://example.com/a");
        assert!(urls[1].contains("docs.opencv.org"));
        // an entirely unrelated page is still refused, so the chain moves on
        let junk = vec![Row::raw("Sign in", "https://example.org/login", "")];
        assert!(accept_draw("opencv read video frame", junk).is_err());
        // an empty draw is not "unrelated", it is empty
        assert_eq!(accept_draw("opencv read video frame", Vec::new()).unwrap().len(), 0);
    }

    #[test]
    fn the_arxiv_draw_is_asked_without_its_meta_words() {
        assert_eq!(
            source_query("arxiv", "attention is all you need transformer paper"),
            "attention is all you need transformer"
        );
        // every other source is asked exactly what was asked
        assert_eq!(source_query("mdn", "css grid paper"), "css grid paper");
        assert_eq!(source_query("rfc", "tcp cubic rfc"), "tcp cubic rfc");
    }

    #[test]
    fn a_comparison_question_is_asked_from_three_angles() {
        assert_eq!(
            decompose_query("sqlite vs duckdb analytics"),
            vec![
                "sqlite vs duckdb analytics",
                "sqlite duckdb analytics comparison benchmark",
                "sqlite duckdb analytics tradeoff",
            ]
        );
        // each side is capped, so a long tail does not turn an angle into a paragraph
        assert_eq!(
            decompose_query("sqlite vs duckdb analytics benchmark 2026 review")[1],
            "sqlite duckdb analytics benchmark comparison benchmark"
        );
        // a marker with nothing on one side is not a comparison
        assert_eq!(decompose_query("vs django"), vec!["vs django", "vs django documentation reference"]);
    }

    #[test]
    fn a_flag_query_and_a_long_query_get_their_own_angles() {
        assert_eq!(
            decompose_query("rg --files-with-matches"),
            vec![
                "rg --files-with-matches",
                "rg files-with-matches",
                "rg files-with-matches documentation manual",
            ]
        );
        // the longest terms carry a long question, joined in the order it wrote them
        assert_eq!(
            decompose_query("how to configure nginx reverse proxy for websockets"),
            vec![
                "how to configure nginx reverse proxy for websockets",
                "configure nginx reverse websockets",
            ]
        );
        // a short question is widened with the page that documents it, and never past three
        assert_eq!(
            decompose_query("serde"),
            vec!["serde", "serde documentation reference"]
        );
        assert!(decompose_query("   ").is_empty());
    }

    #[test]
    fn the_fallback_probe_is_the_relaxed_question() {
        assert_eq!(fallback_query("rg --files-with-matches"), "rg files-with-matches");
        assert_eq!(fallback_query("django migrations squash"), "django migrations squash");
        // A page that spells the option without its leading hyphens is an answer. Since the flag
        // hyphens are no longer part of the term, the raw spelling keeps it too; the probe's
        // remaining job is the engine-side spelling, not the local filter.
        let page = vec![Row::raw(
            "ripgrep files-with-matches",
            "https://docs.example/ripgrep/files-with-matches",
            "print only the paths with at least one match",
        )];
        assert!(accept_draw("rg --files-with-matches", page.clone()).is_ok());
        assert!(
            accept_draw(&fallback_query("rg --files-with-matches"), page).is_ok(),
            "the relaxed probe discarded every fallback row"
        );
    }

    #[test]
    fn rrf_fusion_rewards_the_page_two_angles_agree_on() {
        let first = vec![
            Row::raw("shared doc alpha", "https://alpha.example/shared-doc", "the manual"),
            Row::raw("shared doc beta", "https://beta.example/shared-doc", "the manual"),
        ];
        let second = vec![Row::raw(
            "shared doc beta",
            "https://beta.example/shared-doc",
            "the manual",
        )];
        let got = rrf_merge("shared doc", vec![first, second], 5);
        assert_eq!(got.len(), 2);
        // the page only the first angle liked led that angle, and it still loses to agreement
        assert_eq!(got[0].url, "https://beta.example/shared-doc");
        // nothing to fuse is an empty answer, not a panic
        assert!(rrf_merge("anything", vec![], 5).is_empty());
        assert!(rrf_merge("anything", vec![vec![], vec![]], 5).is_empty());
    }

    #[test]
    fn rrf_fusion_keeps_the_engine_union_and_the_clean_spelling() {
        let first = vec![Row::raw(
            "shared doc",
            "http://www.shared.example/doc/?utm_source=hn",
            "",
        )
        .with_engines(vec!["brave".into()])];
        let second = vec![Row::raw("shared doc", "https://shared.example/doc", "the manual")
            .with_engines(vec!["bing".into()])];
        let got = rrf_merge("shared doc", vec![first, second], 5);
        assert_eq!(got.len(), 1, "one page, one row");
        assert_eq!(got[0].url, "https://shared.example/doc");
        assert_eq!(got[0].snippet, "the manual");
        assert_eq!(got[0].engines, vec!["brave", "bing"]);
    }

    #[test]
    fn rrf_fusion_collapses_clones_and_keeps_the_demotions() {
        let english = vec![
            Row::raw(
                "Django migrations",
                "https://docs.djangoproject.com/en/6.1/topics/migrations/",
                "squash migrations",
            ),
            Row::raw("GitHub", "https://github.com/", ""),
        ];
        let cloned = vec![
            Row::raw(
                "Migrations (ko)",
                "https://docs.djangoproject.com/ko/6.1/topics/migrations/",
                "",
            ),
            Row::raw(
                "장고 마이그레이션",
                "https://velog.io/@me/django-migrations",
                "django migrations",
            ),
        ];
        let got = rrf_merge("django migrations squash", vec![english, cloned], 5);
        let docs: Vec<&str> = got
            .iter()
            .map(|r| r.url.as_str())
            .filter(|u| u.contains("topics/migrations"))
            .collect();
        assert_eq!(docs, vec!["https://docs.djangoproject.com/en/6.1/topics/migrations/"]);
        // a platform bare root and a page in another script are demoted even when every angle
        // found them: agreement between angles is not evidence that a placeholder answers
        assert_eq!(got[0].url, docs[0]);
        assert!(got[1..].iter().any(|r| r.url == "https://github.com/"));
    }

    #[test]
    fn rrf_fusion_still_spreads_one_host() {
        let mut one: Vec<Row> = (1..=4)
            .map(|i| {
                Row::raw(
                    &format!("django migrations squash {}", i),
                    &format!("https://one.example/p{}", i),
                    "",
                )
            })
            .collect();
        one.push(Row::raw("Django migrations", "https://two.example/django", ""));
        let got = rrf_merge("django migrations squash", vec![one], 8);
        let urls: Vec<&str> = got.iter().map(|r| r.url.as_str()).collect();
        assert_eq!(
            urls,
            vec![
                "https://one.example/p1",
                "https://one.example/p2",
                "https://two.example/django",
                "https://one.example/p3",
                "https://one.example/p4",
            ],
            "a fused draw let one host take every primary slot"
        );
    }

    #[test]
    fn rrf_sums_across_collapsed_clones_and_dedupes_within_one_draw() {
        // Angles 1 and 2 find the older 6.0 docs at rank 0; Angle 3 finds the newer 6.1 docs at
        // rank 2 while a rival sits at rank 0 in Angle 3 only. After clone collapse picks 6.1,
        // it must inherit the combined RRF score of all three angles and beat the rival.
        let rival = Row::raw(
            "Django migrations squash guide",
            "https://rival.example/django-migrations-squash",
            "django migrations squash",
        );
        let v60 = Row::raw(
            "Migrations",
            "https://docs.djangoproject.com/en/6.0/topics/migrations/",
            "squash",
        );
        let v61 = Row::raw(
            "Migrations",
            "https://docs.djangoproject.com/en/6.1/topics/migrations/",
            "squash",
        );
        let a1 = vec![v60.clone()];
        let a2 = vec![v60.clone()];
        // Rival is duplicated inside Angle 3 (two URL spellings); it must only score once.
        let rival_dup = Row::raw(
            "Django migrations squash guide",
            "https://rival.example/django-migrations-squash?utm_source=x",
            "django migrations squash",
        );
        let a3 = vec![rival.clone(), rival_dup, v61.clone()];
        let got = rrf_merge("django migrations squash", vec![a1, a2, a3], 5);
        assert_eq!(got[0].url, v61.url);
    }

    #[test]
    fn decompose_preserves_turkish_unicode_words() {
        let angles = decompose_query("docker imaj katmanları nasıl çalışır öğrenelim");
        assert!(angles.len() >= 2);
        assert!(
            angles[1].contains("katmanları") && angles[1].contains("çalışır"),
            "Turkish words were mangled: {:?}",
            angles
        );
    }

    #[test]
    fn rfc_number_accepts_hyphenated_form() {
        assert_eq!(sources::rfc_number("rfc-9438 cubic").as_deref(), Some("9438"));
    }

    #[test]
    fn a_long_question_decomposes_into_its_core_and_one_focused_clause() {
        let q = "As of July 2024, which club did the striker join? Which Kansas City forward led the league in 1998";
        let angles = decompose_query(q);
        assert_eq!(angles[0], q, "angle one is the question as written");
        assert_eq!(
            angles.len(),
            3,
            "a two-clause question earns three angles: {:?}",
            angles
        );
        // The core is what the question names, without the premise or the date anchor.
        let core = &angles[1];
        assert!(
            core.split_whitespace().count() <= 7,
            "the core is not concise: {:?}",
            core
        );
        assert!(core.contains("striker"), "{:?}", core);
        assert!(
            !core.split_whitespace().any(|word| {
                word == "as" || word == "of" || word.eq_ignore_ascii_case("july") || word == "2024"
            }),
            "the scaffolding survived: {:?}",
            core
        );
        // The third angle is one clause asked on its own, and it is a different question.
        let clause = &angles[2];
        assert!(clause.to_lowercase().contains("kansas"), "{:?}", clause);
        assert!(
            !same_angle(clause, core),
            "the third angle repeated the core: {:?}",
            angles
        );
        // A short comparison keeps the two angles it always had.
        let vs = decompose_query("sqlite vs duckdb");
        assert_eq!(vs[0], "sqlite vs duckdb");
        assert!(vs[1].contains("comparison benchmark"), "{:?}", vs);
    }

    #[test]
    fn only_a_long_or_multi_clause_question_gets_an_extra_angle() {
        // An ordinary question is asked the way it always was: the longest terms of the sentence.
        let plain = decompose_query("how do i cancel a stripe subscription in the dashboard");
        assert_eq!(
            plain[0],
            "how do i cancel a stripe subscription in the dashboard"
        );
        assert!(plain[1].contains("subscription"), "{:?}", plain);
        // The two-angle list is the raw question and the core, never the question twice.
        let q = "As of July 2024, which club did the striker join? Which Kansas City forward led the league in 1998";
        let angles = auto_two_angles(q).expect("a two-clause question is asked twice");
        assert_eq!(angles[0], q);
        assert_eq!(angles.len(), 2);
        assert!(
            !same_angle(&angles[0], &angles[1]),
            "the draws would be one query"
        );
    }
}

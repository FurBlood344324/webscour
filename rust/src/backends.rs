//! The web backend: a local SearXNG first, then the keyless fallbacks, and the pacing around them.
//!
//! SearXNG is one loopback call, so it is cheap and it is first. When the query names a subject a
//! specialist source answers, that source is asked beside it in the same second. When the answer
//! is down or thin, the fallbacks run in a fixed order - Mwmbl, Purili, DDG lite, DDG html, Bing -
//! and the chain stops as soon as the answer is no longer thin. `--broad` is the opt-in route that
//! also spends a GitHub search, in parallel. A circuit that silently skipped a backend would
//! report an empty web instead of a closed door, so each failure is one line on stderr.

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
/// When draw 2 ran with a relaxed query, `eval_query` is that relaxed string so valid rows
/// matching the unflagged words (for example `files-with-matches` for `--files-with-matches`)
/// are not discarded by the raw flag spelling.
fn finish_searx_draw(
    eval_query: &str,
    got: Vec<Row>,
    limit: usize,
    dead_count: usize,
) -> Result<Vec<Row>, FetchError> {
    let pool = util::pick_on_topic(eval_query, got);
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

/// The SearXNG query for `--source web`.
pub fn searx_web(query: &str, limit: usize, category: &str, verbose: bool) -> Result<Vec<Row>, FetchError> {
    let (mut got, mut dead) = searx_ask(&searx_params(query, category), verbose)?;
    if !dead.is_empty() && verbose {
        eprintln!(
            "searxng: {} engine(s) down: {}",
            dead.len(),
            dead.iter().take(8).cloned().collect::<Vec<_>>().join(", ")
        );
    }
    // An engine that timed out at that instant does not mean the web is empty, and it does not
    // mean the answer is unrelated either. One retry only: a loop here is the scraper behaviour
    // this tool exists to avoid.
    let mut relaxed_used: Option<String> = None;
    let first_pick = util::prefer_on_topic(query, got.clone(), limit);
    if got.len() < SEARX_RETRY_BELOW || !util::related(query, &first_pick) {
        // Both draws are kept. A second draw is another look at the same question, not a
        // replacement for the first: the rows only the first found are evidence too, and the
        // merge is deduped and ranked, so the retry can no longer lose a row. The second look
        // asks the relaxed query when there is one: repeating a flag-negated query is the one
        // retry guaranteed to return the same nothing.
        let relaxed = relax_query(query);
        let second = relaxed.as_deref().unwrap_or(query);
        let (again, dead2) = searx_ask(&searx_params(second, category), verbose)?;
        got = merge_draws(got, again);
        union_dead(&mut dead, dead2);
        relaxed_used = relaxed;
    }
    let eval = relaxed_used.as_deref().unwrap_or(query);
    finish_searx_draw(eval, got, limit, dead.len())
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
/// First match wins, so an added source never costs more than one request.
const INTENT: [(&str, &[&str]); 3] = [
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
    None
}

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
    let rows = std::thread::scope(|scope| {
        let h_searx = scope.spawn(|| searx_web(query, limit, category, verbose));
        let h_extra = scope.spawn(|| named_draw(name, query, limit));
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
    util::refine(query, rows, limit)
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

/// `--source web` without `--broad`: SearXNG, one intent source beside it when the query names a
/// subject that source answers, then the keyless fallbacks while the answer is still thin.
fn plain_web<W: FnMut(&str)>(
    query: &str,
    limit: usize,
    category: &str,
    verbose: bool,
    warn: &mut W,
) -> Vec<Row> {
    // A category is a SearXNG parameter and nothing else, so a categorised query asks no other
    // source: the intent table would answer a different question than the one asked.
    let extra = if category.is_empty() {
        augment_sources(query, false)
    } else {
        Vec::new()
    };
    let mut results = match extra.first().copied() {
        Some(name) => searx_with(query, limit, category, name, verbose, warn),
        None => match searx_web(query, limit, category, verbose) {
            Ok(rows) => rows,
            Err(e) => {
                warn(&format!("backend searxng: {}", e));
                Vec::new()
            }
        },
    };
    if thin_answer(query, &results, limit, category) {
        for name in WEB_FALLBACKS {
            match fallback_draw(name, query, limit, verbose) {
                Ok(rows) if !rows.is_empty() => {
                    // A thin SearXNG answer is a look at the question, not a deficit the fallback
                    // has to beat: both draws are kept and the finishing pass decides, so a row
                    // only one of them found is not lost.
                    results = util::refine(query, merge_draws(results, rows), limit);
                    if !thin_answer(query, &results, limit, category) {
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
    let (rows, note) = std::thread::scope(|scope| {
        let h_searx = scope.spawn(|| searx_web(query, depth, "", verbose));
        let h_github = scope.spawn(|| named_draw("github", query, depth));
        let h_extra = scope.spawn(|| named_draw(extra, query, depth));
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
    (util::refine(query, rows, limit), note)
}

/// The whole web chain: the cache, then SearXNG (or the broad bundle), then the fallbacks while
/// the answer is thin. `warn` is where each lost backend is reported.
pub fn web_search<W: FnMut(&str)>(
    query: &str,
    limit: usize,
    category: &str,
    broad: bool,
    no_cache: bool,
    verbose: bool,
    warn: &mut W,
) -> (Vec<Row>, Option<String>) {
    let key = cache::Key {
        source: "web",
        category,
        broad,
        query,
    };
    let cache_dir = cache::dir();
    let cached = if cache::off(no_cache) {
        None
    } else {
        cache::get(&cache_dir, &key, limit)
    };
    if let Some(hit) = cached {
        return (hit.rows, None);
    }
    let (results, note) = if broad {
        broad_search(query, limit, verbose, warn)
    } else {
        (plain_web(query, limit, category, verbose, warn), None)
    };
    // An empty answer is not cached: a closed door is worth retrying, and caching it would make
    // the tool report a dead web for twenty minutes after one bad minute. The live GitHub
    // rate-limit footer is never stored either: a cache hit spends no quota, and GitHub's search
    // window resets every 60 seconds, so a cached remaining count would be stale.
    if !results.is_empty() && !cache::off(no_cache) {
        cache::put(
            &cache_dir,
            &key,
            &cache::Entry::new(limit, results.clone(), None),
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
        // Under the raw query (`--files-with-matches`), a page spelling `files-with-matches`
        // without leading hyphens fails `related` and would be discarded.
        assert!(finish_searx_draw(query, rows.clone(), 5, 0).is_err());
        // Under the relaxed query (`rg files-with-matches`), the same valid row survives.
        let kept = finish_searx_draw(&relaxed, rows, 5, 0).expect("relaxed row passes");
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].url, "https://docs.example/ripgrep/files-with-matches");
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
}

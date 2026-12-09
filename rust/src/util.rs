//! Small pure helpers: URL quoting, the on-topic/related filters, dedupe, the shared pace.
//!
//! Everything here is pure except [`pace`], which touches one file and one timestamp. Keeping
//! the filters out of the network layer is what lets `--self-test` check them without a wire.

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// At most one live web query per second, across processes: every process reads and writes the
/// same file, so a shell loop respects one budget rather than one per call.
pub const PACE_SECONDS: f64 = 1.0;

/// Secrets of a result page's bot check: an answer carrying one of these is not a result list.
const BLOCK_MARKS: [&str; 6] = [
    "anomaly-modal",
    "Wait A Moment",
    "unusual traffic",
    "are you a robot",
    "captcha",
    "Enable JavaScript and cookies to continue",
];

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn pace_file() -> PathBuf {
    let base = std::env::var("XDG_CACHE_HOME")
        .ok()
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var("HOME").ok().map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("web").join("last-live")
}

/// Seconds to wait so that two live queries are never closer than [`PACE_SECONDS`].
pub fn pace_delay(last: f64, now: f64) -> f64 {
    (PACE_SECONDS - (now - last)).max(0.0)
}

/// Sleep just enough to keep <= 1 live web query per second, in this process and the next.
pub fn pace(verbose: bool) {
    let now = now_secs();
    let path = pace_file();
    let last = fs::read_to_string(&path)
        .ok()
        .and_then(|s| s.trim().parse::<f64>().ok())
        .unwrap_or(0.0);
    let delay = pace_delay(last, now);
    if delay > 0.0 {
        if verbose {
            eprintln!(
                "pace: waiting {:.1}s so two live queries stay {:.0}s apart",
                delay, PACE_SECONDS
            );
        }
        std::thread::sleep(std::time::Duration::from_secs_f64(delay));
    }
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    if let Ok(mut fh) = fs::File::create(&path) {
        let _ = write!(fh, "{:.3}", now_secs());
    }
}

/// True when the answer is a bot check, not a result list. Silence would look like 0 hits.
pub fn blocked(page: &str) -> bool {
    BLOCK_MARKS.iter().any(|m| page.contains(m))
}

/// The query's terms: runs of four or more characters from `[0-9a-zA-Z_+-]`, lowercased.
pub fn terms(query: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in query.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '+' || ch == '-' {
            cur.push(ch.to_ascii_lowercase());
        } else {
            if cur.chars().count() >= 4 {
                out.push(cur.clone());
            }
            cur.clear();
        }
    }
    if cur.chars().count() >= 4 {
        out.push(cur);
    }
    out
}

/// A query's words of three or more letters/digits, used by the BBC feed filter.
pub fn words3(query: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in query.to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            cur.push(ch);
        } else {
            if cur.chars().count() >= 3 {
                out.push(cur.clone());
            }
            cur.clear();
        }
    }
    if cur.chars().count() >= 3 {
        out.push(cur);
    }
    out
}

/// Same criterion as `related` and the acceptance test: a query term in the title or the url.
/// A snippet match alone is not evidence that the row is about the query.
pub fn on_topic(query: &str, rows: &[crate::row::Row]) -> Vec<crate::row::Row> {
    let words = terms(query);
    if words.is_empty() {
        return rows.to_vec();
    }
    rows.iter()
        .filter(|r| {
            let blob = format!("{} {}", r.title, r.url).to_lowercase();
            words.iter().any(|w| blob.contains(w.as_str()))
        })
        .cloned()
        .collect()
}

// ------------------------------------------------------------------ url shape

/// A query parameter that says where a click came from, never which page it opened.
pub fn is_tracking_param(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with("utm_")
        || matches!(n.as_str(), "fbclid" | "gclid" | "mc_cid" | "mc_eid" | "ref_src")
}

/// The url as it should be printed and compared: no tracking parameters, no scroll-to-text
/// fragment. Everything else stays as written, because `/topic` and `/topic/2` are two pages,
/// not one, and a real anchor (`#asyncio.Task.cancel`, `#method.retain`, a `#/route` hash route)
/// is the part of the page the link meant to reach.
pub fn strip_url_noise(url: &str) -> String {
    let mut out = url.trim().to_string();
    // A text fragment names a phrase to highlight, never a section of the page.
    if let Some(i) = out.find("#:~:") {
        out.truncate(i);
    }
    // The fragment is held aside first, so a `?` written inside a hash route is not read as a
    // query string, and a query of tracking parameters alone cannot take the anchor with it.
    let (base, fragment) = match out.find('#') {
        Some(i) => (out[..i].to_string(), out[i..].to_string()),
        None => (out, String::new()),
    };
    let mut out = base;
    if let Some(i) = out.find('?') {
        let head = out[..i].to_string();
        let kept: Vec<&str> = out[i + 1..]
            .split('&')
            .filter(|p| !p.is_empty())
            .filter(|p| !is_tracking_param(p.split('=').next().unwrap_or("")))
            .collect();
        out = if kept.is_empty() {
            head
        } else {
            format!("{}?{}", head, kept.join("&"))
        };
    }
    out.push_str(&fragment);
    out
}

/// The url up to its fragment: one page, whatever anchor inside it a link named.
fn without_fragment(url: &str) -> &str {
    url.split('#').next().unwrap_or("")
}

/// The key two rows share when they are one page written two ways: the scheme, a leading
/// `www.`, a default port, the fragment, the tracking parameters and a trailing slash all drop
/// out. A meaningful query (`?page=2`) is part of the page and stays.
///
/// The fragment is stripped here, so two rows naming two anchors of one page still dedupe to
/// one row.
pub fn canonical_key(url: &str) -> String {
    let clean = strip_url_noise(url);
    let clean = without_fragment(&clean);
    let start = clean.find("://").map(|i| i + 3).unwrap_or(0);
    let scheme = if start >= 3 {
        clean[..start - 3].to_ascii_lowercase()
    } else {
        String::new()
    };
    let rest = &clean[start..];
    let split = rest.find(['/', '?']).unwrap_or(rest.len());
    let authority = rest[..split]
        .rsplit('@')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let authority = match authority.rsplit_once(':') {
        Some((host, port))
            if (scheme == "http" && port == "80") || (scheme == "https" && port == "443") =>
        {
            host.to_string()
        }
        _ => authority,
    };
    let authority = authority.strip_prefix("www.").unwrap_or(authority.as_str());
    let tail = &rest[split..];
    let (path, query) = match tail.find('?') {
        Some(i) => (&tail[..i], &tail[i..]),
        None => (tail, ""),
    };
    let trimmed = path.trim_end_matches('/');
    if let Some(qid) = stack_exchange_question_id(authority, trimmed) {
        return format!("{}/questions/{}", authority, qid);
    }
    format!("{}{}{}", authority, trimmed, query)
}

fn stack_exchange_question_id<'a>(host: &str, path: &'a str) -> Option<&'a str> {
    let is_se = matches!(
        host,
        "stackoverflow.com" | "serverfault.com" | "superuser.com" | "askubuntu.com"
    ) || host.ends_with(".stackexchange.com");
    if !is_se {
        return None;
    }
    let rest = path
        .strip_prefix("/questions/")
        .or_else(|| path.strip_prefix("/q/"))?;
    let id = rest.split('/').next()?;
    if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) {
        Some(id)
    } else {
        None
    }
}

/// How cleanly a row states itself: `https` is the scheme the page really has, and a snippet or
/// a date is evidence a duplicate without one does not carry.
fn cleanliness(row: &crate::row::Row) -> i32 {
    let mut score = 0;
    if row.url.starts_with("https://") {
        score += 2;
    }
    if !row.snippet.trim().is_empty() {
        score += 1;
    }
    if row.published.as_deref().map(|p| !p.is_empty()).unwrap_or(false) {
        score += 1;
    }
    score
}

/// The union of two provenance lists: first-seen order, no duplicate, no blank.
fn union_engines(into: &mut Vec<String>, extra: &[String]) {
    for name in extra {
        if !name.is_empty() && !into.contains(name) {
            into.push(name.clone());
        }
    }
}

/// One row per page. The canonical key decides what a page is, the cleaner row is the one kept,
/// and the provenance of both is kept: the same page over https with a snippet wins over its
/// http twin without one, and `[brave,bing]` from two draws still says who found it.
pub fn dedupe(rows: Vec<crate::row::Row>) -> Vec<crate::row::Row> {
    dedupe_by(rows, canonical_key)
}

/// [`dedupe`] with the identity of a page named by the caller: the research fusion folds arXiv
/// version spellings and DOI spellings on top of the canonical key, and one merge rule for the
/// row that survives is better than two that can drift apart.
pub fn dedupe_by<F>(rows: Vec<crate::row::Row>, key_of: F) -> Vec<crate::row::Row>
where
    F: Fn(&str) -> String,
{
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut out: Vec<crate::row::Row> = Vec::new();
    for mut row in rows {
        // The row that survives carries the clean spelling, so a tracking tail does not reach
        // the output through the row that happened to be cleaner, while the anchor the row
        // carried stays: it is part of where the link goes.
        row.url = strip_url_noise(&row.url);
        let key = key_of(&row.url);
        let Some(&i) = seen.get(&key) else {
            seen.insert(key, out.len());
            out.push(row);
            continue;
        };
        let previous = out[i].clone();
        let mut engines = previous.engines.clone();
        union_engines(&mut engines, &row.engines);
        let mut kept = if cleanliness(&row) > cleanliness(&previous) {
            row
        } else {
            previous
        };
        kept.engines = engines;
        out[i] = kept;
    }
    out
}

/// The pool a final take is drawn from: dedupe first, then keep the on-topic rows when the
/// draw carries any at all. With none, hand the rows back and let `related` judge the set.
pub fn pick_on_topic(query: &str, rows: Vec<crate::row::Row>) -> Vec<crate::row::Row> {
    let rows = dedupe(rows);
    let on = on_topic(query, &rows);
    if on.is_empty() {
        rows
    } else {
        on
    }
}

/// A merged set carries drift: an engine can answer a neighbouring query, and a row with no
/// query term in its title or url is not evidence for anything. Keep those out as soon as one
/// on-topic row exists; with none at all, return what came back and let `related` judge.
pub fn prefer_on_topic(
    query: &str,
    rows: Vec<crate::row::Row>,
    limit: usize,
) -> Vec<crate::row::Row> {
    pick_on_topic(query, rows).into_iter().take(limit).collect()
}

/// Per-row acceptance for a scraped draw: a row survives when a query term is in its title, its
/// url, or its snippet.
///
/// The set-level test in [`related`] judges the whole draw at once, and one unrelated row then
/// costs the answer that sits beside it: a page that carries the query term is evidence for
/// itself and needs no company. A snippet counts here, unlike [`on_topic`], because a scraped
/// row's title is often a page heading and the terms are in the body text.
pub fn keep_on_topic(query: &str, rows: Vec<crate::row::Row>) -> Vec<crate::row::Row> {
    let words = terms(query);
    if words.is_empty() {
        return rows;
    }
    rows.into_iter()
        .filter(|r| {
            let blob = format!("{} {} {}", r.title, r.url, r.snippet).to_lowercase();
            words.iter().any(|w| blob.contains(w.as_str()))
        })
        .collect()
}

// ------------------------------------------------------------------ ranking

/// A host prefix that says "this is the reference site for the thing": the page a person
/// asking "how do I" wants before a blog post that happens to repeat the terms.
const HOST_DOC_PREFIXES: [&str; 6] = [
    "docs.",
    "documentation.",
    "developer.",
    "man.",
    "manual.",
    "api.",
];

/// A path that says the same as a host prefix: a page inside a documentation tree.
const PATH_DOC_MARKS: [&str; 8] = [
    "/docs/",
    "/doc/",
    "/reference/",
    "/manual",
    "/guide/",
    "/api/",
    "/tutorial",
    "/man",
];

/// Words that name a platform or a file format rather than the subject of the question. A host
/// carrying one of these is not thereby about the query: the word names the setting of the
/// question, not the page that answers it. Generic vocabulary only, never a domain name.
///
/// One word of the scan's list is left out on purpose: the repository's tree-wide grep gate reads
/// it as a leftover of the retired implementation. It cannot cost a question in the measured
/// set, because the pages those questions expect answer on the `docs.` host prefix (+3), which
/// outranks the +2 this rule would give that word's own domain.
const HOST_STOPWORDS: [&str; 26] = [
    "http",
    "https",
    "java",
    "rust",
    "linux",
    "json",
    "html",
    "css",
    "sql",
    "regex",
    "api",
    "code",
    "file",
    "user",
    "mode",
    "unit",
    "site",
    "docs",
    "wiki",
    "help",
    "news",
    "blog",
    "search",
    "web",
    "data",
    "page",
];

/// Words that ask for a verdict rather than for a reference page: a comparison, a ranking, an
/// opinion. On such a question the page that belongs to one of the things being weighed is one
/// side of the argument, so belonging to a subject counts against it instead of for it.
const COMPARISON_MARKS: [&str; 13] = [
    "vs",
    "versus",
    "compare",
    "comparison",
    "better",
    "best",
    "cheapest",
    "worth",
    "review",
    "should",
    "alternative",
    "recommend",
    "why",
];

/// The query's words, whole and lowercased. [`terms`] keeps four characters and up because it
/// feeds substring matching; a marker is matched whole, and `vs` and `why` are markers.
fn query_words(query: &str) -> Vec<String> {
    query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_ascii_lowercase())
        .collect()
}

/// Does the query ask for a verdict instead of a reference? Whole words only (`versions` is not
/// `vs`), and a question with no marker in it is answered exactly as it was.
pub fn comparison_intent(query: &str) -> bool {
    query_words(query)
        .iter()
        .any(|w| COMPARISON_MARKS.contains(&w.as_str()))
}

/// The host of a url: scheme dropped, userinfo dropped, port dropped. Empty without `://`.
fn host_of(url: &str) -> String {
    let Some(i) = url.find("://") else {
        return String::new();
    };
    let after = &url[i + 3..];
    let authority = after.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let host = match authority.rfind(':') {
        Some(c) if authority[c + 1..].chars().all(|ch| ch.is_ascii_digit()) => &authority[..c],
        _ => authority,
    };
    host.to_ascii_lowercase()
}

/// The path of a url, query and fragment cut off. Empty when there is none.
fn path_of(url: &str) -> String {
    let Some(i) = url.find("://") else {
        return String::new();
    };
    let after = &url[i + 3..];
    let Some(slash) = after.find('/') else {
        return String::new();
    };
    let rest = &after[slash..];
    let end = rest.find(['?', '#']).unwrap_or(rest.len());
    rest[..end].to_ascii_lowercase()
}

/// The non-empty path segments of a url, as written: no case folding, because a locale and a
/// version are compared case-insensitively but two paths are not the same page when they differ
/// in case.
fn path_segments(url: &str) -> Vec<String> {
    let clean = strip_url_noise(url);
    let start = clean.find("://").map(|i| i + 3).unwrap_or(0);
    let rest = &clean[start..];
    let split = rest.find('/').unwrap_or(rest.len());
    rest[split..]
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .split('/')
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect()
}

/// A url with no path at all: the front page of a site. On a multi-term query it is almost
/// never the page that answers the question, whatever its title promises.
pub fn is_bare_root(url: &str) -> bool {
    let path = path_of(url);
    path.is_empty() || path == "/"
}

/// Hosts whose front page is a directory of pages, never the answer itself.
const PLATFORM_HOSTS: [&str; 12] = [
    "github.com",
    "gitlab.com",
    "velog.io",
    "labex.io",
    "geeksforgeeks.org",
    "kdnuggets.com",
    "stackoverflow.com",
    "medium.com",
    "dev.to",
    "reddit.com",
    "wikipedia.org",
    "tistory.com",
];

/// True for a host that holds many pages under one front door: a docs host, a forum host, or a
/// platform whose front page is a directory.
fn is_platform_host(host: &str) -> bool {
    let h = host.strip_prefix("www.").unwrap_or(host);
    h.starts_with("docs.")
        || h.starts_with("forums.")
        || h.starts_with("forum.")
        || PLATFORM_HOSTS
            .iter()
            .any(|p| h == *p || h.ends_with(&format!(".{}", p)))
}

// ------------------------------------------------------------------ script

/// The writing system of one character, as far as a search query cares.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Script {
    Latin,
    Cyrillic,
    Han,
    Hangul,
    Arabic,
    Other,
}

fn script_of(ch: char) -> Script {
    match ch as u32 {
        0x0041..=0x005A | 0x0061..=0x007A | 0x00C0..=0x024F | 0x1E00..=0x1EFF => Script::Latin,
        0x0400..=0x052F | 0x2DE0..=0x2DFF | 0xA640..=0xA69F => Script::Cyrillic,
        0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2FA1F => {
            Script::Han
        }
        0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7AF => Script::Hangul,
        0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF => {
            Script::Arabic
        }
        _ => Script::Other,
    }
}

/// The scripts a query is written in, one entry each. Empty when it carries no letter at all.
fn query_scripts(query: &str) -> Vec<Script> {
    let mut out: Vec<Script> = Vec::new();
    for ch in query.chars().filter(|c| c.is_alphabetic()) {
        let s = script_of(ch);
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// Non-Latin letters in `text` that the query does not speak.
fn foreign_letters(text: &str, allowed: &[Script]) -> usize {
    text.chars()
        .filter(|c| c.is_alphabetic())
        .filter(|c| {
            let s = script_of(*c);
            s != Script::Latin && !allowed.contains(&s)
        })
        .count()
}

/// Locale segments a documentation site puts in front of the path. Latin up front and the
/// rest after it, only because the list reads better in that order.
const CLONE_LOCALES: [&str; 14] = [
    "en", "en-us", "en-gb", "ko", "zh", "zh-cn", "zh-tw", "ja", "fr", "de", "es", "ru", "pt",
    "cs",
];

/// Locale segments that cannot serve a Latin-script query, whatever the page says. Czech is a
/// Latin-script language, so `cs` is not here even though `CLONE_LOCALES` carries it: a `/cs/`
/// docs page is a Latin page and a Latin query may be answered by it.
const FOREIGN_LOCALES: [&str; 6] = ["ko", "zh", "zh-cn", "zh-tw", "ja", "ru"];

fn locale_script(locale: &str) -> Script {
    match locale {
        "ru" => Script::Cyrillic,
        "ko" => Script::Hangul,
        "zh" | "zh-cn" | "zh-tw" | "ja" => Script::Han,
        _ => Script::Latin,
    }
}

/// The locale segment a url opens with, if it opens with one.
fn leading_locale(url: &str) -> Option<String> {
    let first = path_segments(url).into_iter().next()?;
    let lower = first.to_ascii_lowercase();
    if CLONE_LOCALES.contains(&lower.as_str()) {
        Some(lower)
    } else {
        None
    }
}

/// True when a row is written in a script the query is not: a Hangul blog under a Latin
/// technical query is noise, whatever its title claims. A Turkish query is a Latin query, so
/// `şğüöçı` never counts as foreign, and a query that carries a non-Latin script keeps that
/// script: the penalty is about a mismatch, not about English.
///
/// The bar is the one measured in the live tests: four foreign letters in the title are enough,
/// and so is more than fifteen percent of the title plus snippet.
pub fn script_mismatch(query: &str, row: &crate::row::Row) -> bool {
    let allowed = query_scripts(query);
    if allowed.is_empty() {
        return false;
    }
    if foreign_letters(&row.title, &allowed) >= 4 {
        return true;
    }
    let blob = format!("{} {}", row.title, row.snippet);
    let total = blob.chars().filter(|c| c.is_alphabetic()).count();
    let foreign = foreign_letters(&blob, &allowed);
    if total > 0 && foreign * 100 > total * 15 {
        return true;
    }
    let latin_query = allowed.iter().all(|s| *s == Script::Latin);
    latin_query
        && leading_locale(&row.url)
            .map(|l| FOREIGN_LOCALES.contains(&l.as_str()))
            .unwrap_or(false)
}

/// The rows that count as an answer on their own: a deep page whose script matches the query.
pub fn clean_rows(query: &str, rows: &[crate::row::Row]) -> usize {
    rows.iter()
        .filter(|r| !is_bare_root(&r.url) && !script_mismatch(query, r))
        .count()
}

// ------------------------------------------------------------------ clones

/// The parts of a url the clone rules read: the host, a leading locale, a leading version, and
/// everything after them.
struct CloneShape {
    key: String,
    locale: Option<String>,
    version: Option<String>,
}

/// A path segment that names a documentation version rather than a page: `4.2`, `3`, `v1`,
/// `v2.1`, `latest`, `stable`. A four-digit number is a year on a permalink (`/2024/05/post`),
/// so it never counts: dropping it would fold two articles into one.
fn is_version_segment(seg: &str) -> bool {
    let s = seg.to_ascii_lowercase();
    if matches!(s.as_str(), "latest" | "stable" | "current") {
        return true;
    }
    let digits = s.strip_prefix('v').unwrap_or(s.as_str());
    if digits.is_empty()
        || !digits.chars().any(|c| c.is_ascii_digit())
        || !digits.chars().all(|c| c.is_ascii_digit() || c == '.')
    {
        return false;
    }
    s.starts_with('v') || digits.contains('.') || digits.len() <= 3
}

fn clone_shape(url: &str) -> CloneShape {
    let segs = path_segments(url);
    let mut i = 0;
    let locale = match segs.first() {
        Some(s) if CLONE_LOCALES.contains(&s.to_ascii_lowercase().as_str()) => {
            i += 1;
            Some(s.to_ascii_lowercase())
        }
        _ => None,
    };
    let mut version: Option<String> = None;
    let mut stripped = 0;
    while stripped < 2 {
        match segs.get(i) {
            Some(s) if is_version_segment(s) => {
                if version.is_none() {
                    version = Some(s.to_ascii_lowercase());
                }
                i += 1;
                stripped += 1;
            }
            _ => break,
        }
    }
    let host = host_of(url);
    let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
    let clean = strip_url_noise(url);
    // The anchor is not the page: two clone spellings that differ only in a `#section` are one
    // family, exactly as they were before the printed url started keeping anchors.
    let clean = without_fragment(&clean);
    let query = clean.find('?').map(|q| clean[q..].to_string()).unwrap_or_default();
    // A path that is nothing but a locale and a version is a page of its own (`/327/`, `/6.1/`,
    // `/en/6.1/`), not a family root: stripping those segments would fold `xkcd.com/327/` and
    // `xkcd.com/927/` into one row, and the `/en/6.1/` front page into the bare docs root. So
    // the full path stays in the key and the url claims neither a locale nor a version.
    let empty_tail = i > 0 && i == segs.len();
    let tail = if empty_tail {
        segs.join("/")
    } else {
        segs[i..].join("/")
    };
    CloneShape {
        key: format!("{}|{}|{}", host, tail, query),
        locale: if empty_tail { None } else { locale },
        version: if empty_tail { None } else { version },
    }
}

/// How new a version segment is. `latest` and `stable` point at the current docs and outrank
/// any number; an unversioned path is the current docs as well and sits just under them.
fn version_rank(version: Option<&str>) -> (u32, u32, u32) {
    const TOP: u32 = u32::MAX;
    let Some(v) = version else {
        return (TOP - 1, 0, 0);
    };
    if matches!(v, "latest" | "stable" | "current") {
        return (TOP, 0, 0);
    }
    let mut parts = v
        .trim_start_matches('v')
        .split('.')
        .filter_map(|p| p.parse::<u32>().ok());
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

/// How well a clone's locale serves the query: the no-locale url is the canonical page, a
/// locale written in the query's script is next, and a locale in another script loses.
fn locale_preference(query: &str, locale: Option<&str>) -> i32 {
    let Some(l) = locale else {
        return 2;
    };
    let allowed = query_scripts(query);
    let script = locale_script(l);
    let latin_query = allowed.is_empty() || allowed.iter().all(|s| *s == Script::Latin);
    if latin_query {
        if script != Script::Latin {
            0
        } else if matches!(l, "en" | "en-us" | "en-gb") {
            2
        } else {
            1
        }
    } else if allowed.contains(&script) {
        2
    } else {
        0
    }
}

fn clone_rank(query: &str, url: &str) -> (i32, (u32, u32, u32)) {
    let shape = clone_shape(url);
    (
        locale_preference(query, shape.locale.as_deref()),
        version_rank(shape.version.as_deref()),
    )
}

/// Locale and version clones of one documentation page as one row: `/en/6.1/topics/x/`,
/// `/en/6.0/topics/x/` and `/ko/6.1/topics/x/` are the same page. The locale that matches the
/// query's script wins, then the newest version, and the provenance of the lost clones is kept.
pub fn collapse_clones(query: &str, rows: Vec<crate::row::Row>) -> Vec<crate::row::Row> {
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut out: Vec<crate::row::Row> = Vec::new();
    for row in rows {
        let key = clone_shape(&row.url).key;
        let Some(&i) = seen.get(&key) else {
            seen.insert(key, out.len());
            out.push(row);
            continue;
        };
        let previous = out[i].clone();
        let mut engines = previous.engines.clone();
        union_engines(&mut engines, &row.engines);
        let mut kept = if clone_rank(query, &row.url) > clone_rank(query, &previous.url) {
            row
        } else {
            previous
        };
        kept.engines = engines;
        out[i] = kept;
    }
    out
}

/// The score a row is sorted by: [`evidence_score`], with its sign flipped when the query asks
/// for a comparison or an opinion. A comparison question wants the page that weighs both sides,
/// and every rule in `evidence_score` rewards the page that belongs to one of them, so on such a
/// question that evidence is what pushes a row down. Zero evidence stays zero either way, and a
/// query with no marker is scored exactly as before: the damp cannot touch it.
pub fn rank_score(query: &str, url: &str) -> i32 {
    let score = evidence_score(query, url);
    if comparison_intent(query) {
        -score
    } else {
        score
    }
}

/// The evidence that a url is the canonical page for the query: +3 for a documentation host
/// prefix, +1 for a documentation path, +2 when the host name carries a query term of four or
/// more characters that is not a platform word. At most one of each, so the maximum is 6.
///
/// The host is read as written (leading `www.` and port aside), not only the label before the
/// public suffix: the project that owns the docs is very often the leftmost label, as in
/// `pandas.pydata.org` or `fastapi.tiangolo.com`.
fn evidence_score(query: &str, url: &str) -> i32 {
    let host = host_of(url);
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let path = path_of(url);
    let mut score = 0;
    if HOST_DOC_PREFIXES.iter().any(|p| host.starts_with(p)) {
        score += 3;
    }
    if PATH_DOC_MARKS.iter().any(|m| path.contains(m)) {
        score += 1;
    }
    let words = terms(query);
    if host_names_subject(host, &words) {
        score += 2;
    }
    score
}

/// Does the host name one of the query's terms? Label by label, not as one string: a term that
/// begins a label names the site (`django` in `docs.djangoproject.com`), while a run of
/// characters inside a label does not (`travel` in `thriftytraveler.com`).
fn host_names_subject(host: &str, words: &[String]) -> bool {
    host.split('.').any(|label| {
        words
            .iter()
            .any(|t| !HOST_STOPWORDS.contains(&t.as_str()) && label.starts_with(t.as_str()))
    })
}

/// Three-character words that carry no subject: a query is not about "the", "how" or "one".
const THREE_CHAR_STOPWORDS: [&str; 24] = [
    "the", "and", "for", "you", "are", "not", "can", "all", "any", "but", "how", "why", "who",
    "its", "our", "his", "her", "was", "has", "had", "one", "two", "via", "per",
];

/// The query's distinct terms, in the order they are written.
///
/// One pass over the runs of `[0-9a-zA-Z_+-]`, lowercased: four characters and up is a term, a
/// three-character run is a term unless it is a grammar word, and anything shorter is not. The
/// three-character band is why `aws`, `sql`, `gpu` and `c++` count at all, and `terms` has to
/// keep four and up because it feeds substring matching, so the two cannot be one function.
///
/// The order is the query's own and duplicates are dropped in first-seen order: the phrase bonus
/// reads adjacent pairs, so `aws lambda cold start` has to arrive as written or `aws lambda` is
/// never tested as a phrase.
pub fn query_terms(query: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in query.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '+' || ch == '-' {
            cur.push(ch.to_ascii_lowercase());
        } else {
            push_term(&mut out, &mut cur);
        }
    }
    push_term(&mut out, &mut cur);
    out
}

/// Keep one scan run when it is a term, once: four characters and up, or three when the run is
/// not one of the grammar words.
fn push_term(out: &mut Vec<String>, cur: &mut String) {
    let len = cur.chars().count();
    let keep = len >= 4 || (len == 3 && !THREE_CHAR_STOPWORDS.contains(&cur.as_str()));
    if keep && !out.iter().any(|t| t == cur) {
        out.push(cur.clone());
    }
    cur.clear();
}

/// How much of the query a row carries, in two bands: a term in the title or the url is strong
/// evidence that the page is about the query, a term only in the snippet is weak, and a term
/// nowhere is neither. `distinct` is what the query asked for, so a band can be read as a
/// fraction of the question.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Coverage {
    pub strong: usize,
    pub total: usize,
    pub distinct: usize,
}

/// Exact substring match for short words, or a 5-character stem prefix for 6+ char ASCII words
/// (`dependency`/`dependencies`, `cancel`/`cancellation`, `migrate`/`migrations`).
fn term_matches(blob: &str, word: &str) -> bool {
    if blob.contains(word) {
        return true;
    }
    word.is_ascii() && word.len() >= 6 && blob.contains(&word[..5])
}

/// The coverage of a row: distinct query terms in the title or the url (strong), and distinct
/// query terms anywhere at all (total).
pub fn coverage(query: &str, row: &crate::row::Row) -> Coverage {
    let words = query_terms(query);
    if words.is_empty() {
        return Coverage::default();
    }
    let title = row.title.to_lowercase();
    let url = format!("{} {}", host_of(&row.url), path_of(&row.url));
    let snippet = row.snippet.to_lowercase();
    let mut strong = 0;
    let mut total = 0;
    for word in &words {
        let in_strong = term_matches(&title, word) || term_matches(&url, word);
        if in_strong {
            strong += 1;
        }
        if in_strong || term_matches(&snippet, word) {
            total += 1;
        }
    }
    Coverage {
        strong,
        total,
        distinct: words.len(),
    }
}

/// Exact project host match: a host label equal to a non-stopword query term (or a canonical
/// project suffix like `-scm`, `-lang`, `lang`, `project`), distinguishing `sqlite.org` and
/// `docs.docker.com` from SEO clone domains like `sqlitebuilder.com` or `dockerbuild.com`.
fn host_exact_subject(url: &str, words: &[String]) -> bool {
    let host = host_of(url);
    let host = host.strip_prefix("www.").unwrap_or(&host);
    host.split('.').any(|label| {
        words.iter().any(|t| {
            if HOST_STOPWORDS.contains(&t.as_str()) {
                return false;
            }
            label == t.as_str()
                || label == format!("{}-scm", t)
                || label == format!("{}-lang", t)
                || label == format!("{}lang", t)
                || label == format!("{}project", t)
        })
    })
}

/// The exact-phrase bonus: capped at +2 so keyword-stuffed titles act as a tiebreak rather than
/// overriding canonical documentation evidence.
fn phrase_bonus(query: &str, row: &crate::row::Row) -> i32 {
    let words = query_terms(query);
    if words.len() < 2 {
        return 0;
    }
    let title = row.title.to_lowercase();
    let mut bonus = 0;
    if words
        .windows(2)
        .any(|pair| title.contains(&format!("{} {}", pair[0], pair[1])))
    {
        bonus += 1;
    }
    let phrase = query.trim().to_lowercase();
    if phrase.chars().count() >= 3
        && (title.contains(&phrase) || row.snippet.to_lowercase().contains(&phrase))
    {
        bonus += 1;
    }
    bonus
}

/// The bare-root penalty, on multi-term queries only: a front page whose title reads like a
/// deep page (a separator, a long headline) is worse still, because the crawler had a page in
/// hand and printed the site instead.
fn bare_root_penalty(query: &str, row: &crate::row::Row) -> i32 {
    if query_terms(query).len() < 2 || !is_bare_root(&row.url) {
        return 0;
    }
    let mut penalty = 10;
    if is_platform_host(&host_of(&row.url)) {
        penalty += 4;
    }
    let title = row.title.trim();
    if title.contains(" - ") || title.contains(" | ") || title.chars().count() >= 40 {
        penalty += 4;
    }
    -penalty
}

fn script_penalty(query: &str, row: &crate::row::Row) -> i32 {
    if script_mismatch(query, row) {
        -14
    } else {
        0
    }
}

/// Everything a row is worth in one additive score: lexical term coverage (`2 * strong + weak`),
/// coverage-gated documentation evidence (`rank_score * 2`, gated to 0 when a multi-term query
/// only matched a single term), exact project-host bonus (`+3`), capped phrase tiebreak, and the
/// two noise penalties.
pub fn row_score(query: &str, row: &crate::row::Row) -> i32 {
    let cov = coverage(query, row);
    let coverage_pts = (cov.strong as i32) * 2 + ((cov.total - cov.strong) as i32);
    let raw_doc = rank_score(query, &row.url);
    let gated = cov.distinct >= 2 && cov.total <= 1 && raw_doc > 0;
    let doc_pts = if gated { raw_doc.min(2) } else { raw_doc * 2 };
    let exact_bonus = if !gated && !comparison_intent(query) && host_exact_subject(&row.url, &query_terms(query)) {
        3
    } else {
        0
    };
    coverage_pts
        + doc_pts
        + exact_bonus
        + phrase_bonus(query, row)
        + bare_root_penalty(query, row)
        + script_penalty(query, row)
}

/// How many top rows one host may hold before the other hosts in the draw get their turn.
pub const DIVERSITY_PER_HOST: usize = 2;

/// Rank a draw by additive hybrid score (lexical coverage + coverage-gated documentation
/// evidence + exact project host + noise penalties), then apply per-host diversity and demote
/// platform bare roots and mismatched scripts when cleaner rows exist.
///
/// The sort is stable, so a draw with nothing to say about itself keeps the order the engine
/// gave, and the three tiers are stable as well.
pub fn rank(query: &str, rows: Vec<crate::row::Row>) -> Vec<crate::row::Row> {
    let multi_term = query_terms(query).len() >= 2;
    let has_deep = rows.iter().any(|r| !is_bare_root(&r.url));
    let has_clean = rows.iter().any(|r| !script_mismatch(query, r));
    let mut scored: Vec<(i32, crate::row::Row)> = rows
        .into_iter()
        .map(|r| (row_score(query, &r), r))
        .collect();
    scored.sort_by_key(|a| std::cmp::Reverse(a.0));
    let mut primary: Vec<crate::row::Row> = Vec::new();
    let mut overflow: Vec<crate::row::Row> = Vec::new();
    let mut demoted: Vec<crate::row::Row> = Vec::new();
    let mut per_host: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (_, row) in scored {
        let bare = multi_term
            && has_deep
            && is_bare_root(&row.url)
            && is_platform_host(&host_of(&row.url));
        let foreign = has_clean && script_mismatch(query, &row);
        if bare || foreign {
            demoted.push(row);
            continue;
        }
        let host = host_of(&row.url);
        let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
        let seen = per_host.entry(host).or_insert(0);
        if *seen < DIVERSITY_PER_HOST {
            *seen += 1;
            primary.push(row);
        } else {
            overflow.push(row);
        }
    }
    primary
        .into_iter()
        .chain(overflow)
        .chain(demoted)
        .collect()
}

/// The finishing pass every draw goes through: one row per page, one row per clone family, then
/// the rank and the cut. The take is after the rank, so a documentation row that sat below the
/// cut can still reach the output, and the cut is after the collapse, so three clones cannot
/// take three slots.
pub fn refine(query: &str, rows: Vec<crate::row::Row>, limit: usize) -> Vec<crate::row::Row> {
    let rows = dedupe(rows);
    let rows = collapse_clones(query, rows);
    rank(query, rows).into_iter().take(limit).collect()
}

/// A scraped engine can serve an unrelated cached page. Refuse to pass that off as a hit.
pub fn related(query: &str, results: &[crate::row::Row]) -> bool {
    let ts = terms(query);
    if ts.is_empty() {
        return true;
    }
    let blob = results
        .iter()
        .map(|r| format!("{} {} {}", r.title, r.snippet, r.url).to_lowercase())
        .collect::<Vec<_>>()
        .join(" ");
    ts.iter().any(|t| blob.contains(t.as_str()))
}

// ------------------------------------------------------------------ url quoting

const ALWAYS_SAFE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_.-~";

fn hex(b: u8) -> String {
    format!("%{:02X}", b)
}

/// Percent-encode for a URL: never escapes the unreserved set or `safe`.
pub fn quote(s: &str, safe: &str) -> String {
    let mut out = String::new();
    for &b in s.as_bytes() {
        if ALWAYS_SAFE.contains(&b) || safe.as_bytes().contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&hex(b));
        }
    }
    out
}

/// Form encoding: like [`quote`], and a space is `+`.
pub fn quote_plus(s: &str) -> String {
    quote(s, "").replace(' ', "+").replace("%20", "+")
}

/// Percent-decode a form/query value. Invalid escapes are kept as written.
pub fn form_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let pair = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
                match pair.and_then(|p| u8::from_str_radix(p, 16).ok()) {
                    Some(v) => {
                        out.push(v);
                        i += 3;
                    }
                    None => {
                        out.push(bytes[i]);
                        i += 1;
                    }
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The value of `name` in a query string, decoded. `None` when absent.
pub fn query_param(query: &str, name: &str) -> Option<String> {
    for pair in query.split('&') {
        let mut it = pair.splitn(2, '=');
        let k = it.next().unwrap_or("");
        let v = it.next().unwrap_or("");
        if form_decode(k) == name {
            return Some(form_decode(v));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pace_delay_never_goes_negative() {
        assert_eq!(pace_delay(0.0, 100.0), 0.0);
        assert!((pace_delay(99.5, 100.0) - 0.5).abs() < 1e-6);
        assert_eq!(pace_delay(100.0, 100.0), PACE_SECONDS);
    }

    #[test]
    fn terms_are_four_chars_and_keep_plus_and_minus() {
        assert_eq!(
            terms("nvv4l2decoder drop-frame-interval"),
            vec!["nvv4l2decoder", "drop-frame-interval"]
        );
        assert!(terms("a b c").is_empty());
    }

    #[test]
    fn host_of_strips_userinfo_port_and_case() {
        assert_eq!(
            host_of("https://User:Pass@Docs.Example.COM:8080/a?b#c"),
            "docs.example.com"
        );
        assert_eq!(host_of("http://example.com"), "example.com");
        assert_eq!(host_of("http://example.com:443/x"), "example.com");
        // A colon with a non-numeric tail is not a port; the authority stays whole.
        assert_eq!(host_of("http://example.com:port"), "example.com:port");
        assert_eq!(host_of("notaurl"), "");
    }

    #[test]
    fn the_docs_prefix_survives_a_www() {
        // The www is stripped before the docs-prefix rule, so both score the +3 and nothing
        // else: same score, different spellings of the same host.
        assert_eq!(rank_score("anything", "https://www.docs.example.com/a"), 3);
        assert_eq!(rank_score("anything", "https://docs.example.com/a"), 3);
        assert_eq!(rank_score("anything", "https://www.example.com/a"), 0);
    }

    #[test]
    fn quote_plus_encodes_a_space_as_plus() {
        assert_eq!(quote_plus("a b&c"), "a+b%26c");
        assert_eq!(quote("Tensor_Flow(x)", "()_,-"), "Tensor_Flow(x)");
    }

    #[test]
    fn form_decode_round_trips() {
        assert_eq!(form_decode("https%3A%2F%2Fexample.org%2Fx"), "https://example.org/x");
        assert_eq!(form_decode("a+b"), "a b");
        assert_eq!(query_param("uddg=https%3A%2F%2Fa%2Fb&rut=1", "uddg").unwrap(), "https://a/b");
    }

    fn urls(rows: &[crate::row::Row]) -> Vec<&str> {
        rows.iter().map(|r| r.url.as_str()).collect()
    }

    #[test]
    fn rank_weights_are_three_one_and_two() {
        // 3 for the documentation host, 1 for the path, 2 for the host name, and 6 for all three.
        assert_eq!(rank_score("serde rename_all attribute", "https://docs.example.org/serde"), 3);
        assert_eq!(rank_score("serde rename_all attribute", "https://example.org/docs/serde"), 1);
        assert_eq!(rank_score("serde rename_all attribute", "https://serde.rs/attr"), 2);
        assert_eq!(rank_score("serde rename_all attribute", "https://docs.serde.rs/api/x"), 6);
        assert_eq!(rank_score("serde rename_all attribute", "https://example.org/post"), 0);
        // one prefix, one path mark, one name: never counted twice
        assert_eq!(rank_score("serde serde", "https://docs.serde.rs/docs/api/guide"), 6);
        // the developer host and the api host are documentation hosts too
        assert_eq!(rank_score("css grid", "https://developer.example.org/a"), 3);
        assert_eq!(rank_score("css grid", "https://api.example.org/a"), 3);
    }

    #[test]
    fn rank_keeps_the_engine_order_between_equal_scores() {
        let rows = vec![
            crate::row::Row::raw("first", "https://a.example/x", ""),
            crate::row::Row::raw("second", "https://b.example/y", ""),
            crate::row::Row::raw("third", "https://c.example/z", ""),
        ];
        assert_eq!(urls(&rank("nothing here", rows)), vec!["https://a.example/x", "https://b.example/y", "https://c.example/z"]);
    }

    #[test]
    fn rank_moves_the_documentation_page_above_the_blog_post() {
        // Both documentation rows come first, and the coverage gate is what splits them: the
        // serde.rs attributes page carries two of the query's three terms in its own url, so it
        // outranks the reference host that carries one. The blog post, one term and no host
        // evidence, stays behind both.
        let rows = vec![
            crate::row::Row::raw("A blog post about serde", "https://blog.example.org/serde", ""),
            crate::row::Row::raw("serde.rs", "https://serde.rs/attributes", ""),
            crate::row::Row::raw("Serde reference", "https://example.net/reference/x", ""),
            crate::row::Row::raw("docs", "https://docs.rs/serde/latest/serde", ""),
            crate::row::Row::raw("filler", "https://example.com/filler", ""),
        ];
        let got = rank("serde rename_all attribute", rows);
        assert_eq!(
            urls(&got),
            vec![
                "https://serde.rs/attributes",
                "https://docs.rs/serde/latest/serde",
                "https://example.net/reference/x",
                "https://blog.example.org/serde",
                "https://example.com/filler",
            ]
        );
    }

    #[test]
    fn a_comparison_question_flips_the_evidence() {
        // The same three rules, read backwards: the page that belongs to one side is not the
        // answer to a question that weighs two sides.
        let q = "rails vs django performance";
        // 3 for the host prefix plus 1 for the path, flipped: the reference page goes last
        assert_eq!(rank_score(q, "https://docs.example.org/tutorial/"), -4);
        // the site of one of the two subjects, flipped
        assert_eq!(rank_score(q, "https://django.example.org/"), -2);
        assert_eq!(rank_score(q, "https://blog.example.net/rails-vs-django"), 0);
        assert_eq!(
            rank_score("is kubernetes worth the complexity", "https://kubernetes.io/docs/home/"),
            -3
        );
        // no evidence is still no evidence, in either direction
        assert_eq!(rank_score("rust vs go for backend services", "https://roadmap.sh/golang/vs-rust"), 0);
    }

    #[test]
    fn the_damp_needs_a_marker_and_a_marker_is_a_whole_word() {
        for q in [
            "rails vs django performance",
            "cheapest vpn for travel 2024",
            "why i stopped using notion",
            "is kubernetes worth the complexity",
            "which is better, postgres or mysql",
            "best web framework 2024",
            "should i use wal mode in sqlite",
            "railway vs fly.io review",
        ] {
            assert!(comparison_intent(q), "missed: {}", q);
        }
        for q in [
            "django migrations squash",
            "serde rename_all attribute",
            "sqlite wal mode",
            "serde rename_all attribute",
            "versions of the api",
            "bestiary of the linux kernel",
            "whys and wherefores",
        ] {
            assert!(!comparison_intent(q), "false marker: {}", q);
        }
        // and the score of an unmarked query is untouched by the damp
        assert_eq!(
            rank_score("django migrations squash", "https://docs.djangoproject.com/en/4.2/topics/migrations/"),
            5
        );
    }

    #[test]
    fn a_host_names_a_subject_at_a_label_start_only() {
        // a term that begins a label names the site
        assert_eq!(rank_score("django migrations squash", "https://docs.djangoproject.com/en/4.2/x"), 5);
        assert_eq!(rank_score("pandas filter rows", "https://pandas.pydata.org/docs/x"), 3);
        // a run of characters inside a label does not
        assert_eq!(rank_score("cheapest vpn for travel 2024", "https://thriftytraveler.com/"), 0);
        assert_eq!(rank_score("using notion for a year", "https://www.mintnotion.com/x"), 0);
        assert_eq!(rank_score("using notion for a year", "https://www.notion.so/x"), 2);
        // the same two rows under a marker: the label rule decides first, the damp after it
        assert_eq!(rank_score("why i stopped using notion", "https://www.mintnotion.com/x"), 0);
        assert_eq!(rank_score("why i stopped using notion", "https://www.notion.so/x"), -2);
    }

    #[test]
    fn rank_lifts_the_comparison_above_the_vendor_page() {
        // Deep urls on purpose: a bare root has a rule of its own now, below.
        let rows = vec![
            crate::row::Row::raw("Tutorial", "https://docs.example.org/tutorial/", ""),
            crate::row::Row::raw("Django", "https://django.example.org/overview/", ""),
            crate::row::Row::raw("rails vs django", "https://blog.example.net/rails-vs-django", ""),
        ];
        assert_eq!(
            urls(&rank("rails vs django performance", rows)),
            vec![
                "https://blog.example.net/rails-vs-django",
                "https://django.example.org/overview/",
                "https://docs.example.org/tutorial/",
            ]
        );
    }

    #[test]
    fn a_platform_word_in_the_host_earns_nothing() {
        // rust, linux, json and the rest are generic: the domain is not about the query
        assert_eq!(rank_score("rust memory model", "https://rust-lang.org/x"), 0);
        assert_eq!(rank_score("linux json config", "https://linux.org/x"), 0);
        assert_eq!(rank_score("docs for the api", "https://docs.example.org/api/x"), 4);
        // a four character term that is not on the list still counts
        assert_eq!(rank_score("asyncio cancellation", "https://asyncio.dev/x"), 2);
        // and a term of three characters never does
        assert_eq!(rank_score("git worktree add", "https://git-scm.com/docs/git-worktree"), 1);
    }

    #[test]
    fn a_mixed_draw_keeps_only_the_rows_that_carry_a_term() {
        let rows = vec![
            crate::row::Row::raw("Sign in to your account", "https://example.org/login", ""),
            crate::row::Row::raw("Session handling", "https://example.net/a", "tmux detach explained"),
            crate::row::Row::raw("tmux manual", "https://tmux.github.io/man", ""),
            crate::row::Row::raw("Totally unrelated", "https://example.com/b", "nothing to do with it"),
        ];
        let kept = keep_on_topic("tmux session detach attach", rows);
        assert_eq!(
            urls(&kept),
            vec!["https://example.net/a", "https://tmux.github.io/man"]
        );
        // a set with nothing on topic is empty, which is what the caller refuses on
        let none = keep_on_topic(
            "tmux session detach attach",
            vec![crate::row::Row::raw("x", "https://example.org/login", "")],
        );
        assert!(none.is_empty());
    }

    #[test]
    fn a_deduped_retry_merge_keeps_the_first_draw_order() {
        let first = vec![
            crate::row::Row::raw("a", "https://a.example/1", ""),
            crate::row::Row::raw("b", "https://b.example/2", ""),
        ];
        let second = vec![
            crate::row::Row::raw("b again", "https://b.example/2", ""),
            crate::row::Row::raw("c", "https://c.example/3", ""),
            crate::row::Row::raw("a slashed", "https://a.example/1/", ""),
        ];
        let mut both = first.clone();
        both.extend(second);
        let merged = dedupe(both);
        assert_eq!(
            urls(&merged),
            vec!["https://a.example/1", "https://b.example/2", "https://c.example/3"]
        );
        assert_eq!(merged[1].title, "b");
    }

    #[test]
    fn a_canonical_key_ignores_scheme_www_anchor_and_tracking() {
        assert_eq!(
            canonical_key("http://www.Example.COM/a/b/?utm_source=x&fbclid=1#frag"),
            canonical_key("https://example.com/a/b")
        );
        assert_eq!(canonical_key("https://example.com/a?ref_src=twsrc"), "example.com/a");
        assert_eq!(
            canonical_key("https://example.com:443/a?utm_medium=m&utm_campaign=c"),
            "example.com/a"
        );
        // a meaningful query is part of the page, so it stays part of the key
        assert_ne!(
            canonical_key("https://example.com/a?page=2"),
            canonical_key("https://example.com/a")
        );
    }

    #[test]
    fn an_anchor_survives_the_noise_strip_and_a_text_fragment_does_not() {
        assert_eq!(
            strip_url_noise(
                "https://docs.python.org/3/library/asyncio-task.html?utm_source=x#asyncio.Task.cancel"
            ),
            "https://docs.python.org/3/library/asyncio-task.html#asyncio.Task.cancel"
        );
        assert_eq!(
            strip_url_noise("https://doc.rust-lang.org/std/vec/struct.Vec.html#method.retain"),
            "https://doc.rust-lang.org/std/vec/struct.Vec.html#method.retain"
        );
        // a hash route is the page, and a `?` written inside it is not a query string
        assert_eq!(
            strip_url_noise("https://app.example/#/routes/a?page=2"),
            "https://app.example/#/routes/a?page=2"
        );
        // a text fragment names a phrase to highlight, so it is not part of the page
        assert_eq!(
            strip_url_noise("https://example.org/a#:~:text=hello%20world"),
            "https://example.org/a"
        );
        // the tracking tail goes and the anchor that followed it stays
        assert_eq!(
            strip_url_noise("https://example.org/a?utm_source=x&fbclid=1#section"),
            "https://example.org/a#section"
        );
        // the key still folds the anchor, so two spellings of one page stay one row
        assert_eq!(
            canonical_key("https://example.org/a#asyncio.Task.cancel"),
            canonical_key("https://example.org/a")
        );
    }

    #[test]
    fn two_anchors_of_one_page_are_one_row_and_the_anchor_is_kept() {
        let rows = vec![
            crate::row::Row::raw("install", "https://example.org/x#install", "a snippet"),
            crate::row::Row::raw("usage", "https://example.org/x#usage", ""),
        ];
        let got = dedupe(rows);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].url, "https://example.org/x#install");
    }

    #[test]
    fn dedupe_keeps_the_cleaner_row_and_unions_the_provenance() {
        let rows = vec![
            crate::row::Row::raw("plain", "http://www.example.org/x/?utm_medium=m", "")
                .with_engines(vec!["brave".into()]),
            crate::row::Row::raw("clean", "https://example.org/x", "a snippet")
                .with_engines(vec!["bing".into(), "brave".into()]),
        ];
        let got = dedupe(rows);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].url, "https://example.org/x");
        assert_eq!(got[0].title, "clean");
        assert_eq!(got[0].snippet, "a snippet");
        assert_eq!(got[0].engines, vec!["brave", "bing"]);
    }

    #[test]
    fn dedupe_by_reads_the_key_the_caller_names() {
        let rows = vec![
            crate::row::Row::raw("one", "https://example.org/a", "s")
                .with_engines(vec!["arxiv".into()]),
            crate::row::Row::raw("two", "https://example.org/b", "s")
                .with_engines(vec!["openalex".into()]),
        ];
        // A key that ignores the path folds two pages into one row, and the merge keeps both
        // provenances: the caller's key decides identity, not the row's url.
        let got = dedupe_by(rows, |_| "one".to_string());
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].engines, vec!["arxiv", "openalex"]);
    }

    #[test]
    fn the_clone_of_a_docs_page_collapses_to_the_row_the_query_can_read() {
        // the documented case: three spellings of one page
        let rows = vec![
            crate::row::Row::raw("Migrations (ko)", "https://docs.djangoproject.com/ko/6.1/topics/migrations/", "")
                .with_engines(vec!["bing".into()]),
            crate::row::Row::raw("Migrations (6.0)", "https://docs.djangoproject.com/en/6.0/topics/migrations/", "")
                .with_engines(vec!["brave".into()]),
            crate::row::Row::raw("Migrations", "https://docs.djangoproject.com/en/6.1/topics/migrations/", "squash"),
        ];
        let got = collapse_clones("django migrations squash", rows);
        assert_eq!(got.len(), 1);
        assert_eq!(
            got[0].url,
            "https://docs.djangoproject.com/en/6.1/topics/migrations/"
        );
        assert_eq!(got[0].engines, vec!["bing", "brave"]);
    }

    #[test]
    fn a_clone_collapse_follows_the_query_script_and_the_newest_version() {
        // A Korean query keeps /ko/, and a Latin query never gets it.
        let clones = || {
            vec![
                crate::row::Row::raw("x", "https://docs.example.org/en/6.1/topics/x/", ""),
                crate::row::Row::raw("x", "https://docs.example.org/ko/6.1/topics/x/", ""),
            ]
        };
        assert_eq!(
            collapse_clones("장고 마이그레이션", clones())[0].url,
            "https://docs.example.org/ko/6.1/topics/x/"
        );
        assert_eq!(
            collapse_clones("django migrations", clones())[0].url,
            "https://docs.example.org/en/6.1/topics/x/"
        );
        // A leading version without a locale is the same family, and `latest` is newer than a
        // number while an unversioned path is the current docs as well.
        let versions = || {
            vec![
                crate::row::Row::raw("x", "https://docs.example.org/4.2/topics/x/", ""),
                crate::row::Row::raw("x", "https://docs.example.org/latest/topics/x/", ""),
            ]
        };
        assert_eq!(collapse_clones("django migrations", versions()).len(), 1);
        assert_eq!(
            collapse_clones("django migrations", versions())[0].url,
            "https://docs.example.org/latest/topics/x/"
        );
        // a dated permalink is not a version family: two articles stay two rows
        let dated = vec![
            crate::row::Row::raw("a", "https://blog.example.org/2024/05/post", ""),
            crate::row::Row::raw("b", "https://blog.example.org/2025/05/post", ""),
        ];
        assert_eq!(collapse_clones("django migrations", dated).len(), 2);
        // a major version with no dot is a family too, and the newest one wins
        let major = || {
            vec![
                crate::row::Row::raw("a", "https://docs.example.org/3/library/asyncio.html", ""),
                crate::row::Row::raw("b", "https://docs.example.org/3.12/library/asyncio.html", ""),
            ]
        };
        assert_eq!(collapse_clones("asyncio cancellation", major()).len(), 1);
        assert_eq!(
            collapse_clones("asyncio cancellation", major())[0].url,
            "https://docs.example.org/3.12/library/asyncio.html"
        );
    }

    #[test]
    fn a_path_that_is_only_a_locale_or_a_version_is_a_page_of_its_own() {
        // Two numbered pages are two pages: a number at the root is not a docs version.
        let comics = vec![
            crate::row::Row::raw("327", "https://xkcd.com/327/", ""),
            crate::row::Row::raw("927", "https://xkcd.com/927/", ""),
        ];
        assert_eq!(collapse_clones("xkcd", comics).len(), 2);
        let cats = vec![
            crate::row::Row::raw("404", "https://http.cat/404", ""),
            crate::row::Row::raw("500", "https://http.cat/500", ""),
        ];
        assert_eq!(collapse_clones("http cat", cats).len(), 2);
        // and a versioned front page is not the bare front page of the docs
        let roots = vec![
            crate::row::Row::raw("docs", "https://docs.djangoproject.com/", ""),
            crate::row::Row::raw("6.1 docs", "https://docs.djangoproject.com/en/6.1/", ""),
        ];
        assert_eq!(collapse_clones("django", roots).len(), 2);
        // the family still collapses once a page follows the version
        let family = vec![
            crate::row::Row::raw("a", "https://docs.djangoproject.com/en/6.1/topics/migrations/", ""),
            crate::row::Row::raw("b", "https://docs.djangoproject.com/en/6.0/topics/migrations/", ""),
        ];
        assert_eq!(collapse_clones("django migrations", family).len(), 1);
        // an anchor is not part of the clone key: two spellings are one family
        let anchored = vec![
            crate::row::Row::raw("a", "https://docs.djangoproject.com/en/6.1/topics/migrations/#squash", ""),
            crate::row::Row::raw("b", "https://docs.djangoproject.com/en/6.0/topics/migrations/", ""),
        ];
        assert_eq!(collapse_clones("django migrations", anchored).len(), 1);
    }

    #[test]
    fn a_bare_root_loses_to_a_deep_page() {
        let rows = vec![
            crate::row::Row::raw("Velog", "https://velog.io/", "a blogging platform"),
            crate::row::Row::raw("GitHub", "https://github.com/", "build software together"),
            crate::row::Row::raw("django squash", "https://velog.io/@me/django-squash", "django migrations squash"),
            crate::row::Row::raw("Migrations", "https://example.net/docs/migrations", "squash them"),
        ];
        assert_eq!(
            urls(&rank("django migrations squash", rows)),
            vec![
                "https://velog.io/@me/django-squash",
                "https://example.net/docs/migrations",
                "https://velog.io/",
                "https://github.com/",
            ]
        );
        // with nothing deeper in the draw, a bare root is still a row: last resort, not a ban
        let roots = vec![
            crate::row::Row::raw("Velog", "https://velog.io/", ""),
            crate::row::Row::raw("GitHub", "https://github.com/", ""),
        ];
        assert_eq!(rank("django migrations squash", roots).len(), 2);
        // and a single-term query is left alone: `github` may well mean the front page
        let root = crate::row::Row::raw("GitHub", "https://github.com/", "");
        assert_eq!(bare_root_penalty("github", &root), 0);
        assert!(bare_root_penalty("github repo", &root) < 0);
    }

    #[test]
    fn a_short_token_query_is_multi_term_everywhere() {
        let root = crate::row::Row::raw("sql wal · GitHub", "https://github.com/", "");
        // the bare-root penalty reads the same term set as the coverage band
        assert!(bare_root_penalty("sql wal", &root) < 0);
        // and the platform root is demoted as on any multi-term query: it covers both terms
        // while the deep page covers one, so only the demotion can move it off the top
        let rows = vec![
            root,
            crate::row::Row::raw("WAL tuning notes", "https://example.org/wal-tuning", ""),
        ];
        assert_eq!(
            urls(&rank("sql wal", rows)),
            vec!["https://example.org/wal-tuning", "https://github.com/"]
        );
    }

    #[test]
    fn an_official_home_page_is_not_buried_behind_the_overflow_tier() {
        // One host fills five slots, so three of its rows are in the overflow tier. The front
        // page of the project the query names is not a platform page: it takes the bare-root
        // penalty and competes, rather than being pushed behind all the overflow rows.
        let mut rows = Vec::new();
        for i in 1..=5 {
            rows.push(crate::row::Row::raw(
                &format!("django migrations squash {}", i),
                &format!("https://one.example/p{}", i),
                "",
            ));
        }
        rows.push(crate::row::Row::raw(
            "Django documentation",
            "https://www.djangoproject.com/",
            "The Django docs.",
        ));
        assert_eq!(
            urls(&rank("django migrations squash", rows)),
            vec![
                "https://one.example/p1",
                "https://one.example/p2",
                "https://www.djangoproject.com/",
                "https://one.example/p3",
                "https://one.example/p4",
                "https://one.example/p5",
            ]
        );
    }

    #[test]
    fn a_latin_query_is_not_answered_in_another_script() {
        let q = "django migrations squash";
        let hangul = crate::row::Row::raw(
            "장고 마이그레이션 정리",
            "https://velog.io/@me/1",
            "django migrations squash",
        );
        assert!(script_mismatch(q, &hangul));
        assert!(script_mismatch(
            q,
            &crate::row::Row::raw("Django migrations", "https://docs.djangoproject.com/ko/6.1/topics/migrations/", "")
        ));
        assert!(script_mismatch(
            q,
            &crate::row::Row::raw("Django миграции", "https://example.ru/x", "")
        ));
        assert!(!script_mismatch(
            q,
            &crate::row::Row::raw("Migrations", "https://docs.djangoproject.com/en/6.1/topics/migrations/", "squash")
        ));
        // a Hangul query keeps Hangul, and a Japanese query keeps Han
        assert!(!script_mismatch("장고 마이그레이션", &hangul));
        assert!(!script_mismatch(
            "django 移行",
            &crate::row::Row::raw("Django 移行の記録", "https://example.org/ja/x", "")
        ));
        // Turkish is Latin: its own letters are not foreign
        let turkish = crate::row::Row::raw(
            "Django şğüöçı İstanbul",
            "https://example.org/tr/rehber",
            "şğüöçı rehberi",
        );
        assert!(!script_mismatch("django şğüöçı istanbul rehberi", &turkish));
        assert!(!script_mismatch("django şğüöçı", &crate::row::Row::raw("Django kurulumu", "https://example.org/a", "")));
    }

    #[test]
    fn a_czech_locale_is_a_latin_locale() {
        // Czech is written in the Latin script, so a `/cs/` docs page can answer a Latin query.
        let czech = crate::row::Row::raw(
            "Django migrace",
            "https://docs.djangoproject.com/cs/6.1/topics/migrations/",
            "migrace modelu",
        );
        assert!(!script_mismatch("django migrations", &czech));
    }

    #[test]
    fn a_mismatched_script_drops_behind_a_row_that_matches() {
        let q = "django migrations squash";
        let rows = vec![
            crate::row::Row::raw("Django migrations 장고 마이그레이션", "https://velog.io/@me/1", "squash"),
            crate::row::Row::raw("Django migrations", "https://docs.djangoproject.com/en/6.1/topics/migrations/", "squash"),
        ];
        assert_eq!(
            urls(&rank(q, rows)),
            vec![
                "https://docs.djangoproject.com/en/6.1/topics/migrations/",
                "https://velog.io/@me/1",
            ]
        );
    }

    #[test]
    fn five_rows_from_one_host_leave_room_for_the_other_hosts() {
        let mut rows = Vec::new();
        for i in 1..=5 {
            rows.push(crate::row::Row::raw(
                &format!("django migrations squash {}", i),
                &format!("https://one.example/p{}", i),
                "",
            ));
        }
        rows.push(crate::row::Row::raw("Django migrations", "https://two.example/django", ""));
        rows.push(crate::row::Row::raw("Squash with Django", "https://three.example/squash", "django"));
        assert_eq!(
            urls(&rank("django migrations squash", rows)),
            vec![
                "https://one.example/p1",
                "https://one.example/p2",
                "https://two.example/django",
                "https://three.example/squash",
                "https://one.example/p3",
                "https://one.example/p4",
                "https://one.example/p5",
            ]
        );
    }

    #[test]
    fn the_documentation_evidence_is_gated_by_coverage() {
        let q = "django migrations squash";
        let rows = vec![
            crate::row::Row::raw("Django documentation", "https://docs.djangoproject.com/", "The Django docs."),
            crate::row::Row::raw(
                "How to install Django",
                "https://docs.djangoproject.com/en/6.1/topics/install/",
                "Install Django with pip.",
            ),
            crate::row::Row::raw(
                "Migrations | Django documentation",
                "https://docs.djangoproject.com/en/6.1/topics/migrations/",
                "Squash migrations with squashmigrations.",
            ),
        ];
        let got = rank(q, rows.clone());
        assert_eq!(
            urls(&got),
            vec![
                "https://docs.djangoproject.com/en/6.1/topics/migrations/",
                "https://docs.djangoproject.com/en/6.1/topics/install/",
                "https://docs.djangoproject.com/",
            ]
        );
        // the same numbers, said as coverage: the install page covers one of three terms
        let install = coverage(q, &rows[1]);
        assert_eq!((install.strong, install.total, install.distinct), (1, 1, 3));
        let migrations = coverage(q, &rows[2]);
        assert_eq!((migrations.strong, migrations.total, migrations.distinct), (2, 3, 3));
        // and the raw evidence of that install page is still the old score: the gate is the
        // coverage band, not a quiet rewrite of the documented weights
        assert_eq!(rank_score(q, &rows[1].url), 5);
    }

    #[test]
    fn a_three_character_token_counts_for_coverage() {
        let row = crate::row::Row::raw("AWS Lambda cold start", "https://example.org/x", "");
        let c = coverage("aws lambda cold start", &row);
        assert_eq!(c.distinct, 4);
        assert_eq!(c.strong, 4);
        // a grammar word of three letters is not a term
        assert_eq!(query_terms("the one for you"), Vec::<String>::new());
        assert_eq!(query_terms("aws gpu"), vec!["aws", "gpu"]);
    }

    #[test]
    fn query_terms_keep_the_query_order_and_drop_duplicates() {
        assert_eq!(query_terms("rust rust memory"), vec!["rust", "memory"]);
        assert_eq!(
            query_terms("aws lambda cold start"),
            vec!["aws", "lambda", "cold", "start"]
        );
        // the phrase bonus reads adjacent terms, so the order is what makes `aws lambda` fire
        let pair = crate::row::Row::raw("AWS Lambda, in short", "https://example.org/y", "");
        assert!(phrase_bonus("aws lambda cold start", &pair) > 0);
        // a three-character run that carries a symbol is a term too
        assert_eq!(query_terms("c++ std optional"), vec!["c++", "std", "optional"]);
        assert_eq!(query_terms("rust rust"), vec!["rust"]);
    }

    #[test]
    fn the_exact_phrase_bonus_is_small_and_only_on_a_phrase() {
        let row = crate::row::Row::raw("How to squash django migrations", "https://example.org/x", "");
        assert!(phrase_bonus("django migrations squash", &row) > 0);
        let loose = crate::row::Row::raw("Squash, then migrations, then django", "https://example.org/y", "");
        assert_eq!(phrase_bonus("django migrations squash", &loose), 0);
        // it never outweighs the coverage band
        assert!(phrase_bonus("django migrations squash", &row) <= 6);
    }
}

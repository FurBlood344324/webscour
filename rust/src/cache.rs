//! A short-lived local cache for answers that already cost one request.
//!
//! Two calls for the same question in the same minute are one question, not two: an agent that
//! asks again while it reads the first answer, or a `for` loop over the same word, used to hit
//! the upstream engines twice and earn a 429 for it. A twenty-minute file answers the second
//! call, and the upstream sees one.
//!
//! The file name is a hash of what was asked, never the question: a cache directory is a place
//! where a private query would otherwise sit in plain text for anyone with `ls`. The body is the
//! rows and nothing about the caller.
//!
//! Everything here fails open. A cache that cannot be read, written or parsed is a miss, never
//! an error: it is an optimisation in front of a network call, and the network call still works.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
static SWEEP_SEQ: AtomicU64 = AtomicU64::new(0);

use serde_json::{Map, Value};

use crate::row::Row;

/// How long an answer is served from disk when nothing else says otherwise. Long enough for a
/// burst, short enough that a reader who asks again after lunch sees today's web.
pub const TTL_SECONDS: u64 = 1200;

/// The shortest lifetime a caller may ask for. Below half a minute a file has not earned its
/// line in the directory.
pub const MIN_TTL_SECONDS: u64 = 30;

/// The longest lifetime a caller may ask for: thirty days. Past that, "cached" quietly becomes
/// "wrong", and a sweep would be trusting a clock nobody checked.
pub const MAX_TTL_SECONDS: u64 = 2_592_000;

/// What a cache file means. It is the first field of the hash, so bumping it retires every file
/// an older binary wrote without touching the directory: a ranking or parsing change ships, and
/// no reader is served rows produced by the shape it replaced.
pub const KEY_EPOCH: &str = "2";

/// How many writes sit between two opportunistic sweeps, and how many directory entries one
/// sweep may look at. The cache is a convenience in front of a network call; a sweep must never
/// become a walk of the whole directory on a hot path.
const SWEEP_EVERY: u64 = 64;
const SWEEP_BUDGET: usize = 512;

/// What a cached answer belongs to. Equality of these five fields is equality of the question:
/// the query text, the category that changes which engines answer, the broad flag that adds
/// sources, the deep flag that asks the same question from several angles, and the route that
/// produced the rows. A normal answer and a `--deep` answer are different answers to the same
/// words, so they can never share a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key<'a> {
    pub source: &'a str,
    pub category: &'a str,
    pub broad: bool,
    pub deep: bool,
    pub query: &'a str,
}

/// One cached answer: when it was written, how deep it was fetched, its rows, the one footer the
/// answer carried (the GitHub rate-limit line, when a broad answer asked GitHub), and how long it
/// is meant to live.
///
/// `ttl` is the writer's own verdict on its freshness, and it is the verdict that wins: a manpage
/// written for a week stays a week even when the reader only expected twenty minutes. A file
/// written before this field existed has `None` and is judged against [`TTL_SECONDS`], which is
/// exactly how the cache behaved then.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub created: u64,
    pub limit: usize,
    pub rows: Vec<Row>,
    pub note: Option<String>,
    pub ttl: Option<u64>,
}

impl Entry {
    /// A fresh entry; [`put`] stamps `created` when it writes. No lifetime is claimed here: a
    /// writer that knows how long its answer stays true sets `ttl` itself, or passes it to
    /// [`put_with`].
    pub fn new(limit: usize, rows: Vec<Row>, note: Option<String>) -> Entry {
        Entry {
            created: 0,
            limit,
            rows,
            note,
            ttl: None,
        }
    }
}

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

fn fnv1a(state: u64, bytes: &[u8]) -> u64 {
    let mut h = state;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(FNV_PRIME);
    }
    h
}

/// The file name for a question: 16 hex digits, and nothing else.
///
/// FNV-1a over the key epoch and then the five fields, each followed by a separator that is not
/// a printable character, so `("ab", "c")` and `("a", "bc")` cannot land on the same digest by
/// construction.
pub fn hash(key: &Key) -> String {
    let mut state = FNV_OFFSET;
    for field in [
        KEY_EPOCH,
        key.source,
        key.category,
        if key.broad { "1" } else { "0" },
        if key.deep { "1" } else { "0" },
        key.query,
    ] {
        state = fnv1a(state, field.as_bytes());
        state = fnv1a(state, &[0x1f]);
    }
    format!("{:016x}", state)
}

/// The cache directory: `WSC_CACHE_DIR` when set, else `$XDG_CACHE_HOME/web/cache`, else
/// `$HOME/.cache/web/cache`, else the system temp directory. `WSC_CACHE_DIR` is the whole
/// directory, not a base to append to, so an isolated test can point at a scratch path.
pub fn dir_from(cache_env: Option<&str>, xdg: Option<&str>, home: Option<&str>) -> PathBuf {
    fn clean(value: Option<&str>) -> Option<&str> {
        value.map(str::trim).filter(|v| !v.is_empty())
    }
    if let Some(exact) = clean(cache_env) {
        return PathBuf::from(exact);
    }
    if let Some(xdg) = clean(xdg) {
        return PathBuf::from(xdg).join("web").join("cache");
    }
    if let Some(home) = clean(home) {
        return PathBuf::from(home).join(".cache").join("web").join("cache");
    }
    std::env::temp_dir().join("web").join("cache")
}

/// [`dir_from`] with the environment it reads.
pub fn dir() -> PathBuf {
    let cache_env = std::env::var("WSC_CACHE_DIR").ok();
    let xdg = std::env::var("XDG_CACHE_HOME").ok();
    let home = std::env::var("HOME").ok();
    dir_from(cache_env.as_deref(), xdg.as_deref(), home.as_deref())
}

/// The file one question is cached in.
pub fn path(dir: &Path, key: &Key) -> PathBuf {
    dir.join(format!("{}.json", hash(key)))
}

/// Whether the cache is off: the flag, or `WSC_NO_CACHE` set to a truthy word.
pub fn off_flag(no_cache: bool, env_value: Option<&str>) -> bool {
    if no_cache {
        return true;
    }
    matches!(
        env_value
            .map(str::trim)
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("1") | Some("true") | Some("yes") | Some("on")
    )
}

/// [`off_flag`] with the environment it reads.
pub fn off(no_cache: bool) -> bool {
    off_flag(no_cache, std::env::var("WSC_NO_CACHE").ok().as_deref())
}

// ------------------------------------------------------------ the life of an answer

/// Hold a requested lifetime inside the range the cache is willing to honour.
pub fn clamp_ttl(secs: u64) -> u64 {
    secs.clamp(MIN_TTL_SECONDS, MAX_TTL_SECONDS)
}

/// How long an answer from this source and category actually stays true.
///
/// One flat twenty minutes is wrong in both directions at once: a manual page or an RFC does not
/// change this month, and a press release about a funding round is stale before the reader
/// finishes the row list. The table is a heuristic, and a caller who says otherwise wins.
pub fn ttl_for(source: &str, category: &str) -> u64 {
    if category.eq_ignore_ascii_case("news") {
        return 300;
    }
    match source {
        // A fresh lane: the whole point of the answer is that it is today's.
        "googlenews" | "bbc" => 300,
        // Versioned manuals and standards: the text changes when a release ships, not at noon.
        "man" | "rfc" | "archwiki" | "mdn" => 604_800,
        // Stable documents with a slow editorial clock.
        "wikipedia" | "wikidata" | "openalex" | "crossref" | "arxiv" | "arxiv-api"
        | "europepmc" | "pubmed" | "pypi" | "npm" | "crates" | "wayback" | "hf" | "devto" => 86_400,
        // The open web, and every route this table has not met yet.
        _ => TTL_SECONDS,
    }
}

/// `WSC_CACHE_TTL`, read in [`off_flag`]'s shape: trimmed, empty is not a number, a number is
/// clamped, and anything else means "nobody said".
pub fn ttl_env(raw: Option<&str>) -> Option<u64> {
    let value = raw.map(str::trim).filter(|v| !v.is_empty())?;
    value.parse::<u64>().ok().map(clamp_ttl)
}

/// The one lifetime a lookup uses, in the only order that respects the caller: an explicit flag,
/// then the environment, then the table. An explicit number always outranks the heuristic.
pub fn resolve_ttl(
    cli_override: Option<u64>,
    env_raw: Option<&str>,
    source: &str,
    category: &str,
) -> u64 {
    cli_override
        .map(clamp_ttl)
        .or_else(|| ttl_env(env_raw))
        .unwrap_or_else(|| ttl_for(source, category))
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Read one answer, [`now`](now_secs) being this second, and judging a file that never claimed a
/// lifetime against [`TTL_SECONDS`].
pub fn get_with_ttl(key: &Key, limit: usize, ttl_hint: u64) -> Option<Entry> {
    get_with(&dir(), key, limit, now_secs(), ttl_hint)
}

/// Read one answer, [`now`](now_secs) being this second.
pub fn get(dir: &Path, key: &Key, limit: usize) -> Option<Entry> {
    get_at(dir, key, limit, now_secs())
}

/// Read one answer as of `now`. An entry past its effective lifetime is removed and missed, and
/// so is one that cannot be parsed: neither could ever answer, and leaving them on disk only makes
/// the next read pay for them.
///
/// `ttl_hint` is only the fallback: the lifetime written with the entry wins, so a file written
/// for a week is not thrown away by a reader that assumed twenty minutes.
///
/// A hit also has to be at least as deep as the request: an answer fetched for `--limit 3` is not
/// an answer for `--limit 8`, and serving it would report a thin web that is only a small file.
pub fn get_at(dir: &Path, key: &Key, limit: usize, now: u64) -> Option<Entry> {
    get_with(dir, key, limit, now, TTL_SECONDS)
}

/// [`get_at`] with an explicit lifetime for entries that never claimed one.
pub fn get_with(
    dir: &Path,
    key: &Key<'_>,
    limit: usize,
    now: u64,
    ttl_hint: u64,
) -> Option<Entry> {
    let path = path(dir, key);
    let body = fs::read_to_string(&path).ok()?;
    let Some(mut entry) = decode(&body) else {
        let _ = fs::remove_file(&path);
        return None;
    };
    let effective = entry.ttl.unwrap_or(ttl_hint);
    // A clock that jumped backwards leaves `created` ahead of `now`; the entry is from a future
    // that no longer exists, so it cannot answer. `saturating_sub` here hid that for as long as
    // real time took to catch up.
    if now < entry.created || now - entry.created >= effective {
        let _ = fs::remove_file(&path);
        return None;
    }
    if entry.limit < limit {
        return None;
    }
    if entry.rows.len() > limit {
        entry.rows.truncate(limit);
    }
    Some(entry)
}

/// Write one answer. [`now`](now_secs) being this second.
pub fn put(dir: &Path, key: &Key, entry: &Entry) {
    put_at(dir, key, entry, now_secs())
}

/// Write one answer that claims a lifetime of its own, through [`dir`].
pub fn put_with_ttl(key: &Key, entry: &Entry, ttl: u64) {
    put_with(&dir(), key, entry, now_secs(), Some(ttl))
}

/// Write one answer as of `now`. The lifetime the entry already carries wins; `ttl` is only
/// stamped on it when the entry has none of its own.
pub fn put_at(dir: &Path, key: &Key, entry: &Entry, now: u64) {
    put_with(dir, key, entry, now, entry.ttl)
}

/// [`put_at`] that also stamps a lifetime, so a caller that computed one does not have to build a
/// second entry to say so.
pub fn put_with(dir: &Path, key: &Key<'_>, entry: &Entry, now: u64, ttl: Option<u64>) {
    let mut stamped = entry.clone();
    stamped.created = now;
    stamped.ttl = entry.ttl.or(ttl);
    let body = encode(&stamped);
    let _ = fs::create_dir_all(dir);
    let target = path(dir, key);
    // The suffix makes two writers of the same question use different temporary files, so the
    // rename that wins is a whole entry rather than two interleaved writes of one.
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(
        ".{}.{}.{}.{}.tmp",
        hash(key),
        std::process::id(),
        now,
        seq
    ));
    if fs::write(&tmp, body.as_bytes()).is_err() {
        let _ = fs::remove_file(&tmp);
        return;
    }
    if fs::rename(&tmp, &target).is_err() {
        let _ = fs::remove_file(&tmp);
        return;
    }
    // Opportunistic collection, on ~1/64 of writes: mix PID, timestamp and sequence so short-lived
    // CLI processes do not sweep on every single cache miss, while long-lived callers still sweep
    // once every SWEEP_EVERY writes. Never on the read path, and never an unbounded walk.
    let ticket = u64::from(std::process::id()) ^ now ^ SWEEP_SEQ.fetch_add(1, Ordering::Relaxed);
    if ticket & (SWEEP_EVERY - 1) == 0 {
        let _ = sweep(dir, now, SWEEP_BUDGET);
    }
}

/// Collect dead files, looking at no more than `budget` directory entries, and return how many
/// were removed.
///
/// Two rules keep it safe when another process is writing in the same directory: a file whose
/// modification time is newer than `now - 30` is never touched, because it may be a temporary file
/// mid-rename, and every IO step is a `let _ =`, so a sweep can never turn a write into an error.
/// An entry is dead when it no longer parses, or when it is past its own lifetime (or
/// [`TTL_SECONDS`] when it never claimed one). Orphaned `.tmp` files are collected after ten
/// minutes, since no rename takes that long.
pub fn sweep(dir: &Path, now: u64, budget: usize) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let floor = now.saturating_sub(30);
    let mut removed = 0usize;
    // The budget is spent on directory entries, not on files: one sweep may look at this many
    // names and no more, which is what keeps it off a hot path whatever the directory holds.
    for entry in entries.flatten().take(budget) {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let Ok(modified) = meta.modified() else {
            continue;
        };
        let mtime = modified
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if mtime > floor {
            // A concurrent writer may still own this file.
            continue;
        }
        match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
            "tmp" => {
                if now.saturating_sub(mtime) > 600 && fs::remove_file(&path).is_ok() {
                    removed += 1;
                }
            }
            "json" => {
                let Ok(body) = fs::read_to_string(&path) else {
                    continue;
                };
                let dead = match decode(&body) {
                    None => true,
                    Some(entry) => {
                        let effective = entry.ttl.unwrap_or(TTL_SECONDS);
                        now < entry.created || now - entry.created >= effective
                    }
                };
                if dead && fs::remove_file(&path).is_ok() {
                    removed += 1;
                }
            }
            _ => continue,
        }
    }
    removed
}

// ------------------------------------------------------------------ the file body

fn encode(entry: &Entry) -> String {
    let mut doc = Map::new();
    doc.insert("created".into(), Value::from(entry.created));
    doc.insert("limit".into(), Value::from(entry.limit as u64));
    if let Some(note) = &entry.note {
        doc.insert("note".into(), Value::String(note.clone()));
    }
    // Only a writer that claimed a lifetime says so, which keeps every file written before the
    // field existed byte for byte what it was.
    if let Some(ttl) = entry.ttl {
        doc.insert("ttl".into(), Value::from(ttl));
    }
    doc.insert(
        "rows".into(),
        Value::Array(entry.rows.iter().map(row_value).collect()),
    );
    Value::Object(doc).to_string()
}

fn row_value(row: &Row) -> Value {
    let mut m = Map::new();
    m.insert("title".into(), Value::String(row.title.clone()));
    m.insert("url".into(), Value::String(row.url.clone()));
    m.insert("snippet".into(), Value::String(row.snippet.clone()));
    m.insert(
        "engines".into(),
        Value::Array(row.engines.iter().cloned().map(Value::String).collect()),
    );
    if let Some(p) = &row.published {
        if !p.is_empty() {
            m.insert("published".into(), Value::String(p.clone()));
        }
    }
    Value::Object(m)
}

fn decode(body: &str) -> Option<Entry> {
    let doc: Value = serde_json::from_str(body).ok()?;
    let created = doc.get("created")?.as_u64()?;
    let limit = doc.get("limit")?.as_u64()? as usize;
    let rows = doc.get("rows")?.as_array()?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let url = r.get("url").and_then(Value::as_str).unwrap_or("");
        if url.is_empty() {
            continue;
        }
        let mut row = Row::raw(
            r.get("title").and_then(Value::as_str).unwrap_or(""),
            url,
            r.get("snippet").and_then(Value::as_str).unwrap_or(""),
        );
        row.published = r
            .get("published")
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty())
            .map(str::to_string);
        row.engines = r
            .get("engines")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .filter(|e| !e.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        out.push(row);
    }
    let note = doc
        .get("note")
        .and_then(Value::as_str)
        .filter(|n| !n.is_empty())
        .map(str::to_string);
    Some(Entry {
        created,
        limit,
        rows: out,
        note,
        ttl: doc.get("ttl").and_then(Value::as_u64),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A scratch directory under the system temp dir, never under `$HOME`: the suite must not
    /// touch the caller's own cache, and it must not depend on it either.
    fn scratch(tag: &str) -> PathBuf {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "wsc-cache-{}-{}-{}",
            std::process::id(),
            tag,
            n
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn key<'a>(query: &'a str) -> Key<'a> {
        Key {
            source: "web",
            category: "",
            broad: false,
            deep: false,
            query,
        }
    }

    fn rows() -> Vec<Row> {
        vec![
            Row::raw("Migrations", "https://docs.example.org/migrations/", "squash")
                .with_engines(vec!["brave".into(), "bing".into()]),
            Row::dated("Dated", "https://example.net/d", "s", "2026-11-14"),
        ]
    }

    #[test]
    fn a_saved_answer_is_read_back_intact() {
        let dir = scratch("hit");
        let k = key("django migrations squash");
        assert!(get(&dir, &k, 8).is_none(), "an empty cache answered");
        put(&dir, &k, &Entry::new(8, rows(), None));
        let hit = get(&dir, &k, 8).expect("the entry just written was missed");
        assert_eq!(hit.rows, rows());
        assert_eq!(hit.limit, 8);
        assert!(hit.note.is_none());
        // the note is part of the answer, so it survives the round trip
        put(&dir, &k, &Entry::new(8, rows(), Some("github rate limit remaining: 9".into())));
        assert_eq!(
            get(&dir, &k, 8).unwrap().note.as_deref(),
            Some("github rate limit remaining: 9")
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_entry_expires_and_the_expired_file_is_removed() {
        let dir = scratch("ttl");
        let k = key("asyncio cancellation");
        put_at(&dir, &k, &Entry::new(5, rows(), None), 1_000);
        let file = path(&dir, &k);
        assert!(file.exists());
        // one second before the deadline is still an answer
        assert!(get_at(&dir, &k, 5, 1_000 + TTL_SECONDS - 1).is_some());
        assert!(file.exists());
        // at the deadline it is stale, and the stale file does not stay behind
        assert!(get_at(&dir, &k, 5, 1_000 + TTL_SECONDS).is_none());
        assert!(!file.exists(), "an expired entry was left on disk");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_deeper_request_is_not_answered_by_a_shallow_entry() {
        let dir = scratch("depth");
        let k = key("nginx proxy_pass");
        put(&dir, &k, &Entry::new(3, rows(), None));
        assert!(get(&dir, &k, 3).is_some());
        assert!(
            get(&dir, &k, 8).is_none(),
            "a three-row answer was served for a request of eight"
        );
        // the other direction is a cut, not a miss
        put(&dir, &k, &Entry::new(8, rows(), None));
        let hit = get(&dir, &k, 1).expect("a deeper entry is an answer");
        assert_eq!(hit.rows.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_deep_answer_never_answers_the_plain_question() {
        let dir = scratch("deep");
        let plain = key("sqlite vs duckdb analytics");
        let deep = Key { deep: true, ..plain };
        put(&dir, &deep, &Entry::new(8, rows(), None));
        assert!(
            get(&dir, &plain, 8).is_none(),
            "a multi-angle entry answered the plain question"
        );
        assert!(get(&dir, &deep, 8).is_some(), "the deep entry was missed");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_corrupt_file_is_a_miss_and_is_cleared() {
        let dir = scratch("corrupt");
        let k = key("set -euo pipefail");
        let file = path(&dir, &k);
        fs::write(&file, "{not json at all").unwrap();
        assert!(get(&dir, &k, 8).is_none(), "a corrupt entry answered");
        assert!(!file.exists(), "a corrupt entry was left on disk");
        // and the cache still works afterwards
        put(&dir, &k, &Entry::new(8, rows(), None));
        assert!(get(&dir, &k, 8).is_some());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_filename_is_a_hash_and_carries_no_query_words() {
        let dir = scratch("name");
        let k = key("bash set -euo pipefail");
        let name = path(&dir, &k)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        assert!(
            name.strip_suffix(".json")
                .is_some_and(|stem| stem.len() == 16 && stem.chars().all(|c| c.is_ascii_hexdigit())),
            "the file name is not 16 hex digits: {:?}",
            name
        );
        for word in ["bash", "set", "euo", "pipefail"] {
            assert!(!name.contains(word), "{:?} leaked into {:?}", word, name);
        }
        // the same question is the same file, and the flag is part of the question
        assert_eq!(hash(&k), hash(&key("bash set -euo pipefail")));
        assert_ne!(hash(&k), hash(&key("bash set -e pipefail")));
        let broad = Key {
            broad: true,
            ..k
        };
        assert_ne!(hash(&k), hash(&broad));
        let other_source = Key {
            source: "mdn",
            ..k
        };
        assert_ne!(hash(&k), hash(&other_source));
        // a deep answer is a different answer to the same words, so it is a different file
        let deep = Key { deep: true, ..k };
        assert_ne!(hash(&k), hash(&deep));
        let broad_deep = Key { broad: true, deep: true, ..k };
        assert_ne!(hash(&broad), hash(&broad_deep));
        assert_eq!(hash(&deep), hash(&Key { deep: true, ..k }));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_bypassed_cache_does_not_answer() {
        let dir = scratch("bypass");
        let k = key("bash set -euo pipefail");
        put(&dir, &k, &Entry::new(8, rows(), None));
        // The gate every caller reads before the lookup: the flag, or the environment switch.
        let read = |no_cache: bool, env_value: Option<&str>| -> Option<Entry> {
            if off_flag(no_cache, env_value) {
                None
            } else {
                get(&dir, &k, 8)
            }
        };
        assert!(read(false, None).is_some(), "the entry was not there to hit");
        assert!(read(true, None).is_none(), "--no-cache read the entry");
        assert!(read(false, Some("1")).is_none(), "WSC_NO_CACHE=1 read the entry");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_file_body_does_not_carry_the_query_either() {
        let dir = scratch("body");
        let k = key("very private question");
        put(&dir, &k, &Entry::new(8, rows(), None));
        let body = fs::read_to_string(path(&dir, &k)).unwrap();
        assert!(!body.contains("private"), "the query reached the file body");
        assert!(body.contains("docs.example.org"), "the rows did not");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_directory_prefers_its_override_then_xdg_then_home() {
        assert_eq!(
            dir_from(Some("/tmp/scratch"), Some("/xdg"), Some("/home/u")),
            PathBuf::from("/tmp/scratch")
        );
        assert_eq!(
            dir_from(None, Some("/xdg"), Some("/home/u")),
            PathBuf::from("/xdg/web/cache")
        );
        assert_eq!(
            dir_from(None, None, Some("/home/u")),
            PathBuf::from("/home/u/.cache/web/cache")
        );
        // an empty variable is not a path
        assert_eq!(
            dir_from(Some("  "), None, Some("/home/u")),
            PathBuf::from("/home/u/.cache/web/cache")
        );
    }

    #[test]
    fn the_bypass_is_the_flag_or_a_truthy_switch() {
        assert!(off_flag(true, None));
        for on in ["1", "true", "YES", " on "] {
            assert!(off_flag(false, Some(on)), "{:?} did not switch it off", on);
        }
        for off_value in [None, Some(""), Some("0"), Some("false"), Some("no")] {
            assert!(!off_flag(false, off_value), "{:?} switched it off", off_value);
        }
    }

    // ---------------------------------------------------------- lifetimes and collection

    /// Write an entry straight to its file, so a test can place `created` and the lifetime
    /// without going through the writer (which sweeps on its own schedule).
    fn write_entry(dir: &Path, k: &Key, created: u64, ttl: Option<u64>) {
        let mut entry = Entry::new(5, rows(), None);
        entry.created = created;
        entry.ttl = ttl;
        fs::write(path(dir, k), encode(&entry)).unwrap();
    }

    #[test]
    fn news_and_man_pages_get_different_lifetimes() {
        // A manual page is the same text next month; a press release is not the same text at all.
        assert_eq!(ttl_for("man", ""), 604_800);
        assert_eq!(ttl_for("mdn", ""), 604_800);
        assert_eq!(ttl_for("web", "news"), 300);
        assert_eq!(ttl_for("googlenews", ""), 300);
        assert_eq!(ttl_for("bbc", ""), 300);
        assert_eq!(ttl_for("wikipedia", ""), 86_400);
        assert_eq!(ttl_for("arxiv", ""), 86_400);
        // the open web keeps the twenty minutes the module was built on
        assert_eq!(ttl_for("web", ""), TTL_SECONDS);
        // the category is spelled by a caller, not by us
        assert_eq!(ttl_for("web", "NEWS"), 300);
    }

    #[test]
    fn an_explicit_ttl_outranks_the_table() {
        assert_eq!(ttl_env(Some("60")), Some(60));
        assert_eq!(ttl_env(Some(" 90 ")), Some(90));
        assert_eq!(ttl_env(Some("  ")), None, "an empty value was a lifetime");
        assert_eq!(ttl_env(Some("abc")), None, "a word was a lifetime");
        assert_eq!(ttl_env(Some("-5")), None, "a negative value was a lifetime");
        assert_eq!(ttl_env(None), None);
        // the floor and the ceiling are the same rule, applied by the same function
        assert_eq!(ttl_env(Some("10")), Some(30));
        assert_eq!(clamp_ttl(10), MIN_TTL_SECONDS);
        assert_eq!(clamp_ttl(u64::MAX), MAX_TTL_SECONDS);
        // flag, then environment, then the table
        assert_eq!(resolve_ttl(Some(120), Some("60"), "man", ""), 120);
        assert_eq!(resolve_ttl(None, Some("60"), "man", ""), 60);
        assert_eq!(resolve_ttl(None, None, "man", ""), 604_800);
        assert_eq!(resolve_ttl(Some(5), None, "web", ""), 30);
    }

    #[test]
    fn the_writer_ttl_expires_the_entry_not_the_reader_ttl() {
        let dir = scratch("writer-ttl");
        let k = key("funding round this hour");
        put_with(&dir, &k, &Entry::new(5, rows(), None), 1_000, Some(60));
        assert!(get_with(&dir, &k, 5, 1_000 + 59, TTL_SECONDS).is_some());
        assert!(
            get_with(&dir, &k, 5, 1_000 + 120, TTL_SECONDS).is_none(),
            "the reader's 1200 s outlived the writer's 60 s"
        );
        assert!(!path(&dir, &k).exists(), "an expired entry was left on disk");
        // and the other direction: the writer's week is not cut to the reader's twenty minutes
        put_with(&dir, &k, &Entry::new(5, rows(), None), 1_000, Some(604_800));
        assert!(get_with(&dir, &k, 5, 1_000 + 100_000, TTL_SECONDS).is_some());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_entry_without_a_ttl_field_still_lives_1200_seconds() {
        let dir = scratch("no-ttl");
        let k = key("written by an older binary");
        let file = path(&dir, &k);
        fs::write(&file, r#"{"created":1000,"limit":5,"rows":[]}"#).unwrap();
        assert!(get_at(&dir, &k, 5, 1_000 + TTL_SECONDS - 1).is_some());
        assert!(
            get_at(&dir, &k, 5, 1_000 + TTL_SECONDS).is_none(),
            "a file with no lifetime claimed outlived the old twenty minutes"
        );
        assert!(!file.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_sweep_removes_only_expired_files() {
        let dir = scratch("sweep");
        // `now` ahead of the real clock, so the concurrent-writer guard (which reads mtime) sees
        // files that were written long ago and is willing to look at them at all.
        let now = now_secs() + 3_600;
        let fresh = key("fresh question");
        let stale = key("stale question");
        write_entry(&dir, &fresh, now, None);
        write_entry(&dir, &stale, now - 2_000, None);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        assert_eq!(sweep(&dir, now, 512), 1, "the sweep removed the wrong number");
        assert!(path(&dir, &fresh).exists(), "a live entry was swept");
        assert!(!path(&dir, &stale).exists(), "an expired entry survived the sweep");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_sweep_respects_its_budget() {
        let dir = scratch("sweep-budget");
        let now = now_secs() + 3_600;
        // Six hundred files, half of them long dead: a sweep that ignored its budget would clear
        // three hundred of them in one go and turn a write into a filesystem walk.
        for i in 0..600u64 {
            let mut entry = Entry::new(5, rows(), None);
            entry.created = if i & 1 == 0 { now - 10_000 } else { now };
            fs::write(dir.join(format!("f{:04}.json", i)), encode(&entry)).unwrap();
        }
        let removed = sweep(&dir, now, 8);
        assert!(removed <= 8, "the sweep removed {} files on a budget of 8", removed);
        assert!(fs::read_dir(&dir).unwrap().count() >= 592, "the sweep cleared the directory");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_clock_that_jumps_backwards_still_expires() {
        let dir = scratch("backwards-clock");
        let k = key("written in a future that no longer exists");
        // The clock said 5000 when this was written, then someone corrected it to 1000. The file
        // is now from the future: no subtraction can say how old it is, so it cannot answer.
        put_at(&dir, &k, &Entry::new(5, rows(), None), 5_000);
        assert!(
            get_at(&dir, &k, 5, 1_000).is_none(),
            "an entry from the future answered a question asked after the jump"
        );
        assert!(!path(&dir, &k).exists(), "the impossible entry was left on disk");
        let _ = fs::remove_dir_all(&dir);
    }
}

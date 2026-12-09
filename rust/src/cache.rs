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

use serde_json::{Map, Value};

use crate::row::Row;

/// How long an answer is served from disk. Long enough for a burst, short enough that a reader
/// who asks again after lunch sees today's web.
pub const TTL_SECONDS: u64 = 1200;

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

/// One cached answer: when it was written, how deep it was fetched, its rows, and the one footer
/// the answer carried (the GitHub rate-limit line, when a broad answer asked GitHub).
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub created: u64,
    pub limit: usize,
    pub rows: Vec<Row>,
    pub note: Option<String>,
}

impl Entry {
    /// A fresh entry; [`put`] stamps `created` when it writes.
    pub fn new(limit: usize, rows: Vec<Row>, note: Option<String>) -> Entry {
        Entry {
            created: 0,
            limit,
            rows,
            note,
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
/// FNV-1a over the five fields, each followed by a separator that is not a printable character,
/// so `("ab", "c")` and `("a", "bc")` cannot land on the same digest by construction.
pub fn hash(key: &Key) -> String {
    let mut state = FNV_OFFSET;
    for field in [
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

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Read one answer, [`now`](now_secs) being this second.
pub fn get(dir: &Path, key: &Key, limit: usize) -> Option<Entry> {
    get_at(dir, key, limit, now_secs())
}

/// Read one answer as of `now`. An entry older than [`TTL_SECONDS`] is removed and missed, and so
/// is one that cannot be parsed: neither could ever answer, and leaving them on disk only makes
/// the next read pay for them.
///
/// A hit also has to be at least as deep as the request: an answer fetched for `--limit 3` is not
/// an answer for `--limit 8`, and serving it would report a thin web that is only a small file.
pub fn get_at(dir: &Path, key: &Key, limit: usize, now: u64) -> Option<Entry> {
    let path = path(dir, key);
    let body = fs::read_to_string(&path).ok()?;
    let Some(mut entry) = decode(&body) else {
        let _ = fs::remove_file(&path);
        return None;
    };
    if now.saturating_sub(entry.created) >= TTL_SECONDS {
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

/// Write one answer as of `now`, through a temporary file and a rename, so a reader never sees
/// half a file: the rename is the moment the entry exists.
pub fn put_at(dir: &Path, key: &Key, entry: &Entry, now: u64) {
    let mut stamped = entry.clone();
    stamped.created = now;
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
    }
}

// ------------------------------------------------------------------ the file body

fn encode(entry: &Entry) -> String {
    let mut doc = Map::new();
    doc.insert("created".into(), Value::from(entry.created));
    doc.insert("limit".into(), Value::from(entry.limit as u64));
    if let Some(note) = &entry.note {
        doc.insert("note".into(), Value::String(note.clone()));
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
}

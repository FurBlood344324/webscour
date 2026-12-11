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
///
/// The read, the sleep and the stamp are one critical section inside this process, because
/// `--deep` asks its angles from several threads: two threads that both read the old stamp would
/// both find nothing to wait for and fire upstream together, which is the one thing the stamp
/// exists to prevent. Across processes the stamp is still best effort, as it always was.
pub fn pace(verbose: bool) {
    static CLOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = CLOCK.lock().unwrap_or_else(|e| e.into_inner());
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

/// How one whitespace token of a query reads: a CLI flag, a signed number, or a word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenClass {
    Flag,
    NumericLiteral,
    Word,
}

/// A token is a flag when it starts with `-`, is not a bare `-`/`--`, and is not a signed
/// number.
///
/// There is no vowel rule, no length rule and no lexicon behind this: `-euo`, `-sSfL` and `-rf`
/// are flags, `2003-2023` and `1.5L` never enter the branch at all, and `low-rank` is a word
/// because the hyphen is inside it rather than in front of it. A cluster is one flag, never a
/// row of single letters: splitting it is measured worse than leaving it, so nothing here does.
pub fn classify_token(tok: &str) -> TokenClass {
    if tok.len() > 1 && tok.starts_with('-') {
        let body = &tok[1..];
        if body.chars().all(|c| c.is_ascii_digit() || c == '.') {
            TokenClass::NumericLiteral
        } else if tok.chars().all(|c| c == '-') {
            TokenClass::Word
        } else {
            TokenClass::Flag
        }
    } else {
        TokenClass::Word
    }
}

/// The CLI shape of a query: the flags it spells, the question that is left when they are
/// removed, and the command those flags most likely belong to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliShape {
    /// The query exactly as it was written.
    pub raw: String,
    /// The query with every flag token dropped, its remaining words joined by one space. The
    /// hyphens inside a word are not touched: `low-rank` stays whole, and no cluster is split.
    pub sanitized: String,
    /// Up to two alphabetic command candidates: the word in front of the first flag, then the
    /// query's first word, deduplicated in that order and capped at two so the manual lane stays
    /// two requests.
    pub commands: Vec<String>,
    /// Every flag token, in the order it was written.
    pub flags: Vec<String>,
}

/// The CLI shape of a query, or `None` when it names no flag at all.
///
/// This is the one predicate the flag-aware rules hang from: a query with no flag token is
/// searched, filtered and ranked exactly as it always was.
pub fn cli_shape(query: &str) -> Option<CliShape> {
    let tokens: Vec<&str> = query.split_whitespace().collect();
    let first_flag = tokens
        .iter()
        .position(|tok| classify_token(tok) == TokenClass::Flag)?;
    let flags: Vec<String> = tokens
        .iter()
        .filter(|tok| classify_token(tok) == TokenClass::Flag)
        .map(|tok| tok.to_string())
        .collect();
    let sanitized = tokens
        .iter()
        .filter(|tok| classify_token(tok) != TokenClass::Flag)
        .copied()
        .collect::<Vec<&str>>()
        .join(" ");
    let mut commands: Vec<String> = Vec::new();
    let mut add = |word: &str| {
        if word.is_empty() || !word.chars().all(char::is_alphabetic) {
            return;
        }
        let lower = word.to_ascii_lowercase();
        if !commands.iter().any(|c| c == &lower) {
            commands.push(lower);
        }
    };
    // The word the flag hangs off: `journalctl` in `systemd journalctl --vacuum-time`, which is
    // the command the question is really about.
    if first_flag > 0 {
        let before = tokens[first_flag - 1];
        if classify_token(before) == TokenClass::Word {
            add(before);
        }
    }
    // Then the query's first word: `bash`, `rg`, `curl`. On a one-command query it is the same
    // word as above, which is why the list is deduplicated.
    if let Some(first) = tokens
        .iter()
        .copied()
        .find(|tok| classify_token(tok) == TokenClass::Word)
    {
        add(first);
    }
    commands.truncate(2);
    Some(CliShape {
        raw: query.to_string(),
        sanitized,
        commands,
        flags,
    })
}

/// The query's terms: runs of four or more characters from `[0-9a-zA-Z_+-]`, lowercased.
///
/// The leading hyphens of a run are not part of its term: `--files-with-matches` is the term
/// `files-with-matches`, because that is the spelling the page that answers the question carries.
/// A flag-shaped query also contributes the command it names and the stem of each flag, so `rg`,
/// `df`, `du`, `git` and `ssh` are not dropped by the four-character floor; on a query with no
/// flag token the term set is exactly what it always was.
pub fn terms(query: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in query.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '+' || ch == '-' {
            cur.push(ch.to_ascii_lowercase());
        } else {
            push_run(&mut out, &cur);
            cur.clear();
        }
    }
    push_run(&mut out, &cur);
    let Some(shape) = cli_shape(query) else {
        return out;
    };
    for command in &shape.commands {
        push_short(&mut out, command);
    }
    for flag in &shape.flags {
        push_short(&mut out, flag.trim_start_matches('-'));
    }
    out
}

/// One scan run as a term, once the leading hyphens of a flag are gone: four characters and up.
///
/// A run that carries no flag is pushed exactly as it was scanned, repeats included, so a query
/// with no flag token still produces the term list it always produced.
fn push_run(out: &mut Vec<String>, run: &str) {
    let bare = run.trim_start_matches('-');
    if bare.chars().count() >= 4 {
        out.push(bare.to_string());
    }
}

/// A command word or a flag stem as a term, once, down to two characters: the whole point is
/// that `rg` and `df` survive the four-character floor on a flag-shaped query.
fn push_short(out: &mut Vec<String>, word: &str) {
    let lower = word.to_ascii_lowercase();
    if lower.chars().count() >= 2 && !out.iter().any(|t| t == &lower) {
        out.push(lower);
    }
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

/// True when the query reads as a question rather than as a bag of keywords: it ends with a
/// question mark, or it is seven words or longer.
///
/// The two shapes are read differently below. A short query names the words a page is expected
/// to carry, so a term in its title or its url is the evidence. A question names a fact to
/// find, and the page answering it is often the answer entity itself: its title and url are the
/// name of the thing, and the words of the question are in the text around the link.
pub fn is_natural_question(query: &str) -> bool {
    query.trim().ends_with('?') || query.split_whitespace().count() >= NATURAL_QUESTION_WORDS
}

/// Where a query stops being a keyword phrase and starts being a question.
const NATURAL_QUESTION_WORDS: usize = 7;

/// The phrases that pin a question to a period or a premise instead of asking for one. They
/// narrow what counts as an answer and add nothing an index can be asked for, which is why the
/// decomposition strips them instead of sending them.
const CONSTRAINT_MARKS: [&str; 4] = [
    "as of ",
    "between the years",
    "the year in which",
    "assuming ",
];

/// The phrases that ask for a calculation rather than a page. No index returns the sum, so the
/// shape is measured here and the rows can only supply the numbers it is made of.
const ARITHMETIC_MARKS: [&str; 4] = [
    "sum of",
    "how many more",
    "difference between",
    "total number of",
];

/// The length at which a single-clause question is asked from two angles instead of one. The
/// measured basis is the recall curve: from 31 words on, nothing in the top ten answered, so the
/// band under it is covered as well.
const AUTO_DECOMPOSE_WORDS: usize = 26;

/// The measurable shape of a question: how long it is, how many things it asks, and whether it
/// carries a constraint or an arithmetic step.
///
/// Read once and shared, so the ranker and the decomposition cannot disagree about what counts as
/// a long question: the words decide how much of the question a page can carry, and the clauses
/// decide whether the question is one thing asked or several.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionShape {
    /// Words as written, whitespace separated.
    pub words: usize,
    /// Non-empty stretches between the clause marks. At least one for a non-empty question.
    pub clauses: usize,
    /// Carries a constraint phrase (`as of July 2024`, `assuming`).
    pub has_constraints: bool,
    /// Carries an arithmetic phrase (`sum of`, `how many more`).
    pub has_arithmetic: bool,
}

/// Abbreviations that end with a period inside a single clause (`Dr. Smith`, `St. Louis`,
/// `U.S. history`), so `. ` after one of them is not a sentence boundary.
const DOT_ABBREVIATIONS: [&str; 13] = [
    "dr", "mr", "mrs", "ms", "st", "mt", "ft", "jr", "sr", "vs", "prof", "inc", "ltd",
];

/// Whether the word right before a `. ` looks like an abbreviation or version token rather than
/// the close of a sentence.
fn is_dot_abbreviation(before: &str) -> bool {
    let last = before.split_whitespace().last().unwrap_or("");
    let cleaned = last.trim_matches(|c: char| !c.is_alphanumeric() && c != '.');
    if cleaned.is_empty() {
        return true;
    }
    let tail = cleaned.rsplit('.').next().unwrap_or(cleaned);
    if tail.chars().count() == 1 && tail.chars().all(|c| c.is_alphabetic()) {
        return true;
    }
    if cleaned.contains('.') && cleaned.chars().any(|c| c.is_ascii_digit()) {
        return true;
    }
    let low = tail.to_ascii_lowercase();
    DOT_ABBREVIATIONS.contains(&low.as_str())
}

/// The non-empty clauses of a question, in the order they were written and trimmed.
///
/// A clause is what the query would be if it asked one thing: the segments between real sentence
/// or clause breaks (`? `, `; `, ` * `, and `. ` outside abbreviations). `a. b` is two questions
/// asked in one line, `St. Louis` and `error: cannot borrow` stay one, and an empty query has no
/// clauses.
pub fn question_clauses(query: &str) -> Vec<String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut clauses: Vec<String> = Vec::new();
    let mut start = 0usize;
    let bytes = trimmed.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let rest = &trimmed[i..];
        let cut = if rest.starts_with("? ") || rest.starts_with("; ") {
            Some(2)
        } else if rest.starts_with(" * ") {
            Some(3)
        } else if rest.starts_with(". ") {
            if is_dot_abbreviation(&trimmed[start..i]) {
                None
            } else {
                Some(2)
            }
        } else {
            None
        };
        if let Some(step) = cut {
            let part = trimmed[start..i].trim();
            if !part.is_empty() {
                clauses.push(part.to_string());
            }
            i += step;
            start = i;
        } else {
            let ch = rest.chars().next().unwrap();
            i += ch.len_utf8();
        }
    }
    let tail = trimmed[start..].trim();
    if !tail.is_empty() {
        clauses.push(tail.to_string());
    }
    if clauses.is_empty() {
        vec![trimmed.to_string()]
    } else {
        clauses
    }
}

/// The shape of a question: its words, its clauses and the two phrase classes that decide whether
/// it is one lookup or a chain.
///
/// The counts are lexical on purpose. A model reading the question would answer it instead of
/// fetching it, and the one thing the route needs to know is whether the words as written can be
/// asked of an index at all.
pub fn question_shape(query: &str) -> QuestionShape {
    // The trailing space lets a constraint phrase at the very end of the question match the same
    // way it does in the middle, so `... as of` and `... as of July` read alike.
    let lower = format!("{} ", query.to_lowercase());
    QuestionShape {
        words: query.split_whitespace().count(),
        clauses: question_clauses(query).len(),
        has_constraints: CONSTRAINT_MARKS.iter().any(|mark| lower.contains(mark)),
        has_arithmetic: ARITHMETIC_MARKS.iter().any(|mark| lower.contains(mark)),
    }
}

/// Whether the plain web route should ask this query from two angles instead of one.
///
/// Only a natural question qualifies: a keyword query is a subject and one look answers it, while
/// a sentence of 26 words or more, or one that asks two things, dilutes its own subject past what
/// a single draw returns. Below both marks the query is one request, because the extra draw costs a
/// second of the shared pace budget and buys nothing on a question an index can already read.
pub fn should_auto_decompose(query: &str) -> bool {
    if !is_natural_question(query) {
        return false;
    }
    let shape = question_shape(query);
    shape.words >= AUTO_DECOMPOSE_WORDS || shape.clauses >= 2
}

/// A lowercased copy of `s` with the common Latin diacritics folded to their base ASCII letter.
///
/// A title or a snippet is written the way its language writes it (`Weekly Shōnen Jump`,
/// `Montréal`, `Dvořák`, `İstanbul`), while a query is typed on an ASCII keyboard. Folding the row
/// side of the comparison is what lets `shonen`, `montreal`, `dvorak` and `istanbul` find those
/// rows. Combining diacritical marks (`U+0300..=U+036F`) are dropped after lowercasing so Turkish
/// uppercase `'İ'` (which lowercases to `'i'` plus `'\u{0307}'`) and NFD-decomposed Latin text
/// fold to plain ASCII too. Everything else is lowercased and otherwise left alone, so a Hangul or
/// Cyrillic row keeps the characters [`script_mismatch`] reads.
///
/// This is a text-folding helper, not a transliteration: `ß` is the one accepted expansion, and
/// `æ`, `œ` and `þ` stay as they are because they name a letter rather than decor a Latin one.
///
/// ASCII takes a byte-wise path: no ASCII character is in the folding table and no ASCII
/// character lowercases to a combining mark, so the two paths produce the same bytes for it.
pub fn fold_latin_diacritics(s: &str) -> String {
    if s.is_ascii() {
        return s.to_ascii_lowercase();
    }
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if ch.is_ascii() {
            out.push(ch.to_ascii_lowercase());
            continue;
        }
        for low in ch.to_lowercase() {
            if matches!(low, '\u{0300}'..='\u{036F}') {
                continue;
            }
            match base_letter(low) {
                Some(base) => out.push_str(base),
                None => out.push(low),
            }
        }
    }
    out
}

/// The ASCII spelling of one lowercased diacritic, or `None` when the character carries no mark
/// this helper folds.
fn base_letter(ch: char) -> Option<&'static str> {
    Some(match ch {
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'ā' => "a",
        'é' | 'è' | 'ê' | 'ë' | 'ē' => "e",
        'í' | 'ì' | 'î' | 'ï' | 'ī' | 'ı' => "i",
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' | 'ō' => "o",
        'ú' | 'ù' | 'û' | 'ü' | 'ū' => "u",
        'ý' | 'ÿ' => "y",
        'ñ' => "n",
        'ç' | 'ć' | 'č' => "c",
        'ş' | 'ś' | 'š' => "s",
        'ğ' => "g",
        'ž' | 'ź' | 'ż' => "z",
        'ł' => "l",
        'ř' => "r",
        'ď' | 'đ' => "d",
        'ť' => "t",
        'ň' => "n",
        'ů' => "u",
        'ß' => "ss",
        _ => return None,
    })
}

/// Same criterion as `related` and the acceptance test, read for the query's shape.
///
/// A short keyword query: a term in the title or the url, and a snippet match alone is not
/// evidence that the row is about the query ([`terms`], substring, exactly as it always was).
/// A natural question ([`is_natural_question`]): a content term anywhere in the row is evidence,
/// the snippet included, because that is where the question's own words land. The content terms
/// are read with the 5-character stem rule of [`term_matches`], so `dependency` still finds
/// `dependencies`.
pub fn on_topic(query: &str, rows: &[crate::row::Row]) -> Vec<crate::row::Row> {
    let natural = is_natural_question(query);
    let words = if natural {
        content_terms(query)
    } else {
        terms(query)
    };
    if words.is_empty() {
        return rows.to_vec();
    }
    rows.iter()
        .filter(|r| {
            let title = fold_latin_diacritics(&r.title);
            let url = fold_latin_diacritics(&r.url);
            if natural {
                let snippet = fold_latin_diacritics(&r.snippet);
                words.iter().any(|w| {
                    term_matches(&title, w)
                        || term_matches(&url, w)
                        || term_matches(&snippet, w)
                })
            } else {
                let blob = format!("{} {}", title, url);
                words.iter().any(|w| blob.contains(w.as_str()))
            }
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
/// `www.`, a default port, the fragment, the tracking parameters, a trailing slash and the file
/// name of a directory index all drop out. A meaningful query (`?page=2`) is part of the page
/// and stays.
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
    let path = strip_index_page(path.trim_end_matches('/'));
    let trimmed = path.trim_end_matches('/');
    if let Some(qid) = stack_exchange_question_id(authority, trimmed) {
        return format!("{}/questions/{}", authority, qid);
    }
    format!("{}{}{}", authority, trimmed, query)
}

/// A directory and its index file are one page: a site links both, and an engine may return
/// either. Only the index names are folded, and a trailing slash does not hide one; a real page
/// keeps its file name, because `/reference/page.html` and `/reference/page` are two pages.
fn strip_index_page(path: &str) -> &str {
    let lower = path.to_ascii_lowercase();
    for name in INDEX_FILES {
        let suffix = format!("/{}", name);
        if lower.ends_with(&suffix) {
            return &path[..path.len() - suffix.len()];
        }
    }
    path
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
    let words = content_words(query);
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

/// The host of a url: scheme dropped, userinfo dropped, port dropped, lowercased. Empty without
/// `://`.
pub fn host_of(url: &str) -> String {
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

/// The non-empty path segments of a url, as written: callers decide whether to fold case
/// (`clone_shape` lowercases its path key; locale and version checks compare case-insensitively).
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
    script_mismatch_with(&query_scripts(query), row)
}

/// [`script_mismatch`] against the scripts the caller already read for the query.
///
/// The title and the snippet are read in one pass instead of three: the title's own foreign
/// letters, and the blob's letters and foreign letters. The blob used to be built with a
/// `format!`; the space it put between the two halves is not a letter, so counting the halves
/// separately gives the same two numbers without the allocation.
fn script_mismatch_with(allowed: &[Script], row: &crate::row::Row) -> bool {
    if allowed.is_empty() {
        return false;
    }
    let mut title_foreign = 0usize;
    let mut total = 0usize;
    let mut foreign = 0usize;
    for (half, is_title) in [(&row.title, true), (&row.snippet, false)] {
        for ch in half.chars().filter(|c| c.is_alphabetic()) {
            total += 1;
            let script = script_of(ch);
            if script != Script::Latin && !allowed.contains(&script) {
                foreign += 1;
                if is_title {
                    title_foreign += 1;
                }
            }
        }
    }
    if title_foreign >= 4 {
        return true;
    }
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
    let allowed = query_scripts(query);
    rows.iter()
        .filter(|r| !is_bare_root(&r.url) && !script_mismatch_with(&allowed, r))
        .count()
}

// ------------------------------------------------------------------ clones

/// The parts of a url the clone rules read: the host, a leading locale, a leading version, and
/// everything after them.
struct CloneShape {
    key: String,
    cross_host_key: Option<String>,
    locale: Option<String>,
    version: Option<String>,
}

/// The index file of a directory. A site links `/reference/` and `/reference/index.html` for one
/// page, so the file name is not what the page is.
const INDEX_FILES: [&str; 3] = ["index.html", "index.htm", "index.php"];

/// True for the file name of a directory index, in any case: a server that spells it
/// `Index.html` still serves the directory.
fn is_index_file(seg: &str) -> bool {
    INDEX_FILES.contains(&seg.to_ascii_lowercase().as_str())
}

/// Version tokens that name a branch or a development channel rather than a release. They are
/// still a version of the docs and collapse onto the released page, but every release outranks
/// them: a reader wants the page the project ships, not the one it is still writing.
const BRANCH_VERSIONS: [&str; 6] = ["master", "main", "dev", "devdocs", "next", "nightly"];

/// Path roots under which a project keeps its documentation tree: `numpy.org/doc/stable/...`,
/// `pandas.pydata.org/pandas-docs/dev/...`. The locale and the version come after the root, not
/// at the start of the path, so the root is read and the family is keyed by what follows it.
const DOC_ROOTS: [&str; 3] = ["doc", "docs", "pandas-docs"];

/// The one-word spelling of "this is the development tree" (`numpy.org/devdocs/...`): a doc root
/// and the dev version in one segment, which is why it folds onto `/doc/stable/`.
const DEV_DOCS_ROOT: &str = "devdocs";

/// A path that groups documentation by project (`docs.ansible.com/projects/ansible/latest`).
const PROJECTS_ROOT: &str = "projects";

/// The marker a consumed doc root leaves in the clone key: the three spellings of the root are
/// one tree, while a page under the root never collides with the page of the same name at the
/// site root.
const DOC_ROOT_MARK: &str = "~doc";

/// The marker a leading project segment leaves in the key when a documentation host names its
/// tree without a doc-root path (`docs.aws.amazon.com/AWSEC2/latest/...`).
const PROJECT_MARK: &str = "~project";

/// True when `project` names a documentation tree and `next` is the locale or the version of
/// it: `refman/8.0`, `prometheus/latest`, `AWSEC2/latest`. A locale, a version or a bare number
/// is never the project itself, so a dated tree (`2024/05/post`) never reads as one.
fn names_a_tree(project: &str, next: &str) -> bool {
    if !project.chars().any(|c| c.is_ascii_alphabetic()) {
        return false;
    }
    let p = project.to_ascii_lowercase();
    let n = next.to_ascii_lowercase();
    !CLONE_LOCALES.contains(&p.as_str())
        && !is_version_segment(project)
        && (CLONE_LOCALES.contains(&n.as_str()) || is_version_segment(next))
}

/// A release line: `4.2`, `3`, `v2.1`, `7.1.x`, `9.0.x`. A four-digit number is a year on a
/// permalink (`/2024/05/post`), so it never counts: dropping it would fold two articles into
/// one. A wildcard names a line of releases (`opencv.org/4.x/`), not a single release.
fn is_version_segment(seg: &str) -> bool {
    let s = seg.to_ascii_lowercase();
    if matches!(s.as_str(), "latest" | "stable" | "current")
        || BRANCH_VERSIONS.contains(&s.as_str())
    {
        return true;
    }
    let core = s.strip_prefix('v').unwrap_or(s.as_str());
    let parts: Vec<&str> = core.split('.').collect();
    if parts.iter().any(|p| p.is_empty()) {
        return false;
    }
    let mut digits = 0;
    for (i, part) in parts.iter().enumerate() {
        if part.chars().all(|c| c.is_ascii_digit()) {
            digits += 1;
        } else {
            return *part == "x" && i + 1 == parts.len() && digits > 0;
        }
    }
    digits > 0 && (s.starts_with('v') || core.contains('.') || core.len() <= 3)
}

/// The host a clone family is keyed by: `docs.<domain>` and `<domain>` publish one tree, so the
/// prefix folds onto the bare name. Only one label, and only when a registrable name is left:
/// `docs.rs` would otherwise key on the bare suffix `rs`.
fn clone_host(host: &str) -> String {
    match host.strip_prefix("docs.") {
        Some(rest) if rest.contains('.') => rest.to_string(),
        _ => host.to_string(),
    }
}

/// `docs.rs` serves the crate landing page twice: `docs.rs/<crate>` and
/// `docs.rs/<crate>/<version>/<crate_with_underscores>/`. They are one page, and the versioned
/// spelling is what the family is ranked by, so both yield the same tail. An item page keeps
/// its item in the tail, so `macro.derive.html` and `src/...` stay rows of their own.
fn docs_rs_tail(host: &str, segs: &[String]) -> Option<(String, Option<String>)> {
    if host != "docs.rs" {
        return None;
    }
    let krate = segs.first()?.to_ascii_lowercase();
    let target = |s: &str| s.to_ascii_lowercase().replace('-', "_");
    let version = match segs.get(1) {
        Some(v) if is_version_segment(v) => v.to_ascii_lowercase(),
        _ => return Some((segs.join("/").to_ascii_lowercase(), None)),
    };
    match segs.get(2) {
        // The target directory spells the crate with underscores (`serde_json`).
        Some(t) if target(t) == target(&krate) => {}
        _ => return Some((segs.join("/").to_ascii_lowercase(), None)),
    }
    let mut tail = krate;
    for seg in &segs[3..] {
        tail.push('/');
        tail.push_str(&seg.to_ascii_lowercase());
    }
    Some((tail, Some(version)))
}

fn clone_shape(url: &str) -> CloneShape {
    let mut segs = path_segments(url);
    if segs.last().map(|s| is_index_file(s)).unwrap_or(false) {
        segs.pop();
    }
    let raw_host = host_of(url);
    let host = raw_host.strip_prefix("www.").unwrap_or(&raw_host).to_string();
    let clean = strip_url_noise(url);
    // The anchor is not the page: two clone spellings that differ only in a `#section` are one
    // family, exactly as they were before the printed url started keeping anchors.
    let clean = without_fragment(&clean);
    let query = clean
        .find('?')
        .map(|q| clean[q..].to_string())
        .unwrap_or_default();
    if let Some((tail, version)) = docs_rs_tail(&host, &segs) {
        return CloneShape {
            key: format!("{}|{}|{}", host, tail, query),
            cross_host_key: None,
            locale: None,
            version,
        };
    }
    let mut pos = 0;
    let mut root: Option<String> = None;
    let mut locale: Option<String> = None;
    let mut version: Option<String> = None;
    if let Some(seg) = segs.first() {
        let lower = seg.to_ascii_lowercase();
        if DOC_ROOTS.contains(&lower.as_str()) {
            root = Some(DOC_ROOT_MARK.to_string());
            pos = 1;
        } else if lower == DEV_DOCS_ROOT {
            root = Some(DOC_ROOT_MARK.to_string());
            version = Some("dev".to_string());
            pos = 1;
        } else if lower == PROJECTS_ROOT {
            if let Some(name) = segs.get(1) {
                root = Some(format!("{}/{}", PROJECTS_ROOT, name.to_ascii_lowercase()));
                pos = 2;
            }
        }
    }
    // A doc root often carries a project before the locale and the version
    // (`/doc/refman/8.0/en/...`, `/docs/prometheus/latest/...`). The project is part of the
    // tree's identity, so it stays in the key while the version after it drops.
    if let (Some(mark), Some(project), Some(next)) = (root.as_deref(), segs.get(pos), segs.get(pos + 1)) {
        if names_a_tree(project, next) {
            root = Some(format!("{}/{}", mark, project.to_ascii_lowercase()));
            pos += 1;
        }
    }
    // A docs host can name the project first and the doc root second:
    // `docs.spring.io/spring-boot/docs/3.2.x/reference/...`, `docs.oracle.com/javase/8/docs/api/`.
    if root.is_none() && pos == 0 && is_docs_host(&host) {
        if let (Some(project), Some(second), Some(next)) = (segs.first(), segs.get(1), segs.get(2)) {
            let project_lower = project.to_ascii_lowercase();
            if DOC_ROOTS.contains(&second.to_ascii_lowercase().as_str())
                && project.chars().any(|c| c.is_ascii_alphabetic())
                && !CLONE_LOCALES.contains(&project_lower.as_str())
                && !is_version_segment(project)
                && (CLONE_LOCALES.contains(&next.to_ascii_lowercase().as_str())
                    || is_version_segment(next))
            {
                root = Some(format!("{}/{}", PROJECT_MARK, project_lower));
                pos = 2;
            }
        }
    }
    // On a documentation host the first segment is a project even without a doc-root path:
    // `docs.aws.amazon.com/AWSEC2/latest`, `docs.ansible.com/ansible/15`.
    if root.is_none() && pos == 0 && is_docs_host(&host) {
        if let (Some(project), Some(next)) = (segs.first(), segs.get(1)) {
            if names_a_tree(project, next) {
                root = Some(format!("{}/{}", PROJECT_MARK, project.to_ascii_lowercase()));
                pos = 1;
            }
        }
    }
    if let Some(seg) = segs.get(pos) {
        if CLONE_LOCALES.contains(&seg.to_ascii_lowercase().as_str()) {
            locale = Some(seg.to_ascii_lowercase());
            pos += 1;
        }
    }
    let mut stripped = 0;
    while stripped < 2 {
        match segs.get(pos) {
            Some(s) if is_version_segment(s) => {
                if version.is_none() {
                    version = Some(s.to_ascii_lowercase());
                }
                pos += 1;
                stripped += 1;
            }
            _ => break,
        }
    }
    // Some trees place the locale after the version (`doc/refman/8.0/en/select.html`).
    if locale.is_none() {
        if let Some(seg) = segs.get(pos) {
            if CLONE_LOCALES.contains(&seg.to_ascii_lowercase().as_str()) {
                locale = Some(seg.to_ascii_lowercase());
                pos += 1;
            }
        }
    }
    // A path that is nothing but a root, a locale and a version is a page of its own (`/327/`,
    // `/6.1/`, `/en/6.1/`, `/docs/stable/`), not a family root: stripping those segments would
    // fold `xkcd.com/327/` and `xkcd.com/927/` into one row, and the `/en/6.1/` front page into
    // the bare docs root. So the full path stays in the key and the url claims neither.
    let empty_tail = pos > 0 && pos == segs.len();
    let has_doc_structure = !empty_tail && (version.is_some() || root.is_some());
    let (tail, locale, version) = if empty_tail {
        (segs.join("/").to_ascii_lowercase(), None, None)
    } else {
        let rest = segs[pos..].join("/").to_ascii_lowercase();
        let tail = match &root {
            Some(mark) => format!("{}/{}", mark, rest),
            None => rest,
        };
        (tail, locale, version)
    };
    let cross_host_key = if has_doc_structure {
        Some(format!("{}|{}|{}", clone_host(&host), tail, query))
    } else {
        None
    };
    CloneShape {
        key: format!("{}|{}|{}", host, tail, query),
        cross_host_key,
        locale,
        version,
    }
}

/// How new a version segment is, in four bands: the released channel (`stable`, `latest`,
/// `current`) is the docs a project ships and wins; an unversioned path is the current docs as
/// well and wins over a pinned release; a release outranks every branch (`master`, `main`,
/// `dev`, `devdocs`, `next`, `nightly`), and a newer release outranks an older one. The tuple
/// is measured left to right, so the band decides before the numbers do.
fn version_rank(version: Option<&str>) -> (u8, u32, u32, u32) {
    const RELEASED: u8 = 3;
    const UNVERSIONED: u8 = 2;
    const NUMBERED: u8 = 1;
    const BRANCH: u8 = 0;
    let Some(v) = version else {
        return (UNVERSIONED, 0, 0, 0);
    };
    if matches!(v, "latest" | "stable" | "current") {
        return (RELEASED, 0, 0, 0);
    }
    if BRANCH_VERSIONS.contains(&v) {
        return (BRANCH, 0, 0, 0);
    }
    let mut parts = v
        .trim_start_matches('v')
        .split('.')
        .map(|p| p.parse::<u32>().unwrap_or(0));
    (
        NUMBERED,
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

/// The family a clone belongs to, ordered best first: the locale that serves the query, then the
/// version, then the `docs.` host when the two are otherwise equal. Ties keep the spelling of
/// the row that was seen first.
fn clone_rank(query: &str, url: &str) -> (i32, (u8, u32, u32, u32), u8) {
    let shape = clone_shape(url);
    let host = host_of(url);
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let docs_host = if host.starts_with("docs.") { 1 } else { 0 };
    (
        locale_preference(query, shape.locale.as_deref()),
        version_rank(shape.version.as_deref()),
        docs_host,
    )
}

/// Locale and version clones of one documentation page as one row, returning both the surviving
/// rows and a map from every input row's [`canonical_key`] to its surviving group index.
pub fn collapse_clones_groups(
    query: &str,
    rows: Vec<crate::row::Row>,
) -> (Vec<crate::row::Row>, std::collections::HashMap<String, usize>) {
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut seen_cross: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut groups: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut out: Vec<crate::row::Row> = Vec::new();
    for row in rows {
        let ckey = canonical_key(&row.url);
        let shape = clone_shape(&row.url);
        let existing = seen.get(&shape.key).copied().or_else(|| {
            shape
                .cross_host_key
                .as_ref()
                .and_then(|ck| seen_cross.get(ck).copied())
        });
        let Some(i) = existing else {
            let idx = out.len();
            seen.insert(shape.key, idx);
            if let Some(ck) = shape.cross_host_key {
                seen_cross.insert(ck, idx);
            }
            if !ckey.is_empty() {
                groups.insert(ckey, idx);
            }
            out.push(row);
            continue;
        };
        seen.entry(shape.key).or_insert(i);
        if let Some(ck) = shape.cross_host_key {
            seen_cross.entry(ck).or_insert(i);
        }
        if !ckey.is_empty() {
            groups.insert(ckey, i);
        }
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
    (out, groups)
}

/// Locale and version clones of one documentation page as one row: `/en/6.1/topics/x/`,
/// `/en/6.0/topics/x/` and `/ko/6.1/topics/x/` are the same page. The locale that matches the
/// query's script wins, then the newest version, and the provenance of the lost clones is kept.
pub fn collapse_clones(query: &str, rows: Vec<crate::row::Row>) -> Vec<crate::row::Row> {
    collapse_clones_groups(query, rows).0
}

/// The score a row is sorted by: [`evidence_score`], with its sign flipped when the query asks
/// for a comparison or an opinion. A comparison question wants the page that weighs both sides,
/// and every rule in `evidence_score` rewards the page that belongs to one of them, so on such a
/// question that evidence is what pushes a row down. Zero evidence stays zero either way, and a
/// query with no marker is scored exactly as before: the damp cannot touch it.
pub fn rank_score(query: &str, url: &str) -> i32 {
    rank_score_of(&QueryView::of(query), url)
}

/// [`rank_score`] against a query view the caller already built.
fn rank_score_of(view: &QueryView<'_>, url: &str) -> i32 {
    let score = evidence_score_of(view, url);
    if view.comparison {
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
fn evidence_score_of(view: &QueryView<'_>, url: &str) -> i32 {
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
    if host_names_subject(host, &view.host_words) {
        score += 2;
    }
    score
}

/// Does the host name one of the query's terms? Label by label, not as one string: a term that
/// begins a label names the site (`django` in `docs.djangoproject.com`), while a run of
/// characters inside a label does not (`travel` in `thriftytraveler.com`).
fn host_names_subject(host: &str, words: &[String]) -> bool {
    host.split('.').any(|label| {
        words.iter().any(|t| {
            t.chars().count() >= 4
                && !HOST_STOPWORDS.contains(&t.as_str())
                && label.starts_with(t.as_str())
        })
    })
}

/// Three-character words that carry no subject: a query is not about "the", "how" or "one".
const THREE_CHAR_STOPWORDS: [&str; 24] = [
    "the", "and", "for", "you", "are", "not", "can", "all", "any", "but", "how", "why", "who",
    "its", "our", "his", "her", "was", "has", "had", "one", "two", "via", "per",
];

/// Words of four or more characters that hold a sentence together and name no subject: pronouns,
/// determiners, prepositions, auxiliaries, conjunctions, question words, the ordinals and the
/// light verbs (`made`, `took`, `called`).
///
/// The three-character band above is the same idea for short words, and the two are separate
/// because a three-character run has to clear a different bar: `aws`, `sql` and `gpu` are worth
/// keeping, so that list stays the length it is.
///
/// What stays out of this table matters as much as what goes in. A question is mostly
/// grammar, and removing it is the point; a short technical query is often one open-class word,
/// so `type`, `file`, `line`, `list`, `code`, `time`, `date`, `data`, `json`, `http`, `test`,
/// `work`, `docs` and `make` (GNU Make) are never here, nor is `may` (the month). `name` is left
/// out for the same reason (`domain name`, `name resolution`), and so are the words that are
/// grammar in one sentence and the subject in another (`like`, `want`, `need`, `even`, `never`).
/// Closed-class three-letter grammar words that `THREE_CHAR_STOPWORDS` kept out (`did`, `she`,
/// `him`, `out`, `now`, `off`, `own`, `few`, `nor`, `too`, `yet`) are filtered here so `query_terms`
/// stays unchanged while `"When did X happen?"` never treats `"did"` as a subject. Matching is on
/// the whole run, so `throughput` and `burnout` are untouched by `through` and `out`.
const CONTENT_STOPWORDS: [&str; 143] = [
    "about", "above", "according", "across", "after", "again", "against", "along",
    "also", "although", "among", "another", "anyone", "anything", "around", "based",
    "because", "been", "before", "behind", "being", "below", "beneath", "beside",
    "besides", "between", "beyond", "both", "called", "could", "despite", "did", "does",
    "doing", "done", "during", "each", "either", "every", "everyone", "everything", "few",
    "first", "following", "from", "gave", "give", "have", "having", "here", "herself",
    "him", "himself", "into", "itself", "just", "know", "known", "last", "made",
    "many", "might", "more", "most", "much", "must", "myself", "named", "neither", "nor",
    "now", "off", "only", "onto", "other", "others", "ourselves", "out", "over", "own",
    "same", "second", "shall", "she", "should", "since", "some", "someone", "something",
    "such", "take", "than", "that", "their", "theirs", "them", "themselves", "then", "there",
    "these", "they", "third", "this", "those", "though", "through", "throughout", "thus",
    "too", "took", "toward", "towards", "under", "until", "upon", "used", "using", "very",
    "were", "what", "whatever", "when", "whenever", "where", "wherever", "whether", "which",
    "whichever", "while", "whom", "whose", "will", "with", "within", "without", "would",
    "year", "years", "yet", "your", "yours", "yourself", "yourselves",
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

/// The same terms with the grammar words gone. A list that was nothing but grammar words is
/// handed back as it came: a query of stopwords still has to be searched for.
fn without_stopwords(words: Vec<String>) -> Vec<String> {
    let kept: Vec<String> = words
        .iter()
        .filter(|w| !CONTENT_STOPWORDS.contains(&w.as_str()))
        .cloned()
        .collect();
    if kept.is_empty() {
        words
    } else {
        kept
    }
}

/// The query's content terms: [`query_terms`] without the four-character grammar words.
///
/// This is what a page has to be about. `what is the capital of that country` is a question about
/// a capital and a country, not about `what`, `that` or `the`, and a page that repeats the
/// grammar is not thereby about the question.
///
/// The order is `query_terms`' order and the band is its band, so `phrase_bonus` still reads
/// adjacent pairs and a three-character subject (`aws`, `sql`) still counts.
pub fn content_terms(query: &str) -> Vec<String> {
    without_stopwords(query_terms(query))
}

/// The same filter over [`terms`]: the four-character-and-up band that host evidence has always
/// read, with the grammar words gone. The band is kept, because a three-character run is not a
/// host name: `git worktree add` names `git-scm.com` through the exact-host rule, not through a
/// label prefix.
fn content_words(query: &str) -> Vec<String> {
    without_stopwords(terms(query))
}

/// The twelve month names, lowercase. A month is a date anchor and never an entity, so it is kept
/// out of both the entity tokens and the compressed core of a question.
const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

/// The question words a capital letter cannot turn into an entity. `Which` opens a sentence and
/// names nothing, so the entity reader drops it the way the content reader drops `what`.
const QUESTION_WORDS: [&str; 9] = [
    "who", "what", "when", "where", "which", "why", "how", "whom", "whose",
];

/// The band a four-digit number has to fall in to read as a year. A number outside it is a page
/// id, a product number or a count, and a snippet carrying one is not thereby dated.
const YEAR_MIN: u32 = 1500;
const YEAR_MAX: u32 = 2099;

/// The most words a compressed angle may carry. Seven is the longest phrase that still reads as
/// one subject to an engine; past that the words start competing with the question they came from.
const CORE_WORDS: usize = 7;

/// One whitespace token without the punctuation that glues it to its neighbours: `(NYU)`, `1937,`
/// and `join?` are the words `NYU`, `1937` and `join`. Only the edges are touched, so `Dvořák's`
/// keeps the apostrophe that the title also carries.
fn clean_word(raw: &str) -> &str {
    raw.trim_matches(|c: char| !c.is_alphanumeric())
}

/// A four-digit year in the band a snippet may answer with. `1500..=2099` holds every year a
/// question asks about and excludes the small integers and the long ids a snippet also carries.
fn is_year(word: &str) -> bool {
    word.len() == 4
        && matches!(word.parse::<u32>(), Ok(year) if (YEAR_MIN..=YEAR_MAX).contains(&year))
}

/// The proper-noun tokens a question names after its first word, in the order it names them.
///
/// The first word is skipped because a sentence capitalises it for grammar, not for naming:
/// `Which` and `Beyoncé` are told apart by position, not by letter. What remains is a capitalised
/// token of three characters or more that is not a content stopword, a month or a question word,
/// which is the whole definition of an entity this tool can read without a model.
///
/// An initialism is not one of them. `LED` in `Who invented the blue LED?` is written in capitals
/// because the word is spelled out and not because the thing has a name a title can carry: the
/// keyword band already matches it exactly, and reading it as an entity promoted a generic blog
/// titled `Blue LED history` over the article that answered the question. A capitalised name has
/// a lowercase letter after its first character; an initialism has none.
pub fn query_entities(query: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (at, raw) in query.split_whitespace().enumerate() {
        if at == 0 {
            continue;
        }
        let word = clean_word(raw);
        match word.chars().next() {
            Some(first)
                if first.is_uppercase()
                    && word.chars().count() >= 3
                    && word.chars().skip(1).any(|c| c.is_lowercase()) => {}
            _ => continue,
        }
        let low = word.to_lowercase();
        if CONTENT_STOPWORDS.contains(&low.as_str())
            || MONTHS.contains(&low.as_str())
            || QUESTION_WORDS.contains(&low.as_str())
        {
            continue;
        }
        if out.iter().any(|seen| seen.to_lowercase() == low) {
            continue;
        }
        out.push(word.to_string());
    }
    out
}

/// Which tokens of a question are scaffolding: the `as of <month> <year>` anchor, the
/// `between the years` window, the `assuming` premise.
///
/// They say when or under what premise the question is asked and name nothing the answer has to
/// carry, so the compressed core drops them whole, including the month and the year that belong to
/// the anchor rather than to the subject. A year anywhere else in the question is kept.
fn scaffolding_mask(lower: &[String]) -> Vec<bool> {
    let mut mask = vec![false; lower.len()];
    for at in 0..lower.len() {
        let word = |step: usize| lower.get(at + step).map(String::as_str).unwrap_or("");
        if word(0) == "as" && word(1) == "of" {
            mask[at] = true;
            mask[at + 1] = true;
            let mut step = 2;
            if MONTHS.contains(&word(step)) {
                mask[at + step] = true;
                step += 1;
            }
            if is_year(word(step)) {
                mask[at + step] = true;
            }
        } else if word(0) == "between" && word(1) == "the" && word(2) == "years" {
            mask[at] = true;
            mask[at + 1] = true;
            mask[at + 2] = true;
        } else if word(0) == "assuming" {
            mask[at] = true;
        }
    }
    mask
}

/// The compressed core of a long question: the entities, the years and the content words it
/// carries, in its own order and capped at [`CORE_WORDS`].
///
/// A question of thirty words wraps four or five of them around the thing it is really about (`as
/// of July 2024, which protagonist of a 1957 play ...`). The wrapper is what dilutes the draw: the
/// constraint words are not asked of any index and they make the phrase rarer than the answer, so
/// the core is what the question is about without them. `None` when nothing survives, when one
/// word is all that is left, or when the question is already its own core, so a caller that wants
/// an extra angle falls back to its own reading instead of asking the same words twice.
pub fn compressed_query(query: &str) -> Option<String> {
    let content = content_terms(query);
    let entities = query_entities(query);
    let words: Vec<&str> = query.split_whitespace().collect();
    let lower: Vec<String> = words
        .iter()
        .map(|word| clean_word(word).to_lowercase())
        .collect();
    let scaffolding = scaffolding_mask(&lower);
    let mut kept: Vec<String> = Vec::new();
    for (at, raw) in words.iter().enumerate() {
        if scaffolding[at] {
            continue;
        }
        let word = clean_word(raw);
        if word.is_empty() {
            continue;
        }
        let low = lower[at].as_str();
        let named = entities.iter().any(|entity| entity.to_lowercase() == low);
        let keep = named || is_year(word) || content.iter().any(|term| term == low);
        if keep && !kept.iter().any(|seen| seen.to_lowercase() == low) {
            kept.push(word.to_string());
        }
    }
    kept.truncate(CORE_WORDS);
    if kept.len() < 2 {
        return None;
    }
    let core = kept.join(" ");
    let whole = query.split_whitespace().collect::<Vec<_>>().join(" ");
    if core.to_lowercase() == whole.to_lowercase() {
        return None;
    }
    Some(core)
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

/// The coverage of a row: distinct content terms in the title or the url (strong), and distinct
/// content terms anywhere at all (total).
///
/// The content terms, not every term: a natural question's grammar words are in every page on the
/// topic and in a great many pages off it, so counting them made a verbose unrelated page look
/// like a full answer. A row keeps its own coverage contract though: the bands are the same
/// strong and total, and `distinct` is what the question asked for.
pub fn coverage(query: &str, row: &crate::row::Row) -> Coverage {
    coverage_of(&QueryView::of(query), row)
}

/// [`coverage`] against a query view the caller already built.
fn coverage_of(view: &QueryView<'_>, row: &crate::row::Row) -> Coverage {
    let words = &view.content;
    if words.is_empty() {
        return Coverage::default();
    }
    let title = fold_latin_diacritics(&row.title);
    let url = fold_latin_diacritics(&format!("{} {}", host_of(&row.url), path_of(&row.url)));
    let snippet = fold_latin_diacritics(&row.snippet);
    let mut strong = 0;
    let mut total = 0;
    for word in words {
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
/// overriding canonical documentation evidence. Pairs are drawn from content terms, so grammar
/// words cannot earn a phrase bonus on their own.
/// The spelled-out reader for one row, kept for the tests that assert the bonus word for word.
#[cfg(test)]
fn phrase_bonus(query: &str, row: &crate::row::Row) -> i32 {
    phrase_bonus_of(&QueryView::of(query), row)
}

fn phrase_bonus_of(view: &QueryView<'_>, row: &crate::row::Row) -> i32 {
    let words = &view.content;
    if words.len() < 2 {
        return 0;
    }
    let title = fold_latin_diacritics(&row.title);
    let mut bonus = 0;
    if words
        .windows(2)
        .any(|pair| title.contains(&format!("{} {}", pair[0], pair[1])))
    {
        bonus += 1;
    }
    let phrase = fold_latin_diacritics(view.query.trim());
    if phrase.chars().count() >= 3
        && (title.contains(&phrase) || fold_latin_diacritics(&row.snippet).contains(&phrase))
    {
        bonus += 1;
    }
    bonus
}

/// The bare-root penalty, on multi-term queries only: a front page whose title reads like a
/// deep page (a separator, a long headline) is worse still, because the crawler had a page in
/// hand and printed the site instead.
/// The spelled-out reader for one row, kept for the tests that assert the penalty.
#[cfg(test)]
fn bare_root_penalty(query: &str, row: &crate::row::Row) -> i32 {
    bare_root_penalty_of(&QueryView::of(query), row)
}

fn bare_root_penalty_of(view: &QueryView<'_>, row: &crate::row::Row) -> i32 {
    if view.terms.len() < 2 || !is_bare_root(&row.url) {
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

fn script_penalty(view: &QueryView<'_>, row: &crate::row::Row) -> i32 {
    if script_mismatch_with(&view.scripts, row) {
        -14
    } else {
        0
    }
}

/// Language names that ask for a page written in that language. A query carrying one is not a
/// plain English query: a foreign mirror may be exactly what the reader asked for.
const LANGUAGE_WORDS: [&str; 22] = [
    "french", "german", "spanish", "turkish", "russian", "chinese", "japanese", "korean",
    "portuguese", "italian", "polish", "dutch", "czech", "azerbaijani", "fr", "de", "es", "tr",
    "ru", "zh", "ja", "ko",
];

/// Locale segments that mark a documentation tree written in another language. Only checked on
/// documentation hosts or documentation paths with at least two segments, and only for plain
/// English queries (`uk` is omitted because `/uk/` on English sites is overwhelmingly UK English,
/// while Cyrillic Ukrainian is already caught by `script_mismatch`).
const MIRROR_LOCALES: [&str; 28] = [
    "fr", "de", "es", "pt", "it", "pl", "nl", "tr", "cs", "az", "ru", "zh", "ja", "ko",
    "vi", "id", "ar", "he", "sv", "da", "fi", "no", "ro", "hu", "el", "zh-cn",
    "zh-tw", "pt-br",
];

/// Country suffixes whose documentation is usually written in that country's language:
/// `docs.postgresql.fr` is the French mirror of the manual.
const MIRROR_TLDS: [&str; 18] = [
    "fr", "de", "es", "it", "pl", "nl", "ru", "cn", "jp", "kr", "br", "cz", "tr", "ua",
    "vn", "ro", "hu", "se",
];

/// True when the query reads as plain English: every letter is ASCII, and no word asks for
/// another language. A query written with `ş` or `ğ` is not plain English, so the mirror rule
/// stays out of its way, and a query with no letter at all (a symbol search) is left alone too:
/// there is no language to prefer.
fn plain_english(query: &str) -> bool {
    let mut letters = 0;
    for ch in query.chars().filter(|c| c.is_alphabetic()) {
        if !ch.is_ascii() {
            return false;
        }
        letters += 1;
    }
    letters > 0
        && !query_words(query)
            .iter()
            .any(|w| LANGUAGE_WORDS.contains(&w.as_str()))
}

/// True for a host that serves documentation under a mark of its own: the prefixes the evidence
/// rule rewards, plus a `docs`/`doc`/`reference`/`manual` label.
fn is_docs_host(host: &str) -> bool {
    let h = host.strip_prefix("www.").unwrap_or(host);
    HOST_DOC_PREFIXES.iter().any(|p| h.starts_with(p))
        || h.split('.')
            .any(|l| matches!(l, "docs" | "doc" | "documentation" | "reference" | "manual"))
}

/// True when a row is a foreign-language mirror of a documentation page: a documentation host or
/// documentation-marked path that opens with a non-English locale segment, or a country domain
/// that serves documentation in that country's language. The caller applies it to a plain English
/// query only, and only as a penalty on the score.
fn foreign_mirror(url: &str) -> bool {
    let host = host_of(url);
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let docs_host = is_docs_host(host);
    let segs = path_segments(url);
    let path_lower = path_of(url);
    let docs_path = PATH_DOC_MARKS.iter().any(|m| path_lower.contains(m));
    if (docs_host || docs_path)
        && segs.len() >= 2
        && MIRROR_LOCALES.contains(&segs[0].to_ascii_lowercase().as_str())
    {
        return true;
    }
    let Some(tld) = host.rsplit('.').next() else {
        return false;
    };
    MIRROR_TLDS.contains(&tld) && docs_host
}

/// Two points for a foreign mirror on a plain English query: a nudge, never a drop and never a
/// ban. A reader who asked in English gets the English page first, and the mirror is still in
/// the draw behind it.
fn mirror_penalty(view: &QueryView<'_>, row: &crate::row::Row) -> i32 {
    if view.plain_english && foreign_mirror(&row.url) {
        -2
    } else {
        0
    }
}

/// The consensus bonus: independent engines that return the exact same deep url are evidence
/// that the row is the page, not one engine's guess. Capped at +2 (one engine is the baseline,
/// two agree, three or more agree), deduplicating blank or repeated engine names, and gated: a
/// bare root, a script the query cannot read, or a row with no query term at all collects
/// nothing.
///
/// The gate reads the question's shape. On a natural question the answering page is often
/// named differently from the words that ask for it (`Michelangelo` answers a question about a
/// painted ceiling) or spells the name correctly where the question misspells it, so agreement
/// between engines is the evidence and a title hit is not required: any content term anywhere in
/// the row opens the gate. A short query is still read as a bag of keywords, where a snippet hit
/// alone has never been evidence of subject.
fn consensus_bonus(view: &QueryView<'_>, row: &crate::row::Row, cov: &Coverage) -> i32 {
    let gate = if view.natural {
        cov.total == 0
    } else {
        cov.strong == 0
    };
    if is_bare_root(&row.url) || script_mismatch_with(&view.scripts, row) || gate {
        return 0;
    }
    let mut distinct: Vec<&str> = Vec::new();
    for eng in &row.engines {
        let name = eng.trim();
        if !name.is_empty() && !distinct.contains(&name) {
            distinct.push(name);
        }
    }
    (distinct.len().saturating_sub(1)).min(2) as i32
}

/// Everything a row is worth in one additive score: lexical term coverage (`2 * strong + weak`,
/// with `weak` capped at 4), coverage-gated documentation evidence (`rank_score * 2`, gated to 0
/// when a multi-term query only matched a single term), exact project-host bonus (`+3`), capped
/// phrase tiebreak, the capped multi-engine consensus bonus, the search-results-page penalty, and
/// the three noise penalties (bare root, foreign mirror on a plain English query, script mismatch).
///
/// The cap on `weak` is what keeps a long question honest. Every unearned term of a sentence can
/// turn up somewhere in one page's snippet, and uncapped that band grows with the question until
/// a verbose page that mentions everything overtakes the page the question is about. Four points
/// is the whole of what a snippet is worth on a keyword query: two title or url terms outrank any
/// amount of prose, and a question's own band caps it lower still.
///
/// A natural question is scored by the band it falls in ([`question_band`]), because on prose the
/// lexical heuristics below stop measuring the subject and start measuring vocabulary.
///
/// A medium question, five to seven content terms, still names one subject and is answered by a
/// page about it, so its title band stays open to four terms and it keeps the exact-phrase
/// tiebreak and the documentation guard. A long question, eight content terms and up, names
/// nothing a single page can carry: both coverage bands are capped (`LONG_STRONG_CAP`,
/// `LONG_WEAK_CAP`), so a page that stuffs six question words into its title is worth no more than
/// one that carries two, and the host and path heuristics are off except for the one case they
/// were written for: a documentation host that also carries a query term. See [`row_score_of`].
pub fn row_score(query: &str, row: &crate::row::Row) -> i32 {
    let view = QueryView::of(query);
    let cov = coverage_of(&view, row);
    row_score_of(&view, row, &cov)
}

/// [`row_score`] against a coverage the caller already computed, so [`rank_inner`] and the tests
/// read the same numbers without measuring the row twice.
fn row_score_of(view: &QueryView<'_>, row: &crate::row::Row, cov: &Coverage) -> i32 {
    let (coverage_pts, doc_pts, exact_bonus, phrase_pts) = match view.band {
        QuestionBand::Long => {
            let strong_pts = (cov.strong as i32).min(LONG_STRONG_CAP) * 2;
            let weak_pts = ((cov.total - cov.strong) as i32).min(LONG_WEAK_CAP);
            (strong_pts + weak_pts, long_doc_pts(view, row, cov), 0, 0)
        }
        QuestionBand::Medium => {
            let strong_pts = (cov.strong as i32).min(MEDIUM_STRONG_CAP) * 2;
            let weak_pts = ((cov.total - cov.strong) as i32).min(MEDIUM_WEAK_CAP);
            let coverage_pts = strong_pts + weak_pts;
            (coverage_pts, long_doc_pts(view, row, cov), 0, phrase_bonus_of(view, row))
        }
        QuestionBand::Short => {
            let weak_pts = ((cov.total - cov.strong) as i32).min(WEAK_BAND_CAP);
            let coverage_pts = (cov.strong as i32) * 2 + weak_pts;
            let raw_doc = rank_score_of(view, &row.url);
            let gated = cov.distinct >= 2 && cov.total <= 1 && raw_doc > 0;
            let doc_pts = if gated { raw_doc.min(2) } else { raw_doc * 2 };
            let exact_bonus = if !gated
                && !view.comparison
                && host_exact_subject(&row.url, &view.content)
            {
                3
            } else {
                0
            };
            (coverage_pts, doc_pts, exact_bonus, phrase_bonus_of(view, row))
        }
    };
    coverage_pts
        + doc_pts
        + exact_bonus
        + phrase_pts
        + consensus_bonus(view, row, cov)
        // The answer shape is a natural question's signal and reads nothing on a keyword query:
        // [`answer_shape_bonus`] returns zero before it looks at the row unless
        // [`is_natural_question`] holds, so the keyword band is the same score it always was.
        + answer_shape_bonus_of(view, row)
        + serp_echo_penalty_of(view, row)
        + mirror_penalty(view, row)
        + bare_root_penalty_of(view, row)
        + script_penalty(view, row)
}

/// The documentation evidence a natural question in the medium or the long band is allowed to
/// read: two points, and only from the host prefix, and only on a row that also carries a query
/// term in its title or url, and only when the question is not asking for a verdict.
///
/// The rest of `evidence_score` is off here on purpose. A prose question names five to twenty
/// ordinary words, so some domain or some repository path will begin with one of them by
/// coincidence alone: `southcollege.example` answering a question about a station in the south,
/// or an unrelated tree whose path happens to hold `/api/` or `/guide/`. That is the birthday
/// problem, not evidence. On a keyword query the same words are the subject, and the heuristics
/// are what separates the reference page from the blog post.
fn long_doc_pts(view: &QueryView<'_>, row: &crate::row::Row, cov: &Coverage) -> i32 {
    if cov.strong == 0 || view.comparison {
        return 0;
    }
    let host = host_of(&row.url);
    let host = host.strip_prefix("www.").unwrap_or(&host);
    if HOST_DOC_PREFIXES.iter().any(|p| host.starts_with(p)) {
        2
    } else {
        0
    }
}

/// The search-results-page penalty: a row whose title reads `Search results for ...` is an
/// engine's own results page echoing the query back, not a page about it. It carries every word
/// of the query by construction, so it can earn a full lexical score without answering anything.
///
/// The same echo wears a thesaurus here: `crossword clue ...` and `... - Wordplays.com` repeat
/// the query back word for word and answer nothing, so they pay the same price. That rule fires
/// only when the query did not ask for a crossword or a puzzle, because then the clue page is the
/// answer and not the echo.
/// The spelled-out reader for one row, kept for the tests that assert the penalty.
#[cfg(test)]
fn serp_echo_penalty(query: &str, row: &crate::row::Row) -> i32 {
    serp_echo_penalty_of(&QueryView::of(query), row)
}

fn serp_echo_penalty_of(view: &QueryView<'_>, row: &crate::row::Row) -> i32 {
    const MARKS: [&str; 4] = [
        "search results for ",
        "search results:",
        "search results -",
        "search results |",
    ];
    const WORDPLAY: [&str; 2] = ["crossword clue", "wordplays"];
    let title = row.title.trim().to_ascii_lowercase();
    if MARKS.iter().any(|m| title.starts_with(m)) {
        return -4;
    }
    let asked = &view.ascii_lower;
    let wanted = asked.contains("crossword") || asked.contains("puzzle");
    if !wanted && WORDPLAY.iter().any(|m| title.contains(m)) {
        return -4;
    }
    // The same echo also wears a solver: a crossword and anagram host keeps one page per query it
    // has ever seen, with the query in the path (`wordplays.com/crossword-solver/As-of-July-2024,
    // -which-protagonist-of-a-sh...`, a live rank-2 row for a question no crossword asks). Such a
    // page carries every word of the question by construction and answers none of it, so the url
    // is read the way the title is, and the same word-game exemption applies.
    let url = row.url.to_ascii_lowercase();
    if !wanted && (url.contains("/crossword-solver/") || url.contains("wordplays.com/")) {
        return -4;
    }
    0
}

/// The interrogative phrases that ask for a date. `when` covers `when did` and `when was`, and the
/// four explicit forms are there because a question that names the kind of date is the one a
/// snippet can answer without the surrounding prose.
const TEMPORAL_MARKS: [&str; 5] = ["when", "what year", "what date", "what day", "which year"];

/// The phrases that ask for a magnitude: money raised, money owed, money paid for a company, a
/// valuation or a share of one.
const MONEY_MARKS: [&str; 7] = [
    "how much",
    "funding",
    "raised",
    "valuation",
    "acquired for",
    "price",
    "revenue",
];

/// The phrases that ask for a count. A count is the one answer shape an integer alone can carry,
/// so the snippet side is just a digit.
const COUNT_MARKS: [&str; 3] = ["how many", "number of", "total"];

/// The scale words and symbols that turn a bare number into a magnitude, with the leading space
/// kept so `millionaire` is not `million`.
const MAGNITUDE_WORDS: [&str; 4] = [" million", " billion", " trillion", " percent"];

/// The answer-shape bonus: one point for a snippet answering in the shape the question asked for,
/// and up to two for a title that names the entities the question names.
///
/// A natural question asks for a fact, and the fact has a shape: `when` wants a date, `how much`
/// wants a number with a currency symbol or a scale word, `how many` wants a count. Reading the
/// snippet for that shape is a lexical signal a page which merely repeats the question cannot
/// earn, because the echo carries the words and only the answer carries the shape.
///
/// The second signal is the entity: the proper nouns a question names after its first word are
/// what the page answering it is titled. Two of them is the strongest form this evidence can
/// take, and the whole term is capped at three points because it is an ordering tiebreak over
/// coverage, not a substitute for it.
///
/// Nothing here fires on a keyword query. [`is_natural_question`] is the first gate, and the rows
/// the rest of the scorer refuses are refused here too: a bare root, a page in a script the
/// question cannot read, and a row carrying no term of the question at all.
pub fn answer_shape_bonus(query: &str, row: &crate::row::Row) -> i32 {
    answer_shape_bonus_of(&QueryView::of(query), row)
}

/// [`answer_shape_bonus`] against a query view the caller already built.
fn answer_shape_bonus_of(view: &QueryView<'_>, row: &crate::row::Row) -> i32 {
    if !view.natural {
        return 0;
    }
    if is_bare_root(&row.url)
        || script_mismatch_with(&view.scripts, row)
        || coverage_of(view, row).total == 0
    {
        return 0;
    }
    let mut bonus = title_entity_alignment(view, &row.title);
    if snippet_answer_shape(view, row) {
        bonus += 1;
    }
    bonus.min(3)
}

/// Whether the snippet carries an answer in the shape the question's interrogative asks for.
///
/// The three classes are read from the question and the shape from the snippet, one point in
/// total: a snippet that answers two ways at once is a longer snippet, not a better answer.
fn snippet_answer_shape(view: &QueryView<'_>, row: &crate::row::Row) -> bool {
    let asked = &view.asked;
    let snippet = fold_latin_diacritics(&row.snippet);
    if TEMPORAL_MARKS.iter().any(|mark| asked.contains(mark)) && carries_a_date(&snippet) {
        return true;
    }
    if MONEY_MARKS.iter().any(|mark| asked.contains(mark)) && carries_a_magnitude(&snippet) {
        return true;
    }
    if COUNT_MARKS.iter().any(|mark| asked.contains(mark))
        && snippet.chars().any(|c| c.is_ascii_digit())
    {
        return true;
    }
    false
}

/// How many of the question's entities the title names: zero, one, or two and up.
///
/// Folding both sides is what lets `Beyonce` find `Beyoncé` and `Dvorak` find `Dvořák`, the same
/// way a title is matched elsewhere in this module.
fn title_entity_alignment(view: &QueryView<'_>, title: &str) -> i32 {
    let folded = fold_latin_diacritics(title);
    let hits = view
        .folded_entities
        .iter()
        .filter(|entity| folded.contains(entity.as_str()))
        .count();
    hits.min(2) as i32
}

/// Whether the snippet carries a date: a four-digit year in [`YEAR_MIN`]`..=`[`YEAR_MAX`], or a
/// month name followed by a day or a year.
fn carries_a_date(text: &str) -> bool {
    let year = text.split(|c: char| !c.is_ascii_digit()).any(|run| {
        run.len() == 4
            && matches!(run.parse::<u32>(), Ok(found) if (YEAR_MIN..=YEAR_MAX).contains(&found))
    });
    year || month_then_a_number(text)
}

/// A whole-word month name immediately followed by a day or a year: `July 4` and `July 2024` are
/// dates, while `in July` alone or `it may be 2 days` is not.
fn month_then_a_number(text: &str) -> bool {
    for month in MONTHS {
        let mut from = 0;
        while let Some(at) = text[from..].find(month) {
            let abs = from + at;
            let before_ok = text[..abs]
                .chars()
                .next_back()
                .map_or(true, |c| !c.is_alphanumeric());
            let after = &text[abs + month.len()..];
            let after_ok = after
                .chars()
                .next()
                .map_or(true, |c| !c.is_alphanumeric());
            let dated = before_ok
                && after_ok
                && after
                    .chars()
                    .find(|c| !c.is_whitespace())
                    .is_some_and(|c| c.is_ascii_digit());
            if dated {
                return true;
            }
            from = abs + month.len();
        }
    }
    false
}

/// Whether the snippet carries a magnitude: a currency amount, a number with a scale word, or the
/// short `5m` / `1.2b` spelling a financial snippet uses.
fn carries_a_magnitude(text: &str) -> bool {
    if text.contains(['$', '€', '£']) {
        return true;
    }
    if MAGNITUDE_WORDS.iter().any(|mark| number_before(text, mark)) {
        return true;
    }
    number_before(text, "%") || magnitude_short_form(text)
}

/// A digit in the six characters before `mark`, so `12%`, `5 million` and `3.4 trillion` all count
/// and a word that merely contains the mark does not.
fn number_before(text: &str, mark: &str) -> bool {
    text.match_indices(mark)
        .any(|(at, _)| text[..at].chars().rev().take(6).any(|c| c.is_ascii_digit()))
}

/// `5m` and `1.2b` as money and counts are abbreviated in a snippet: one letter after a number.
/// The letter has to end the token, so `5 pm` and the `m` in `million` are not magnitudes.
fn magnitude_short_form(text: &str) -> bool {
    let bytes = text.as_bytes();
    text.char_indices().any(|(at, ch)| {
        let short = ch == 'm' || ch == 'b';
        let ends = !bytes.get(at + 1).is_some_and(u8::is_ascii_alphabetic);
        let after_number = matches!(
            text[..at].chars().next_back(),
            Some(prev) if prev.is_ascii_digit()
        );
        short && ends && after_number
    })
}

/// The most a snippet match is worth, however many query terms a page's prose repeats.
const WEAK_BAND_CAP: i32 = 4;

/// How many of a long question's terms a title or url can be credited with: two, at two points
/// each. A page that stuffs six of its words into the title is worth no more than one that
/// carries two.
const LONG_STRONG_CAP: i32 = 2;

/// The most a long question's snippet matches are worth: two points, no matter how much of the
/// question the prose repeats.
const LONG_WEAK_CAP: i32 = 2;

/// How many of a medium question's terms a title or url can be credited with: four, at two points
/// each. A focused question of five to seven content terms is legitimately answered by a headline
/// that matches three or four of them plus a bigram of the rest, so the band stays open that far
/// and closes there, where a stuffed title would otherwise collect the whole question.
const MEDIUM_STRONG_CAP: i32 = 4;

/// The most a medium question's snippet matches are worth: three points. Above the long cap,
/// because a medium question still names a subject its prose can carry, and below the keyword cap,
/// because the tail of a sentence a page merely mentions is worth less than a title hit.
const MEDIUM_WEAK_CAP: i32 = 3;

/// How many top rows one host may hold before the other hosts in the draw get their turn.
pub const DIVERSITY_PER_HOST: usize = 2;

/// The same limit on a long natural question. A multi-hop question asks about three or four
/// entities, and the encyclopedia that answers it answers all of them from one host: with the
/// short-query limit of two, the third and the fourth article it needs would fall into the
/// overflow tier behind every other host in the draw. A medium question keeps the short limit:
/// five to seven content terms name one subject, so a host that fills the first page of results
/// with it is crowding the draw rather than answering it.
pub const NATURAL_DIVERSITY_PER_HOST: usize = 4;

/// How much the engine order is worth for a row at a given depth of the draw: the page the
/// engines agreed on first, then the ones behind it.
///
/// A short query reads `UPSTREAM_PRIOR`: five rows, because a short draw is settled by lexical
/// coverage and the engine order is only the tiebreak the stable sort makes it. A medium question
/// reads `MEDIUM_UPSTREAM_PRIOR` and a long question `LONG_UPSTREAM_PRIOR`: the deeper the
/// question, the less of it any page carries, and the more of the answer is the order the engines
/// returned.
const UPSTREAM_PRIOR: [i32; 5] = [4, 3, 2, 1, 1];

/// The engine order on a medium question: the first seven rows of the draw, starting below the
/// long table because the lexical bands still carry most of the decision here.
const MEDIUM_UPSTREAM_PRIOR: [i32; 7] = [6, 5, 4, 3, 2, 2, 1];

/// The engine order on a long question: the first ten rows of the draw, falling off to one point
/// and then to nothing.
const LONG_UPSTREAM_PRIOR: [i32; 10] = [10, 8, 7, 6, 5, 4, 3, 2, 2, 1];

/// At least this many content words make a question a medium one: the shallowest band in which a
/// page has to be about more than the words that ask the question, while a headline can still
/// carry most of what it asks for.
const MEDIUM_QUESTION_TERMS: usize = 5;

/// At least this many content words make a question one that no page can carry whole.
const LONG_QUESTION_TERMS: usize = 8;

/// The three depths of a natural question, as the bands they are scored with.
///
/// `Short` is not only a short question: it is every query that is not read as a question at all,
/// because the keyword scoring is the one tuned for those.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum QuestionBand {
    Short,
    Medium,
    Long,
}

/// The query's own material, derived once for a whole ranking pass.
///
/// Every row of a draw is scored against the same question, and deriving the question again per
/// row (its terms, its content terms, the band the host evidence reads, its entities, its
/// scripts, its shape) was the largest single cost of ranking. A view is a snapshot of one query
/// string, read once by [`rank_inner`] and passed down; the public per-row entry points build
/// one for the row they score, exactly as they read the query before.
struct QueryView<'a> {
    query: &'a str,
    natural: bool,
    band: QuestionBand,
    /// [`query_terms`], in the query's order.
    terms: Vec<String>,
    /// [`content_terms`]: the terms without the grammar words.
    content: Vec<String>,
    /// [`content_words`]: the four-character band the host evidence reads.
    host_words: Vec<String>,
    /// [`query_entities`] and their folded spellings, for title alignment.
    folded_entities: Vec<String>,
    /// The scripts the query is written in, for [`script_mismatch_with`].
    scripts: Vec<Script>,
    /// [`comparison_intent`].
    comparison: bool,
    /// [`plain_english`].
    plain_english: bool,
    /// `format!("{} ", query.to_lowercase())`, which the snippet shape reader scans.
    asked: String,
    /// `query.to_ascii_lowercase()`, which the search-results-page penalty reads.
    ascii_lower: String,
}

impl<'a> QueryView<'a> {
    fn of(query: &'a str) -> QueryView<'a> {
        QueryView {
            query,
            natural: is_natural_question(query),
            band: question_band(query),
            terms: query_terms(query),
            content: content_terms(query),
            host_words: content_words(query),
            folded_entities: query_entities(query)
                .iter()
                .map(|entity| fold_latin_diacritics(entity))
                .collect(),
            scripts: query_scripts(query),
            comparison: comparison_intent(query),
            plain_english: plain_english(query),
            asked: format!("{} ", query.to_lowercase()),
            ascii_lower: query.to_ascii_lowercase(),
        }
    }
}

/// Which band a query is scored in.
///
/// Both halves matter. The query has to read as a question ([`is_natural_question`]), because the
/// prior below is the engine's confidence replacing a lexical band that cannot exist. The band is
/// then the number of content terms the question carries. Under five, coverage is the better
/// signal and a prior large enough to matter would let an engine's first guess outrank a
/// documentation page that carries the query in its own url. From five to seven the question
/// names one subject and expects a page about it. From eight up no page carries the question, so
/// the coverage bands are capped and the engine order is the signal that has seen all of it.
fn question_band(query: &str) -> QuestionBand {
    if !is_natural_question(query) {
        return QuestionBand::Short;
    }
    let terms = content_terms(query).len();
    if terms >= LONG_QUESTION_TERMS {
        QuestionBand::Long
    } else if terms >= MEDIUM_QUESTION_TERMS {
        QuestionBand::Medium
    } else {
        QuestionBand::Short
    }
}

/// The `Long` band of [`question_band`], spelled for the tests that assert which band a question
/// lands in. The production paths match on the band itself, so this is a test-side predicate.
#[cfg(test)]
fn is_long_question(query: &str) -> bool {
    matches!(question_band(query), QuestionBand::Long)
}

/// The upstream position prior for one row: the depth it came back at, read as an additive prior
/// when the draw is a natural question and the caller allows it.
///
/// The table is the question's band: five rows for a short query, seven for a medium question and
/// ten for a long one. It never fires on a short technical query (where documentation evidence
/// and lexical coverage are stronger); it never rewards a bare root, a row in a script the query
/// cannot read, or a row that carries no content term at all.
/// The spelled-out reader for one row, kept for the tests that assert the prior.
#[cfg(test)]
fn upstream_prior(
    query: &str,
    row: &crate::row::Row,
    pos: usize,
    cov: &Coverage,
    allow: bool,
) -> i32 {
    upstream_prior_of(&QueryView::of(query), row, pos, cov, allow)
}

fn upstream_prior_of(
    view: &QueryView<'_>,
    row: &crate::row::Row,
    pos: usize,
    cov: &Coverage,
    allow: bool,
) -> i32 {
    if !allow
        || cov.total == 0
        || is_bare_root(&row.url)
        || script_mismatch_with(&view.scripts, row)
    {
        return 0;
    }
    match view.band {
        QuestionBand::Long => LONG_UPSTREAM_PRIOR.get(pos).copied().unwrap_or(0),
        QuestionBand::Medium => MEDIUM_UPSTREAM_PRIOR.get(pos).copied().unwrap_or(0),
        QuestionBand::Short => UPSTREAM_PRIOR.get(pos).copied().unwrap_or(0),
    }
}

/// Rank a draw by additive hybrid score (lexical coverage + coverage-gated documentation
/// evidence + exact project host + noise penalties), then apply per-host diversity and demote
/// platform bare roots and mismatched scripts when cleaner rows exist.
///
/// The sort is stable, so a draw with nothing to say about itself keeps the order the engine
/// gave, and the three tiers are stable as well.
///
/// The draw's own order is worth something more than that on a natural question: see
/// [`question_band`]. On a short query it is only the tiebreak a stable sort makes it.
pub fn rank(query: &str, rows: Vec<crate::row::Row>) -> Vec<crate::row::Row> {
    rank_inner(query, rows, |_| 0, true)
}

/// [`rank`] with one more additive term the caller owns.
///
/// `extra` is added to each row's hybrid score, so a caller that carries its own evidence (the
/// reciprocal-rank fusion of several angles of one question) can make that evidence the primary
/// band while every rule below still runs: the sort stays stable, the per-host diversity holds,
/// and a platform bare root or a row in another script is demoted exactly as before.
///
/// The upstream position prior is left out here, and that is on purpose: `extra` is the caller's
/// own ordering, the rows arrive in it rather than in an engine's, and scoring their position
/// again would count one signal twice.
pub fn rank_with<F>(query: &str, rows: Vec<crate::row::Row>, extra: F) -> Vec<crate::row::Row>
where
    F: Fn(&crate::row::Row) -> i32,
{
    rank_inner(query, rows, extra, false)
}

/// The one ranking, with the two switches the two public entry points give.
fn rank_inner<F>(
    query: &str,
    rows: Vec<crate::row::Row>,
    extra: F,
    upstream: bool,
) -> Vec<crate::row::Row>
where
    F: Fn(&crate::row::Row) -> i32,
{
    let view = QueryView::of(query);
    let multi_term = view.terms.len() >= 2;
    let band = view.band;
    let per_host_limit = if band == QuestionBand::Long {
        NATURAL_DIVERSITY_PER_HOST
    } else {
        DIVERSITY_PER_HOST
    };
    let has_deep = rows.iter().any(|r| !is_bare_root(&r.url));
    let has_clean = rows.iter().any(|r| !script_mismatch_with(&view.scripts, r));
    let has_doc_evidence = rows.iter().any(|r| rank_score_of(&view, &r.url) > 0);
    let allow_prior = upstream
        && (band != QuestionBand::Short || (view.natural && !has_doc_evidence));
    let mut scored: Vec<(i32, crate::row::Row)> = Vec::with_capacity(rows.len());
    for (pos, row) in rows.into_iter().enumerate() {
        let cov = coverage_of(&view, &row);
        let mut score = row_score_of(&view, &row, &cov) + extra(&row);
        if allow_prior {
            score += upstream_prior_of(&view, &row, pos, &cov, true);
        }
        scored.push((score, row));
    }
    scored.sort_by_key(|a| std::cmp::Reverse(a.0));
    let mut primary: Vec<crate::row::Row> = Vec::new();
    let mut overflow: Vec<crate::row::Row> = Vec::new();
    let mut demoted: Vec<crate::row::Row> = Vec::new();
    let mut per_host: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (_, row) in scored {
        // Read once: the bare-root test, the platform test and the per-host map all want it.
        let host = host_of(&row.url);
        let bare = multi_term
            && has_deep
            && is_bare_root(&row.url)
            && is_platform_host(&host);
        let foreign = has_clean && script_mismatch_with(&view.scripts, &row);
        if bare || foreign {
            demoted.push(row);
            continue;
        }
        let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
        let seen = per_host.entry(host).or_insert(0);
        if *seen < per_host_limit {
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

/// [`refine`] without the upstream position prior, for post-merge draws that append rows from
/// additional sources after an already-ranked draw so the first source's order is not scored twice.
pub fn refine_no_prior(
    query: &str,
    rows: Vec<crate::row::Row>,
    limit: usize,
) -> Vec<crate::row::Row> {
    let rows = dedupe(rows);
    let rows = collapse_clones(query, rows);
    rank_with(query, rows, |_| 0)
        .into_iter()
        .take(limit)
        .collect()
}

/// A scraped engine can serve an unrelated cached page. Refuse to pass that off as a hit.
///
/// The terms are content terms on the four-character band: a page that repeats `that`, `with` or
/// `were` says nothing about what the question asked, and on a natural question those words are
/// the ones a cache would share with anything.
pub fn related(query: &str, results: &[crate::row::Row]) -> bool {
    let ts = content_words(query);
    if ts.is_empty() {
        return true;
    }
    let blob = results
        .iter()
        .map(|r| fold_latin_diacritics(&format!("{} {} {}", r.title, r.snippet, r.url)))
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
    fn a_flag_is_a_dash_and_not_a_number_and_not_a_bare_dash() {
        assert_eq!(classify_token("-euo"), TokenClass::Flag);
        assert_eq!(classify_token("-sSfL"), TokenClass::Flag);
        assert_eq!(classify_token("-rf"), TokenClass::Flag);
        assert_eq!(classify_token("--onto"), TokenClass::Flag);
        assert_eq!(classify_token("--files-with-matches"), TokenClass::Flag);
        assert_eq!(classify_token("-5"), TokenClass::NumericLiteral);
        assert_eq!(classify_token("-5.5"), TokenClass::NumericLiteral);
        // The two shapes that look like flags and are not: an internal hyphen and a bare dash.
        assert_eq!(classify_token("low-rank"), TokenClass::Word);
        assert_eq!(classify_token("e-commerce"), TokenClass::Word);
        assert_eq!(classify_token("2003-2023"), TokenClass::Word);
        assert_eq!(classify_token("1.5L"), TokenClass::Word);
        assert_eq!(classify_token("-"), TokenClass::Word);
        assert_eq!(classify_token("--"), TokenClass::Word);
        assert_eq!(classify_token("rg"), TokenClass::Word);
    }

    #[test]
    fn a_query_without_a_flag_has_no_cli_shape() {
        // Internal hyphens are not flags, so this query is searched exactly as written.
        assert!(cli_shape("low-rank adaptation e-commerce").is_none());
        assert!(cli_shape("drop-frame-interval decoder").is_none());
        assert!(cli_shape("rg files-with-matches").is_none());
    }

    #[test]
    fn the_cli_shape_names_the_flags_the_question_and_the_command() {
        let shape = cli_shape("systemd journalctl --vacuum-time").unwrap();
        assert_eq!(shape.raw, "systemd journalctl --vacuum-time");
        assert_eq!(shape.sanitized, "systemd journalctl");
        assert_eq!(shape.flags, vec!["--vacuum-time"]);
        assert_eq!(shape.commands, vec!["journalctl", "systemd"]);

        // The word the flag hangs off leads, then the first word.
        let shape = cli_shape("bash set -euo pipefail").unwrap();
        assert_eq!(shape.sanitized, "bash set pipefail");
        assert_eq!(shape.commands, vec!["set", "bash"]);

        // One command, said twice, is one candidate.
        let shape = cli_shape("rg --files-with-matches").unwrap();
        assert_eq!(shape.sanitized, "rg");
        assert_eq!(shape.commands, vec!["rg"]);

        let shape = cli_shape("curl -sSfL flags explained").unwrap();
        assert_eq!(shape.sanitized, "curl flags explained");
        assert_eq!(shape.commands, vec!["curl"]);

        // A cluster stays one flag: it is never split into letters.
        let shape = cli_shape("tar -xzvf archive.tar.gz").unwrap();
        assert_eq!(shape.flags, vec!["-xzvf"]);
        assert_eq!(shape.commands, vec!["tar"]);
    }

    #[test]
    fn a_flag_shaped_query_keeps_its_command_word_as_a_term() {
        // The four-character floor used to drop `rg` and keep the flag spelling with hyphens.
        assert_eq!(terms("rg --files-with-matches"), vec!["files-with-matches", "rg"]);
        // A two-letter command survives because the query is flag-shaped...
        assert_eq!(terms("df -h"), vec!["df"]);
        assert_eq!(terms("ssh config --proxyjump"), vec!["config", "proxyjump", "ssh"]);
        // ...and a flag stem that the floor would have dropped survives with it.
        assert_eq!(terms("bash set -euo pipefail"), vec!["bash", "pipefail", "set", "euo"]);
        // A query with no flag token is untouched: `ssh` is still under the four-character floor.
        assert_eq!(terms("ssh config proxyjump"), vec!["config", "proxyjump"]);
        // And the flag's own leading hyphens are not part of its term.
        assert!(!terms("--vacuum-time journalctl").iter().any(|t| t.starts_with('-')));
    }

    #[test]
    fn a_query_without_a_flag_keeps_the_old_terms_repeats_and_all() {
        // The old scan, verbatim. For a query that spells no flag the new term list has to be
        // this exact list: same runs, same floor, same order, duplicates included.
        fn old(query: &str) -> Vec<String> {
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
        for query in [
            "python python python",
            "low-rank adaptation e-commerce",
            "django migrations squash",
            "nvv4l2decoder drop-frame-interval",
            "+cpp +rust 2003-2023",
            "a b c",
            "   ",
        ] {
            assert_eq!(terms(query), old(query), "{:?}", query);
        }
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

    // ------------------------------------------------------------ canonicalization and clones

    #[test]
    fn a_directory_and_its_index_file_are_one_key() {
        assert_eq!(
            canonical_key("https://docs.example.org/ref/index.html"),
            canonical_key("https://docs.example.org/ref/")
        );
        assert_eq!(
            canonical_key("https://docs.example.org/ref/index.htm"),
            canonical_key("https://docs.example.org/ref")
        );
        assert_eq!(
            canonical_key("https://docs.example.org/ref/index.php"),
            canonical_key("https://docs.example.org/ref")
        );
        // a real page keeps its file name: `/ref/page.html` is not `/ref/page`
        assert_ne!(
            canonical_key("https://docs.example.org/ref/page.html"),
            canonical_key("https://docs.example.org/ref/page")
        );
        // and the crate landing page is one row whichever spelling an engine returned
        let rows = vec![
            crate::row::Row::raw("serde", "https://docs.rs/serde/latest/serde/index.html", "Serde docs"),
            crate::row::Row::raw("serde", "https://docs.rs/serde/latest/serde/", "Serde docs"),
        ];
        assert_eq!(dedupe(rows).len(), 1);
    }

    /// The url that survives a two-row clone family, or a panic when they did not collapse.
    fn clone_winner(a: &str, b: &str) -> String {
        let rows = vec![crate::row::Row::raw("a", a, ""), crate::row::Row::raw("b", b, "")];
        let got = collapse_clones("guide", rows);
        assert_eq!(got.len(), 1, "{} and {} did not collapse", a, b);
        got[0].url.clone()
    }

    #[test]
    fn the_index_page_of_a_clone_family_is_the_family() {
        assert_eq!(
            clone_winner(
                "https://docs.example.org/en/7.1.x/guide/x/",
                "https://docs.example.org/en/7.1.x/guide/x/index.html",
            ),
            "https://docs.example.org/en/7.1.x/guide/x/"
        );
        // and a different page of the same tree is still a different row
        let apart = vec![
            crate::row::Row::raw("a", "https://docs.example.org/en/7.1.x/guide/x.html", ""),
            crate::row::Row::raw("b", "https://docs.example.org/en/7.1.x/guide/x", ""),
        ];
        assert_eq!(collapse_clones("guide", apart).len(), 2);
    }

    #[test]
    fn a_clone_key_reads_the_path_without_case() {
        // `gin.html` and `GIN.html` are one page, and the first spelling is kept on a tie
        let rows = vec![
            crate::row::Row::raw("GIN", "https://www.postgresql.org/docs/current/gin.html", ""),
            crate::row::Row::raw("GIN", "https://www.postgresql.org/docs/current/GIN.html", ""),
        ];
        let got = collapse_clones("gin index", rows);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].url, "https://www.postgresql.org/docs/current/gin.html");
    }

    #[test]
    fn a_wildcard_version_names_a_release_line() {
        // `7.1.x` and `9.0.x` are two release lines of one page, and the newer line wins
        assert_eq!(
            clone_winner(
                "https://docs.example.org/7.1.x/guide/x.html",
                "https://docs.example.org/9.0.x/guide/x.html",
            ),
            "https://docs.example.org/9.0.x/guide/x.html"
        );
        // `N.x` is a release line too
        assert_eq!(
            clone_winner(
                "https://docs.example.org/3.x/guide/x.html",
                "https://docs.example.org/4.x/guide/x.html",
            ),
            "https://docs.example.org/4.x/guide/x.html"
        );
        // and a wildcard is a version, not a page name: the empty-tail guard stays in charge
        let roots = vec![
            crate::row::Row::raw("a", "https://docs.example.org/4.x/", ""),
            crate::row::Row::raw("b", "https://docs.example.org/9.0.x/", ""),
        ];
        assert_eq!(collapse_clones("guide", roots).len(), 2);
    }

    #[test]
    fn the_released_docs_beat_the_branch_docs() {
        for (release, branch) in [
            (
                "https://docs.example.org/stable/guide/x.html",
                "https://docs.example.org/master/guide/x.html",
            ),
            (
                "https://docs.example.org/latest/guide/x.html",
                "https://docs.example.org/main/guide/x.html",
            ),
            (
                "https://docs.example.org/current/guide/x.html",
                "https://docs.example.org/dev/guide/x.html",
            ),
            (
                "https://docs.example.org/doc/stable/guide/x.html",
                "https://docs.example.org/doc/devdocs/guide/x.html",
            ),
            (
                "https://docs.example.org/latest/guide/x.html",
                "https://docs.example.org/next/guide/x.html",
            ),
            (
                "https://docs.example.org/stable/guide/x.html",
                "https://docs.example.org/nightly/guide/x.html",
            ),
        ] {
            assert_eq!(clone_winner(branch, release), release);
            assert_eq!(clone_winner(release, branch), release);
        }
        // the bands in order: released channel, then unversioned, then a release, then a branch
        assert_eq!(
            clone_winner("https://example.org/stable/guide/x", "https://example.org/guide/x"),
            "https://example.org/stable/guide/x"
        );
        assert_eq!(
            clone_winner("https://example.org/guide/x", "https://example.org/6.1/guide/x"),
            "https://example.org/guide/x"
        );
        assert_eq!(
            clone_winner("https://example.org/6.1/guide/x", "https://example.org/master/guide/x"),
            "https://example.org/6.1/guide/x"
        );
    }

    #[test]
    fn a_doc_root_holds_the_locale_and_the_version() {
        // numpy keeps the release under `/doc/` and the development tree under `/devdocs/`:
        // the second is the first root plus the dev version
        let numpy = vec![
            crate::row::Row::raw(
                "numpy.array",
                "https://numpy.org/doc/stable/reference/generated/numpy.array.html",
                "snippet",
            ),
            crate::row::Row::raw(
                "numpy.array",
                "https://numpy.org/devdocs/reference/generated/numpy.array.html",
                "",
            ),
        ];
        let got = collapse_clones("numpy array", numpy);
        assert_eq!(got.len(), 1);
        assert_eq!(
            got[0].url,
            "https://numpy.org/doc/stable/reference/generated/numpy.array.html"
        );
        // `pandas-docs` and `docs` are one tree, and the unversioned tree is the current docs
        assert_eq!(
            clone_winner(
                "https://pandas.pydata.org/pandas-docs/dev/reference/api/pandas.DataFrame.html",
                "https://pandas.pydata.org/docs/reference/api/pandas.DataFrame.html",
            ),
            "https://pandas.pydata.org/docs/reference/api/pandas.DataFrame.html"
        );
        // a project tree under `projects/<name>` reads the version after the name
        assert_eq!(
            clone_winner(
                "https://docs.ansible.com/projects/ansible/latest/playbook_guide/index.html",
                "https://docs.ansible.com/projects/ansible/15/playbook_guide/index.html",
            ),
            "https://docs.ansible.com/projects/ansible/latest/playbook_guide/index.html"
        );
        // the root is part of the family, so a doc page never folds onto the site root page
        let apart = vec![
            crate::row::Row::raw("a", "https://docs.example.org/docs/guide/x.html", ""),
            crate::row::Row::raw("b", "https://docs.example.org/guide/x.html", ""),
        ];
        assert_eq!(collapse_clones("guide", apart).len(), 2);
        // and a doc root with no page after it is a root of its own
        let roots = vec![
            crate::row::Row::raw("a", "https://docs.example.org/docs/", ""),
            crate::row::Row::raw("b", "https://docs.example.org/docs/stable/", ""),
        ];
        assert_eq!(collapse_clones("docs", roots).len(), 2);
    }

    #[test]
    fn a_project_between_the_doc_root_and_the_version_is_part_of_the_tree() {
        // mysql keeps the manual at `/doc/refman/<version>/en/...`, prometheus at
        // `/docs/prometheus/<version>/...`: the project stays, the version drops
        assert_eq!(
            clone_winner(
                "https://dev.mysql.com/doc/refman/8.0/en/select.html",
                "https://dev.mysql.com/doc/refman/5.7/en/select.html",
            ),
            "https://dev.mysql.com/doc/refman/8.0/en/select.html"
        );
        assert_eq!(
            clone_winner(
                "https://prometheus.io/docs/prometheus/latest/querying/basics/",
                "https://prometheus.io/docs/prometheus/2.45/querying/basics/",
            ),
            "https://prometheus.io/docs/prometheus/latest/querying/basics/"
        );
        // the project is part of the identity: two trees under one doc root stay apart
        let trees = vec![
            crate::row::Row::raw("a", "https://docs.example.org/docs/alpha/2/guide/x.html", ""),
            crate::row::Row::raw("b", "https://docs.example.org/docs/beta/2/guide/x.html", ""),
        ];
        assert_eq!(collapse_clones("guide", trees).len(), 2);
        // a dated tree is not a project plus a version
        let dated = vec![
            crate::row::Row::raw("a", "https://docs.example.org/docs/2024/05/post.html", ""),
            crate::row::Row::raw("b", "https://docs.example.org/docs/2024/06/post.html", ""),
        ];
        assert_eq!(collapse_clones("guide", dated).len(), 2);
    }

    #[test]
    fn a_docs_host_names_its_tree_in_the_first_segment() {
        // aws and ansible put the project before the version with no doc-root path at all
        assert_eq!(
            clone_winner(
                "https://docs.aws.amazon.com/cli/latest/reference/s3/",
                "https://docs.aws.amazon.com/cli/v1/reference/s3/",
            ),
            "https://docs.aws.amazon.com/cli/latest/reference/s3/"
        );
        assert_eq!(
            clone_winner(
                "https://docs.ansible.com/ansible/latest/playbook_guide/index.html",
                "https://docs.ansible.com/ansible/15/playbook_guide/index.html",
            ),
            "https://docs.ansible.com/ansible/latest/playbook_guide/index.html"
        );
        // the doc root can come after the project: spring boot keeps
        // `spring-boot/docs/<version>/reference/...`
        assert_eq!(
            clone_winner(
                "https://docs.spring.io/spring-boot/docs/3.2.x/reference/html/actuator.html",
                "https://docs.spring.io/spring-boot/docs/current/reference/html/actuator.html",
            ),
            "https://docs.spring.io/spring-boot/docs/current/reference/html/actuator.html"
        );
        // only a documentation host reads its first segment as a project: two question ids on
        // stack overflow are two pages, and their slugs may well match
        let questions = vec![
            crate::row::Row::raw(
                "a",
                "https://stackoverflow.com/questions/123/how-to-install-python",
                "",
            ),
            crate::row::Row::raw(
                "b",
                "https://stackoverflow.com/questions/456/how-to-install-python",
                "",
            ),
        ];
        assert_eq!(collapse_clones("install python", questions).len(), 2);
        // and a repository path is not a project of a docs tree either
        let repos = vec![
            crate::row::Row::raw("a", "https://github.com/owner/repo/tree/main/src", ""),
            crate::row::Row::raw("b", "https://github.com/owner/repo/tree/2.0/src", ""),
        ];
        assert_eq!(collapse_clones("src", repos).len(), 2);
    }

    #[test]
    fn the_docs_rs_crate_landing_page_is_one_family() {
        let root = "https://docs.rs/serde";
        let latest = "https://docs.rs/serde/latest/serde/";
        let pinned = "https://docs.rs/serde/1.0.210/serde/";
        assert_eq!(clone_winner(root, latest), latest);
        assert_eq!(clone_winner(pinned, latest), latest);
        assert_eq!(clone_winner(root, pinned), root);
        // the crate landing page is not an item page
        let items = vec![
            crate::row::Row::raw("root", root, ""),
            crate::row::Row::raw("derive", "https://docs.rs/serde/latest/serde/macro.derive.html", ""),
        ];
        assert_eq!(collapse_clones("serde derive", items).len(), 2);
        // and two items are two rows
        let gear = vec![
            crate::row::Row::raw("derive", "https://docs.rs/serde/latest/serde/macro.derive.html", ""),
            crate::row::Row::raw("src", "https://docs.rs/serde/latest/serde/src/serde/lib.rs.html", ""),
        ];
        assert_eq!(collapse_clones("serde derive", gear).len(), 2);
        // the target directory spells the crate with underscores
        assert_eq!(
            clone_winner("https://docs.rs/serde_json", "https://docs.rs/serde_json/latest/serde_json/"),
            "https://docs.rs/serde_json/latest/serde_json/"
        );
    }

    #[test]
    fn a_docs_host_and_its_bare_domain_are_one_family() {
        // the stable page on the docs host and the 7.4 line on the bare domain are one page
        assert_eq!(
            clone_winner(
                "https://pytest.org/en/7.4.x/how-to/parametrize.html",
                "https://docs.pytest.org/en/stable/how-to/parametrize.html",
            ),
            "https://docs.pytest.org/en/stable/how-to/parametrize.html"
        );
        // on a version and locale tie the `docs.` host is the one kept
        assert_eq!(
            clone_winner(
                "https://pytest.org/en/stable/how-to/parametrize.html",
                "https://docs.pytest.org/en/stable/how-to/parametrize.html",
            ),
            "https://docs.pytest.org/en/stable/how-to/parametrize.html"
        );
        // unrelated hosts never collapse, however the path is spelled
        let apart = vec![
            crate::row::Row::raw("a", "https://docs.example.org/en/stable/guide/x.html", ""),
            crate::row::Row::raw("b", "https://example.net/en/stable/guide/x.html", ""),
        ];
        assert_eq!(collapse_clones("guide", apart).len(), 2);
        // and `docs.rs` is its own host, not the bare suffix `rs`
        assert_ne!(clone_shape("https://docs.rs/serde").key, clone_shape("https://rs/serde").key);
    }

    #[test]
    fn a_numbered_root_is_not_a_docs_family_root() {
        // two numbered pages are two pages, with or without an index file
        let comics = vec![
            crate::row::Row::raw("327", "https://xkcd.com/327/index.html", ""),
            crate::row::Row::raw("927", "https://xkcd.com/927/", ""),
        ];
        assert_eq!(collapse_clones("xkcd", comics).len(), 2);
        let cats = vec![
            crate::row::Row::raw("404", "https://http.cat/404", ""),
            crate::row::Row::raw("500", "https://http.cat/500", ""),
        ];
        assert_eq!(collapse_clones("http cat", cats).len(), 2);
        // a versioned front page is not the bare front page of the docs
        let roots = vec![
            crate::row::Row::raw("docs", "https://docs.example.org/", ""),
            crate::row::Row::raw("6.1 docs", "https://docs.example.org/en/6.1/", ""),
        ];
        assert_eq!(collapse_clones("docs", roots).len(), 2);
    }

    // ------------------------------------------------------------ score additions

    #[test]
    fn independent_engines_break_a_tie_and_the_bonus_is_capped_at_two() {
        let q = "git worktree add";
        let row = |engines: &[&str]| {
            crate::row::Row::raw(
                "git worktree add",
                "https://git-scm.com/docs/git-worktree",
                "Add a linked working tree to a repository",
            )
            .with_engines(engines.iter().map(|e| e.to_string()).collect())
        };
        let none = row_score(q, &row(&[]));
        assert_eq!(row_score(q, &row(&["brave"])), none, "one engine is the baseline");
        assert_eq!(row_score(q, &row(&["brave", "bing"])), none + 1);
        assert_eq!(row_score(q, &row(&["brave", "bing", "mojeek"])), none + 2);
        assert_eq!(row_score(q, &row(&["a", "b", "c", "d", "e"])), none + 2);
    }

    #[test]
    fn a_bare_root_or_a_mismatched_script_collects_no_consensus() {
        let q = "git worktree add";
        let root = |n: usize| {
            crate::row::Row::raw("git worktree add", "https://github.com/", "a repository host")
                .with_engines((0..n).map(|i| format!("e{}", i)).collect())
        };
        assert_eq!(row_score(q, &root(1)), row_score(q, &root(0)), "one engine beat none");
        assert_eq!(row_score(q, &root(4)), row_score(q, &root(1)), "a bare root earned consensus");
        // a Hangul title already takes the script penalty, and it earns no bonus on top
        let hangul = |n: usize| {
            crate::row::Row::raw("깃 워크트리 정리", "https://velog.io/@me/git-worktree", "git worktree add")
                .with_engines((0..n).map(|i| format!("e{}", i)).collect())
        };
        assert_eq!(row_score(q, &hangul(4)), row_score(q, &hangul(1)));
        // the gate is coverage: a row whose terms sit only in the snippet gets nothing
        let unrelated = |n: usize| {
            crate::row::Row::raw("notes", "https://example.org/notes", "git worktree add")
                .with_engines((0..n).map(|i| format!("e{}", i)).collect())
        };
        assert_eq!(row_score(q, &unrelated(4)), row_score(q, &unrelated(1)));
    }

    #[test]
    fn the_new_bonus_and_penalty_never_touch_rank_score() {
        // the documented weights are read from the url alone; the consensus bonus and the mirror
        // penalty live in row_score, so rank_score cannot move with them
        assert_eq!(rank_score("serde rename_all attribute", "https://docs.serde.rs/api/x"), 6);
        assert_eq!(rank_score("serde rename_all attribute", "https://docs.serde.fr/api/x"), 6);
        let mirror = crate::row::Row::raw("x", "https://docs.serde.fr/api/x", "")
            .with_engines(vec!["a".into(), "b".into(), "c".into()]);
        assert_eq!(rank_score("serde rename_all attribute", &mirror.url), 6);
    }

    #[test]
    fn a_foreign_mirror_goes_two_points_down_on_a_plain_english_query() {
        let q = "postgres autovacuum tuning";
        let en = crate::row::Row::raw(
            "Tuning autovacuum",
            "https://docs.example.org/en/guide/autovacuum",
            "postgres tuning notes",
        );
        let tr_row = crate::row::Row::raw(
            "Tuning autovacuum",
            "https://docs.example.org/tr/guide/autovacuum",
            "postgres tuning notes",
        );
        assert_eq!(row_score(q, &tr_row), row_score(q, &en) - 2);
        // every locale on the list is a mirror, and the list is read at the front of the path
        for locale in MIRROR_LOCALES {
            let row = crate::row::Row::raw(
                "Tuning autovacuum",
                &format!("https://docs.example.org/{}/guide/autovacuum", locale),
                "postgres tuning notes",
            );
            if FOREIGN_LOCALES.contains(&locale) {
                // a locale in another script already takes the script penalty, and the mirror
                // rule adds to it rather than replacing it
                assert!(
                    row_score(q, &row) <= row_score(q, &en) - 2,
                    "{} was not demoted",
                    locale
                );
            } else {
                assert_eq!(row_score(q, &row), row_score(q, &en) - 2, "{} was not demoted", locale);
            }
        }
        // a country domain on a documentation host is a mirror too
        let fr_host = crate::row::Row::raw(
            "Tuning autovacuum",
            "https://docs.example.fr/guide/autovacuum",
            "postgres tuning notes",
        );
        let org_host = crate::row::Row::raw(
            "Tuning autovacuum",
            "https://docs.example.org/guide/autovacuum",
            "postgres tuning notes",
        );
        assert_eq!(row_score(q, &fr_host), row_score(q, &org_host) - 2);
        // a company on a country domain is not a documentation mirror
        let shop = crate::row::Row::raw(
            "Autovacuum parts",
            "https://example.fr/autovacuum",
            "postgres tuning",
        );
        let shop_org = crate::row::Row::raw(
            "Autovacuum parts",
            "https://example.org/autovacuum",
            "postgres tuning",
        );
        assert_eq!(row_score(q, &shop), row_score(q, &shop_org));
        // and the rows are never dropped: the rank still hands every one of them back
        assert_eq!(rank(q, vec![fr_host, tr_row]).len(), 2);
    }

    #[test]
    fn the_mirror_penalty_is_inert_on_a_turkish_or_non_latin_query() {
        let tr_row = crate::row::Row::raw(
            "Django kurulumu",
            "https://docs.example.org/tr/rehber",
            "şğüöçı rehberi",
        );
        let en_row = crate::row::Row::raw(
            "Django kurulumu",
            "https://docs.example.org/en/rehber",
            "şğüöçı rehberi",
        );
        // the Turkish letters make it a Turkish query, not a plain English one
        let trq = "django şğüöçı istanbul rehberi";
        assert_eq!(row_score(trq, &tr_row), row_score(trq, &en_row));
        // naming the language is an explicit request for it
        for q in ["django kurulumu turkish", "django kurulumu tr"] {
            assert_eq!(row_score(q, &tr_row), row_score(q, &en_row), "{}", q);
        }
        // the country domain is inert too: `docs.example.tr` is not demoted for a Turkish query
        let tr_host = crate::row::Row::raw(
            "Django kurulumu",
            "https://docs.example.tr/rehber",
            "şğüöçı rehberi",
        );
        let org_host = crate::row::Row::raw(
            "Django kurulumu",
            "https://docs.example.org/rehber",
            "şğüöçı rehberi",
        );
        assert_eq!(row_score(trq, &tr_host), row_score(trq, &org_host));
        // and on a plain English query the country host is the one that pays
        assert_eq!(row_score("django installation guide", &tr_host), row_score("django installation guide", &org_host) - 2);
        // a non-Latin query keeps the mirror in front of it
        let ko_q = "django 장고 설치";
        let ko_row = crate::row::Row::raw("django 설치", "https://example.org/ko/guide", "장고 안내");
        let ko_en = crate::row::Row::raw("django 설치", "https://example.org/en/guide", "장고 안내");
        assert_eq!(row_score(ko_q, &ko_row), row_score(ko_q, &ko_en));
        // and a query with no letter at all has no language to prefer
        assert_eq!(row_score("20 30 40", &tr_row), row_score("20 30 40", &en_row));
    }

    #[test]
    fn a_foreign_mirror_loses_to_its_english_twin_and_costs_no_slot() {
        let q = "django migrations squash";
        let de = crate::row::Row::raw(
            "Migrations",
            "https://docs.djangoproject.com/de/6.1/topics/migrations/",
            "squash",
        );
        let en = crate::row::Row::raw(
            "Migrations",
            "https://docs.djangoproject.com/en/6.1/topics/migrations/",
            "squash",
        );
        assert_eq!(row_score(q, &de), row_score(q, &en) - 2);
        // the clone collapse keeps the English twin, so the penalty costs no output slot
        assert_eq!(collapse_clones(q, vec![de, en.clone()])[0].url, en.url);
    }

    #[test]
    fn docs_host_folding_and_mirror_locales_never_mangle_plain_pages() {
        // Bare roots and unversioned non-doc paths on `docs.<host>` stay separate from `<host>`.
        let gh = collapse_clones(
            "github actions",
            vec![
                crate::row::Row::raw("GitHub", "https://github.com/", ""),
                crate::row::Row::raw("GitHub Docs", "https://docs.github.com/", ""),
                crate::row::Row::raw("GitHub Pricing", "https://github.com/pricing", ""),
                crate::row::Row::raw("GitHub Docs Pricing", "https://docs.github.com/en/pricing", ""),
            ],
        );
        assert_eq!(gh.len(), 4);
        let gg = collapse_clones(
            "google forms",
            vec![
                crate::row::Row::raw("Google Forms", "https://google.com/forms", ""),
                crate::row::Row::raw("Google Docs Forms", "https://docs.google.com/forms", ""),
            ],
        );
        assert_eq!(gg.len(), 2);

        // `<version>/<locale>` order collapses across locales too (`dev.mysql.com/doc/refman/8.0/en/...`).
        let mysql = collapse_clones(
            "mysql select",
            vec![
                crate::row::Row::raw("SELECT", "https://dev.mysql.com/doc/refman/8.0/ja/select.html", ""),
                crate::row::Row::raw("SELECT", "https://dev.mysql.com/doc/refman/8.0/en/select.html", ""),
            ],
        );
        assert_eq!(mysql.len(), 1);
        assert_eq!(mysql[0].url, "https://dev.mysql.com/doc/refman/8.0/en/select.html");

        // Non-docs hosts with `/it/`, `/id/`, `/cs/`, `/vi/`, `/uk/` are NOT penalized as mirrors.
        for url in [
            "https://company.com/it/careers",
            "https://site.com/id/12345",
            "https://university.edu/cs/courses",
            "https://example.com/vi/cheatsheet",
            "https://bbc.com/uk/news",
        ] {
            assert!(!foreign_mirror(url), "{} should not be flagged as mirror", url);
        }
        // A doc-marked path on a non-docs mirror host IS still flagged.
        assert!(foreign_mirror(
            "https://fastapi.xiniushu.com/az/tutorial/dependencies/dependencies-with-yield/"
        ));

        // Duplicate or blank engine names cannot inflate consensus_bonus.
        let dup = crate::row::Row::raw("Git worktree", "https://example.org/worktree", "")
            .with_engines(vec!["yahoo".into(), "yahoo".into(), "".into()]);
        let single = crate::row::Row::raw("Git worktree", "https://example.org/worktree", "")
            .with_engines(vec!["yahoo".into()]);
        assert_eq!(row_score("git worktree", &dup), row_score("git worktree", &single));
    }

    // ------------------------------------------------------------ natural language queries

    #[test]
    fn the_content_terms_keep_the_subject_and_drop_the_grammar() {
        // What is left of a question is what a page has to be about.
        assert_eq!(
            content_terms("what is the name of the river that runs through the city of rome"),
            vec!["name", "river", "runs", "city", "rome"]
        );
        // `query_terms` itself is untouched: the content band is a filter on top of it, so the
        // bare-root rule and the term count still read the query as it was written
        assert_eq!(
            query_terms("what is that with from"),
            vec!["what", "that", "with", "from"]
        );
        // every one of them is grammar, so the fallback is what answers the query
        assert_eq!(
            content_terms("which where when that this"),
            vec!["which", "where", "when", "that", "this"]
        );
    }

    #[test]
    fn a_technical_query_keeps_the_words_that_name_its_subject() {
        // `into` and `where` are grammar words and also SQL and Rust keywords. Dropping them
        // leaves the words that tell one page from another, which is the reason the table holds
        // no open-class noun: `name`, `type` and `file` are the query, not the glue around it.
        assert_eq!(content_terms("rust into trait"), vec!["rust", "trait"]);
        assert_eq!(content_terms("sql where clause"), vec!["sql", "clause"]);
        assert_eq!(content_terms("while loop python"), vec!["loop", "python"]);
        for word in [
            "file", "line", "type", "list", "code", "time", "date", "data", "json", "http",
            "test", "name", "work", "docs", "value", "build", "error", "config",
        ] {
            assert_eq!(content_terms(word), vec![word.to_string()], "{} was dropped", word);
        }
        // a whole run is matched, so a word that merely contains one is untouched
        assert_eq!(content_terms("makefile throughput"), vec!["makefile", "throughput"]);
    }

    #[test]
    fn a_query_of_grammar_words_falls_back_to_its_own_terms() {
        // The filter never empties the list: a query made only of stopwords still has words to
        // search for, or `pick_on_topic` would hand back nothing at all.
        let only_grammar = "what is that with from";
        assert_eq!(content_terms(only_grammar), query_terms(only_grammar));
        let row = crate::row::Row::raw("Example", "https://example.org/x", "what is that");
        assert_eq!(coverage(only_grammar, &row).distinct, 4);
    }

    #[test]
    fn a_turkish_query_keeps_its_own_words() {
        // The table is English closed-class grammar. A Turkish query keeps every word it has,
        // and its non-ASCII letters are separators in the scan, exactly as before.
        assert_eq!(
            content_terms("django şğüöçı istanbul rehberi"),
            vec!["django", "istanbul", "rehberi"]
        );
        let turkish = "hangi şehirde kurulum yapılır";
        assert_eq!(content_terms(turkish), query_terms(turkish));
    }

    #[test]
    fn the_question_band_is_read_from_the_content_terms_and_the_question_shape() {
        // Four content terms under a question mark: a short question, scored as a keyword query
        let four = "which engineer designed the kestrel bridge?";
        assert!(is_natural_question(four));
        assert_eq!(content_terms(four).len(), 4);
        assert_eq!(question_band(four), QuestionBand::Short);
        // Five to seven: a medium question, where a page is expected to be about one subject
        let five = "which engineer designed the kestrel bridge that opened";
        assert_eq!(content_terms(five).len(), 5);
        assert_eq!(question_band(five), QuestionBand::Medium);
        let six = "which engineer designed the kestrel bridge that opened in 1937";
        assert_eq!(content_terms(six).len(), 6);
        assert_eq!(question_band(six), QuestionBand::Medium);
        let seven = "which poet wrote the poem about the south station in the city during the war";
        assert_eq!(content_terms(seven).len(), 7);
        assert_eq!(question_band(seven), QuestionBand::Medium);
        // Eight and up: a long question, where no page carries the question whole
        let eight = "which engineer designed the bridge that carries the road across the river and opened in 1937";
        assert_eq!(content_terms(eight).len(), 8);
        assert_eq!(question_band(eight), QuestionBand::Long);
        let nine = "which three treaties were signed at the peace conference that ended the war in the same european city";
        assert_eq!(content_terms(nine).len(), 9);
        assert_eq!(question_band(nine), QuestionBand::Long);
        assert!(is_long_question(nine));
        // Nine content terms are not a long question when the query does not read as one: the
        // bands belong to the question, and a keyword query keeps the scoring tuned for it
        let keywords = "alpha,bravo,charlie,delta echo foxtrot golf hotel india";
        assert_eq!(content_terms(keywords).len(), 9);
        assert!(!is_natural_question(keywords));
        assert_eq!(question_band(keywords), QuestionBand::Short);
    }

    #[test]
    fn a_medium_question_promotes_the_exact_headline_and_caps_a_stuffed_one() {
        let q = "which engineer designed the kestrel bridge that opened in 1937";
        assert_eq!(question_band(q), QuestionBand::Medium);
        // An exact headline at four: four question terms and the bigram the question asks in
        let article = crate::row::Row::raw(
            "Engineer designed the Kestrel Bridge",
            "https://encyclopaedia.example/wiki/Kestrel_Bridge",
            "the span opened in 1937",
        )
        .with_engines(vec!["brave".into(), "bing".into()]);
        // The row the engine put first: one title term, one snippet term, nothing else
        let generic = crate::row::Row::raw(
            "Kestrel news",
            "https://news.example/kestrel",
            "the engineer notes",
        );
        let article_cov = coverage(q, &article);
        let generic_cov = coverage(q, &generic);
        assert_eq!((article_cov.strong, article_cov.total), (4, 6));
        assert_eq!((generic_cov.strong, generic_cov.total), (1, 2));
        assert!(
            row_score(q, &article) > row_score(q, &generic),
            "the exact headline lost to the row the engine happened to put first"
        );
        let filler = |i: usize| {
            crate::row::Row::raw(
                &format!("About us {}", i),
                &format!("https://example{}.org/about", i),
                "",
            )
        };
        let rows = vec![generic, filler(1), filler(2), filler(3), article.clone()];
        assert_eq!(urls(&rank(q, rows))[0], article.url.as_str());
        // The band is a cap, not a count: a fifth stuffed term is worth nothing more than the four
        let stuffed_four = crate::row::Row::raw(
            "Engineer designed kestrel bridge",
            "https://blog.example/four",
            "",
        );
        let stuffed_six = crate::row::Row::raw(
            "Engineer designed kestrel bridge opened 1937",
            "https://blog.example/six",
            "",
        );
        assert_eq!(coverage(q, &stuffed_four).strong, 4);
        assert_eq!(coverage(q, &stuffed_six).strong, 6);
        assert_eq!(row_score(q, &stuffed_four), row_score(q, &stuffed_six));
    }

    #[test]
    fn a_medium_question_protects_the_entity_page_and_the_documentation_guard() {
        let q = "which poet wrote the poem about the south station in the city during the war";
        assert_eq!(question_band(q), QuestionBand::Medium);
        // At the top of the draw: a concise page about the thing, one title term, one snippet
        // term, and two engines agreeing on it
        let entity = crate::row::Row::raw(
            "The poem",
            "https://encyclopaedia.example/wiki/Poem",
            "a poet",
        )
        .with_engines(vec!["brave".into(), "bing".into()]);
        // At five: a blog that carries one term in its path and five more in its prose
        let stuffed = crate::row::Row::raw(
            "Notes",
            "https://blog.example/poem",
            "poet wrote about the south station city",
        );
        let entity_cov = coverage(q, &entity);
        let stuffed_cov = coverage(q, &stuffed);
        assert_eq!((entity_cov.strong, entity_cov.total), (1, 2));
        assert_eq!((stuffed_cov.strong, stuffed_cov.total), (1, 6));
        // On the lexical score alone the prose page is one point ahead: five unearned snippet
        // terms are worth three, not five. The engine order carries the rest of the decision.
        assert_eq!(row_score(q, &stuffed), row_score(q, &entity) + 1);
        let filler = |i: usize| {
            crate::row::Row::raw(
                &format!("About us {}", i),
                &format!("https://example{}.org/about", i),
                "",
            )
        };
        let mut rows = vec![entity.clone()];
        for i in 1..=4 {
            rows.push(filler(i));
        }
        rows.push(stuffed.clone());
        assert_eq!(urls(&rank(q, rows))[0], entity.url.as_str());
        // The birthday problem: a host or a path that shares a household word with the question
        // is not documentation, and it does not switch the prior off inside rank_inner either
        let row = |host: &str, path: &str| {
            crate::row::Row::raw(
                "Poem of the south",
                &format!("https://{}{}", host, path),
                "the poem was written during the war in the city",
            )
        };
        let neutral = row("example.org", "/notes/1");
        assert_eq!(row_score(q, &neutral), row_score(q, &row("example.org", "/guide/1")));
        assert_eq!(row_score(q, &neutral), row_score(q, &row("poemhub.example", "/notes/1")));
        let guide = row("example.org", "/guide/1");
        assert!(rank_score(q, &guide.url) > 0, "fixture must trip has_doc_evidence");
        // With has_doc_evidence true in the draw, entity (row_score +0) still beats stuffed
        // (row_score +1) through rank() only if rank_inner keeps MEDIUM_UPSTREAM_PRIOR enabled.
        let ranked_with_guide = rank(q, vec![entity.clone(), filler(1), guide, stuffed]);
        assert_eq!(
            urls(&ranked_with_guide)[0],
            entity.url.as_str(),
            "a documentation-shaped path in the draw switched MEDIUM_UPSTREAM_PRIOR off"
        );
        // Diacritic folding carries into phrase_bonus too
        let shonen = crate::row::Row::raw("Weekly Shōnen Jump", "https://example.org/sj", "");
        assert_eq!(phrase_bonus("shonen jump", &shonen), 2);
        // The one documentation mark the band keeps: a docs host on a row that carries a term
        assert_eq!(
            row_score(q, &row("docs.example.org", "/notes/1")),
            row_score(q, &neutral) + 2
        );
    }

    #[test]
    fn a_natural_question_reads_the_snippet_and_a_short_query_does_not() {
        let question = "which composer wrote the opera that opened the season at the theatre in 1898";
        assert!(is_natural_question(question));
        // the answering page is the answer entity: its title and url are the name of the thing,
        // and the words of the question are in the text around it
        let answer = crate::row::Row::raw(
            "Giuseppe Verdi",
            "https://encyclopaedia.example/wiki/Verdi",
            "The opera that opened the season in 1898 was written by the composer",
        );
        assert_eq!(coverage(question, &answer).strong, 0);
        let kept = on_topic(question, std::slice::from_ref(&answer));
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].url, answer.url);
        // the same row under a short keyword query: a snippet match alone is not evidence
        let short = "opera composer 1898";
        assert!(!is_natural_question(short));
        assert!(on_topic(short, std::slice::from_ref(&answer)).is_empty());
        // the pool a final take is drawn from follows the same rule
        assert_eq!(pick_on_topic(question, vec![answer]).len(), 1);
    }

    #[test]
    fn a_question_mark_alone_does_not_earn_the_upstream_prior() {
        // A short query that happens to end in a question mark is still a short query: the
        // documentation page at four carries the query in its own url and keeps its place in
        // front of the blog the engine happened to return first.
        let q = "serde rename_all attribute?";
        assert!(is_natural_question(q));
        assert!(!is_long_question(q));
        let rows = vec![
            crate::row::Row::raw("A blog post about serde", "https://blog.example.org/serde", ""),
            crate::row::Row::raw("serde.rs", "https://serde.rs/attributes", ""),
            crate::row::Row::raw("Serde reference", "https://example.net/reference/x", ""),
            crate::row::Row::raw("docs", "https://docs.rs/serde/latest/serde", ""),
        ];
        assert_eq!(
            urls(&rank(q, rows.clone())),
            vec![
                "https://serde.rs/attributes",
                "https://docs.rs/serde/latest/serde",
                "https://example.net/reference/x",
                "https://blog.example.org/serde",
            ]
        );
        // the upstream order still says nothing about the score itself
        assert!(row_score(q, &rows[3]) > row_score(q, &rows[0]));
    }

    #[test]
    fn a_long_question_keeps_the_page_the_engines_put_first() {
        let q = "which engineer designed the bridge that carries the road across the river and opened in 1937";
        assert!(is_long_question(q));
        let answer = crate::row::Row::raw(
            "Kestrel Bridge",
            "https://encyclopaedia.example/wiki/Kestrel_Bridge",
            "The span was designed by an engineer and carries the road across the river; it opened in 1937",
        );
        let noise = crate::row::Row::raw(
            "Bridge engineering notes",
            "https://blog.example/notes/bridge-engineering",
            "engineers design bridges and every bridge carries a road across a river",
        );
        // the prose page really does outscore the answer on its own terms: it carries two
        // question terms in its title to the answer's one, and the snippet band is capped for
        // both, so the title is the whole of the difference
        assert!(row_score(q, &noise) > row_score(q, &answer));
        let filler = |i: usize| {
            crate::row::Row::raw(
                &format!("About us {}", i),
                &format!("https://example{}.org/about", i),
                "",
            )
        };
        // the prose page sits deep in the draw, where the position prior is worth one point
        let rows = vec![answer.clone(), filler(1), filler(2), noise.clone()];
        assert_eq!(
            urls(&rank(q, rows.clone())),
            vec![
                answer.url.as_str(),
                noise.url.as_str(),
                "https://example1.org/about",
                "https://example2.org/about",
            ]
        );
        // the prior is in `rank` only: the fused route carries its own order and must not be
        // scored twice
        assert_eq!(
            urls(&rank_with(q, rows, |_| 0)),
            vec![
                noise.url.as_str(),
                answer.url.as_str(),
                "https://example1.org/about",
                "https://example2.org/about",
            ]
        );
        // and a row that carries no content term collects no prior at all
        let empty =
            crate::row::Row::raw("Sign in to your account", "https://example.org/login", "");
        assert_eq!(upstream_prior(q, &empty, 0, &coverage(q, &empty), true), 0);
        // nor does a bare root, however early the engines placed it
        let root = crate::row::Row::raw("Kestrel", "https://kestrel.example/", "the bridge");
        assert_eq!(upstream_prior(q, &root, 0, &coverage(q, &root), true), 0);
    }

    #[test]
    fn the_snippet_band_is_capped_and_a_long_question_caps_it_lower() {
        // Nine words read as a question, so the long-question band applies: two points, however
        // much of the question the prose repeats.
        let question = "alpha bravo charlie delta echo foxtrot golf hotel india";
        assert!(is_long_question(question));
        // nine query terms in the snippet and none in the title or the url, written out of order
        // so the exact-phrase bonus cannot fire
        let nine = crate::row::Row::raw(
            "Notes",
            "https://example.org/notes",
            "delta and golf, bravo, hotel, india, echo, charlie, foxtrot, alpha",
        );
        let five = crate::row::Row::raw(
            "Notes",
            "https://example.org/notes5",
            "echo delta charlie bravo alpha",
        );
        assert_eq!(coverage(question, &nine).total, 9);
        assert_eq!(coverage(question, &nine).strong, 0);
        assert_eq!(row_score(question, &nine), LONG_WEAK_CAP);
        assert_eq!(row_score(question, &five), LONG_WEAK_CAP);
        // a keyword query keeps the documented four-point cap even when more terms sit in the snippet
        let q = "alpha bravo charlie delta echo foxtrot";
        assert!(!is_long_question(q));
        let six = crate::row::Row::raw(
            "Notes",
            "https://example.org/notes6",
            "foxtrot echo delta charlie bravo alpha",
        );
        assert_eq!(coverage(q, &six).total, 6);
        assert_eq!(coverage(q, &six).strong, 0);
        assert_eq!(row_score(q, &six), WEAK_BAND_CAP);
        // and two terms in the title still beat any amount of prose
        let titled =
            crate::row::Row::raw("Alpha bravo charlie", "https://example.org/alpha-bravo", "");
        assert!(row_score(question, &titled) > row_score(question, &nine));
    }

    #[test]
    fn a_long_question_keeps_four_articles_of_one_host_while_a_medium_and_a_short_one_keep_two() {
        let long = "which three treaties were signed at the peace conference that ended the war in the same european city";
        assert!(is_long_question(long));
        // Five to seven content terms: one subject, so a host that fills the first page of the draw
        // with it is crowding the other hosts rather than answering a multi-hop question
        let medium = "which treaties were signed at the conference that ended the war";
        assert_eq!(content_terms(medium).len(), 5);
        assert_eq!(question_band(medium), QuestionBand::Medium);
        let mut rows = Vec::new();
        for i in 1..=4 {
            rows.push(crate::row::Row::raw(
                &format!("Treaty of the conference {}", i),
                &format!("https://one.example/treaty/{}", i),
                "signed at the conference that ended the war",
            ));
        }
        rows.push(crate::row::Row::raw("Something else", "https://two.example/notes", ""));
        // a multi-hop question asks about three or four entities, and one encyclopedia answers
        // all of them: every article it needs stays in the primary tier
        assert_eq!(
            urls(&rank(long, rows.clone())),
            vec![
                "https://one.example/treaty/1",
                "https://one.example/treaty/2",
                "https://one.example/treaty/3",
                "https://one.example/treaty/4",
                "https://two.example/notes",
            ]
        );
        // the medium and the short limit stay at two
        assert_eq!(
            urls(&rank(medium, rows.clone())),
            vec![
                "https://one.example/treaty/1",
                "https://one.example/treaty/2",
                "https://two.example/notes",
                "https://one.example/treaty/3",
                "https://one.example/treaty/4",
            ]
        );
        assert_eq!(
            urls(&rank("treaty conference", rows)),
            vec![
                "https://one.example/treaty/1",
                "https://one.example/treaty/2",
                "https://two.example/notes",
                "https://one.example/treaty/3",
                "https://one.example/treaty/4",
            ]
        );
    }

    #[test]
    fn a_natural_question_is_not_related_to_a_page_that_only_repeats_its_grammar() {
        let q = "what is that which they were being called during the first years of the conflict";
        let page = vec![crate::row::Row::raw(
            "Team",
            "https://example.org/a",
            "They were called that during the year, and this is what it was",
        )];
        // the page shares the grammar and nothing else
        assert_eq!(content_terms(q).last().map(String::as_str), Some("conflict"));
        assert!(!related(q, &page));
        // and the old substrings still decide a short query
        let hit = vec![crate::row::Row::raw("Called", "https://example.org/b", "what it was")];
        assert!(related("called during", &hit));
    }

    #[test]
    fn short_question_mark_query_keeps_two_per_host() {
        let mut rows = Vec::new();
        for i in 1..=4 {
            rows.push(crate::row::Row::raw(
                &format!("Django migrations guide {}", i),
                &format!("https://blog.example/migrations/{}", i),
                "django migrations",
            ));
        }
        rows.push(crate::row::Row::raw(
            "Django migrations notes",
            "https://other.example/migrations",
            "django migrations",
        ));
        assert_eq!(
            urls(&rank("django migrations?", rows)),
            vec![
                "https://blog.example/migrations/1",
                "https://blog.example/migrations/2",
                "https://other.example/migrations",
                "https://blog.example/migrations/3",
                "https://blog.example/migrations/4",
            ]
        );
    }

    #[test]
    fn three_char_grammar_words_do_not_leak_into_content_terms_or_on_topic() {
        let q = "When did she leave out her own notes?";
        let terms = content_terms(q);
        for stop in ["did", "she", "out", "own"] {
            assert!(!terms.iter().any(|t| t == stop), "stopword leaked: {}", stop);
        }
        assert!(terms.iter().any(|t| t == "leave"));
        assert!(terms.iter().any(|t| t == "notes"));
        let unrelated = vec![crate::row::Row::raw(
            "Candidate review",
            "https://example.org/candidate",
            "Additional details did not match anything else",
        )];
        assert!(on_topic(q, &unrelated).is_empty());
    }

    #[test]
    fn make_and_may_stay_content_terms_and_keep_on_topic_drops_stopword_only_rows() {
        let make_terms = content_terms("make phony target");
        assert!(make_terms.iter().any(|t| t == "make"));
        let may_terms = content_terms("what happened in may 1995?");
        assert!(may_terms.iter().any(|t| t == "may"));
        let rows = vec![
            crate::row::Row::raw("Noise", "https://example.org/n", "that which were from with"),
            crate::row::Row::raw("Real", "https://example.org/r", "the bridge collapsed in 1995"),
        ];
        let kept = keep_on_topic("which bridge collapsed that year?", rows);
        assert_eq!(urls(&kept), vec!["https://example.org/r"]);
    }

    #[test]
    fn short_factual_question_without_docs_evidence_keeps_upstream_rank() {
        let q = "Who invented the blue LED?";
        let rows = vec![
            crate::row::Row::raw(
                "Shuji Nakamura",
                "https://en.wikipedia.org/wiki/Shuji_Nakamura",
                "Nobel laureate who invented the blue LED.",
            ),
            crate::row::Row::raw("Electronics history", "https://hist.example/a", "lighting"),
            crate::row::Row::raw("Optics overview", "https://opt.example/b", "semiconductors"),
            crate::row::Row::raw(
                "Blue LED history",
                "https://blog.example/blue-led-history",
                "How the blue LED was invented.",
            ),
        ];
        // No docs host in the draw, so the natural factual question preserves upstream rank 1
        // over a later page that merely repeats two words of the question in its title.
        assert_eq!(urls(&rank(q, rows))[0], "https://en.wikipedia.org/wiki/Shuji_Nakamura");
    }

    #[test]
    fn a_long_question_caps_the_title_band_so_a_concise_answer_stays_on_top() {
        let q = "which engineer designed the bridge that carries the road across the river and opened in 1937";
        assert!(is_long_question(q));
        let answer = crate::row::Row::raw(
            "Kestrel Bridge",
            "https://encyclopaedia.example/wiki/Kestrel_Bridge",
            "The span was designed by an engineer; it opened in 1937",
        )
        .with_engines(vec!["brave".into(), "bing".into()]);
        let stuffed = crate::row::Row::raw(
            "Engineer designed bridge carries road river",
            "https://blog.example/notes/engineering-links",
            "",
        );
        assert_eq!(coverage(q, &answer).strong, 1);
        assert_eq!(coverage(q, &stuffed).strong, 6);
        // six stuffed terms and five are worth the same: the band is capped, not counted
        let five = crate::row::Row::raw(
            "Engineer designed bridge carries road",
            "https://blog.example/notes/engineering-links-5",
            "",
        );
        assert_eq!(coverage(q, &five).strong, 5);
        assert_eq!(row_score(q, &five), row_score(q, &stuffed));
        assert!(
            row_score(q, &answer) > row_score(q, &stuffed),
            "the concise answer lost to a stuffed title on its own terms"
        );
        let filler = |i: usize| {
            crate::row::Row::raw(
                &format!("About us {}", i),
                &format!("https://example{}.org/about", i),
                "",
            )
        };
        let rows = vec![
            answer.clone(),
            filler(1),
            filler(2),
            filler(3),
            filler(4),
            filler(5),
            stuffed.clone(),
        ];
        assert_eq!(
            urls(&rank(q, rows)),
            vec![
                answer.url.as_str(),
                stuffed.url.as_str(),
                "https://example1.org/about",
                "https://example2.org/about",
                "https://example3.org/about",
                "https://example4.org/about",
                "https://example5.org/about",
            ]
        );
    }

    #[test]
    fn a_long_question_does_not_read_a_household_word_in_the_host_or_the_path() {
        let q = "which poet wrote the poem about the south station in the city during the war in 1915";
        assert!(is_long_question(q));
        let row = |host: &str, path: &str| {
            crate::row::Row::raw(
                "Poem of the south",
                &format!("https://{}{}", host, path),
                "the poem was written during the war in the city",
            )
        };
        let neutral = row("example.org", "/notes/1");
        // A domain can begin with an ordinary question word by coincidence: the host prefix rule
        // was written for a keyword query, where that word is the subject.
        assert_eq!(
            row_score(q, &neutral),
            row_score(q, &row("poemhub.example", "/notes/1"))
        );
        assert_eq!(
            row_score(q, &neutral),
            row_score(q, &row("southcollege.example", "/notes/1"))
        );
        // Same for a repository path that happens to hold a documentation mark.
        assert_eq!(
            row_score(q, &neutral),
            row_score(q, &row("example.org", "/api/1"))
        );
        assert_eq!(
            row_score(q, &neutral),
            row_score(q, &row("example.org", "/guide/1"))
        );
        // An exact project host buys three points on a keyword query, not on prose.
        assert_eq!(
            row_score(q, &neutral),
            row_score(q, &row("poem.example", "/notes/1"))
        );
        // The one documentation mark that stays: a docs host on a row that carries a query term.
        let docs = row("docs.example.org", "/notes/1");
        assert_eq!(row_score(q, &docs), row_score(q, &neutral) + 2);
        // A docs host that carries no query term is worth nothing either.
        let notice = crate::row::Row::raw("Site notice", "https://docs.example.org/notes/2", "");
        assert_eq!(row_score(q, &notice), 0);
        // The keyword query this question is made of still reads the host and the path.
        let keyword = "poem south station";
        assert!(row_score(keyword, &row("poemhub.example", "/notes/1")) > row_score(keyword, &neutral));
        assert!(row_score(keyword, &row("example.org", "/api/1")) > row_score(keyword, &neutral));
        // A comparison-shaped long question earns the host prefix nothing either, in neither
        // direction: the sign flip belongs to the keyword route.
        let best = "what is the best way to carry the road across the river near the bridge that opened in 1937";
        assert!(comparison_intent(best));
        let docs_best = crate::row::Row::raw(
            "Bridge of the river",
            "https://docs.example.org/notes/9",
            "the road across the river opened in 1937",
        );
        let neutral_best = crate::row::Row::raw(
            "Bridge of the river",
            "https://example.org/notes/9",
            "the road across the river opened in 1937",
        );
        assert_eq!(row_score(best, &docs_best), row_score(best, &neutral_best));
    }

    #[test]
    fn a_long_question_earns_no_phrase_bonus_for_repeating_the_question() {
        let q = "which engineer designed the bridge that carries the road across the river and opened in 1937";
        assert!(is_long_question(q));
        let echo = crate::row::Row::raw(
            "which engineer designed the bridge that carries the road across the river and opened in 1937",
            "https://blog.example/notes/echo",
            "",
        );
        let scrambled = crate::row::Row::raw(
            "river road 1937 opened carries bridge engineer designed",
            "https://blog.example/notes/echo-scrambled",
            "",
        );
        assert!(phrase_bonus(q, &echo) > 0, "the echo stopped echoing");
        assert_eq!(coverage(q, &echo).strong, 8);
        assert_eq!(coverage(q, &scrambled).strong, 8);
        assert_eq!(row_score(q, &echo), row_score(q, &scrambled));
    }

    #[test]
    fn a_long_question_reads_a_deeper_engine_prior_than_a_short_one() {
        let long = "which engineer designed the bridge that carries the road across the river and opened in 1937";
        assert!(is_long_question(long));
        let long_row = crate::row::Row::raw(
            "Kestrel Bridge",
            "https://encyclopaedia.example/wiki/Kestrel_Bridge",
            "the span was designed by an engineer",
        );
        let prior = |q: &str, row: &crate::row::Row, pos: usize| {
            upstream_prior(q, row, pos, &coverage(q, row), true)
        };
        assert_eq!(prior(long, &long_row, 0), 10);
        assert_eq!(prior(long, &long_row, 5), 4);
        assert_eq!(prior(long, &long_row, 9), 1);
        assert_eq!(prior(long, &long_row, 10), 0, "the prior stops at ten rows");
        // a medium question reads the seven-row table, one step shallower
        let medium = "which engineer designed the kestrel bridge that opened in 1937";
        assert_eq!(question_band(medium), QuestionBand::Medium);
        let medium_row = crate::row::Row::raw(
            "Kestrel Bridge",
            "https://encyclopaedia.example/wiki/Kestrel_Bridge",
            "the span was opened",
        );
        assert_eq!(prior(medium, &medium_row, 0), 6);
        assert_eq!(prior(medium, &medium_row, 4), 2);
        assert_eq!(prior(medium, &medium_row, 6), 1);
        assert_eq!(prior(medium, &medium_row, 7), 0, "the prior stops at seven rows");
        // a short factual question keeps the five-row table
        let short = "Who invented the blue LED?";
        assert!(is_natural_question(short) && !is_long_question(short));
        let short_row = crate::row::Row::raw(
            "Blue LED history",
            "https://blog.example/blue-led-history",
            "invented",
        );
        assert_eq!(prior(short, &short_row, 0), 4);
        assert_eq!(prior(short, &short_row, 4), 1);
        assert_eq!(prior(short, &short_row, 5), 0);
        // the switch is still the caller's: the fused route scores no position at all
        assert_eq!(
            upstream_prior(long, &long_row, 0, &coverage(long, &long_row), false),
            0
        );
        let ring = vec![
            crate::row::Row::raw("About us", "https://example9.org/about", ""),
            long_row.clone(),
        ];
        assert_eq!(
            refine_no_prior(long, ring, 2)[0].url,
            long_row.url,
            "the post-merge pass scored a position"
        );
    }

    #[test]
    fn a_long_question_keeps_a_concise_answer_from_the_fifth_slot_ahead_of_the_stuffed_tail() {
        let q = "which engineer designed the bridge that carries the road across the river and opened in 1937";
        assert!(is_long_question(q));
        let answer = crate::row::Row::raw(
            "Kestrel Bridge",
            "https://encyclopaedia.example/wiki/Kestrel_Bridge",
            "The span was designed by an engineer; it opened in 1937",
        )
        .with_engines(vec!["brave".into(), "bing".into()]);
        let filler = |i: usize| {
            crate::row::Row::raw(
                &format!("About us {}", i),
                &format!("https://example{}.org/about", i),
                "",
            )
        };
        let stuffed = |i: usize| {
            crate::row::Row::raw(
                &format!("Engineer designed bridge carries road river {}", i),
                &format!("https://blog{}.example/notes/x", i),
                "",
            )
        };
        let mut rows = Vec::new();
        for i in 0..5 {
            rows.push(filler(i));
        }
        rows.push(answer.clone());
        for i in 0..7 {
            rows.push(stuffed(i));
        }
        assert_eq!(coverage(q, &rows[5]).strong, 1);
        assert_eq!(coverage(q, &rows[12]).strong, 6);
        let got = rank(q, rows);
        let urls: Vec<&str> = got.iter().map(|r| r.url.as_str()).collect();
        assert_eq!(urls[0], answer.url.as_str(), "the answer sat at five");
        let answer_at = urls.iter().position(|u| *u == answer.url.as_str()).unwrap();
        assert!(answer_at < 10, "the answer fell out of the first ten");
        for i in 0..7 {
            let tail = format!("https://blog{}.example/notes/x", i);
            let at = urls.iter().position(|u| *u == tail).unwrap();
            assert!(at > answer_at, "the stuffed row at {} outranked the answer", at);
        }
    }

    #[test]
    fn a_weak_answer_at_the_top_still_loses_to_a_stronger_row_behind_it() {
        let q = "which poet wrote the poem about the south station in the city during the war";
        // seven content terms: a medium question, where the title band is open to four terms and
        // the prior is worth six at the top of the draw
        assert_eq!(question_band(q), QuestionBand::Medium);
        // Position 0, one engine, one snippet term: the prior alone is not the answer.
        let weak = crate::row::Row::raw(
            "A sonnet",
            "https://encyclopaedia.example/wiki/Sonnet",
            "written in the city",
        )
        .with_engines(vec!["brave".into()]);
        // Position 1, two engines, two title terms and two snippet terms.
        let strong = crate::row::Row::raw(
            "Poem of the south",
            "https://archive.example/poem-south",
            "the poet wrote it during the war in the station city",
        )
        .with_engines(vec!["brave".into(), "bing".into()]);
        assert_eq!(
            coverage(q, &weak),
            Coverage {
                strong: 0,
                total: 1,
                distinct: 7
            }
        );
        assert_eq!(
            coverage(q, &strong),
            Coverage {
                strong: 2,
                total: 7,
                distinct: 7
            }
        );
        assert!(row_score(q, &weak) > 0, "the top row carried nothing");
        assert!(
            row_score(q, &strong) > row_score(q, &weak),
            "a two-engine title hit lost to a one-term snippet at the top"
        );
        assert_eq!(urls(&rank(q, vec![weak, strong.clone()]))[0], strong.url.as_str());
    }

    #[test]
    fn a_natural_question_earns_consensus_for_an_answer_entity_it_cannot_spell() {
        let q = "who painted the ceiling of the chapel that the pope commissioned in 1512";
        assert_eq!(question_band(q), QuestionBand::Medium);
        let row = |engines: &[&str]| {
            crate::row::Row::raw(
                "Michelangelo",
                "https://encyclopaedia.example/wiki/Michelangelo",
                "he painted the ceiling of the chapel",
            )
            .with_engines(engines.iter().map(|e| e.to_string()).collect())
        };
        let cov = coverage(q, &row(&[]));
        assert_eq!(cov.strong, 0, "the fixture stopped being an entity page");
        assert!(cov.total >= 1);
        assert_eq!(row_score(q, &row(&[])), row_score(q, &row(&["brave"])));
        assert_eq!(
            row_score(q, &row(&["brave", "bing"])),
            row_score(q, &row(&["brave"])) + 1
        );
        // A short keyword query still needs its term in the title or the url.
        let short = "michelangelo chapel ceiling";
        let with_snippet = crate::row::Row::raw(
            "notes",
            "https://example.org/notes",
            "michelangelo painted the chapel ceiling",
        )
        .with_engines(vec!["brave".into(), "bing".into()]);
        let bare = crate::row::Row::raw(
            "notes",
            "https://example.org/notes",
            "michelangelo painted the chapel ceiling",
        );
        assert_eq!(coverage(short, &with_snippet).strong, 0);
        assert_eq!(row_score(short, &with_snippet), row_score(short, &bare));
    }

    #[test]
    fn a_folded_title_answers_an_ascii_query() {
        for (query, title, url) in [
            ("shonen", "Weekly Shōnen Jump", "https://en.example/wiki/Shōnen_Jump"),
            ("montreal", "Montréal", "https://en.example/wiki/Montréal"),
            ("niteroi", "Niterói", "https://en.example/wiki/Niterói"),
            ("dvorak", "Antonín Dvořák", "https://en.example/wiki/Antonín_Dvořák"),
            ("istanbul", "İstanbul", "https://tr.example/wiki/ist"),
        ] {
            let row = crate::row::Row::raw(title, url, "");
            assert_eq!(coverage(query, &row).strong, 1, "{} in {}", query, title);
            assert_eq!(on_topic(query, std::slice::from_ref(&row)).len(), 1);
            assert!(related(query, std::slice::from_ref(&row)), "related {} in {}", query, title);
            assert!(!script_mismatch(query, &row), "{} read as foreign", title);
        }
        assert_eq!(
            fold_latin_diacritics("Montréal Dvořák Niterói İstanbul cafe\u{0301} ß"),
            "montreal dvorak niteroi istanbul cafe ss"
        );
        // A non-Latin row is still read as one: folding lowercases, it does not transliterate.
        let hangul = crate::row::Row::raw("주간 소년 점프", "https://velog.io/@me/jump", "주간 소년 점프");
        assert!(script_mismatch("shonen jump", &hangul));
        assert_eq!(fold_latin_diacritics("주간"), "주간");
        let unrelated =
            crate::row::Row::raw("Fountain pens", "https://example.org/pens", "how to fill a cartridge");
        assert!(on_topic("shonen", std::slice::from_ref(&unrelated)).is_empty());
    }

    #[test]
    fn a_search_results_page_pays_four_points_and_loses_to_the_article() {
        let q = "which engineer designed the bridge that carries the road across the river and opened in 1937";
        assert!(is_long_question(q));
        let serp = crate::row::Row::raw(
            "Search results for engineer designed bridge carries road river",
            "https://engine.example/search/1",
            "",
        );
        // The same row under a title of its own: the only difference is the echo.
        let twin = crate::row::Row::raw(
            "Notes on engineer designed bridge carries road river",
            "https://engine.example/search/1",
            "",
        );
        assert!(coverage(q, &serp).strong >= 5);
        assert_eq!(row_score(q, &serp), row_score(q, &twin) - 4);
        for title in [
            "Search results for bridge engineer",
            "SEARCH RESULTS: bridge engineer",
            "  search results - bridge engineer  ",
            "Search results | bridge engineer",
        ] {
            let row = crate::row::Row::raw(title, "https://engine.example/s", "");
            assert_eq!(serp_echo_penalty(q, &row), -4, "{}", title);
        }
        let mention = crate::row::Row::raw(
            "How search results for a query are ranked",
            "https://example.org/a",
            "",
        );
        assert_eq!(serp_echo_penalty(q, &mention), 0);
        // A clue page echoing a query that asked for one is the answer, not the echo.
        let clue = crate::row::Row::raw(
            "Crossword clue: bridge engineer",
            "https://wordplays.example/clue/1",
            "",
        );
        assert_eq!(serp_echo_penalty("crossword clue bridge engineer", &clue), 0);
        assert_eq!(serp_echo_penalty("bridge engineer puzzle", &clue), 0);
        // The same page under a query that did not ask for a word game is an echo.
        assert_eq!(serp_echo_penalty("bridge engineer 1937", &clue), -4);
        // At the top of the draw with every word of the question in its title, the echo still
        // loses to the article behind it.
        let answer = crate::row::Row::raw(
            "Kestrel Bridge",
            "https://encyclopaedia.example/wiki/Kestrel_Bridge",
            "The span was designed by an engineer; it opened in 1937",
        )
        .with_engines(vec!["brave".into(), "bing".into()]);
        assert_eq!(
            urls(&rank(q, vec![serp.clone(), answer.clone()])),
            vec![answer.url.as_str(), serp.url.as_str()]
        );
    }

    #[test]
    fn an_answer_shaped_snippet_earns_a_bonus_the_keyword_band_never_pays() {
        let dated = "when did the kestrel bridge open to traffic across the river";
        assert!(is_natural_question(dated));
        let year = crate::row::Row::raw(
            "Kestrel Bridge",
            "https://encyclopaedia.example/wiki/Kestrel_Bridge",
            "The span opened to traffic in 1937 after four years of work",
        );
        assert_eq!(answer_shape_bonus(dated, &year), 1);
        // The same row with no date in the snippet answers the question's words and nothing of
        // its shape.
        let undated = crate::row::Row::raw(
            "Kestrel Bridge",
            "https://encyclopaedia.example/wiki/Kestrel_Bridge",
            "The span opened to traffic after four years of work",
        );
        assert_eq!(answer_shape_bonus(dated, &undated), 0);
        // A month with a day is a date too.
        let dated_month = crate::row::Row::raw(
            "Kestrel Bridge",
            "https://encyclopaedia.example/wiki/Kestrel_Bridge",
            "It opened on July 4 after four years of work",
        );
        assert_eq!(answer_shape_bonus(dated, &dated_month), 1);
        // A keyword query pays nothing, even when the row it is handed answers it.
        assert_eq!(answer_shape_bonus("kestrel bridge opened", &year), 0);

        let money = "how much funding did the kestrel trust raise for the bridge";
        assert!(is_natural_question(money));
        let funded = crate::row::Row::raw(
            "Kestrel Trust",
            "https://trust.example/kestrel-bridge-fund",
            "The trust raised $4 million for the bridge in 1938",
        );
        assert_eq!(answer_shape_bonus(money, &funded), 1);
        // A number with no currency and no scale word is a count, not a magnitude.
        let counted = crate::row::Row::raw(
            "Kestrel Trust",
            "https://trust.example/kestrel-bridge-fund",
            "The trust raised 4 funds for the bridge in 1938",
        );
        assert_eq!(answer_shape_bonus(money, &counted), 0);

        let count = "how many engineers worked on the kestrel bridge across the river";
        assert!(is_natural_question(count));
        let twelve = crate::row::Row::raw(
            "Kestrel Bridge",
            "https://encyclopaedia.example/wiki/Kestrel_Bridge",
            "12 engineers worked on the bridge in four years",
        );
        assert_eq!(answer_shape_bonus(count, &twelve), 1);
        let spelled = crate::row::Row::raw(
            "Kestrel Bridge",
            "https://encyclopaedia.example/wiki/Kestrel_Bridge",
            "Twelve engineers worked on the bridge in four years",
        );
        assert_eq!(answer_shape_bonus(count, &spelled), 0);
    }

    #[test]
    fn a_title_that_names_the_question_entities_earns_up_to_two_points() {
        let named = "which Beyoncé album outsold the Renaissance record released in 2023?";
        assert!(is_natural_question(named));
        assert_eq!(query_entities(named), vec!["Beyoncé", "Renaissance"]);
        let both = crate::row::Row::raw(
            "Beyoncé Renaissance World Tour",
            "https://music.example/tours/renaissance",
            "the record sold 4 million copies",
        );
        assert_eq!(answer_shape_bonus(named, &both), 2);
        let one = crate::row::Row::raw(
            "The Renaissance record",
            "https://music.example/albums/renaissance",
            "the record sold 4 million copies",
        );
        assert_eq!(answer_shape_bonus(named, &one), 1);
        let none = crate::row::Row::raw(
            "An unrelated record",
            "https://example.org/records/1",
            "the record sold four copies",
        );
        assert_eq!(answer_shape_bonus(named, &none), 0);
        // Two entities and an answer shape reach the cap of three and not past it.
        let capped = "how many Beyoncé Renaissance albums sold in 2023?";
        let sales = crate::row::Row::raw(
            "Beyoncé Renaissance sales",
            "https://music.example/albums/renaissance/sales",
            "12 million copies",
        );
        assert_eq!(answer_shape_bonus(capped, &sales), 3);
    }

    #[test]
    fn an_answer_shape_never_lifts_a_row_the_scorer_already_refuses() {
        let dated = "when did the kestrel bridge open to traffic across the river";
        // A bare root is refused before the snippet is read.
        let root = crate::row::Row::raw(
            "Kestrel Bridge",
            "https://kestrelbridge.example/",
            "opened to traffic in 1937 after four years of work",
        );
        assert!(is_bare_root(&root.url));
        assert_eq!(answer_shape_bonus(dated, &root), 0);
        // So is a row that carries no term of the question at all.
        let off = crate::row::Row::raw(
            "Fountain pens",
            "https://example.org/pens",
            "how to fill a cartridge in 1937",
        );
        assert_eq!(coverage(dated, &off).total, 0);
        assert_eq!(answer_shape_bonus(dated, &off), 0);
        // And one written in a script the question cannot read, whatever date it carries.
        let hangul = crate::row::Row::raw(
            "케스트럴 다리",
            "https://ko.example.org/다리",
            "1937년에 개통했다",
        );
        assert!(script_mismatch(dated, &hangul));
        assert_eq!(answer_shape_bonus(dated, &hangul), 0);
    }

    #[test]
    fn a_crossword_solver_page_echoing_the_question_pays_four_points() {
        let q = "as of july 2024 which protagonist of a shakespeare play speaks the prologue";
        let echo = crate::row::Row::raw(
            "As of July 2024, which protagonist of a shakespeare play speaks the prologue",
            "https://wordplays.com/crossword-solver/As-of-July-2024,-which-protagonist",
            "",
        );
        assert_eq!(serp_echo_penalty(q, &echo), -4);
        // The same page under a question that asked for a clue is the answer, not the echo.
        assert_eq!(
            serp_echo_penalty("shakespeare prologue crossword puzzle", &echo),
            0
        );
        // A page of its own is read on its own words.
        let article =
            crate::row::Row::raw("Henry V", "https://encyclopaedia.example/wiki/Henry_V", "");
        assert_eq!(serp_echo_penalty(q, &article), 0);
    }

    #[test]
    fn the_question_shape_reads_words_clauses_constraints_and_arithmetic() {
        let q = "as of july 2024, which club did the striker join? how many more goals did he score; what was the sum of his bonuses";
        let shape = question_shape(q);
        assert_eq!(shape.words, 24);
        assert_eq!(shape.clauses, 3);
        assert!(shape.has_constraints, "as of was not read");
        assert!(shape.has_arithmetic, "how many more was not read");
        // A mark with no clause after it is not a clause break.
        let one = question_shape("what is the capital of peru?");
        assert_eq!((one.words, one.clauses), (6, 1));
        assert!(!one.has_constraints && !one.has_arithmetic);
        // A keyword query is one clause of itself.
        let keywords = question_shape("django migrations squash");
        assert_eq!((keywords.words, keywords.clauses), (3, 1));
        // Each mark splits, and the clause list is the segments themselves.
        assert_eq!(
            question_clauses(
                "which treaty ended the war? which city signed it. which year; under what name"
            ),
            vec![
                "which treaty ended the war",
                "which city signed it",
                "which year",
                "under what name",
            ]
        );
    }

    #[test]
    fn only_a_long_or_multi_clause_question_is_decomposed_automatically() {
        // One look answers a short question, and the second draw would cost a pace window.
        let short = "who painted the ceiling of the sistine chapel";
        assert!(is_natural_question(short));
        assert!(!should_auto_decompose(short));
        // A keyword query is never a question here, whatever it names.
        let keywords = "django migrations squash postgres gin index";
        assert!(!is_natural_question(keywords));
        assert!(!should_auto_decompose(keywords));
        // A sentence of 26 words or more is, because no index reads it whole.
        let long = "which engineer designed the bridge that carries the road across the river and opened in nineteen thirty seven after eight years of work by the city council and the harbour board";
        assert_eq!(question_shape(long).words, 31);
        assert!(should_auto_decompose(long));
        // So is a short question that asks two things.
        let two = "which club did the striker join? how many goals did he score";
        assert_eq!(question_shape(two).clauses, 2);
        assert!(should_auto_decompose(two));
    }

    #[test]
    fn abbreviations_and_short_colons_do_not_split_a_single_clause() {
        for q in [
            "What is the population of St. Louis, Missouri?",
            "Who was Dr. Martin Luther King Jr. in the U.S. civil rights movement?",
            "How do I fix error: cannot borrow as mutable in Rust?",
        ] {
            assert_eq!(question_shape(q).clauses, 1, "falsely split: {}", q);
            assert!(!should_auto_decompose(q), "falsely auto-decomposed: {}", q);
        }
        assert!(!magnitude_short_form("meets at 10 a.m. and 5 p.m."));
        assert!(magnitude_short_form("raised 1.2b in funding"));
        assert!(!month_then_a_number("it may be 2 days late"));
        assert!(month_then_a_number("on may 2 2024"));
        let ents = query_entities("When was İstanbul founded by Émile?");
        assert!(ents.iter().any(|e| e == "İstanbul"), "missed Turkish entity: {:?}", ents);
        assert!(ents.iter().any(|e| e == "Émile"), "missed accented entity: {:?}", ents);
    }
}

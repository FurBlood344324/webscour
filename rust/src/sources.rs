//! The keyless sources: one free endpoint per kind of question.
//!
//! Each is two things in one place: a pure parser (JSON or feed in, rows out)
//! and the one request that feeds it. The parsers are pure so `--self-test` exercises them with
//! no network - the same rule `search.rs` and `html.rs` follow.
//!
//! Every endpoint here was measured before it was ported: no key, no login, a 200 and a body
//! with the fact in it. The sources that failed that test (Reddit 403, Semantic Scholar 429
//! without a key, GDELT 429, Openverse 403, Mojeek 403, Marginalia's bot wall) are listed here
//! so nobody spends an afternoon rediscovering them.
//!
//! Row shape is the same everywhere: title, url, snippet, plus `published` when the source really
//! carries a publication date. Nothing invents one: a Wikipedia article has no publication date,
//! and pretending its last-edit timestamp is one would corrupt `--fresh`.
//!
//! Two fusion modes sit on top of these sources: `--source research` asks arXiv, OpenAlex,
//! Crossref and GitHub repositories in parallel, and `--source code` asks GitHub repositories,
//! Stack Overflow and Hacker News in parallel. Each row is tagged with the source that found it,
//! duplicates across sources collapse while keeping every provenance, and the merged draw is
//! ranked once by the Hybrid v2 rules in [`util::rank`].

use serde_json::Value;

use crate::net::{self, FetchError};
use crate::row::Row;
use crate::search::{arxiv_search, gh_repos, hn_search, js_num, so_search};
use crate::util;

const JSON_ACCEPT: &str = "application/json";

/// The names `--source` accepts from the API table. `arxiv` is the API route already
/// (`export.arxiv.org`), so `arxiv-api` is an alias for it rather than a second implementation.
///
/// `wikidata` is an entity index and not a search engine: it resolves a name to its item, which is
/// the answer to `who is` and `what is` questions, and it is asked with the question scaffolding
/// already removed ([`clean_entity_query`]) because it matches labels, not sentences.
pub const API_SOURCES: [&str; 20] = [
    "wikipedia",
    "wikidata",
    "openalex",
    "crossref",
    "arxiv",
    "arxiv-api",
    "europepmc",
    "pubmed",
    "pypi",
    "npm",
    "crates",
    "devto",
    "wayback",
    "mdn",
    "archwiki",
    "man",
    "rfc",
    "hf",
    "googlenews",
    "bbc",
];

pub const FRESH_SOURCES: [&str; 2] = ["googlenews", "bbc"];

/// The sources `--source research` asks, in the order their pools are reported.
pub const RESEARCH_SOURCES: [&str; 4] = ["arxiv", "openalex", "crossref", "github"];

/// The sources `--source code` asks.
pub const CODE_SOURCES: [&str; 3] = ["github", "so", "hn"];

/// The SearXNG categories passed through as `--category`. Opt-in and never a default: a category
/// changes which engines answer, so it changes the answer.
pub const CATEGORIES: [&str; 7] = ["general", "it", "science", "news", "images", "files", "social"];

/// Every name `--source` accepts, in one string: the error message and help text are the same
/// list, so a name can never be accepted by the parser and missing from the message that lists it.
pub fn sources_help() -> String {
    let names: Vec<&str> = API_SOURCES
        .iter()
        .copied()
        .filter(|s| *s != "arxiv-api")
        .collect();
    format!(
        "web|github|so|hn|research|code|discourse:<base>|{}",
        names.join("|")
    )
}

// ------------------------------------------------------------------ small helpers

/// True only for a value that carries a month and a day, not just a year.
fn full_date(value: &str) -> bool {
    let b = value.as_bytes();
    b.len() >= 7
        && b[..4].iter().all(|c| c.is_ascii_digit())
        && (b[4] == b'-' || b[4] == b'/')
        && b[5].is_ascii_digit()
        && b[6].is_ascii_digit()
}

/// The many ways these APIs spell a date, to `YYYY-MM-DD`. Empty when it cannot be read.
pub fn iso_date(value: &str) -> String {
    let v = value.trim();
    let b = v.as_bytes();
    if b.len() >= 10
        && b[..4].iter().all(|c| c.is_ascii_digit())
        && b[4] == b'-'
        && b[5..7].iter().all(|c| c.is_ascii_digit())
        && b[7] == b'-'
        && b[8..10].iter().all(|c| c.is_ascii_digit())
    {
        return format!("{}-{}-{}", &v[..4], &v[5..7], &v[8..10]);
    }
    if b.len() >= 10
        && b[..4].iter().all(|c| c.is_ascii_digit())
        && b[4] == b'/'
        && b[5..7].iter().all(|c| c.is_ascii_digit())
        && b[7] == b'/'
        && b[8..10].iter().all(|c| c.is_ascii_digit())
    {
        return format!("{}-{}-{}", &v[..4], &v[5..7], &v[8..10]);
    }
    String::new()
}

pub const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Strip every `<...>` tag. Entities are left as they are: the contract unescapes only
/// in the rss path, which calls `html_unescape` itself; every other source prints the raw text.
pub fn strip_tags(text: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for ch in text.chars() {
        match ch {
            '<' => depth += 1,
            '>' if depth > 0 => depth -= 1,
            c if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

/// The five named entities plus numeric ones. These feeds use nothing more exotic.
pub fn html_unescape(text: &str) -> String {
    let mut out = String::new();
    let bytes: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == '&' {
            let rest: String = bytes[i..].iter().take(12).collect();
            if let Some(semi) = rest.find(';') {
                let entity = &rest[1..semi];
                let replacement = match entity {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "nbsp" => Some('\u{a0}'),
                    other if other.starts_with("#x") || other.starts_with("#X") => {
                        u32::from_str_radix(&other[2..], 16).ok().and_then(char::from_u32)
                    }
                    other if other.starts_with('#') => {
                        other[1..].parse::<u32>().ok().and_then(char::from_u32)
                    }
                    _ => None,
                };
                if let Some(c) = replacement {
                    out.push(c);
                    i += semi + 1;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

fn get_str<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(|x| x.as_str()).unwrap_or("")
}

fn get_arr<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(|x| x.as_array())
        .map(|a| a.as_slice())
        .unwrap_or(&[])
}

// ------------------------------------------------------------------ pure parsers

/// MediaWiki `list=search`. The snippet carries `<span class="searchmatch">` highlight markup and
/// the escaped entities MediaWiki writes its prose with. The tags come off before the entities are
/// decoded, never after: decoding first would turn an escaped `&lt;b&gt;` into a tag `strip_tags`
/// then eats, and a page that prints a literal `<b>` would lose it.
pub fn parse_wikipedia(doc: &Value) -> Vec<Row> {
    let mut out = Vec::new();
    for it in get_arr(doc.get("query").unwrap_or(&Value::Null), "search") {
        let title = get_str(it, "title").trim();
        if title.is_empty() {
            continue;
        }
        let snippet = html_unescape(&strip_tags(get_str(it, "snippet")));
        let slug = util::quote(&title.replace(' ', "_"), "()_,-");
        out.push(Row::new(
            title,
            &format!("https://en.wikipedia.org/wiki/{}", slug),
            &snippet,
        ));
    }
    out
}

/// The spelling MediaWiki suggests for a query it answered under a correction: `who is marie
/// curie` comes back with `maria curie`, while the rows above it are the answer to the question as
/// asked. Reported, never followed on its own: re-asking would spend a second request of someone
/// else's endpoint without the caller knowing it happened.
pub fn wikipedia_suggestion(body: &str) -> Option<String> {
    let doc: Value = serde_json::from_str(body).ok()?;
    let suggestion = doc
        .get("query")
        .and_then(|q| q.get("searchinfo"))
        .and_then(|i| i.get("suggestion"))
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .trim();
    if suggestion.is_empty() {
        None
    } else {
        Some(suggestion.to_string())
    }
}

/// The English scaffolding a question carries in front of the name it is really about.
/// `wbsearchentities` matches labels and aliases and does no full text, so `who is` is spent on a
/// label nobody has. Longest first, so `tell me about` is not read as `tell me`.
const ENTITY_PREFIXES: [&str; 11] = [
    "tell me about",
    "who were",
    "who was",
    "who is",
    "what was",
    "what are",
    "what is",
    "where is",
    "the",
    "an",
    "a",
];

/// The subject of a question, for an index that matches names.
///
/// `who is Marie Curie?` is a question about a person, and an entity index knows the person, not
/// the sentence: the interrogative and the article come off the front, the question mark comes off
/// the end, and runs of whitespace collapse to one space. The query is asked as written when
/// nothing but scaffolding is left, because an empty search parameter is a request spent on
/// nothing.
pub fn clean_entity_query(query: &str) -> String {
    let base = collapse(query.trim().trim_end_matches('?'));
    let mut rest = base.clone();
    loop {
        // `to_ascii_lowercase` maps one byte to one byte, so an offset in the lowercased copy is
        // the same offset in `rest`, and every prefix is ASCII: the slice cannot split a char.
        let lower = rest.to_ascii_lowercase();
        let mut cut: Option<usize> = None;
        for prefix in ENTITY_PREFIXES {
            if let Some(tail) = lower.strip_prefix(prefix) {
                // A prefix is a whole word: `theatre` keeps its `the`.
                if tail.is_empty() || tail.starts_with(char::is_whitespace) {
                    cut = Some(prefix.len());
                    break;
                }
            }
        }
        let Some(len) = cut else { return rest };
        let tail = rest[len..].trim();
        if tail.is_empty() {
            return base;
        }
        rest = tail.to_string();
    }
}

/// `display.<field>.value`: the per-language text an entry can carry beside the flat
/// `label`/`description` fields, which are the ones that go missing first.
fn display_value<'a>(item: &'a Value, field: &str) -> &'a str {
    item.get("display")
        .and_then(|d| d.get(field))
        .and_then(|d| d.get("value"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
}

/// The page an entry names. The payload's own `url` is protocol relative
/// (`//www.wikidata.org/wiki/Q7186`) and is never printed as written; the id is the same page in a
/// form that cannot be relative.
fn wikidata_url(item: &Value) -> String {
    let id = get_str(item, "id").trim();
    if !id.is_empty() {
        return format!("https://www.wikidata.org/wiki/{}", id);
    }
    let url = get_str(item, "url").trim();
    if let Some(host) = url.strip_prefix("//") {
        format!("https://{}", host)
    } else if url.starts_with("http://") || url.starts_with("https://") {
        url.to_string()
    } else {
        String::new()
    }
}

/// Wikidata's `wbsearchentities`: `search[]` carries an entity id, its label and one line of
/// prose, which is what a `who is` or `what is` question is asking for.
///
/// The route is an entity index, not a search engine: `title` comes from `label` (then
/// `display.label.value`, then the entry's own `title`), `snippet` from `description` (then
/// `display.description.value`), and there is no publication date to carry. An entry with neither
/// a label nor a description is a Q-id with no prose: nothing to print, so no row. The body is
/// taken as written because this parser is also the one the live fetcher uses; a body that is not
/// JSON yields no rows rather than a guess.
pub fn parse_wikidata(body: &str, limit: usize) -> Vec<Row> {
    let Ok(doc) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    wikidata_rows(&doc, limit)
}

/// The row half of [`parse_wikidata`], for a body the caller already parsed.
fn wikidata_rows(doc: &Value, limit: usize) -> Vec<Row> {
    let mut out = Vec::new();
    for item in get_arr(doc, "search") {
        let flat_label = get_str(item, "label").trim();
        let label = if flat_label.is_empty() {
            display_value(item, "label").trim()
        } else {
            flat_label
        };
        let flat_description = get_str(item, "description").trim();
        let description = if flat_description.is_empty() {
            display_value(item, "description").trim()
        } else {
            flat_description
        };
        if label.is_empty() && description.is_empty() {
            continue;
        }
        let url = wikidata_url(item);
        if url.is_empty() {
            continue;
        }
        let mut title = label;
        if title.is_empty() {
            title = get_str(item, "title").trim();
        }
        if title.is_empty() {
            title = get_str(item, "id").trim();
        }
        out.push(Row::new(title, &url, description).with_engines(vec!["wikidata".to_string()]));
    }
    out.truncate(limit);
    out
}

/// OpenAlex knows the year and nothing finer, and a year sorted against a full date is a lie
/// about precision, so `published` stays empty and the year lives in the snippet.
pub fn parse_openalex(doc: &Value) -> Vec<Row> {
    let mut out = Vec::new();
    for w in get_arr(doc, "results") {
        let year = w.get("publication_year").cloned().unwrap_or(Value::Null);
        let venue = w
            .get("best_oa_location")
            .and_then(|l| l.get("source"))
            .and_then(|s| s.get("display_name"))
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .to_string();
        let mut title = get_str(w, "display_name").to_string();
        if title.is_empty() {
            title = get_str(w, "title").to_string();
        }
        let mut bits: Vec<String> = Vec::new();
        if !year.is_null() {
            let y = js_num(&year);
            if !y.is_empty() && y != "null" {
                bits.push(y);
            }
        }
        if !venue.is_empty() {
            bits.push(venue);
        }
        bits.push(format!(
            "{} citations",
            w.get("cited_by_count").map(js_num).unwrap_or_else(|| "0".into())
        ));
        let mut url = get_str(w, "doi").to_string();
        if url.is_empty() {
            url = get_str(w, "id").to_string();
        }
        if let Some(rest) = url.strip_prefix("https://doi.org/https://") {
            url = rest.to_string();
        }
        let year_text = if year.is_null() { String::new() } else { js_num(&year) };
        let published = if full_date(&year_text) { iso_date(&year_text) } else { String::new() };
        out.push(Row::dated(&title, &url, &bits.join(" · "), &published));
    }
    out
}

pub fn parse_crossref(doc: &Value) -> Vec<Row> {
    let mut out = Vec::new();
    let message = doc.get("message").cloned().unwrap_or(Value::Null);
    for it in get_arr(&message, "items") {
        let title = it
            .get("title")
            .and_then(|t| t.as_array())
            .and_then(|a| a.first())
            .and_then(|t| t.as_str())
            .unwrap_or("");
        if title.is_empty() {
            continue;
        }
        let date: Vec<Value> = it
            .get("issued")
            .and_then(|i| i.get("date-parts"))
            .and_then(|d| d.as_array())
            .and_then(|a| a.first())
            .and_then(|p| p.as_array())
            .cloned()
            .unwrap_or_default();
        let published = if date.len() >= 3 {
            date.iter()
                .map(|p| format!("{:02}", p.as_u64().unwrap_or(0)))
                .collect::<Vec<_>>()
                .join("-")
        } else {
            String::new()
        };
        let venue = it
            .get("container-title")
            .and_then(|c| c.as_array())
            .and_then(|a| a.first())
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let mut bits: Vec<String> = Vec::new();
        if !venue.is_empty() {
            bits.push(venue.to_string());
        }
        if let Some(n) = it.get("is-referenced-by-count") {
            if n.as_u64().unwrap_or(0) != 0 {
                bits.push(format!("{} citations", js_num(n)));
            }
        }
        let mut url = get_str(it, "URL").to_string();
        if url.is_empty() {
            let doi = get_str(it, "DOI");
            if !doi.is_empty() {
                url = format!("https://doi.org/{}", doi);
            }
        }
        out.push(Row::dated(title, &url, &bits.join(" · "), &published));
    }
    out
}

/// Atom, with the one field `search::parse_arxiv` drops: `<published>`.
pub fn parse_arxiv_api(xml_text: &str) -> Vec<Row> {
    let doc = match roxmltree::Document::parse(xml_text) {
        Ok(d) => d,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    for entry in doc
        .descendants()
        .filter(|n| n.has_tag_name((ATOM_NS, "entry")))
    {
        let text = |name: &str| -> String {
            entry
                .children()
                .find(|c| c.has_tag_name((ATOM_NS, name)))
                .and_then(|c| c.text())
                .unwrap_or("")
                .to_string()
        };
        let published = iso_date(&text("published"));
        out.push(Row::dated(
            &text("title"),
            text("id").trim(),
            &text("summary"),
            &published,
        ));
    }
    out
}

const ATOM_NS: &str = "http://www.w3.org/2005/Atom";

pub fn parse_europepmc(doc: &Value) -> Vec<Row> {
    let mut out = Vec::new();
    let list = doc.get("resultList").cloned().unwrap_or(Value::Null);
    for it in get_arr(&list, "result") {
        let title = get_str(it, "title").to_string();
        if get_str(it, "source") == "PPR" && title.is_empty() {
            continue;
        }
        let url = if !get_str(it, "doi").is_empty() {
            format!("https://doi.org/{}", get_str(it, "doi"))
        } else if !get_str(it, "pmid").is_empty() {
            format!("https://pubmed.ncbi.nlm.nih.gov/{}/", get_str(it, "pmid"))
        } else {
            format!(
                "https://europepmc.org/article/{}/{}",
                get_str(it, "source"),
                get_str(it, "id")
            )
        };
        let bits: Vec<String> = [get_str(it, "journalTitle"), get_str(it, "authorString")]
            .iter()
            .filter(|b| !b.is_empty())
            .map(|b| b.to_string())
            .collect();
        let raw_date = if !get_str(it, "firstPublicationDate").is_empty() {
            get_str(it, "firstPublicationDate")
        } else {
            get_str(it, "pubYear")
        };
        out.push(Row::dated(&title, &url, &bits.join(" · "), &iso_date(raw_date)));
    }
    out
}

/// `esummary.fcgi`: `result.uids` is the order, and the same keys also hold the records.
pub fn parse_pubmed(doc: &Value) -> Vec<Row> {
    let result = doc.get("result").cloned().unwrap_or(Value::Null);
    let mut out = Vec::new();
    for uid in get_arr(&result, "uids") {
        let uid_text = js_num(uid);
        let it = result.get(&uid_text).cloned().unwrap_or(Value::Null);
        let title = get_str(&it, "title").trim_end_matches('.').to_string();
        if title.is_empty() {
            continue;
        }
        let journal = if !get_str(&it, "fulljournalname").is_empty() {
            get_str(&it, "fulljournalname")
        } else {
            get_str(&it, "source")
        };
        out.push(Row::dated(
            &title,
            &format!("https://pubmed.ncbi.nlm.nih.gov/{}/", uid_text),
            journal,
            &pubmed_date(&it),
        ));
    }
    out
}

/// `2026 Nov 13` and `2026 Nov` are the two shapes esummary uses.
fn pubmed_date(record: &Value) -> String {
    let text = get_str(record, "pubdate");
    let parts: Vec<&str> = text.split_whitespace().collect();
    if parts.len() < 2 || parts[0].len() != 4 || !parts[0].chars().all(|c| c.is_ascii_digit()) {
        return String::new();
    }
    let month = match MONTHS.iter().position(|m| *m == parts[1]) {
        Some(i) => i + 1,
        None => 1,
    };
    let day = parts
        .get(2)
        .and_then(|d| d.parse::<u32>().ok())
        .unwrap_or(1);
    format!("{}-{:02}-{:02}", parts[0], month, day)
}

pub fn parse_pypi(doc: &Value) -> Vec<Row> {
    let info = doc.get("info").cloned().unwrap_or(Value::Null);
    let version = get_str(&info, "version").to_string();
    let files = doc
        .get("releases")
        .and_then(|r| r.get(&version))
        .and_then(|f| f.as_array())
        .cloned()
        .unwrap_or_default();
    let mut uploaded = String::new();
    if let Some(first) = files.first() {
        let raw = if !get_str(first, "upload_time_iso_8601").is_empty() {
            get_str(first, "upload_time_iso_8601")
        } else {
            get_str(first, "upload_time")
        };
        uploaded = raw.chars().take(10).collect();
    }
    let mut bits: Vec<String> = vec![
        if version.is_empty() { "?".into() } else { version },
        get_str(&info, "summary").to_string(),
    ];
    if !get_str(&info, "requires_python").is_empty() {
        bits.push(format!("python {}", get_str(&info, "requires_python")));
    }
    if !uploaded.is_empty() {
        bits.push(format!("released {}", uploaded));
    }
    let url = if !get_str(&info, "project_url").is_empty() {
        get_str(&info, "project_url")
    } else {
        get_str(&info, "package_url")
    };
    vec![Row::dated(
        get_str(&info, "name"),
        url,
        &bits
            .iter()
            .filter(|b| !b.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join(" · "),
        &uploaded,
    )]
}

pub fn parse_npm(doc: &Value) -> Vec<Row> {
    let mut bits: Vec<String> = vec![
        if get_str(doc, "version").is_empty() {
            "?".into()
        } else {
            get_str(doc, "version").to_string()
        },
        get_str(doc, "description").to_string(),
    ];
    match doc.get("license") {
        Some(Value::String(s)) if !s.is_empty() => bits.push(s.clone()),
        Some(Value::Object(_)) => bits.push("see license".into()),
        _ => {}
    }
    if let Some(node) = doc.get("engines").and_then(|e| e.get("node")).and_then(|n| n.as_str()) {
        bits.push(format!("node {}", node));
    }
    if let Some(dep) = doc.get("deprecated") {
        let text = match dep {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        if !text.is_empty() {
            bits.push(format!("DEPRECATED: {}", text));
        }
    }
    let repo_url = doc
        .get("repository")
        .and_then(|r| r.get("url").and_then(|u| u.as_str()))
        .unwrap_or("");
    let mut url = if repo_url.is_empty() {
        get_str(doc, "homepage").to_string()
    } else {
        repo_url.to_string()
    };
    url = url.replace("git+", "");
    if url.ends_with(".git") {
        url.truncate(url.len() - 4);
    }
    vec![Row::new(
        get_str(doc, "name"),
        &url,
        &bits
            .iter()
            .filter(|b| !b.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join(" · "),
    )]
}

pub fn parse_crates(doc: &Value) -> Vec<Row> {
    let krate = doc.get("crate").cloned().unwrap_or(Value::Null);
    let versions = get_arr(doc, "versions");
    let mut bits: Vec<String> = vec![
        if get_str(&krate, "max_version").is_empty() {
            "?".into()
        } else {
            get_str(&krate, "max_version").to_string()
        },
        get_str(&krate, "description").to_string(),
    ];
    if let Some(d) = krate.get("recent_downloads") {
        if d.as_u64().unwrap_or(0) != 0 {
            bits.push(format!("{} downloads (90d)", js_num(d)));
        }
    }
    let updated: String = get_str(&krate, "updated_at").chars().take(10).collect();
    if !updated.is_empty() {
        bits.push(format!("updated {}", updated));
    }
    if let Some(first) = versions.first() {
        if first.get("yanked").and_then(|y| y.as_bool()).unwrap_or(false) {
            bits.push("latest yanked".into());
        }
    }
    let url = if !get_str(&krate, "repository").is_empty() {
        get_str(&krate, "repository")
    } else {
        get_str(&krate, "homepage")
    };
    vec![Row::dated(
        get_str(&krate, "name"),
        url,
        &bits
            .iter()
            .filter(|b| !b.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join(" · "),
        &updated,
    )]
}

pub fn parse_devto(doc: &Value) -> Vec<Row> {
    let mut out = Vec::new();
    for it in doc.as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
        let mut bits: Vec<String> = Vec::new();
        if let Some(m) = it.get("reading_time_minutes") {
            if m.as_u64().unwrap_or(0) != 0 {
                bits.push(format!("{} min read", js_num(m)));
            }
        }
        if let Some(r) = it.get("positive_reactions_count") {
            if r.as_u64().unwrap_or(0) != 0 {
                bits.push(format!("{} reactions", js_num(r)));
            }
        }
        let tags: Vec<String> = get_arr(it, "tag_list")
            .iter()
            .filter_map(|t| t.as_str())
            .take(5)
            .map(|t| t.to_string())
            .collect();
        if !tags.is_empty() {
            bits.push(tags.join(", "));
        }
        out.push(Row::dated(
            get_str(it, "title"),
            get_str(it, "url"),
            &bits.join(" · "),
            &iso_date(get_str(it, "published_at")),
        ));
    }
    out
}

/// CDX JSON: `[[timestamp, original, statuscode], ...]` with a header row.
pub fn parse_wayback(doc: &Value) -> Vec<Row> {
    let mut out = Vec::new();
    for row in doc.as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
        let cells = match row.as_array() {
            Some(c) if c.len() >= 2 => c,
            _ => continue,
        };
        let stamp = match cells[0].as_str() {
            Some(s) => s.to_string(),
            None => continue,
        };
        let original = cells[1].as_str().unwrap_or("").to_string();
        if stamp == "timestamp" || stamp == "urlkey" {
            continue;
        }
        let status = cells
            .get(2)
            .and_then(|v| v.as_str())
            .unwrap_or("?")
            .to_string();
        let date = if stamp.len() >= 8 {
            format!("{}-{}-{}", &stamp[..4], &stamp[4..6], &stamp[6..8])
        } else {
            String::new()
        };
        let head: String = stamp.chars().take(8).collect();
        out.push(Row::dated(
            &format!("{} ({})", original, head),
            &format!("https://web.archive.org/web/{}id_/{}", stamp, original),
            &format!(
                "archived {}, status {}",
                if date.is_empty() { "?".to_string() } else { date.clone() },
                status
            ),
            &date,
        ));
    }
    out
}

/// MDN `api/v1/search`. `mdn_url` is a site path, so the origin is put back in front of it.
/// A document without one is not a page a reader can open, and it is dropped.
pub fn parse_mdn(doc: &Value) -> Vec<Row> {
    let mut out = Vec::new();
    for d in get_arr(doc, "documents") {
        let mdn_url = get_str(d, "mdn_url");
        if mdn_url.is_empty() {
            continue;
        }
        let url = if mdn_url.starts_with("http") {
            mdn_url.to_string()
        } else {
            format!("https://developer.mozilla.org{}", mdn_url)
        };
        let title = get_str(d, "title");
        let title = if title.is_empty() { mdn_url } else { title };
        out.push(Row::new(title, &url, get_str(d, "summary")));
    }
    out
}

/// MediaWiki `list=search`. The snippet carries `<span class="searchmatch">` highlight markup and
/// the escaped entities the API writes its prose with, and both come off before the row is built.
/// A title keeps its slash: `Systemd/Journal` is a subpage, not a path to escape.
pub fn parse_archwiki(doc: &Value) -> Vec<Row> {
    let mut out = Vec::new();
    let query = doc.get("query").unwrap_or(&Value::Null);
    for it in get_arr(query, "search") {
        let title = get_str(it, "title");
        if title.is_empty() {
            continue;
        }
        let slug = util::quote(&title.replace(' ', "_"), "()_,-/");
        out.push(Row::new(
            title,
            &format!("https://wiki.archlinux.org/title/{}", slug),
            &html_unescape(&strip_tags(get_str(it, "snippet"))),
        ));
    }
    out
}

/// Mankier's manpage index: `{"results": [{name, section, description, url}]}`. The title is the
/// page as a manpage spells it, `systemd-cat(1)`, and a result without an http url is not a page
/// a reader can open, so it is dropped rather than printed as a title with nowhere to go.
pub fn parse_man(doc: &Value) -> Vec<Row> {
    let mut out = Vec::new();
    for r in get_arr(doc, "results") {
        let url = get_str(r, "url").trim();
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            continue;
        }
        let name = get_str(r, "name").trim();
        let section = get_str(r, "section").trim();
        let title = match (name.is_empty(), section.is_empty()) {
            (true, _) => url.to_string(),
            (false, true) => name.to_string(),
            (false, false) => format!("{}({})", name, section),
        };
        out.push(Row::new(&title, url, get_str(r, "description")));
    }
    out
}

/// IETF Datatracker's document search: `{"meta": {...}, "objects": [...]}`, one object per
/// internet draft or RFC. The abstract is the snippet, and the page a reader opens is the
/// datatracker's own HTML rendering of the document.
///
/// A document is named by `name` (`rfc9438`); `rfc` carries the same number as a string and
/// `rfc_number` as a JSON number, so a payload that spells only one of them still yields a row.
/// `time` is the datatracker's own stamp on the document, so it is a real date and not a guess.
pub fn parse_rfc(doc: &Value) -> Vec<Row> {
    let mut out = Vec::new();
    for d in get_arr(doc, "objects") {
        let name = get_str(d, "name").trim();
        let number = {
            let spelled = get_str(d, "rfc").trim();
            if !spelled.is_empty() {
                spelled.to_string()
            } else {
                d.get("rfc_number")
                    .and_then(Value::as_u64)
                    .map(|n| n.to_string())
                    .unwrap_or_default()
            }
        };
        if name.is_empty() && number.is_empty() {
            continue;
        }
        let slug = if name.is_empty() {
            format!("rfc{}", number)
        } else {
            name.to_string()
        };
        let label = if number.is_empty() {
            slug.clone()
        } else {
            format!("RFC {}", number)
        };
        let title = match get_str(d, "title").trim() {
            "" => label,
            text => format!("{}: {}", label, text),
        };
        let published = iso_date(get_str(d, "time"));
        out.push(Row::dated(
            &title,
            &format!("https://datatracker.ietf.org/doc/html/{}", slug),
            get_str(d, "abstract"),
            &published,
        ));
    }
    out
}

/// Hugging Face's model search: a bare array, and `pipeline_tag` can be null on a model that has
/// not been tagged. The snippet says what the numbers mean, so a row reads without the JSON.
pub fn parse_hf(doc: &Value) -> Vec<Row> {
    let mut out = Vec::new();
    for m in doc.as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
        let id = get_str(m, "id");
        if id.is_empty() {
            continue;
        }
        let pipeline = get_str(m, "pipeline_tag");
        let downloads = m.get("downloads").and_then(Value::as_u64).unwrap_or(0);
        let likes = m.get("likes").and_then(Value::as_u64).unwrap_or(0);
        let mut parts: Vec<String> = Vec::new();
        if !pipeline.is_empty() {
            parts.push(pipeline.to_string());
        }
        parts.push(format!("{} downloads", downloads));
        parts.push(format!("{} likes", likes));
        out.push(Row::new(
            id,
            &format!("https://huggingface.co/{}", id),
            &parts.join(" \u{b7} "),
        ));
    }
    out
}

/// Mwmbl answers an array, and its title and extract are fragment lists (`[{"value": "..."}]`)
/// so the engine can mark the words it matched: joining the values is the row.
pub fn parse_mwmbl(doc: &Value) -> Vec<Row> {
    let mut out = Vec::new();
    for item in doc.as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
        let url = get_str(item, "url").trim();
        if url.is_empty() {
            continue;
        }
        let title = fragments(item.get("title"));
        let title = if title.is_empty() { url.to_string() } else { title };
        out.push(Row::raw(&title, url, &fragments(item.get("extract"))));
    }
    out
}

/// Purili answers `{"results": [{title, url, description}]}`, one object per row.
pub fn parse_purili(doc: &Value) -> Vec<Row> {
    let mut out = Vec::new();
    for r in get_arr(doc, "results") {
        let url = get_str(r, "url").trim();
        if url.is_empty() {
            continue;
        }
        let title = get_str(r, "title");
        let title = if title.is_empty() { url.to_string() } else { title.to_string() };
        out.push(Row::raw(&title, url, get_str(r, "description")));
    }
    out
}

/// A fragment list as one string. A plain string is read as itself, because one endpoint may
/// answer the same field either way and neither spelling is an error.
fn fragments(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|i| match i {
                Value::String(s) => s.clone(),
                other => get_str(other, "value").to_string(),
            })
            .collect(),
        _ => String::new(),
    }
}

/// RSS 2.0 and Atom, the two shapes a news feed uses. Returns rows with a real date.
pub fn parse_rss(xml_text: &str) -> Vec<Row> {
    let doc = match roxmltree::Document::parse(xml_text) {
        Ok(d) => d,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    for item in doc.descendants() {
        let local = item.tag_name().name();
        if local != "item" && local != "entry" {
            continue;
        }
        let field = |name: &str| -> String {
            item.children()
                .find(|c| c.tag_name().name() == name)
                .and_then(|c| c.text())
                .unwrap_or("")
                .to_string()
        };
        let mut title = html_unescape(&field("title"));
        let mut link = field("link");
        if link.is_empty() {
            if let Some(child) = item
                .children()
                .find(|c| c.tag_name().name() == "link" && c.attribute("href").is_some())
            {
                link = child.attribute("href").unwrap_or("").to_string();
            }
        }
        let raw_date = {
            let p = field("pubDate");
            let q = field("published");
            let r = field("updated");
            if !p.is_empty() {
                p
            } else if !q.is_empty() {
                q
            } else {
                r
            }
        };
        let mut published = iso_date(&raw_date);
        if published.is_empty() {
            published = rfc822_date(&raw_date);
        }
        let source = html_unescape(&field("source"));
        if !source.is_empty() {
            let suffix = format!(" - {}", source);
            if title.ends_with(&suffix) {
                title.truncate(title.len() - suffix.len());
                title = title.trim_end().to_string();
            }
        }
        let desc = {
            let d = field("description");
            if d.is_empty() {
                field("summary")
            } else {
                d
            }
        };
        let mut snippet = collapse(&html_unescape(&strip_tags(&desc)));
        // Google News repeats the headline and then the outlet inside <description>. Left alone
        // that prints the title three times per row and reads as a bug in the output.
        if !title.is_empty() && snippet.to_lowercase().starts_with(&title.to_lowercase()) {
            snippet = snippet[title.len()..]
                .trim_start_matches([' ', '-', '|', ':'])
                .to_string();
        }
        for repeat in [&title, &source] {
            if repeat.is_empty() {
                continue;
            }
            let low = snippet.to_lowercase();
            let needle = repeat.to_lowercase();
            if low.ends_with(&needle) {
                let cut = snippet.len() - repeat.len();
                snippet = snippet[..cut].trim_end_matches([' ', '-', '|', ':']).to_string();
            }
        }
        let snippet = collapse(&snippet);
        let snippet = if source.is_empty() {
            snippet
        } else if snippet.is_empty() {
            source.clone()
        } else {
            format!("{} · {}", source, snippet)
        };
        out.push(Row::dated(&title, &link, &snippet, &published));
    }
    out
}

fn collapse(text: &str) -> String {
    text.replace('\u{a0}', " ").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `Sat, 14 Nov 2026 19:43:32 GMT` -> `2026-11-14`. Empty when it is not that shape.
pub fn rfc822_date(text: &str) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| if c.is_ascii_alphabetic() || c.is_ascii_digit() || c == ' ' { c } else { ' ' })
        .collect();
    let parts: Vec<&str> = cleaned.split_whitespace().collect();
    for i in 0..parts.len().saturating_sub(2) {
        let day = parts[i];
        let month = parts[i + 1];
        let year = parts[i + 2];
        if year.len() != 4 || !year.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if let Some(m) = MONTHS.iter().position(|x| *x == month) {
            if let Ok(d) = day.parse::<u32>() {
                return format!("{}-{:02}-{:02}", year, m + 1, d);
            }
        }
    }
    String::new()
}

// ------------------------------------------------------------------ fusion

/// Tag every row that does not name its upstream yet, so a fused row always says which source
/// found it. A row that already carries provenance keeps it: only a blank list is filled.
pub fn tag_source(mut rows: Vec<Row>, name: &str) -> Vec<Row> {
    for row in &mut rows {
        if row.engines.is_empty() {
            row.engines = vec![name.to_string()];
        }
    }
    rows
}

/// Round-robin pools into one draw: no source's own order decides a tie on the whole bundle,
/// and the first pool still leads the first round.
fn interleave(pools: Vec<Vec<Row>>) -> Vec<Row> {
    let mut chains: Vec<std::vec::IntoIter<Row>> = pools.into_iter().map(Vec::into_iter).collect();
    let mut out: Vec<Row> = Vec::new();
    loop {
        let mut moved = false;
        for chain in &mut chains {
            if let Some(row) = chain.next() {
                out.push(row);
                moved = true;
            }
        }
        if !moved {
            return out;
        }
    }
}

/// The key two research rows share when they name one paper: [`util::canonical_key`] plus the
/// spellings that name the same work rather than two pages. An arXiv landing page and its PDF
/// route lose the version suffix, the `/abs/` and `/pdf/` routes, and the arXiv DOI
/// (`10.48550/arXiv.<id>`) lands on the same key, so an OpenAlex or Crossref hit for that DOI
/// joins the arXiv row. The `doi.org` and `dx.doi.org` spellings of one DOI collapse as well.
pub fn research_dedupe_key(url: &str) -> String {
    let key = util::canonical_key(url);
    let (host, path) = match key.find('/') {
        Some(i) => (&key[..i], &key[i..]),
        None => (key.as_str(), ""),
    };
    if host == "arxiv.org" || host.ends_with(".arxiv.org") {
        if let Some(id) = arxiv_path_id(path) {
            return format!("arxiv:{}", id);
        }
    }
    if host == "doi.org" || host == "dx.doi.org" {
        let doi = path
            .split('?')
            .next()
            .unwrap_or("")
            .trim_start_matches('/')
            .trim_end_matches('/')
            .to_ascii_lowercase();
        if let Some(id) = doi.strip_prefix("10.48550/arxiv.") {
            return format!("arxiv:{}", strip_version(id));
        }
        if !doi.is_empty() {
            return format!("doi:{}", doi);
        }
    }
    key
}

/// The paper id in an arXiv path: `/abs/1706.03762v7`, `/pdf/1706.03762`, `/html/1706.03762v1`
/// and an old-style `abs/hep-th/9901001v2` all yield the lowercased id without its version.
fn arxiv_path_id(path: &str) -> Option<String> {
    let lower = path
        .split('?')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let rest = lower
        .strip_prefix("/abs/")
        .or_else(|| lower.strip_prefix("/pdf/"))
        .or_else(|| lower.strip_prefix("/html/"))?
        .trim_end_matches('/');
    let id = strip_version(rest);
    if id.is_empty() {
        None
    } else {
        Some(id)
    }
}

/// The words an arXiv query never needs. They name the corpus or the artifact, not the subject,
/// and arXiv's `all:` search matches every token against a paper's title and abstract, where
/// "original" and "paper" rarely appear.
const ARXIV_META_WORDS: [&str; 6] = ["paper", "arxiv", "preprint", "study", "original", "pdf"];

/// The arXiv search a question should spend: the same words with the meta ones removed.
///
/// A sentence a person writes ("the LoRA original paper") describes the artifact as well as the
/// subject, and every extra token narrows `all:`: keeping them turns a good question into one
/// arXiv answers with nothing. Whole words only, so `paperless` and `pdfium` survive, and a query
/// that is nothing but meta words is returned as written rather than emptied.
pub fn clean_arxiv_query(query: &str) -> String {
    let words: Vec<&str> = query.split_whitespace().collect();
    let kept: Vec<&str> = words
        .iter()
        .copied()
        .filter(|word| {
            let bare = word.trim_matches(|c: char| !c.is_ascii_alphanumeric());
            !ARXIV_META_WORDS.contains(&bare.to_ascii_lowercase().as_str())
        })
        .collect();
    if kept.is_empty() || kept.len() == words.len() {
        return query.to_string();
    }
    kept.join(" ")
}

/// The words a Datatracker title search should not spend: they name the corpus, not the subject,
/// and `title__icontains` is a substring match on RFC titles.
const RFC_META_WORDS: [&str; 5] = ["rfc", "ietf", "standard", "spec", "protocol"];

/// The RFC number a question names, when it names one: `rfc9438`, `rfc 9438` and `ietf 9438` all
/// mean 9438, and a bare number in another sentence (`802.11`) is not reported by RFC.
///
/// A number is read only next to the word that makes it an RFC number, because a stray three or
/// four digit token in a web question is usually a version, a port or a year.
pub fn rfc_number(query: &str) -> Option<String> {
    let words: Vec<String> = query
        .split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_ascii_alphanumeric())
                .to_ascii_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect();
    for (i, word) in words.iter().enumerate() {
        if let Some(rest) = word.strip_prefix("rfc") {
            let rest = rest.strip_prefix('-').unwrap_or(rest);
            if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
                return Some(rest.to_string());
            }
        }
        if word == "rfc" || word == "ietf" {
            if let Some(next) = words.get(i + 1) {
                if next.len() >= 3 && next.chars().all(|c| c.is_ascii_digit()) {
                    return Some(next.clone());
                }
            }
        }
    }
    None
}

/// The Datatracker filter for one question.
///
/// `title__icontains` is a substring match on an RFC title, so the whole sentence is not a filter
/// it can answer: the meta words come out and the most distinctive remaining term goes in. A
/// question that names a number is asked by name instead, which is the one filter that answers
/// `rfc 9438` exactly.
pub fn rfc_params(query: &str) -> String {
    if let Some(number) = rfc_number(query) {
        return format!("name=rfc{}", number);
    }
    let terms = util::query_terms(query);
    let subject = terms
        .iter()
        .filter(|t| !RFC_META_WORDS.contains(&t.as_str()))
        .max_by_key(|t| t.chars().count())
        .or_else(|| terms.first())
        .cloned()
        .unwrap_or_else(|| first_word(query));
    format!("title__icontains={}", util::quote_plus(&subject))
}

/// The command a manpage question is really about: `journalctl` from
/// `journalctl --vacuum-time`, and nothing when the question is already one word.
///
/// Mankier searches page names and descriptions, so a flag or an operator in the question makes
/// the search narrower than the answer: the first word that is not a flag is the command, and it
/// is worth one retry when the whole question found no page.
pub fn man_command(query: &str) -> Option<String> {
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.len() < 2 {
        return None;
    }
    let command = words
        .iter()
        .map(|w| w.trim_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')))
        .find(|w| !w.is_empty() && !w.starts_with('-'))?;
    Some(command.to_string())
}

/// `1706.03762v7` and `1706.03762v2.pdf` become `1706.03762`; an id with no version is returned
/// as written.
fn strip_version(text: &str) -> String {
    let text = text.strip_suffix(".pdf").unwrap_or(text);
    let bytes = text.as_bytes();
    let mut cut = bytes.len();
    while cut > 0 && bytes[cut - 1].is_ascii_digit() {
        cut -= 1;
    }
    if cut > 0 && cut < bytes.len() && bytes[cut - 1] == b'v' {
        text[..cut - 1].to_string()
    } else {
        text.to_string()
    }
}

/// Fuse the pools of a bundle: one interleaved draw, one row per page or paper with every source
/// that found it in `engines`, and the Hybrid v2 ranking (coverage, evidence, per-host
/// diversity) over the merged set, cut to `limit`.
pub fn merge_bundle(query: &str, pools: Vec<Vec<Row>>, limit: usize) -> Vec<Row> {
    let rows = interleave(pools);
    let rows = util::dedupe_by(rows, research_dedupe_key);
    util::rank_with(query, rows, |_| 0)
        .into_iter()
        .take(limit)
        .collect()
}

// ------------------------------------------------------------------ the requests

fn first_word(query: &str) -> String {
    query
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_lowercase()
}

pub fn wikipedia(query: &str, limit: usize) -> Result<Vec<Row>, FetchError> {
    let url = format!(
        "https://en.wikipedia.org/w/api.php?action=query&list=search&format=json&srlimit={}&srsearch={}",
        limit,
        util::quote_plus(query)
    );
    let doc = net::get_json_as(&url, Some(JSON_ACCEPT), net::TIMEOUT, net::ARCHIVE_UA)?;
    let mut rows = parse_wikipedia(&doc);
    rows.truncate(limit);
    Ok(rows)
}

/// Wikidata's entity index: one request, `wbsearchentities`, with the question scaffolding taken
/// off the query first. `type=item` keeps properties out of the answer, because a property match
/// (`stated in`, `instance of`) otherwise outranks the entity the question names.
///
/// Wikimedia asks for serial requests and a descriptive caller, which is the reason this is one
/// source and never part of a bundle: nothing here fires twice at `*.wikidata.org` in one second.
pub fn wikidata(query: &str, limit: usize) -> Result<Vec<Row>, FetchError> {
    let url = format!(
        "https://www.wikidata.org/w/api.php?action=wbsearchentities&format=json&language=en&uselang=en&type=item&limit={}&search={}",
        limit,
        util::quote_plus(&clean_entity_query(query))
    );
    let doc = net::get_json_as(&url, Some(JSON_ACCEPT), net::TIMEOUT, net::ARCHIVE_UA)?;
    Ok(wikidata_rows(&doc, limit))
}

pub fn openalex(query: &str, limit: usize) -> Result<Vec<Row>, FetchError> {
    let url = format!(
        "https://api.openalex.org/works?per-page={}&search={}",
        limit,
        util::quote_plus(query)
    );
    let doc = net::get_json(&url, Some(JSON_ACCEPT), net::TIMEOUT)?;
    let mut rows = parse_openalex(&doc);
    rows.truncate(limit);
    Ok(rows)
}

pub fn crossref(query: &str, limit: usize) -> Result<Vec<Row>, FetchError> {
    let url = format!(
        "https://api.crossref.org/works?rows={}&query={}",
        limit,
        util::quote_plus(query)
    );
    let doc = net::get_json(&url, Some(JSON_ACCEPT), net::TIMEOUT)?;
    let mut rows = parse_crossref(&doc);
    rows.truncate(limit);
    Ok(rows)
}

pub fn arxiv_api(query: &str, limit: usize) -> Result<Vec<Row>, FetchError> {
    let url = format!(
        "https://export.arxiv.org/api/query?max_results={}&search_query={}",
        limit,
        util::quote(&format!("all:{}", query), "")
    );
    let resp = net::http(&url, None, None, net::TIMEOUT)?;
    let mut rows = parse_arxiv_api(&resp.body);
    rows.truncate(limit);
    Ok(rows)
}

pub fn europepmc(query: &str, limit: usize) -> Result<Vec<Row>, FetchError> {
    let url = format!(
        "https://www.ebi.ac.uk/europepmc/webservices/rest/search?format=json&pageSize={}&query={}",
        limit,
        util::quote_plus(query)
    );
    let doc = net::get_json(&url, Some(JSON_ACCEPT), net::TIMEOUT)?;
    let mut rows = parse_europepmc(&doc);
    rows.truncate(limit);
    Ok(rows)
}

/// Two calls, because esearch returns ids and esummary returns the facts.
pub fn pubmed(query: &str, limit: usize) -> Result<Vec<Row>, FetchError> {
    let search_url = format!(
        "https://eutils.ncbi.nlm.nih.gov/entrez/eutils/esearch.fcgi?db=pubmed&retmode=json&retmax={}&term={}",
        limit,
        util::quote_plus(query)
    );
    let ids = net::get_json(&search_url, Some(JSON_ACCEPT), net::TIMEOUT)?;
    let found: Vec<String> = ids
        .get("esearchresult")
        .and_then(|r| r.get("idlist"))
        .and_then(|l| l.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str())
                .take(limit)
                .map(|s| s.to_string())
                .collect()
        })
        .unwrap_or_default();
    if found.is_empty() {
        return Ok(Vec::new());
    }
    let summary_url = format!(
        "https://eutils.ncbi.nlm.nih.gov/entrez/eutils/esummary.fcgi?db=pubmed&retmode=json&id={}",
        found.join(",")
    );
    let summary = net::get_json(&summary_url, Some(JSON_ACCEPT), net::TIMEOUT)?;
    let mut rows = parse_pubmed(&summary);
    rows.truncate(limit);
    Ok(rows)
}

pub fn pypi(query: &str, _limit: usize) -> Result<Vec<Row>, FetchError> {
    let name = util::quote(&first_word(query), "");
    let url = format!("https://pypi.org/pypi/{}/json", name);
    let doc = net::get_json(&url, Some(JSON_ACCEPT), net::TIMEOUT)?;
    Ok(parse_pypi(&doc))
}

pub fn npm(query: &str, _limit: usize) -> Result<Vec<Row>, FetchError> {
    let name = util::quote(&first_word(query), "");
    let url = format!("https://registry.npmjs.org/{}/latest", name);
    let doc = net::get_json(&url, Some(JSON_ACCEPT), net::TIMEOUT)?;
    Ok(parse_npm(&doc))
}

pub fn crates(query: &str, _limit: usize) -> Result<Vec<Row>, FetchError> {
    let name = util::quote(&first_word(query), "");
    let url = format!("https://crates.io/api/v1/crates/{}", name);
    // crates.io answers 403 to a client with no contact story in its UA, and it is slower.
    let doc = net::get_json(&url, Some(JSON_ACCEPT), 20)?;
    Ok(parse_crates(&doc))
}

/// dev.to has tags, not full text: the query becomes one tag (`rust`, `async`).
pub fn devto(query: &str, limit: usize) -> Result<Vec<Row>, FetchError> {
    let tag: String = first_word(query)
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .collect();
    let tag = if tag.is_empty() { "webdev".to_string() } else { tag };
    let url = format!(
        "https://dev.to/api/articles?per_page={}&tag={}",
        limit,
        util::quote(&tag, "")
    );
    let doc = net::get_json(&url, Some(JSON_ACCEPT), net::TIMEOUT)?;
    let mut rows = parse_devto(&doc);
    rows.truncate(limit);
    Ok(rows)
}

/// The query is a URL or a host: CDX lists snapshots, newest last.
pub fn wayback(query: &str, limit: usize) -> Result<Vec<Row>, FetchError> {
    let target = util::quote(query.trim(), "");
    let url = format!(
        "https://web.archive.org/cdx/search/cdx?url={}&output=json&limit=-{}&fl=timestamp,original,statuscode&filter=statuscode:200",
        target, limit
    );
    let resp = net::http(&url, None, Some(JSON_ACCEPT), 15)?;
    let body = resp.body.trim();
    let doc: Value = if body.is_empty() {
        Value::Array(vec![])
    } else {
        serde_json::from_str(body).map_err(|e| FetchError::new(format!("invalid JSON: {}", e)))?
    };
    let mut rows = parse_wayback(&doc);
    rows.truncate(limit);
    Ok(rows)
}

/// MDN's documentation search: the one source that answers a web-platform question with the
/// page that defines the thing rather than a blog post about it.
pub fn mdn(query: &str, limit: usize) -> Result<Vec<Row>, FetchError> {
    let url = format!(
        "https://developer.mozilla.org/api/v1/search?q={}&size={}",
        util::quote_plus(query),
        limit
    );
    let doc = net::get_json(&url, Some(JSON_ACCEPT), net::TIMEOUT)?;
    let mut rows = parse_mdn(&doc);
    rows.truncate(limit);
    Ok(rows)
}

/// MediaWiki `list=search` on the Arch wiki: the manual a Linux question is answered from.
pub fn archwiki(query: &str, limit: usize) -> Result<Vec<Row>, FetchError> {
    let url = format!(
        "https://wiki.archlinux.org/api.php?action=query&list=search&srsearch={}&srlimit={}&format=json",
        util::quote_plus(query),
        limit
    );
    let doc = net::get_json(&url, Some(JSON_ACCEPT), net::TIMEOUT)?;
    let mut rows = parse_archwiki(&doc);
    rows.truncate(limit);
    Ok(rows)
}

/// Mankier's manpage index: one JSON call, and the page a command's manual is read from.
///
/// A miss is retried once with the command word alone: `journalctl --vacuum-time` is a
/// question about `journalctl`, and Mankier matches names and descriptions, so the flag that
/// makes the question precise is what makes the search empty.
pub fn man(query: &str, limit: usize) -> Result<Vec<Row>, FetchError> {
    let mut rows = man_matches(query)?;
    if rows.is_empty() {
        if let Some(command) = man_command(query) {
            rows = man_matches(&command)?;
        }
    }
    rows.truncate(limit);
    Ok(rows)
}

fn man_matches(query: &str) -> Result<Vec<Row>, FetchError> {
    let url = format!(
        "https://www.mankier.com/api/v2/mans/?q={}",
        util::quote_plus(query)
    );
    let doc = net::get_json(&url, Some(JSON_ACCEPT), net::TIMEOUT)?;
    Ok(parse_man(&doc))
}

/// The IETF Datatracker: the document an internet standard is specified in.
///
/// The pool is ranked and checked against the question before the cut, because the filter is a
/// substring of one title term and a neighbouring RFC can carry it too: the rows that share the
/// question's terms lead, and the rest are still evidence rather than noise.
pub fn rfc(query: &str, limit: usize) -> Result<Vec<Row>, FetchError> {
    let url = format!(
        "https://datatracker.ietf.org/api/v1/doc/document/?format=json&type=rfc&{}&limit={}",
        rfc_params(query),
        limit.clamp(5, 10)
    );
    let doc = net::get_json(&url, Some(JSON_ACCEPT), net::TIMEOUT)?;
    let rows = parse_rfc(&doc);
    Ok(util::refine(query, rows, limit))
}

/// Hugging Face's model search: the model card, by downloads and likes.
pub fn hf(query: &str, limit: usize) -> Result<Vec<Row>, FetchError> {
    let url = format!(
        "https://huggingface.co/api/models?search={}&limit={}",
        util::quote_plus(query),
        limit
    );
    let doc = net::get_json(&url, Some(JSON_ACCEPT), net::TIMEOUT)?;
    let mut rows = parse_hf(&doc);
    rows.truncate(limit);
    Ok(rows)
}

/// Mwmbl's index, keyless and fast enough to ask before a scraper: one JSON call, no page.
pub fn mwmbl(query: &str, limit: usize) -> Result<Vec<Row>, FetchError> {
    let url = format!(
        "https://mwmbl.org/api/v1/search/?s={}",
        util::quote_plus(query)
    );
    let doc = net::get_json(&url, Some(JSON_ACCEPT), net::TIMEOUT)?;
    let mut rows = parse_mwmbl(&doc);
    rows.truncate(limit);
    Ok(rows)
}

/// Purili's index: the same shape of call as Mwmbl, and its own crawl behind it.
pub fn purili(query: &str, limit: usize) -> Result<Vec<Row>, FetchError> {
    let url = format!(
        "https://puri.li/api/search?q={}&page=1",
        util::quote_plus(query)
    );
    let doc = net::get_json(&url, Some(JSON_ACCEPT), net::TIMEOUT)?;
    let mut rows = parse_purili(&doc);
    rows.truncate(limit);
    Ok(rows)
}

pub fn googlenews(query: &str, limit: usize) -> Result<Vec<Row>, FetchError> {
    let url = format!(
        "https://news.google.com/rss/search?hl=en-US&gl=US&ceid=US:en&q={}",
        util::quote_plus(query)
    );
    let resp = net::http(&url, None, None, net::TIMEOUT)?;
    let mut rows = parse_rss(&resp.body);
    rows.truncate(limit);
    Ok(rows)
}

/// One outlet, no query facility: the query filters its latest feed, newest first.
///
/// A query with no match in the feed returns the newest items rather than nothing, because
/// "what happened today" is the question this source answers and the filter is a convenience.
pub fn bbc(query: &str, limit: usize) -> Result<Vec<Row>, FetchError> {
    let resp = net::http("https://feeds.bbci.co.uk/news/rss.xml", None, None, net::TIMEOUT)?;
    let mut rows = parse_rss(&resp.body);
    rows.sort_by(|a, b| {
        b.published
            .clone()
            .unwrap_or_default()
            .cmp(&a.published.clone().unwrap_or_default())
    });
    let terms = util::words3(query);
    if !terms.is_empty() {
        let hit: Vec<Row> = rows
            .iter()
            .filter(|r| {
                let blob = format!("{} {}", r.title, r.snippet).to_lowercase();
                terms.iter().any(|t| blob.contains(t.as_str()))
            })
            .cloned()
            .collect();
        if !hit.is_empty() {
            rows = hit;
        }
    }
    rows.truncate(limit);
    Ok(rows)
}

/// One source's request: `(query, limit) -> rows`. Named so the table below reads as a table.
pub type Fetcher = fn(&str, usize) -> Result<Vec<Row>, FetchError>;

/// The fetcher table: one name per source, `arxiv-api` an alias rather than a second call.
///
/// Lookup and call are separate on purpose. `--self-test` and the fixture suite check that every
/// declared name is in the table; if that check had to call the fetcher it would put thirteen
/// live requests in a test run, which is both slow and exactly the scraper habit this tool
/// exists not to have.
pub fn fetcher(name: &str) -> Option<Fetcher> {
    let f: Fetcher = match name {
        "wikipedia" => wikipedia,
        "wikidata" => wikidata,
        "openalex" => openalex,
        "crossref" => crossref,
        "arxiv" | "arxiv-api" => arxiv_api,
        "europepmc" => europepmc,
        "pubmed" => pubmed,
        "pypi" => pypi,
        "npm" => npm,
        "crates" => crates,
        "devto" => devto,
        "wayback" => wayback,
        "mdn" => mdn,
        "archwiki" => archwiki,
        "man" => man,
        "rfc" => rfc,
        "hf" => hf,
        "googlenews" => googlenews,
        "bbc" => bbc,
        _ => return None,
    };
    Some(f)
}

/// The one request for a named source.
pub fn fetch(name: &str, query: &str, limit: usize) -> Option<Result<Vec<Row>, FetchError>> {
    fetcher(name).map(|f| f(query, limit))
}

/// The freshness merge, pure: drop rows with no date, apply the floor, dedupe, newest first.
///
/// Split out of [`fresh`] because it is the part with a rule in it, and a rule that can only be
/// reached through two live feeds is a rule nobody will test twice.
pub fn merge_fresh(rows: Vec<Row>, limit: usize, since: &str) -> Vec<Row> {
    let mut seen = std::collections::HashSet::new();
    let mut merged: Vec<Row> = Vec::new();
    for row in rows {
        let Some(published) = row.published.clone().filter(|p| !p.is_empty()) else {
            continue;
        };
        if !since.is_empty() && published.as_str() < since {
            continue;
        }
        let key = row
            .url
            .split('#')
            .next()
            .unwrap_or("")
            .trim_end_matches('/')
            .to_string();
        if !seen.insert(key) {
            continue;
        }
        merged.push(row);
    }
    merged.sort_by(|a, b| b.published.cmp(&a.published));
    merged.truncate(limit);
    merged
}

/// One feed the caller named: `rss:<url>`, parsed with the same RSS/Atom reader the news
/// sources use, and cut to `limit`. This is the smallest way to
/// let a caller point the tool at a feed the tables have never heard of, and it is one request.
pub fn rss_url(url: &str, limit: usize) -> Result<Vec<Row>, FetchError> {
    let resp = net::http(url, None, None, net::TIMEOUT)?;
    let mut rows = parse_rss(&resp.body);
    rows.truncate(limit);
    Ok(rows)
}

/// The freshness sources, merged and sorted by publication date, newest first.
///
/// `searx` is the callable that answers the SearXNG `news` category, injected so this module does
/// not import the search backend and a box without SearXNG still runs `--fresh`.
pub fn fresh<F>(query: &str, limit: usize, since: &str, searx: Option<F>, verbose: bool) -> Vec<Row>
where
    F: Fn(&str, usize) -> Vec<Row>,
{
    let mut rows: Vec<Row> = Vec::new();
    for name in FRESH_SOURCES {
        match fetch(name, query, limit) {
            Some(Ok(mut got)) => rows.append(&mut got),
            Some(Err(e)) if verbose => eprintln!("fresh: {}: {}", name, e),
            _ => {}
        }
    }
    if let Some(f) = searx {
        rows.extend(f(query, limit));
    }
    merge_fresh(rows, limit, since)
}

/// How deep each source of a bundle is asked: enough rows to rank and dedupe across sources,
/// and never more than one GitHub unauthenticated search should spend.
fn bundle_depth(limit: usize) -> usize {
    limit.clamp(5, 10)
}

/// What one worker in a fused bundle answered: its rows and the one footer a source can add.
struct Answer {
    name: &'static str,
    rows: Result<(Vec<Row>, Option<String>), FetchError>,
}

impl Answer {
    fn plain(name: &'static str, got: Result<Vec<Row>, FetchError>) -> Answer {
        Answer {
            name,
            rows: got.map(|rows| (rows, None)),
        }
    }
}

/// The GitHub answer with its rate-limit footer already worded, the same contract `--source
/// github` keeps: a call that answered prints the header, and a missing header is `None` rather
/// than an invented number.
fn github_answer(query: &str, depth: usize) -> Answer {
    Answer {
        name: "github",
        rows: gh_repos(query, depth).map(|(rows, remaining)| {
            (
                rows,
                Some(format!(
                    "github rate limit remaining: {}",
                    remaining.unwrap_or_else(|| "None".into())
                )),
            )
        }),
    }
}

/// Wait for one worker, and turn a panic into that source's failure instead of the command's: a
/// fused answer fails open one source at a time.
fn joined(handle: std::thread::ScopedJoinHandle<'_, Answer>, name: &'static str) -> Answer {
    handle.join().unwrap_or_else(|_| Answer {
        name,
        rows: Err(FetchError::new("worker thread panicked")),
    })
}

/// Tag, report and fuse the answers of one bundle. A source that failed is named on stderr and
/// its pool stays empty, so every healthy source still lands.
fn gather(answers: Vec<Answer>, query: &str, limit: usize) -> (Vec<Row>, Option<String>) {
    let mut pools: Vec<Vec<Row>> = Vec::with_capacity(answers.len());
    let mut footer: Option<String> = None;
    for answer in answers {
        match answer.rows {
            Ok((rows, note)) => {
                footer = note.or(footer);
                pools.push(tag_source(rows, answer.name));
            }
            Err(e) => eprintln!("backend {}: {}", answer.name, e),
        }
    }
    (merge_bundle(query, pools, limit), footer)
}

/// `--source research`: arXiv, OpenAlex, Crossref and GitHub repositories, one scoped thread
/// each. The answer is one fused draw with every source's provenance, plus the GitHub
/// rate-limit footer when that call answered.
pub fn research(query: &str, limit: usize) -> (Vec<Row>, Option<String>) {
    let depth = bundle_depth(limit);
    let arxiv_query = clean_arxiv_query(query);
    let answers = std::thread::scope(|scope| {
        let h_arxiv = scope.spawn(|| Answer::plain("arxiv", arxiv_search(&arxiv_query, depth)));
        let h_openalex = scope.spawn(|| Answer::plain("openalex", openalex(query, depth)));
        let h_crossref = scope.spawn(|| Answer::plain("crossref", crossref(query, depth)));
        let h_github = scope.spawn(|| github_answer(query, depth));
        vec![
            joined(h_arxiv, "arxiv"),
            joined(h_openalex, "openalex"),
            joined(h_crossref, "crossref"),
            joined(h_github, "github"),
        ]
    });
    gather(answers, query, limit)
}

/// `--source code`: GitHub repositories, Stack Overflow and Hacker News, one scoped thread each,
/// fused the same way as [`research`]. GitHub is asked once, repositories only, because two
/// calls would spend two thirds of the unauthenticated minute.
pub fn code(query: &str, limit: usize) -> (Vec<Row>, Option<String>) {
    let depth = bundle_depth(limit);
    let answers = std::thread::scope(|scope| {
        let h_github = scope.spawn(|| github_answer(query, depth));
        let h_so = scope.spawn(|| Answer::plain("so", so_search(query, depth)));
        let h_hn = scope.spawn(|| Answer::plain("hn", hn_search(query, depth)));
        vec![
            joined(h_github, "github"),
            joined(h_so, "so"),
            joined(h_hn, "hn"),
        ]
    });
    gather(answers, query, limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(text: &str) -> Value {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn wikipedia_strips_the_highlight_and_builds_the_url() {
        let doc = v(r#"{"query":{"search":[{"title":"Transformer (deep learning)",
            "snippet":"a family of <span class=\"searchmatch\">transformer</span> models"}]}}"#);
        let rows = parse_wikipedia(&doc);
        assert_eq!(rows[0].url, "https://en.wikipedia.org/wiki/Transformer_(deep_learning)");
        assert!(!rows[0].snippet.contains("span"));
        assert!(rows[0].published.is_none(), "an article has no publication date");
    }

    #[test]
    fn a_wikipedia_snippet_is_decoded_after_its_markup_is_stripped() {
        let doc = v(r#"{"query":{"search":[{"title":"Caf\u00e9 \"culture\"",
            "snippet":"&quot;Caf\u00e9&quot; &amp; <span class=\"searchmatch\">bar</span>"}]}}"#);
        let row = &parse_wikipedia(&doc)[0];
        assert_eq!(row.title, "Caf\u{e9} \"culture\"");
        assert_eq!(row.snippet, "\"Caf\u{e9}\" & bar");
        assert!(!row.snippet.contains("&quot;"), "an entity was printed as written");
        // an escaped tag is text the page printed, so it survives the tag stripper
        let escaped = v(r#"{"query":{"search":[{"title":"T","snippet":"&lt;b&gt;not a tag"}]}}"#);
        assert_eq!(parse_wikipedia(&escaped)[0].snippet, "<b>not a tag");
        // a titleless entry has no page to open
        assert!(parse_wikipedia(&v(r#"{"query":{"search":[{"snippet":"x"}]}}"#)).is_empty());
    }

    #[test]
    fn wikipedia_reports_the_spelling_it_would_have_searched() {
        let body = r#"{"query":{"searchinfo":{"totalhits":3891,"suggestion":"maria curie",
            "suggestionsnippet":"maria curie"},"search":[]}}"#;
        assert_eq!(wikipedia_suggestion(body).as_deref(), Some("maria curie"));
        assert!(wikipedia_suggestion(r#"{"query":{"searchinfo":{"totalhits":3}}}"#).is_none());
        assert!(wikipedia_suggestion(r#"{"query":{"searchinfo":{"suggestion":"  "}}}"#).is_none());
        assert!(wikipedia_suggestion("not json").is_none());
    }

    #[test]
    fn entity_questions_reach_the_index_without_their_scaffolding() {
        assert_eq!(clean_entity_query("who is Marie Curie?"), "Marie Curie");
        assert_eq!(clean_entity_query("What was the Manhattan Project?"), "Manhattan Project");
        assert_eq!(clean_entity_query("tell me about the Eiffel Tower"), "Eiffel Tower");
        assert_eq!(clean_entity_query("  where   is  Ubud  "), "Ubud");
        assert_eq!(clean_entity_query("Marie Curie"), "Marie Curie");
        // a prefix is a whole word, so a name that starts with one keeps every letter
        assert_eq!(clean_entity_query("theatre history"), "theatre history");
        assert_eq!(clean_entity_query("whistle stop"), "whistle stop");
    }

    #[test]
    fn a_query_that_is_nothing_but_scaffolding_is_asked_as_written() {
        assert_eq!(clean_entity_query("who is"), "who is");
        assert_eq!(clean_entity_query("the"), "the");
        assert_eq!(clean_entity_query(""), "");
    }

    #[test]
    fn wikidata_rows_are_entity_pages_with_their_description() {
        let body = r#"{"searchinfo":{"search":"Marie Curie"},"search":[
            {"id":"Q7186","title":"Q7186","url":"//www.wikidata.org/wiki/Q7186",
             "label":"Marie Curie","description":"Polish-born French physicist and chemist"},
            {"id":"Q114939443","title":"Q114939443","label":"Marie Curie",
             "description":"2022 Czech book edition"}]}"#;
        let rows = parse_wikidata(body, 5);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].title, "Marie Curie");
        assert_eq!(rows[0].url, "https://www.wikidata.org/wiki/Q7186");
        assert!(rows[0].snippet.contains("physicist"));
        assert_eq!(rows[0].engines, vec!["wikidata"]);
        assert!(rows[0].published.is_none(), "an entity has no publication date");
        assert_eq!(rows[1].url, "https://www.wikidata.org/wiki/Q114939443");
    }

    #[test]
    fn a_wikidata_entry_with_no_label_and_no_prose_is_not_a_row() {
        let body = r#"{"search":[
            {"id":"Q1","title":"Q1","label":"","description":""},
            {"id":"Q2","title":"Q2","display":{"label":{"value":"Label from display"},
                "description":{"value":"Description from display"}}},
            {"id":"Q3","title":"Q3","label":"","description":"only a description"}]}"#;
        let rows = parse_wikidata(body, 10);
        assert_eq!(rows.len(), 2, "the entry with no prose survived");
        assert_eq!(rows[0].title, "Label from display");
        assert_eq!(rows[0].snippet, "Description from display");
        assert_eq!(rows[1].title, "Q3", "prose without a label still names its page");
    }

    #[test]
    fn wikidata_never_prints_a_protocol_relative_url_and_cuts_at_the_limit() {
        let body = r#"{"search":[{"id":"Q1","label":"One"},{"id":"Q2","label":"Two"}]}"#;
        let rows = parse_wikidata(body, 1);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].snippet.is_empty());
        let no_id = r#"{"search":[{"url":"//www.wikidata.org/wiki/Q9","label":"Nine"}]}"#;
        let row = &parse_wikidata(no_id, 5)[0];
        assert_eq!(row.url, "https://www.wikidata.org/wiki/Q9");
        assert!(parse_wikidata("not json", 5).is_empty());
    }

    #[test]
    fn archwiki_snippets_lose_their_escaped_quotes_too() {
        let doc = v(
            r#"{"query":{"search":[{"title":"Systemd","snippet":"&quot;unit&quot; files"}]}}"#,
        );
        assert_eq!(parse_archwiki(&doc)[0].snippet, "\"unit\" files");
    }

    #[test]
    fn openalex_keeps_the_year_in_the_snippet_only() {
        let doc = v(r#"{"results":[{"display_name":"The Heroes of CRISPR",
            "doi":"https://doi.org/10.1016/j.cell.2015.12.041","publication_year":2016,
            "cited_by_count":542,"best_oa_location":{"source":{"display_name":"Cell"}}}]}"#);
        let row = &parse_openalex(&doc)[0];
        assert_eq!(row.url, "https://doi.org/10.1016/j.cell.2015.12.041");
        assert!(row.snippet.contains("542 citations"));
        assert!(row.snippet.contains("Cell"));
        assert!(row.published.is_none());
        assert!(row.snippet.contains("2016"));
    }

    #[test]
    fn crossref_carries_the_issued_date_and_drops_a_titleless_item() {
        let doc = v(r#"{"message":{"items":[{"title":["A paper"],"DOI":"10.1/x",
            "URL":"https://doi.org/10.1/x","container-title":["Journal of Tests"],
            "is-referenced-by-count":7,"issued":{"date-parts":[[2020,10,1]]}}]}}"#);
        let row = &parse_crossref(&doc)[0];
        assert_eq!(row.title, "A paper");
        assert_eq!(row.published.as_deref(), Some("2020-10-01"));
        assert!(row.snippet.contains("Journal of Tests"));
        let empty = v(r#"{"message":{"items":[{"DOI":"10.1/x"}]}}"#);
        assert!(parse_crossref(&empty).is_empty());
    }

    #[test]
    fn arxiv_api_keeps_published_and_flattens_the_summary() {
        let atom = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <entry>
    <id>http://arxiv.org/abs/1706.03762v7</id>
    <published>2017-06-12T17:57:34Z</published>
    <title>Attention Is All You Need</title>
    <summary> The dominant sequence transduction models are based on complex recurrent or
convolutional neural networks. </summary>
  </entry>
</feed>"#;
        let row = &parse_arxiv_api(atom)[0];
        assert_eq!(row.published.as_deref(), Some("2017-06-12"));
        assert!(!row.snippet.contains('\n'));
        assert_eq!(row.url, "http://arxiv.org/abs/1706.03762v7");
    }

    #[test]
    fn europepmc_prefers_the_doi_then_the_pmid() {
        let doc = v(r#"{"resultList":{"result":[{"title":"With DOI","doi":"10.1/a","journalTitle":"J"},
            {"title":"No DOI","pmid":"123","journalTitle":"J"}]}}"#);
        let rows = parse_europepmc(&doc);
        assert_eq!(rows[0].url, "https://doi.org/10.1/a");
        assert_eq!(rows[1].url, "https://pubmed.ncbi.nlm.nih.gov/123/");
    }

    #[test]
    fn pubmed_keeps_uid_order_and_reads_both_date_shapes() {
        let doc = v(r#"{"result":{"uids":["2","1"],
            "2":{"title":"Second.","fulljournalname":"J Two","pubdate":"2026 Nov 13"},
            "1":{"title":"First.","source":"J One","pubdate":"2026 Nov"}}}"#);
        let rows = parse_pubmed(&doc);
        assert_eq!(rows[0].title, "Second");
        assert_eq!(rows[1].title, "First");
        assert_eq!(rows[0].published.as_deref(), Some("2026-11-13"));
        assert_eq!(rows[1].published.as_deref(), Some("2026-11-01"));
        assert!(parse_pubmed(&v(r#"{"result":{"uids":["1"],"1":{"title":""}}}"#)).is_empty());
    }

    #[test]
    fn pypi_reports_the_release_and_its_date() {
        let doc = v(r#"{"info":{"name":"requests","version":"2.34.2",
            "summary":"Python HTTP for Humans.","requires_python":">=3.10",
            "project_url":"https://pypi.org/project/requests/"},
            "releases":{"2.34.2":[{"upload_time_iso_8601":"2026-05-14T19:25:26.443000Z"}]}}"#);
        let row = &parse_pypi(&doc)[0];
        assert_eq!(row.title, "requests");
        assert!(row.snippet.contains("2.34.2"));
        assert_eq!(row.published.as_deref(), Some("2026-05-14"));
    }

    #[test]
    fn npm_flags_a_deprecated_package() {
        let doc = v(r#"{"name":"old-thing","version":"1.0.0","deprecated":"use new-thing"}"#);
        assert!(parse_npm(&doc)[0].snippet.contains("DEPRECATED"));
    }

    #[test]
    fn crates_reports_downloads_and_a_yanked_latest() {
        let doc = v(r#"{"crate":{"name":"serde","max_version":"1.0.229",
            "description":"A generic serialization framework","recent_downloads":434411314,
            "updated_at":"2026-07-18T23:05:13Z","repository":"https://github.com/serde-rs/serde"},
            "versions":[{"num":"1.0.229","yanked":true}]}"#);
        let row = &parse_crates(&doc)[0];
        assert!(row.snippet.contains("downloads (90d)"));
        assert!(row.snippet.contains("yanked"));
        assert_eq!(row.url, "https://github.com/serde-rs/serde");
    }

    #[test]
    fn devto_carries_tags_and_reading_time() {
        let doc = v(r#"[{"title":"Follow a live blockchain","url":"https://dev.to/x/y",
            "published_at":"2026-11-12T21:50:21Z","reading_time_minutes":4,
            "tag_list":["python","asyncio"]}]"#);
        let row = &parse_devto(&doc)[0];
        assert_eq!(row.published.as_deref(), Some("2026-11-12"));
        assert!(row.snippet.contains("python"));
        assert!(row.snippet.contains("4 min read"));
    }

    #[test]
    fn wayback_skips_the_header_row_and_uses_id() {
        let doc = v(r#"[["timestamp","original","statuscode"],
            ["20261113195909","https://example.com/","200"]]"#);
        let row = &parse_wayback(&doc)[0];
        assert!(row.url.contains("/20261113195909id_/"));
        assert_eq!(row.published.as_deref(), Some("2026-11-13"));
    }

    const RSS: &str = r#"<?xml version="1.0"?><rss version="2.0"><channel>
<item><title>Story one - Outlet</title><link>https://ex.com/1</link>
<pubDate>Sat, 14 Nov 2026 19:43:32 GMT</pubDate>
<description>&lt;a&gt;Story one&lt;/a&gt; Outlet</description><source>Outlet</source></item>
<item><title>Old story</title><link>https://ex.com/2</link>
<pubDate>Mon, 02 Jan 2026 10:00:00 GMT</pubDate><description>text</description></item>
</channel></rss>"#;

    #[test]
    fn rss_dates_become_iso_and_the_outlet_is_not_repeated() {
        let rows = parse_rss(RSS);
        assert_eq!(rows[0].published.as_deref(), Some("2026-11-14"));
        assert_eq!(rows[1].published.as_deref(), Some("2026-01-02"));
        assert_eq!(rows[0].title, "Story one");
        assert_eq!(rows[0].snippet, "Outlet");
    }

    #[test]
    fn an_atom_feed_reads_the_same_way_and_broken_xml_is_empty() {
        let atom = r#"<?xml version="1.0"?><feed xmlns="http://www.w3.org/2005/Atom">
<entry><title>Atom item</title><link href="https://ex.com/a"/><published>2026-03-04T00:00:00Z</published>
<summary>body</summary></entry></feed>"#;
        let row = &parse_rss(atom)[0];
        assert_eq!(row.url, "https://ex.com/a");
        assert_eq!(row.published.as_deref(), Some("2026-03-04"));
        assert!(parse_rss("<rss><channel><item>").is_empty());
    }

    #[test]
    fn mdn_builds_the_site_url_and_drops_a_document_without_one() {
        let doc = v(r#"{"documents":[
            {"mdn_url":"/en-US/docs/Web/CSS/Guides/Grid_layout","title":"CSS grid layout",
             "summary":"The grid module."},
            {"title":"no path","summary":"x"}]}"#);
        let rows = parse_mdn(&doc);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].url,
            "https://developer.mozilla.org/en-US/docs/Web/CSS/Guides/Grid_layout"
        );
        assert_eq!(rows[0].title, "CSS grid layout");
        assert!(rows[0].published.is_none());
    }

    #[test]
    fn archwiki_keeps_a_subpage_slash_and_strips_the_highlight() {
        let doc = v(r#"{"query":{"search":[
            {"title":"Systemd/Journal","snippet":"the <span class=\"searchmatch\">journal</span> binary"},
            {"title":"Pacman/Tips","snippet":"<b>pacman</b> tips"}]}}"#);
        let rows = parse_archwiki(&doc);
        assert_eq!(rows[0].url, "https://wiki.archlinux.org/title/Systemd/Journal");
        assert_eq!(rows[0].snippet, "the journal binary");
        assert_eq!(rows[1].url, "https://wiki.archlinux.org/title/Pacman/Tips");
        assert!(!rows[1].snippet.contains('<'), "markup reached the snippet");
        assert!(parse_archwiki(&v(r#"{"query":{"search":[]}}"#)).is_empty());
    }

    #[test]
    fn hf_reads_the_numbers_and_a_null_pipeline_tag() {
        let doc = v(r#"[{"id":"org/model","pipeline_tag":"text-generation","downloads":580023,"likes":6949},
            {"id":"org/untagged","pipeline_tag":null,"downloads":0,"likes":2}]"#);
        let rows = parse_hf(&doc);
        assert_eq!(rows[0].url, "https://huggingface.co/org/model");
        assert_eq!(
            rows[0].snippet,
            "text-generation \u{b7} 580023 downloads \u{b7} 6949 likes"
        );
        // a null tag does not become an empty field with a separator in front of it
        assert_eq!(rows[1].snippet, "0 downloads \u{b7} 2 likes");
        assert!(parse_hf(&v(r#"[{"id":""}]"#)).is_empty());
        assert!(parse_hf(&v(r#"[]"#)).is_empty());
    }

    #[test]
    fn mwmbl_joins_its_fragment_lists() {
        let doc = v(r#"[{"url":"https://ex.com/a","title":[{"value":"Rust "},{"value":"serde"}],
            "extract":[{"value":"the "},{"value":"docs"}]},
            {"url":"https://ex.com/b","title":"plain string","extract":"plain extract"},
            {"url":"","title":[{"value":"dropped"}]}]"#);
        let rows = parse_mwmbl(&doc);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].title, "Rust serde");
        assert_eq!(rows[0].snippet, "the docs");
        // the same field may arrive as a plain string; it is read as itself
        assert_eq!(rows[1].title, "plain string");
        assert_eq!(rows[1].snippet, "plain extract");
        assert!(parse_mwmbl(&v(r#"{ "not": "an array" }"#)).is_empty());
    }

    #[test]
    fn purili_reads_the_results_array() {
        let doc = v(r#"{"results":[{"title":"serde - Rust","url":"https://docs.rs/serde",
            "description":"the crate"},{"title":"","url":"https://ex.com/no-title","description":""},
            {"title":"no url","url":""}]}"#);
        let rows = parse_purili(&doc);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].url, "https://docs.rs/serde");
        assert_eq!(rows[0].snippet, "the crate");
        assert_eq!(rows[1].title, "https://ex.com/no-title");
        assert!(parse_purili(&v(r#"{"results":[]}"#)).is_empty());
    }

    #[test]
    fn every_declared_source_has_a_fetcher_and_the_help_lists_it() {
        let help = sources_help();
        for name in API_SOURCES {
            assert!(fetcher(name).is_some(), "{} has no fetcher", name);
            if name != "arxiv-api" {
                assert!(help.contains(name), "{} is missing from the help", name);
            }
        }
    }

    #[test]
    fn the_fresh_merge_sorts_by_date_and_drops_undated_rows() {
        let rows = vec![
            Row::dated("old", "https://a/1", "", "2026-11-01"),
            Row::dated("new", "https://b/2", "", "2026-11-14"),
            Row::raw("undated", "https://c/3", ""),
        ];
        let got = merge_fresh(rows, 5, "");
        assert_eq!(
            got.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(),
            vec!["new", "old"]
        );
    }

    #[test]
    fn the_fresh_merge_applies_the_since_floor_and_dedupes_urls() {
        let rows = vec![
            Row::dated("dated", "https://a/1", "", "2026-11-10"),
            Row::dated("same url", "https://a/1#frag", "", "2026-11-11"),
            Row::dated("too old", "https://a/2", "", "2026-11-01"),
        ];
        // First occurrence wins: the merge is first-seen-wins on the
        // url before it is sorted, so a fragment cannot smuggle a second copy in.
        let got = merge_fresh(rows.clone(), 5, "2026-11-01");
        assert_eq!(
            got.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(),
            vec!["dated", "too old"]
        );
        // The later copy is the one that survives the floor, and it arrives after the first
        // copy was dropped for being too old - the url is still only seen once.
        let late = merge_fresh(rows.clone(), 5, "2026-11-11");
        assert_eq!(late.len(), 1);
        assert_eq!(late[0].title, "same url");
        assert!(merge_fresh(rows, 5, "2026-11-15").is_empty());
    }

    #[test]
    fn iso_dates_read_the_shapes_the_apis_send() {
        assert_eq!(iso_date("2026-11-10T21:50:21Z"), "2026-11-10");
        assert_eq!(iso_date("2026/11/10"), "2026-11-10");
        assert_eq!(iso_date("2016"), "");
    }

    fn research_row(title: &str, url: &str, snippet: &str, source: &str) -> Vec<Row> {
        tag_source(vec![Row::raw(title, url, snippet)], source)
    }

    #[test]
    fn tag_source_fills_only_a_blank_provenance() {
        let mine = Row::raw("a", "https://example.org/a", "").with_engines(vec!["searxng".into()]);
        let got = tag_source(vec![Row::raw("b", "https://example.org/b", ""), mine], "arxiv");
        assert_eq!(got[0].engines, vec!["arxiv"]);
        assert_eq!(got[1].engines, vec!["searxng"], "a named upstream stays named");
    }

    #[test]
    fn arxiv_versions_and_doi_spellings_share_one_key() {
        let key = research_dedupe_key;
        let v1 = key("https://arxiv.org/abs/1706.03762v1");
        assert_eq!(v1, key("http://arxiv.org/abs/1706.03762v7"));
        assert_eq!(v1, key("https://arxiv.org/pdf/1706.03762"));
        assert_eq!(v1, key("https://export.arxiv.org/pdf/1706.03762v2.pdf"));
        assert_eq!(v1, key("https://doi.org/10.48550/arXiv.1706.03762"));
        assert_eq!(
            key("https://doi.org/10.1016/j.cell.2015.12.041"),
            key("http://dx.doi.org/10.1016/j.cell.2015.12.041")
        );
        // an old-style id keeps its slash and loses only the version
        assert_eq!(
            key("https://arxiv.org/abs/hep-th/9901001v2"),
            key("http://arxiv.org/abs/hep-th/9901001")
        );
        // two different papers never share a key
        assert_ne!(key("https://doi.org/10.1/a"), key("https://dx.doi.org/10.1/b"));
        assert_ne!(v1, key("https://arxiv.org/abs/1706.03763"));
    }

    #[test]
    fn a_paper_found_three_ways_is_one_row_with_three_engines() {
        let title = "Attention Is All You Need";
        let pools = vec![
            research_row(title, "https://arxiv.org/abs/1706.03762v1", "", "arxiv"),
            research_row(
                title,
                "https://doi.org/10.48550/arXiv.1706.03762",
                "NeurIPS 2017 · high citation count",
                "openalex",
            ),
            research_row(
                title,
                "https://dx.doi.org/10.48550/arXiv.1706.03762",
                "NeurIPS 2017",
                "crossref",
            ),
        ];
        let got = merge_bundle("attention is all you need", pools, 5);
        assert_eq!(got.len(), 1, "one paper, one row");
        assert_eq!(got[0].engines, vec!["arxiv", "openalex", "crossref"]);
        assert_eq!(got[0].url, "https://doi.org/10.48550/arXiv.1706.03762");
        assert!(got[0].snippet.contains("NeurIPS"), "the richer row survived");
    }

    #[test]
    fn a_fused_bundle_ranks_by_coverage_and_spreads_the_hosts() {
        let mut first = Vec::new();
        for i in 1..=5 {
            first.push(Row::raw(
                &format!("django migrations squash {}", i),
                &format!("https://one.example/p{}", i),
                "",
            ));
        }
        let second = vec![
            Row::raw("Django migrations", "https://two.example/django", ""),
            Row::raw("Squash with Django", "https://three.example/squash", "django"),
        ];
        let got = merge_bundle(
            "django migrations squash",
            vec![tag_source(first, "arxiv"), tag_source(second, "crossref")],
            8,
        );
        let urls: Vec<&str> = got.iter().map(|r| r.url.as_str()).collect();
        assert_eq!(
            urls,
            vec![
                "https://one.example/p1",
                "https://one.example/p2",
                "https://two.example/django",
                "https://three.example/squash",
                "https://one.example/p3",
                "https://one.example/p4",
                "https://one.example/p5",
            ],
            "coverage sorts first and one host cannot swallow the primary slots"
        );
        assert!(got.iter().all(|r| !r.engines.is_empty()));
    }

    #[test]
    fn a_failed_or_empty_pool_does_not_take_the_bundle_with_it() {
        assert!(merge_bundle("anything", vec![], 5).is_empty());
        assert!(merge_bundle("anything", vec![vec![], vec![]], 5).is_empty());
        let alive = research_row(
            "Django migrations",
            "https://docs.example.org/en/6.1/topics/migrations/",
            "squash",
            "crossref",
        );
        let got = merge_bundle("django migrations squash", vec![vec![], alive, vec![]], 5);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].engines, vec!["crossref"]);
        // the limit is the bundle's, not each source's
        let many: Vec<Vec<Row>> = (0..5)
            .map(|i| {
                research_row(
                    &format!("django {}", i),
                    &format!("https://h{}.example/", i),
                    "",
                    "arxiv",
                )
            })
            .collect();
        assert_eq!(merge_bundle("django", many, 3).len(), 3);
    }

    #[test]
    fn man_rows_are_numbered_pages_and_a_result_without_a_page_is_dropped() {
        let doc = v(r#"{"results":[
            {"name":"systemd-run","section":"1","description":"Run programs in transient units",
             "url":"https://www.mankier.com/1/systemd-run"},
            {"name":"systemd.v","section":"7","description":"Versioned resources","url":""},
            {"name":"","section":"","description":"no page","url":"not a url"}
        ]}"#);
        let rows = parse_man(&doc);
        assert_eq!(rows.len(), 1, "a result without an http page is not a row");
        assert_eq!(rows[0].title, "systemd-run(1)");
        assert_eq!(rows[0].url, "https://www.mankier.com/1/systemd-run");
        assert_eq!(rows[0].snippet, "Run programs in transient units");
        assert!(rows[0].published.is_none());
    }

    #[test]
    fn rfc_rows_carry_the_number_the_title_and_a_real_date() {
        let doc = v(r#"{"meta":{"limit":5,"total_count":2},"objects":[
            {"name":"rfc9438","rfc":"9438","rfc_number":9438,
             "title":"CUBIC for Fast and Long-Distance Networks",
             "time":"2026-05-20T15:44:26Z",
             "abstract":"CUBIC is a standard TCP congestion control algorithm.\n\n This document updates RFC 5681."},
            {"name":"rfc8312","rfc_number":8312,"title":"CUBIC, older",
             "abstract":"an extension to the current TCP standards"}
        ]}"#);
        let rows = parse_rfc(&doc);
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0].url,
            "https://datatracker.ietf.org/doc/html/rfc9438"
        );
        assert_eq!(
            rows[0].title,
            "RFC 9438: CUBIC for Fast and Long-Distance Networks"
        );
        // the abstract is flattened into one line, the way every keyless snippet is
        assert!(!rows[0].snippet.contains('\n'));
        assert!(rows[0].snippet.contains("This document updates RFC 5681."));
        assert_eq!(rows[0].published.as_deref(), Some("2026-05-20"));
        // a document that spells only the numeric field is still named by its number
        assert_eq!(rows[1].title, "RFC 8312: CUBIC, older");
        assert_eq!(
            rows[1].url,
            "https://datatracker.ietf.org/doc/html/rfc8312"
        );
        assert!(rows[1].published.is_none(), "an undated document got a date");
        // a payload with neither a name nor a number is not a page
        assert!(parse_rfc(&v(r#"{"objects":[{"title":"x"}]}"#)).is_empty());
    }

    #[test]
    fn arxiv_meta_words_are_stripped_and_never_leave_nothing() {
        assert_eq!(
            clean_arxiv_query("attention is all you need transformer paper"),
            "attention is all you need transformer"
        );
        assert_eq!(
            clean_arxiv_query("lora low-rank adaptation original paper"),
            "lora low-rank adaptation"
        );
        assert_eq!(clean_arxiv_query("arxiv preprint study"), "arxiv preprint study");
        // whole words only, so a product name that starts with a meta word survives
        assert_eq!(clean_arxiv_query("paperless pdfium notes"), "paperless pdfium notes");
        // nothing to strip is the query as written, whitespace and all
        assert_eq!(clean_arxiv_query("diffusion models"), "diffusion models");
    }

    #[test]
    fn the_rfc_filter_is_a_number_or_the_longest_subject_term() {
        assert_eq!(rfc_number("rfc9438"), Some("9438".to_string()));
        assert_eq!(rfc_number("cubic rfc 9438"), Some("9438".to_string()));
        assert_eq!(rfc_number("ietf 5681 cubic"), Some("5681".to_string()));
        assert_eq!(rfc_number("802.11 wireless"), None);
        assert_eq!(rfc_params("rfc 9438 cubic"), "name=rfc9438");
        assert_eq!(
            rfc_params("tcp congestion control cubic rfc"),
            "title__icontains=congestion"
        );
        // a question of nothing but meta words still asks something
        assert_eq!(rfc_params("rfc ietf spec"), "title__icontains=rfc");
        assert_eq!(rfc_params("quic"), "title__icontains=quic");
    }

    #[test]
    fn a_manpage_question_is_retried_with_its_command_word() {
        assert_eq!(
            man_command("journalctl --vacuum-time").as_deref(),
            Some("journalctl")
        );
        assert_eq!(man_command("(systemd-analyze) blame").as_deref(), Some("systemd-analyze"));
        // one word is already the command, so there is nothing to retry
        assert_eq!(man_command("systemd"), None);
        assert_eq!(man_command("--help"), None);
    }

    #[test]
    fn merge_bundle_does_not_apply_upstream_prior_from_pool_order() {
        let q = "which sparse attention transformer architecture reduces memory complexity on long documents?";
        let pool_a = vec![Row::raw(
            "Sparse notes",
            "https://arxiv.org/abs/2501.00001",
            "Brief note mentioning sparse.",
        )];
        let pool_b = vec![Row::raw(
            "Sparse attention transformer architecture for long documents",
            "https://github.com/org/sparse-transformer",
            "Reduces memory complexity on long documents.",
        )];
        let fused = merge_bundle(q, vec![pool_a, pool_b], 5);
        assert_eq!(fused[0].url, "https://github.com/org/sparse-transformer");
    }
}

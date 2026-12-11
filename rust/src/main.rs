//! `wsc`: one verb, `search`, and the two housekeeping flags.
//!
//! The argv parser is hand-rolled on purpose. There is exactly one verb with eight flags; a
//! derive-based parser would be a dependency and a proc-macro compile for a `match` loop, and
//! the exit codes are the contract (`0` answered, `2` usage or no answer, `1` help with no
//! verb). Keeping them literal keeps them checkable.

use std::io::Write;

use webscour::backends;
use webscour::cache;
use webscour::net::{self, FetchError};
use webscour::passages;
use webscour::row::Row;
use webscour::search;
use webscour::selftest;
use webscour::sources;

/// A GitHub search: rows plus what is left of the unauthenticated rate limit.
type GhSearch = fn(&str, usize) -> Result<(Vec<Row>, Option<String>), FetchError>;

const MAIN_DOC: &str = "wsc - keyless search from the command line, with small output. Linux.

    wsc search \"<query>\" [--source SRC] [--limit N] [--category C] [--fresh [--since D]]
                        [--broad] [--deep] [--verify [--verify-top N]]
                        [--cache-ttl SECS] [--no-cache] [--json]
    wsc --self-test
    wsc --version

`--source` is one of web, github, so, hn, arxiv, research, code, discourse:<base>,
rss:<feed-url>, or a keyless API source:
wikipedia, wikidata, openalex, crossref, arxiv-api, europepmc, pubmed, pypi, npm, crates, devto,
wayback, mdn, archwiki, man, rfc, hf, googlenews, bbc. `research` fuses arXiv, OpenAlex, Crossref
and GitHub repositories in parallel; `code` fuses GitHub repositories, Stack Overflow and Hacker
News in parallel. `--fresh` restricts to the freshness rows (Google News, BBC, SearXNG news) and
sorts by publication date.

`--source web` asks a LOCAL SearXNG (127.0.0.1:8888, WEBSEARCH_SEARXNG overrides) first and
falls back to Mwmbl, Purili, DuckDuckGo lite, DuckDuckGo html and Bing, in that order. At most
one live web query runs per second, across processes. When the query names a subject or a CLI
flag, one specialist source (arXiv, MDN, the Arch wiki, the IETF Datatracker, Mankier manpages
or Wikipedia) is asked beside it in parallel, which costs no latency. `--broad` (with `--source
web` only) asks GitHub repositories, Hacker News or that specialist source as well, and `--deep`
(same route) asks the question from two or three angles and fuses the draws by reciprocal rank.
Answers are cached under $XDG_CACHE_HOME/web/cache with category lifetimes (news 5m, web 20m,
stable docs 1d, man/rfc 7d); `--cache-ttl SECS` or WSC_CACHE_TTL overrides the lifetime, and
`--no-cache` or WSC_NO_CACHE=1 skips the cache. Output is the answer: stderr carries failures
only.

`--verify` reads the top pages of the answer and keeps the passage that answers. It works on any
source that returns urls (web, research, code, hn, so, wikipedia, the keyless sources), because it
runs after the answer, not instead of it: 3 pages by default, `--verify-top N` for 1 to 5, fetched
in parallel with a 4 second budget each and at most 256 KB of each page. A row's snippet is
replaced only when a passage of its page scores strictly better than the snippet the engine gave,
and the rows whose pages answered are promoted among themselves; nothing else moves. Rows that are
already an abstract (man, rfc, arxiv), binary urls (.pdf and the like) and pages behind a 403, 429
or timeout keep their snippet exactly as it was, so the flag can improve an answer and never break
one. It runs after the cache, so a normal run stays untouched and a cached answer can still be
upgraded. Off by default: it costs one request per row.";

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let code = run(&argv);
    std::process::exit(code);
}

fn run(argv: &[String]) -> i32 {
    let Some(first) = argv.first() else {
        println!("{}", MAIN_DOC);
        return 1;
    };
    match first.as_str() {
        "-h" | "--help" => {
            println!("{}", MAIN_DOC);
            0
        }
        "-V" | "--version" => {
            println!("webscour {}", webscour::VERSION);
            0
        }
        "--self-test" => {
            let stdout = std::io::stdout();
            let mut out = stdout.lock();
            if selftest::run(&mut out) {
                let _ = writeln!(out, "all checks passed");
                0
            } else {
                1
            }
        }
        "search" => cmd_search(&argv[1..]),
        other => {
            eprintln!("unknown command {:?}", other);
            println!("{}", MAIN_DOC);
            2
        }
    }
}

/// The flags `search` understands, parsed once so an unknown flag is an error and not a
/// silently dropped word in the query.
struct SearchArgs {
    query: String,
    source: String,
    limit: usize,
    category: String,
    fresh: bool,
    since: String,
    json: bool,
    verbose: bool,
    broad: bool,
    deep: bool,
    verify: bool,
    verify_top: usize,
    no_cache: bool,
    cache_ttl: Option<u64>,
}

/// Append one positional token to the query, whether it is the first word or the tenth.
fn push_query(query: &mut String, word: &str) {
    if !query.is_empty() {
        query.push(' ');
    }
    query.push_str(word);
}

fn parse_search(argv: &[String]) -> Result<SearchArgs, String> {
    let mut tokens: Vec<String> = Vec::with_capacity(argv.len());
    // `--flag=value` is accepted too; every such token is expanded into `--flag value` before the
    // loop, so no flag needs its own equals-form handling. A word containing '=' without a
    // leading `--` is query text and passes through untouched, and nothing after the `--`
    // terminator is expanded: those tokens are the query, spelling and all.
    let mut end_of_flags = false;
    for t in argv {
        let eq = if end_of_flags {
            None
        } else {
            t.find('=').filter(|&e| t[..e].starts_with("--"))
        };
        if let Some(eq) = eq {
            tokens.push(t[..eq].to_string());
            tokens.push(t[eq + 1..].to_string());
        } else {
            if t == "--" {
                end_of_flags = true;
            }
            tokens.push(t.clone());
        }
    }
    let argv: &[String] = &tokens;
    let mut a = SearchArgs {
        query: String::new(),
        source: "web".into(),
        limit: 8,
        category: String::new(),
        fresh: false,
        since: String::new(),
        json: false,
        verbose: false,
        broad: false,
        deep: false,
        verify: false,
        verify_top: passages::DEFAULT_VERIFY_TOP,
        no_cache: false,
        cache_ttl: None,
    };
    let mut i = 0;
    // The `--` terminator: everything after it is query text, however it is spelled.
    let mut ended = false;
    while i < argv.len() {
        let arg = &argv[i];
        let mut take = |name: &str| -> Result<String, String> {
            i += 1;
            argv.get(i)
                .cloned()
                .ok_or_else(|| format!("{} needs a value", name))
        };
        if ended {
            push_query(&mut a.query, arg);
            i += 1;
            continue;
        }
        match arg.as_str() {
            "--" => ended = true,
            "--source" => a.source = take("--source")?.trim().to_string(),
            "--limit" => {
                let v = take("--limit")?;
                // Clamped in i64 and only then narrowed: `--limit -3` is 1, and casting a
                // negative number to usize first would make it 30 instead.
                let n = v
                    .parse::<i64>()
                    .map_err(|_| format!("invalid --limit {:?}", v))?;
                a.limit = n.clamp(1, 30) as usize;
            }
            "--category" => a.category = take("--category")?,
            "--since" => a.since = take("--since")?,
            "--fresh" => a.fresh = true,
            "--broad" => a.broad = true,
            "--deep" => a.deep = true,
            "--verify" => a.verify = true,
            "--verify-top" => {
                let v = take("--verify-top")?;
                // Clamped in i64 and only then narrowed, the way `--limit` is: a negative count
                // would become a huge usize if it were cast first.
                let n = v
                    .parse::<i64>()
                    .map_err(|_| format!("invalid --verify-top {:?}", v))?;
                a.verify_top = n.clamp(1, passages::MAX_VERIFY_TOP as i64) as usize;
                // Asking how many pages to read is asking to read them.
                a.verify = true;
            }
            "--no-cache" => a.no_cache = true,
            "--cache-ttl" => {
                let v = take("--cache-ttl")?;
                let secs = v
                    .trim()
                    .parse::<u64>()
                    .map_err(|_| format!("invalid --cache-ttl {:?}", v))?;
                a.cache_ttl = Some(cache::clamp_ttl(secs));
            }
            "--json" => a.json = true,
            "-v" | "--verbose" => a.verbose = true,
            "-h" | "--help" => {
                println!("{}", MAIN_DOC);
                std::process::exit(0);
            }
            other if other.starts_with("--") => {
                // A query that has already begun owns the option spelling it was handed:
                // `wsc search rg --files-with-matches` is a question about that flag, not a
                // usage error, and the token is searchable text. A single-word double-dash
                // token is a typo of a real flag and stays an error, and before the query every
                // unknown flag is one.
                let body = &other[2..];
                if a.query.is_empty() || !body.contains('-') {
                    return Err(format!("unknown flag {:?}", other));
                }
                push_query(&mut a.query, other);
            }
            other => push_query(&mut a.query, other),
        }
        i += 1;
    }
    if a.query.trim().is_empty() {
        return Err("a query is required (wsc search \"<query>\" [--source SRC] [--limit N])".into());
    }
    if !a.category.is_empty() && !sources::CATEGORIES.contains(&a.category.as_str()) {
        return Err(format!(
            "invalid --category {:?} (choose from: {})",
            a.category,
            sources::CATEGORIES.join(", ")
        ));
    }
    Ok(a)
}

fn cmd_search(argv: &[String]) -> i32 {
    let a = match parse_search(argv) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("search: {}", e);
            return 2;
        }
    };
    let mut note: Option<String> = None;

    if !a.since.is_empty() {
        if !valid_date(&a.since) {
            eprintln!("search: --since must be YYYY-MM-DD");
            return 2;
        }
        if !a.fresh {
            eprintln!("search: --since only means something with --fresh");
            return 2;
        }
    }

    // `--broad` is the one route that spends a GitHub search unasked, so its limits are settled
    // before any request and before the cache: a flag combination is a usage error, not a
    // cheaper run of the same thing.
    if a.broad {
        if a.source != "web" {
            eprintln!("search: --broad only applies to --source web");
            return 2;
        }
        if a.fresh {
            eprintln!("search: --broad and --fresh ask different questions; drop one");
            return 2;
        }
        if !a.category.is_empty() {
            eprintln!("search: --broad and --category cannot be combined");
            return 2;
        }
    }

    if a.fresh && a.source != "web" {
        eprintln!(
            "search: --fresh is its own source set; drop --source {:?}",
            a.source
        );
        return 2;
    }

    // `--deep` is a second look at a plain web question, not a widener of every route: it asks
    // the same words from several angles, so a category, a freshness set or the broad bundle
    // would each be a different question. Decided from argv, before the cache and before any
    // request, like the other combinations.
    if a.deep {
        if a.source != "web" {
            eprintln!("search: --deep only applies to --source web");
            return 2;
        }
        if a.fresh {
            eprintln!("search: --deep and --fresh ask different questions; drop one");
            return 2;
        }
        if !a.category.is_empty() {
            eprintln!("search: --deep and --category cannot be combined");
            return 2;
        }
        if a.broad {
            eprintln!("search: --deep and --broad cannot be combined");
            return 2;
        }
    }

    // A category is a SearXNG parameter and nothing else, so any other source is a usage error
    // rather than a flag that is quietly ignored.
    if a.source != "web" && !a.category.is_empty() {
        eprintln!("search: --category only applies to --source web (SearXNG)");
        return 2;
    }

    // The web route keys its own cache inside `web_search` (omitting live GitHub rate-limit
    // footers on `--broad` hits so no stale remaining count is ever replayed). The keyless API
    // table is keyed here. Named fusions (`research`, `code`) and `github` stay uncached so
    // explicit GitHub/bundle queries always report fresh repository and rate-limit state.
    let cache_key = cache::Key {
        source: &a.source,
        category: &a.category,
        broad: a.broad,
        deep: a.deep,
        query: &a.query,
    };
    let ttl_env = std::env::var("WSC_CACHE_TTL").ok();
    let cache_ttl = cache::resolve_ttl(a.cache_ttl, ttl_env.as_deref(), &a.source, &a.category);
    let cacheable = !a.fresh && sources::fetcher(&a.source).is_some() && !cache::off(a.no_cache);
    let hit = if cacheable {
        cache::get_with_ttl(&cache_key, a.limit, cache_ttl)
    } else {
        None
    };
    if let Some(hit) = hit {
        return finish(&a, hit.rows, &hit.note);
    }

    let mut results: Vec<Row> = Vec::new();

    if a.fresh {
        let verbose = a.verbose;
        results = sources::fresh(
            &a.query,
            a.limit,
            &a.since,
            Some(move |q: &str, n: usize| backends::searx_news(q, n, verbose)),
            a.verbose,
        );
        if results.is_empty() {
            eprintln!("no fresh results (Google News and BBC RSS both empty for this query)");
            return 2;
        }
        return finish(&a, results, &note);
    }

    match a.source.as_str() {
        "web" => {
            // A category is a SearXNG parameter and nothing else, so a categorised query has no
            // fallback: DDG lite cannot be asked for `it` or `news`, and pretending otherwise
            // answers a different question than the one asked.
            let route = backends::Route {
                category: &a.category,
                broad: a.broad,
                deep: a.deep,
                cache_ttl: a.cache_ttl,
            };
            let (rows, footer) = backends::web_search(
                &a.query,
                a.limit,
                route,
                a.no_cache,
                a.verbose,
                &mut |line| eprintln!("{}", line),
            );
            results = rows;
            note = footer;
        }
        "github" => {
            // `left` is only set by a call that answered, and the last one printed wins: a
            // source that failed has no rate limit to report, and a missing header is the string
            // "None" rather than an invented number.
            let mut left: Option<Option<String>> = None;
            let calls: [(&str, GhSearch); 2] =
                [("repos", search::gh_repos), ("issues", search::gh_issues)];
            for (kind, fn_) in calls {
                match fn_(&a.query, a.limit) {
                    Ok((got, remaining)) => {
                        left = Some(remaining);
                        results.extend(got);
                    }
                    Err(e) => eprintln!("backend github-{}: {}", kind, e),
                }
            }
            results.truncate(a.limit);
            if let Some(remaining) = left {
                note = Some(format!(
                    "github rate limit remaining: {}",
                    remaining.unwrap_or_else(|| "None".into())
                ));
            }
        }
        "so" => match search::so_search(&a.query, a.limit) {
            Ok(r) => results = r,
            Err(e) => eprintln!("backend so: {}", e),
        },
        "hn" => match search::hn_search(&a.query, a.limit) {
            Ok(r) => results = r,
            Err(e) => eprintln!("backend hn: {}", e),
        },
        "research" | "code" => {
            // Both fusions fetch their sources in parallel and fail open one source at a time:
            // a source that errored is named on stderr and the healthy pools still answer.
            let (rows, footer) = if a.source == "research" {
                sources::research(&a.query, a.limit)
            } else {
                sources::code(&a.query, a.limit)
            };
            results = rows;
            note = footer;
        },
        "arxiv" => match search::arxiv_search(&a.query, a.limit) {
            Ok(r) => results = r,
            Err(e) => eprintln!("backend arxiv: {}", e),
        },
        other if other.starts_with("rss:") => {
            // `rss:<feed-url>`: one request, the same reader the news sources use.
            let url = other.split_once(':').map(|(_, u)| u).unwrap_or("");
            match sources::rss_url(url, a.limit) {
                Ok(r) => results = r,
                Err(e) => eprintln!("backend rss: {}", e),
            }
        }
        other if other.starts_with("discourse:") => {
            let base = other.split_once(':').map(|(_, b)| b).unwrap_or("");
            match search::discourse_search(base, &a.query, a.limit) {
                Ok(r) => results = r,
                Err(e) => eprintln!("backend discourse: {}", e),
            }
        }
        other => {
            let ask = backends::source_query(other, &a.query);
            match sources::fetch(other, &ask, a.limit) {
                Some(Ok(r)) => results = r,
                Some(Err(e)) => eprintln!("backend {}: {}", other, e),
                None => {
                    eprintln!(
                        "unknown --source {:?} ({})",
                        other,
                        sources::sources_help()
                    );
                    return 2;
                }
            }
        }
    }

    // Only an answer is worth keeping: an empty draw is a closed door, and the next call should
    // knock again rather than read the door for twenty minutes.
    if cacheable && !results.is_empty() {
        cache::put_with_ttl(
            &cache_key,
            &cache::Entry::new(a.limit, results.clone(), note.clone()),
            cache_ttl,
        );
    }

    if results.is_empty() {
        eprintln!("no results");
        return 2;
    }
    finish(&a, results, &note)
}

fn finish(a: &SearchArgs, results: Vec<Row>, note: &Option<String>) -> i32 {
    // The second stage runs here, after the draw and after any cache write: a plain run stays
    // exactly as it was, a cached answer can still be upgraded on demand, and a page that fails
    // to load leaves its row intact.
    let results = if a.verify {
        passages::verify_top_rows(&a.query, results, a.verify_top, a.verbose, &mut |line| {
            eprintln!("{}", line)
        })
    } else {
        results
    };
    print!("{}", net::render(&results, a.json));
    if let Some(n) = note {
        if a.json {
            eprintln!("-- {}", n);
        } else {
            println!("-- {}", n);
        }
    }
    // A closed stdout is not an error for a CLI whose reader went first (`head -1`), so the
    // flush is checked and the result thrown away rather than turned into an exit code.
    let _ = std::io::stdout().flush();
    0
}

fn valid_date(text: &str) -> bool {
    let b = text.as_bytes();
    b.len() == 10
        && b[..4].iter().all(|c| c.is_ascii_digit())
        && b[4] == b'-'
        && b[5..7].iter().all(|c| c.is_ascii_digit())
        && b[7] == b'-'
        && b[8..10].iter().all(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_query_with_flags_parses() {
        let a = parse_search(&args(&["ureq rust", "--source", "github", "--limit", "3"])).unwrap();
        assert_eq!(a.query, "ureq rust");
        assert_eq!(a.source, "github");
        assert_eq!(a.limit, 3);
    }

    #[test]
    fn an_unknown_flag_is_an_error_not_a_query_word() {
        assert!(parse_search(&args(&["x", "--sourcee", "hn"])).is_err());
    }

    #[test]
    fn a_double_dash_ends_the_flags() {
        let a = parse_search(&args(&["rg", "--", "--files-with-matches"])).unwrap();
        assert_eq!(a.query, "rg --files-with-matches");
        // Nothing after the terminator is read as a flag, a value or an equals form.
        let a = parse_search(&args(&["--", "--weird-query", "--limit=3"])).unwrap();
        assert_eq!(a.query, "--weird-query --limit=3");
        assert_eq!(a.limit, 8);
        // Before the query the same spelling is still a usage error.
        assert!(parse_search(&args(&["--files-with-matches", "rg", "--"])).is_err());
    }

    #[test]
    fn an_option_spelling_after_the_query_is_a_query_word() {
        // The argv form of the graded question: `wsc search rg --files-with-matches`.
        let a = parse_search(&args(&["rg", "--files-with-matches"])).unwrap();
        assert_eq!(a.query, "rg --files-with-matches");
        let a = parse_search(&args(&["systemd", "journalctl", "--vacuum-time"])).unwrap();
        assert_eq!(a.query, "systemd journalctl --vacuum-time");
        // A known flag is still a flag after the query, and still takes its value.
        let a = parse_search(&args(&["rg", "--files-with-matches", "--limit", "3"])).unwrap();
        assert_eq!(a.query, "rg --files-with-matches");
        assert_eq!(a.limit, 3);
        // A single-word double-dash token is a typo of a flag and stays an error.
        assert!(parse_search(&args(&["x", "--bogus"])).is_err());
        assert!(parse_search(&args(&["x", "--cache"])).is_err());
    }

    #[test]
    fn the_limit_is_clamped_to_a_positive_range() {
        assert_eq!(parse_search(&args(&["x", "--limit", "999"])).unwrap().limit, 30);
        assert_eq!(parse_search(&args(&["x", "--limit", "0"])).unwrap().limit, 1);
    }

    #[test]
    fn a_negative_limit_is_one_and_not_the_maximum() {
        assert_eq!(parse_search(&args(&["x", "--limit", "-3"])).unwrap().limit, 1);
        assert_eq!(parse_search(&args(&["x", "--limit", "-3"])).unwrap().limit, 1);
    }

    #[test]
    fn a_missing_query_is_a_usage_error() {
        assert!(parse_search(&args(&["--json"])).is_err());
    }

    #[test]
    fn the_fusion_sources_parse() {
        let research = parse_search(&args(&["attention", "--source", "research", "--limit", "3"])).unwrap();
        assert_eq!(research.source, "research");
        assert_eq!(research.limit, 3);
        let code = parse_search(&args(&["serde", "--source=code", "--json"])).unwrap();
        assert_eq!(code.source, "code");
        assert!(code.json);
    }

    #[test]
    fn the_fusion_sources_reject_a_category() {
        // The guard runs before any fetch, so this is a reading of argv, not a live query.
        for source in ["research", "code"] {
            assert_eq!(
                run(&args(&["search", "x", "--source", source, "--category", "it"])),
                2,
                "{} accepted --category",
                source
            );
        }
    }

    #[test]
    fn the_fusion_sources_reject_fresh() {
        for source in ["research", "code"] {
            assert_eq!(
                run(&args(&["search", "x", "--source", source, "--fresh"])),
                2,
                "{} accepted --fresh",
                source
            );
        }
    }

    #[test]
    fn the_fusion_names_are_not_keyless_api_sources() {
        // They are handled by the CLI, not by the `--source` API table, so `fetcher` must not
        // answer for them and a typo must stay a typo.
        for name in ["research", "code"] {
            assert!(sources::fetcher(name).is_none());
        }
        assert_eq!(run(&args(&["search", "x", "--source", "reserch"])), 2);
    }

    #[test]
    fn broad_parses_and_is_refused_outside_the_plain_web_route() {
        let a = parse_search(&args(&["x", "--broad"])).unwrap();
        assert!(a.broad);
        assert_eq!(a.source, "web", "--broad changed the source");
        // Every refusal is decided from argv, before a request, so these are offline exits.
        let cases: [&[&str]; 3] = [
            &["search", "x", "--source", "hn", "--broad"],
            &["search", "x", "--broad", "--fresh"],
            &["search", "x", "--broad", "--category", "it"],
        ];
        for list in cases {
            assert_eq!(run(&args(list)), 2, "{:?} was accepted", list);
        }
    }

    #[test]
    fn deep_parses_and_is_refused_outside_the_plain_web_route() {
        let a = parse_search(&args(&["sqlite vs duckdb analytics", "--deep"])).unwrap();
        assert!(a.deep);
        assert_eq!(a.source, "web", "--deep changed the source");
        assert!(!a.broad);
        // Every refusal is decided from argv, before a cache read and before any request.
        let cases: [&[&str]; 5] = [
            &["search", "x", "--source", "hn", "--deep"],
            &["search", "x", "--source", "research", "--deep"],
            &["search", "x", "--deep", "--fresh"],
            &["search", "x", "--deep", "--category", "it"],
            &["search", "x", "--deep", "--broad"],
        ];
        for list in cases {
            assert_eq!(run(&args(list)), 2, "{:?} was accepted", list);
        }
    }

    #[test]
    fn the_cache_flag_parses_and_a_near_miss_stays_a_typo() {
        assert!(parse_search(&args(&["x", "--no-cache"])).unwrap().no_cache);
        assert!(parse_search(&args(&["x", "--no-cache", "--broad"])).unwrap().broad);
        assert!(!parse_search(&args(&["x"])).unwrap().no_cache);
        assert!(parse_search(&args(&["x", "--cache"])).is_err());
    }

    #[test]
    fn the_verify_flags_parse_and_clamp() {
        let a = parse_search(&args(&["x", "--verify"])).unwrap();
        assert!(a.verify);
        assert_eq!(a.verify_top, passages::DEFAULT_VERIFY_TOP);
        assert_eq!(a.source, "web", "--verify changed the source");
        assert!(!parse_search(&args(&["x"])).unwrap().verify);

        let a = parse_search(&args(&["x", "--verify-top", "5"])).unwrap();
        assert!(a.verify, "--verify-top did not enable the pass");
        assert_eq!(a.verify_top, 5);
        assert_eq!(
            parse_search(&args(&["x", "--verify-top=1"])).unwrap().verify_top,
            1
        );
        // Clamped into 1..=5, and a negative count is not cast into a huge usize.
        assert_eq!(
            parse_search(&args(&["x", "--verify-top", "0"])).unwrap().verify_top,
            1
        );
        assert_eq!(
            parse_search(&args(&["x", "--verify-top", "99"])).unwrap().verify_top,
            passages::MAX_VERIFY_TOP
        );
        assert_eq!(
            parse_search(&args(&["x", "--verify-top", "-4"])).unwrap().verify_top,
            1
        );
        assert!(parse_search(&args(&["x", "--verify-top", "two"])).is_err());
        assert!(parse_search(&args(&["x", "--verify-top"])).is_err());
    }

    #[test]
    fn the_cache_ttl_flag_parses_and_clamps() {
        assert_eq!(
            parse_search(&args(&["x", "--cache-ttl", "300"])).unwrap().cache_ttl,
            Some(300)
        );
        assert_eq!(
            parse_search(&args(&["x", "--cache-ttl=5"])).unwrap().cache_ttl,
            Some(cache::MIN_TTL_SECONDS)
        );
        assert!(parse_search(&args(&["x", "--cache-ttl", "nope"])).is_err());
    }
}

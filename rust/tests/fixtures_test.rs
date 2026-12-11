//! The fixture suite, read from disk - the same payloads `--self-test` compiles in.
//!
//! `src/selftest.rs` embeds these files with `include_str!` because a released binary has no
//! checkout beside it. This file reads them at run time instead, so the two paths cannot agree
//! by accident: a fixture edited into something the embedded copy also rejects would still have
//! to satisfy the assertions here, written as tests with names that say what broke.

use std::fs;
use std::path::PathBuf;

use serde_json::Value;
use webscour::{backends, html, net, row::Row, search, sources, util};

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {}", path.display(), e))
}

fn json(name: &str) -> Value {
    serde_json::from_str(&fixture(name)).expect("fixture is valid JSON")
}

#[test]
fn searxng_fixture_yields_two_rows_and_two_dead_engines() {
    let (rows, dead) = backends::parse_searxng(&json("searxng.json"));
    assert_eq!(rows.len(), 2, "the row with no url must be dropped");
    assert_eq!(rows[0].engines, vec!["brave", "naver"]);
    assert_eq!(dead, vec!["qwant", "mojeek"]);
}

#[test]
fn the_fallback_pages_each_parse_to_their_own_shape() {
    let lite = html::parse_ddg_lite(&fixture("ddg_lite.html"));
    assert_eq!(lite.len(), 2);
    assert_eq!(lite[0].url, "https://example.com/a");
    assert_eq!(lite[1].url, "https://example.com/b", "// must become https://");

    let html_page = html::parse_ddg_html(&fixture("ddg_html.html"));
    assert_eq!(html_page.len(), 1);
    assert_eq!(html_page[0].url, "https://example.org/x");
    assert_eq!(html_page[0].snippet, "Snippet text here.");

    let bing = html::parse_bing(&fixture("bing.html"));
    assert_eq!(bing.len(), 2);
    assert_eq!(bing[0].snippet, "Some snippet.");
}

#[test]
fn the_bot_check_page_is_recognised_and_a_result_page_is_not() {
    assert!(util::blocked(&fixture("anomaly.html")));
    assert!(!util::blocked(&fixture("bing.html")));
}

#[test]
fn github_fixtures_keep_repo_and_issue_provenance() {
    let repos = search::parse_github_repos(&json("gh_repos.json"));
    assert_eq!(repos[0].title, "serengil/retinaface");
    assert!(repos[0].snippet.contains("2100 stars"));
    let issues = search::parse_github_issues(&json("gh_issues.json"));
    assert_eq!(issues[0].title, "x/y#12 How to drop frames");
}

#[test]
fn stack_overflow_and_hn_fixtures_parse() {
    assert_eq!(
        search::parse_so(&json("so.json"))[0].url,
        "https://stackoverflow.com/q/1"
    );
    assert_eq!(search::parse_hn(&json("hn.json"))[0].url, "https://example.com/s");
}

#[test]
fn the_two_arxiv_routes_differ_only_in_the_date() {
    let plain = search::parse_arxiv(&fixture("arxiv.xml"));
    assert_eq!(plain[0].url, "http://arxiv.org/abs/1905.00641v1");
    assert!(plain[0].published.is_none(), "the search route has no date");

    let api = sources::parse_arxiv_api(&fixture("arxiv_api.xml"));
    assert_eq!(api[0].published.as_deref(), Some("2017-06-12"));
}

#[test]
fn discourse_fixture_builds_the_topic_url_and_finds_the_blurb() {
    let rows = search::parse_discourse_search(&json("discourse.json"), "https://forums.developer.nvidia.com");
    assert_eq!(rows[0].url, "https://forums.developer.nvidia.com/t/123456");
    assert_eq!(rows[0].snippet, "set live-source to 1");
}

#[test]
fn the_specialist_fixtures_answer_with_the_page_that_defines_the_thing() {
    let mdn = sources::parse_mdn(&json("mdn.json"));
    assert_eq!(mdn.len(), 2);
    assert_eq!(
        mdn[0].url,
        "https://developer.mozilla.org/en-US/docs/Web/CSS/Guides/Grid_layout"
    );
    assert!(mdn[0].snippet.contains("grid layout module"));
    assert!(mdn[1].title.contains("grid CSS property"));

    let arch = sources::parse_archwiki(&json("archwiki.json"));
    assert_eq!(arch[0].url, "https://wiki.archlinux.org/title/Systemd");
    // a subpage keeps its slash: Systemd/Journal is a title, not a path to escape
    assert_eq!(arch[1].url, "https://wiki.archlinux.org/title/Systemd/Journal");
    assert!(!arch[0].snippet.contains("span"), "highlight markup survived");

    let hf = sources::parse_hf(&json("hf.json"));
    assert_eq!(hf.len(), 2);
    assert_eq!(
        hf[0].snippet,
        "text-generation \u{b7} 580023 downloads \u{b7} 6949 likes"
    );
    assert_eq!(hf[0].url, "https://huggingface.co/meta-llama/Meta-Llama-3-8B-Instruct");
}

#[test]
fn the_two_json_indexes_are_parsed_and_asked_before_the_scrapers() {
    let mwmbl = sources::parse_mwmbl(&json("mwmbl.json"));
    assert_eq!(mwmbl.len(), 3);
    assert_eq!(
        mwmbl[0].title,
        "Rust serde How deserialize xml \"weird\" lists? - help - The Rust \u{2026}"
    );
    assert!(mwmbl[0].snippet.is_empty(), "an empty extract invented text");
    assert!(mwmbl[1].snippet.contains("[package]"));

    let purili = sources::parse_purili(&json("purili.json"));
    assert_eq!(purili.len(), 3);
    assert_eq!(purili[2].url, "https://docs.rs/serde/1.0.168/serde");
    assert!(purili[0].snippet.contains("REPL"));

    // the pinned order: the two JSON indexes are asked before any page is scraped
    assert_eq!(
        backends::WEB_FALLBACKS,
        ["mwmbl", "purili", "ddg-lite", "ddg-html", "bing"]
    );
}

#[test]
fn the_wikidata_fixture_resolves_an_entity_and_drops_the_prose_less_entry() {
    let rows = sources::parse_wikidata(&fixture("wikidata.json"), 5);
    assert_eq!(rows.len(), 3, "the entry with no label and no prose is not a row");
    assert_eq!(rows[0].title, "Marie Curie");
    assert_eq!(rows[0].url, "https://www.wikidata.org/wiki/Q7186");
    assert!(rows[0].snippet.contains("physicist and chemist"));
    assert_eq!(rows[0].engines, vec!["wikidata"]);
    assert!(rows[0].published.is_none(), "an entity has no publication date");
    assert_eq!(rows[1].url, "https://www.wikidata.org/wiki/Q114939443");
    assert_eq!(rows[2].url, "https://www.wikidata.org/wiki/Q30668387");
    for row in &rows {
        assert!(
            row.url.starts_with("https://www.wikidata.org/wiki/Q"),
            "{}",
            row.url
        );
    }
}

#[test]
fn every_keyless_fixture_carries_the_fact_a_reader_searches_for() {
    let w = sources::parse_wikipedia(&json("wikipedia.json"));
    assert_eq!(w[0].url, "https://en.wikipedia.org/wiki/Transformer_(deep_learning)");
    assert!(w[0].published.is_none());

    let o = sources::parse_openalex(&json("openalex.json"));
    assert!(o[0].snippet.contains("542 citations"));
    assert!(o[0].published.is_none(), "a year is not a date");

    let c = sources::parse_crossref(&json("crossref.json"));
    assert_eq!(c.len(), 1, "the titleless item is dropped");
    assert_eq!(c[0].published.as_deref(), Some("2020-10-01"));

    let e = sources::parse_europepmc(&json("europepmc.json"));
    assert_eq!(e[1].url, "https://pubmed.ncbi.nlm.nih.gov/123/");

    let p = sources::parse_pubmed(&json("pubmed.json"));
    assert_eq!(p[0].published.as_deref(), Some("2026-11-13"));
    assert_eq!(p[1].published.as_deref(), Some("2026-11-01"));

    let py = sources::parse_pypi(&json("pypi.json"));
    assert_eq!(py[0].published.as_deref(), Some("2026-05-14"));

    assert!(sources::parse_npm(&json("npm.json"))[0].snippet.contains("DEPRECATED"));
    assert!(sources::parse_crates(&json("crates.json"))[0].snippet.contains("yanked"));
    assert_eq!(
        sources::parse_devto(&json("devto.json"))[0].published.as_deref(),
        Some("2026-11-12")
    );
    assert!(sources::parse_wayback(&json("wayback.json"))[0]
        .url
        .contains("/20261113195909id_/"));
}

#[test]
fn the_rfc_and_manpage_fixtures_answer_the_question_they_were_captured_for() {
    let rfc = sources::parse_rfc(&json("rfc.json"));
    assert_eq!(rfc.len(), 2);
    assert_eq!(
        rfc[0].url,
        "https://datatracker.ietf.org/doc/html/rfc9438"
    );
    assert_eq!(
        rfc[0].title,
        "RFC 9438: CUBIC for Fast and Long-Distance Networks"
    );
    assert_eq!(rfc[0].published.as_deref(), Some("2026-05-20"));
    assert!(rfc[0].snippet.starts_with("CUBIC is a standard TCP"));
    assert!(!rfc[0].snippet.contains('\n'), "the abstract was not flattened");
    // the second document spells no `rfc` string: the numeric field names it
    assert_eq!(rfc[1].title, "RFC 8312: CUBIC for Fast Long-Distance Networks");
    assert_eq!(rfc[1].published.as_deref(), Some("2026-05-20"));

    let man = sources::parse_man(&json("man.json"));
    assert_eq!(man.len(), 3, "the result with no url is not a page");
    assert_eq!(man[0].title, "systemd(1)");
    assert_eq!(man[0].url, "https://www.mankier.com/1/systemd");
    assert_eq!(man[0].snippet, "systemd system and service manager");
    assert_eq!(man[1].title, "systemd.v(7)");
    assert_eq!(man[2].title, "systemd-run(1)");
}

#[test]
fn feeds_keep_the_date_and_drop_the_repeated_outlet() {
    let rss = sources::parse_rss(&fixture("rss.xml"));
    assert_eq!(rss[0].title, "Story one");
    assert_eq!(rss[0].snippet, "Outlet");
    assert_eq!(rss[1].published.as_deref(), Some("2026-01-02"));
    let atom = sources::parse_rss(&fixture("atom.xml"));
    assert_eq!(atom[0].url, "https://ex.com/a");
}

#[test]
fn the_renderer_is_the_numbered_format_with_an_engine_tag() {
    let rows = vec![
        Row::raw("Asyncio task cancellation", "https://example.org/asyncio", "text")
            .with_engines(vec!["brave".into(), "naver".into()]),
        Row::dated("Dated", "https://example.net/d", "s", "2026-11-14"),
    ];
    let out = net::render(&rows, false);
    assert!(out.contains("1. Asyncio task cancellation - https://example.org/asyncio  [brave,naver]\n"));
    assert!(out.contains("2. Dated - https://example.net/d\n   [2026-11-14] s\n"));
    let js = net::render(&rows, true);
    let parsed: Value = serde_json::from_str(&js).unwrap();
    assert_eq!(parsed[0]["engines"][0], "brave");
    assert!(parsed[1]["published"] == "2026-11-14");
    assert!(parsed[0].get("published").is_none());
}

#[test]
fn the_source_table_is_complete_and_the_help_matches_it() {
    let help = sources::sources_help();
    assert_eq!(sources::API_SOURCES.len(), 20);
    for name in sources::API_SOURCES {
        assert!(sources::fetcher(name).is_some(), "{} has no fetcher", name);
        if name != "arxiv-api" {
            assert!(help.contains(name), "{} is missing from the help", name);
        }
    }
    assert_eq!(sources::FRESH_SOURCES, ["googlenews", "bbc"]);
}

// ---------------------------------------------------------------- search quality

#[test]
fn one_page_written_two_ways_is_one_row_with_both_engines() {
    let rows = vec![
        Row::raw("plain", "http://www.example.org/x/?utm_medium=m&fbclid=1", "")
            .with_engines(vec!["brave".into()]),
        Row::raw("clean", "https://example.org/x#section", "a snippet")
            .with_engines(vec!["bing".into(), "brave".into()]),
    ];
    assert_eq!(
        util::canonical_key("http://Example.org/x?utm_source=s"),
        util::canonical_key("https://example.org/x/")
    );
    let got = util::dedupe(rows);
    assert_eq!(got.len(), 1, "one page, one row");
    assert_eq!(
        got[0].url, "https://example.org/x#section",
        "https wins and the tracking tail goes, while the anchor stays"
    );
    assert_eq!(got[0].snippet, "a snippet");
    assert_eq!(got[0].engines, vec!["brave", "bing"], "provenance is unioned");
}

#[test]
fn the_coverage_gate_puts_the_migrations_page_first() {
    let q = "django migrations squash";
    let rows = vec![
        Row::raw("Django documentation", "https://docs.djangoproject.com/", "The Django docs."),
        Row::raw(
            "How to install Django",
            "https://docs.djangoproject.com/en/6.1/topics/install/",
            "Install Django with pip.",
        ),
        Row::raw(
            "Migrations | Django documentation",
            "https://docs.djangoproject.com/en/6.1/topics/migrations/",
            "Squash migrations with squashmigrations.",
        ),
    ];
    let got = util::rank(q, rows);
    let urls: Vec<&str> = got.iter().map(|r| r.url.as_str()).collect();
    assert_eq!(
        urls,
        vec![
            "https://docs.djangoproject.com/en/6.1/topics/migrations/",
            "https://docs.djangoproject.com/en/6.1/topics/install/",
            "https://docs.djangoproject.com/",
        ]
    );
}

#[test]
fn the_clone_family_of_a_docs_page_is_one_row() {
    let clones = || {
        vec![
            Row::raw("ko", "https://docs.djangoproject.com/ko/6.1/topics/migrations/", ""),
            Row::raw("6.0", "https://docs.djangoproject.com/en/6.0/topics/migrations/", ""),
            Row::raw("6.1", "https://docs.djangoproject.com/en/6.1/topics/migrations/", "squash"),
        ]
    };
    let got = util::collapse_clones("django migrations squash", clones());
    assert_eq!(got.len(), 1, "three clone urls, one page");
    assert_eq!(
        got[0].url,
        "https://docs.djangoproject.com/en/6.1/topics/migrations/"
    );
    // and the finishing pass cannot spend three slots on it
    assert_eq!(util::refine("django migrations squash", clones(), 8).len(), 1);
}

#[test]
fn a_bare_root_and_a_hangul_page_lose_to_the_deep_english_row() {
    let q = "django migrations squash";
    let rows = vec![
        Row::raw("GitHub", "https://github.com/", "build software together"),
        Row::raw("장고 마이그레이션 장고", "https://velog.io/@me/1", "django migrations squash"),
        Row::raw("Velog", "https://velog.io/", "a blogging platform"),
        Row::raw(
            "Migrations",
            "https://docs.djangoproject.com/en/6.1/topics/migrations/",
            "squash them",
        ),
    ];
    assert!(util::is_bare_root("https://github.com/"));
    assert!(!util::is_bare_root("https://github.com/x/y"));
    let got = util::rank(q, rows);
    let urls: Vec<&str> = got.iter().map(|r| r.url.as_str()).collect();
    assert_eq!(
        urls,
        vec![
            "https://docs.djangoproject.com/en/6.1/topics/migrations/",
            "https://velog.io/@me/1",
            "https://github.com/",
            "https://velog.io/",
        ],
        "the deep row leads, and the last two slots are the rows that were demoted"
    );
    // a Turkish query is a Latin query: its own letters are not a mismatch
    let turkish = Row::raw("Django şğüöçı rehberi", "https://example.org/tr/rehber", "İstanbul");
    assert!(!util::script_mismatch("django şğüöçı istanbul rehberi", &turkish));
}

#[test]
fn five_rows_from_one_host_leave_room_for_the_other_hosts() {
    let mut rows = Vec::new();
    for i in 1..=5 {
        rows.push(Row::raw(
            &format!("django migrations squash {}", i),
            &format!("https://one.example/p{}", i),
            "",
        ));
    }
    rows.push(Row::raw("Django migrations", "https://two.example/django", ""));
    rows.push(Row::raw("Squash with Django", "https://three.example/squash", "django"));
    let got = util::rank("django migrations squash", rows);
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
        ]
    );
}

#[test]
fn a_thin_searxng_answer_merges_the_scraper_draw() {
    let q = "django migrations squash";
    // two rows is thin, and one bare root plus one Hangul page is not coverage either
    assert!(backends::thin_answer(q, &[], 8, ""));
    assert!(backends::thin_answer(q, &[Row::raw("Velog", "https://velog.io/", "")], 8, ""));
    let clean: Vec<Row> = (0..3)
        .map(|i| {
            Row::raw(
                "Django migrations",
                &format!("https://docs.example.org/en/6.1/topics/migrations/{}", i),
                "squash",
            )
        })
        .collect();
    assert!(!backends::thin_answer(q, &clean, 8, ""));
    assert!(!backends::thin_answer(q, &[], 8, "it"), "a category never falls back");

    let searx = vec![
        Row::raw("Migrations", "https://docs.example.org/en/6.1/topics/migrations/", "squash")
            .with_engines(vec!["brave".into()]),
        Row::raw("Velog", "https://velog.io/", ""),
    ];
    let scraper = vec![
        Row::raw(
            "Migrations again",
            "https://docs.example.org/en/6.1/topics/migrations/#squash",
            "squash them",
        )
        .with_engines(vec!["bing".into()]),
        Row::raw("Stack Overflow", "https://stackoverflow.com/q/7", "django migrations squash"),
    ];
    let merged = backends::merge_draws(searx, scraper);
    assert_eq!(merged.len(), 3, "both draws survive the merge");
    assert_eq!(merged[0].engines, vec!["brave", "bing"]);
}

// ---------------------------------------------------------------- fusion

#[test]
fn research_and_code_are_fusion_modes_and_not_keyless_sources() {
    for name in ["research", "code"] {
        assert!(sources::fetcher(name).is_none(), "{} is in the API table", name);
    }
    let help = sources::sources_help();
    assert!(help.contains("research") && help.contains("code"), "{}", help);
    assert_eq!(
        sources::RESEARCH_SOURCES,
        ["arxiv", "openalex", "crossref", "github"]
    );
    assert_eq!(sources::CODE_SOURCES, ["github", "so", "hn"]);
}

#[test]
fn arxiv_versions_and_doi_spellings_share_one_key() {
    let key = sources::research_dedupe_key;
    assert_eq!(
        key("https://arxiv.org/abs/1706.03762v1"),
        key("http://arxiv.org/abs/1706.03762v7")
    );
    assert_eq!(
        key("https://arxiv.org/abs/1706.03762v1"),
        key("http://arxiv.org/pdf/1706.03762")
    );
    assert_eq!(
        key("https://doi.org/10.1016/j.cell.2015.12.041"),
        key("http://dx.doi.org/10.1016/j.cell.2015.12.041")
    );
    assert_eq!(
        key("https://doi.org/10.48550/arXiv.1706.03762"),
        key("https://arxiv.org/abs/1706.03762v7")
    );
    assert_ne!(
        key("https://example.org/a"),
        key("https://example.org/b"),
        "different pages never collapse"
    );
}

#[test]
fn a_paper_found_by_three_sources_is_one_row_with_three_engines() {
    let title = "Attention Is All You Need";
    let pools = vec![
        sources::tag_source(
            vec![Row::raw(title, "https://arxiv.org/abs/1706.03762v1", "")],
            "arxiv",
        ),
        sources::tag_source(
            vec![Row::raw(
                title,
                "https://doi.org/10.48550/arXiv.1706.03762",
                "NeurIPS 2017 · high citation count",
            )],
            "openalex",
        ),
        sources::tag_source(
            vec![Row::raw(
                title,
                "https://dx.doi.org/10.48550/arXiv.1706.03762",
                "NeurIPS 2017",
            )],
            "crossref",
        ),
    ];
    let got = sources::merge_bundle("attention is all you need", pools, 5);
    assert_eq!(got.len(), 1, "one paper, one row");
    assert_eq!(got[0].engines, vec!["arxiv", "openalex", "crossref"]);
    assert_eq!(got[0].url, "https://doi.org/10.48550/arXiv.1706.03762");
    assert!(got[0].snippet.contains("NeurIPS"));
}

#[test]
fn a_fused_bundle_spreads_the_hosts_without_losing_coverage() {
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
    let got = sources::merge_bundle(
        "django migrations squash",
        vec![
            sources::tag_source(first, "arxiv"),
            sources::tag_source(second, "crossref"),
        ],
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
        ]
    );
}

#[test]
fn a_fused_fixture_bundle_names_every_source_it_used() {
    let arxiv = sources::tag_source(search::parse_arxiv(&fixture("arxiv.xml")), "arxiv");
    let openalex = sources::tag_source(sources::parse_openalex(&json("openalex.json")), "openalex");
    let crossref = sources::tag_source(sources::parse_crossref(&json("crossref.json")), "crossref");
    let github = sources::tag_source(search::parse_github_repos(&json("gh_repos.json")), "github");
    let got = sources::merge_bundle(
        "retinaface face detection",
        vec![arxiv, openalex, crossref, github],
        10,
    );
    assert_eq!(got.len(), 4, "four distinct pages, none collapsed");
    for name in ["arxiv", "openalex", "crossref", "github"] {
        assert!(
            got.iter()
                .any(|r| r.engines.iter().any(|e| e == name)),
            "{} is missing from the fused provenance",
            name
        );
    }
}

// ---------------------------------------------------------------- ranking precision (v05)

/// The rows of one draw in `rank_v05.json`, the payload `--self-test` embeds as well.
fn rows_of(draw: &Value) -> Vec<Row> {
    draw.as_array()
        .expect("a draw is an array")
        .iter()
        .map(|v| {
            let engines = v["engines"]
                .as_array()
                .map(|a| a.iter().filter_map(|e| e.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            Row::raw(
                v["title"].as_str().expect("a row has a title"),
                v["url"].as_str().expect("a row has a url"),
                v["snippet"].as_str().unwrap_or(""),
            )
            .with_engines(engines)
        })
        .collect()
}

#[test]
fn the_v05_clone_draw_collapses_to_one_row_with_every_engine() {
    let doc = json("rank_v05.json");
    let query = doc["clone_query"].as_str().expect("a query");
    let got = util::refine(query, rows_of(&doc["clone_draw"]), 8);
    assert_eq!(got.len(), 1, "four spellings of one page are one row");
    assert_eq!(
        got[0].url, "https://docs.djangoproject.com/en/5.2/topics/migrations/",
        "the released page wins over the older one and over the dev tree"
    );
    assert_eq!(
        got[0].engines,
        vec!["brave", "bing", "duckduckgo", "mojeek"],
        "the provenance of every clone is kept"
    );
}

#[test]
fn the_v05_pair_table_says_which_spellings_are_one_page() {
    let doc = json("rank_v05.json");
    let pairs = doc["clone_pairs"].as_array().expect("a pair table");
    assert!(pairs.len() >= 24, "the table is the rule list");
    for pair in pairs {
        let a = pair["a"].as_str().expect("a side");
        let b = pair["b"].as_str().expect("b side");
        let want_rows = pair["rows"].as_u64().unwrap_or(1) as usize;
        let got = util::collapse_clones("guide", vec![Row::raw("a", a, ""), Row::raw("b", b, "")]);
        assert_eq!(got.len(), want_rows, "{} vs {}", a, b);
        if let Some(win) = pair["win"].as_str() {
            let kept = if win == "b" { b } else { a };
            assert_eq!(got[0].url, kept, "the wrong side won: {} vs {}", a, b);
        }
    }
}

#[test]
fn the_v05_consensus_draw_rewards_the_page_four_engines_agree_on() {
    let doc = json("rank_v05.json");
    let query = doc["consensus_query"].as_str().expect("a query");
    let draw = rows_of(&doc["consensus_draw"]);
    let lone = draw[0].clone().with_engines(vec!["brave".into()]);
    let two = draw[0]
        .clone()
        .with_engines(vec!["brave".into(), "bing".into()]);
    let base = util::row_score(query, &lone);
    assert_eq!(util::row_score(query, &two), base + 1, "two engines agree");
    assert_eq!(util::row_score(query, &draw[0]), base + 2, "four engines cap at two");
    let got = util::rank(query, draw);
    assert_eq!(got[0].url, "https://git-scm.com/docs/git-worktree");
}

#[test]
fn the_v05_mirror_draw_keeps_the_english_page_first() {
    let doc = json("rank_v05.json");
    let query = doc["mirror_query"].as_str().expect("a query");
    let draw = rows_of(&doc["mirror_draw"]);
    assert_eq!(draw.len(), 2);
    assert_eq!(
        util::row_score(query, &draw[0]),
        util::row_score(query, &draw[1]) - 2,
        "the country mirror is two points down on a plain English query"
    );
    let got = util::rank(query, draw);
    assert_eq!(got.len(), 2, "the mirror is demoted, never dropped");
    assert_eq!(got[0].url, "https://docs.example.org/guide/autovacuum");
}

// ---------------------------------------------------------------- natural language queries (v06)

#[test]
fn the_v06_natural_draw_keeps_the_page_the_engines_put_first() {
    let doc = json("rank_v06.json");
    let query = doc["natural_query"].as_str().expect("a query");
    let draw = rows_of(&doc["natural_draw"]);
    assert_eq!(draw.len(), 6, "the draw is the fixture");
    assert!(util::is_natural_question(query), "the question read as keywords");
    // The prose page carries more of the question on its own terms: this is the draw the old
    // score demoted the answer in.
    assert!(
        util::row_score(query, &draw[3]) > util::row_score(query, &draw[0]),
        "the fixture no longer separates the two rules"
    );
    let got = util::rank(query, draw);
    let urls: Vec<&str> = got.iter().map(|r| r.url.as_str()).collect();
    assert_eq!(
        urls,
        vec![
            "https://encyclopaedia.example/wiki/Kestrel_Bridge",
            "https://blog.example/notes/bridge-engineering",
            "https://blog.example/notes/crossings",
            "https://news.example/bridge",
            "https://example.org/login",
            "https://example.com/b",
        ]
    );
    // The fused route carries its own order, so the position prior is not applied a second time
    // there: on its own terms the prose page is still the higher row.
    let fused = util::rank_with(query, rows_of(&doc["natural_draw"]), |_| 0);
    assert_eq!(
        fused[0].url,
        "https://blog.example/notes/bridge-engineering",
        "rank_with scored the caller's own order"
    );
    // A long question is read through the snippet as well as the title, so the pool the final
    // take is drawn from still holds the answer page.
    let pool = util::pick_on_topic(query, rows_of(&doc["natural_draw"]));
    assert!(
        pool.iter().any(|r| r.url.contains("Kestrel_Bridge")),
        "the on-topic pool dropped the answer page"
    );
    assert_eq!(pool.len(), 4, "the login page and the unrelated page carry no term");
}

#[test]
fn the_v06_one_host_holds_four_articles_for_a_long_question_and_two_for_a_medium_one() {
    let doc = json("rank_v06.json");
    let query = doc["diversity_query"].as_str().expect("a query");
    let short = doc["short_query"].as_str().expect("a query");
    let medium = doc["medium_query"].as_str().expect("a query");
    let draw = || rows_of(&doc["diversity_draw"]);
    let four = util::rank(query, draw());
    let urls: Vec<&str> = four.iter().map(|r| r.url.as_str()).collect();
    assert_eq!(
        urls,
        vec![
            "https://one.example/treaty/1",
            "https://one.example/treaty/2",
            "https://one.example/treaty/3",
            "https://one.example/treaty/4",
            "https://two.example/notes",
        ],
        "the third and fourth article were pushed into the overflow tier"
    );
    // The medium and the short limit are not touched: the second host takes its turn at three.
    for q in [short, medium] {
        let two = util::rank(q, draw());
        let two_urls: Vec<&str> = two.iter().map(|r| r.url.as_str()).collect();
        assert_eq!(
            two_urls,
            vec![
                "https://one.example/treaty/1",
                "https://one.example/treaty/2",
                "https://two.example/notes",
                "https://one.example/treaty/3",
                "https://one.example/treaty/4",
            ],
            "{} moved the per-host limit",
            q
        );
    }
}

#[test]
fn the_v06_medium_question_promotes_the_exact_headline_and_caps_a_host_at_two() {
    let doc = json("rank_v06.json");
    let query = doc["medium_query"].as_str().expect("a query");
    let draw = rows_of(&doc["medium_draw"]);
    assert_eq!(draw.len(), 9, "the draw is the fixture");
    assert!(util::is_natural_question(query), "the question read as keywords");
    // A focused question of six content terms: a headline can carry four of them plus a bigram.
    let article = util::coverage(query, &draw[4]);
    let generic = util::coverage(query, &draw[0]);
    assert_eq!((article.strong, article.total), (4, 6), "the article moved");
    assert_eq!((generic.strong, generic.total), (1, 2), "the generic row moved");
    assert!(
        util::row_score(query, &draw[4]) > util::row_score(query, &draw[0]),
        "the exact headline lost to the row the engine put first"
    );
    let got = util::rank(query, draw);
    let urls: Vec<&str> = got.iter().map(|r| r.url.as_str()).collect();
    assert_eq!(
        urls,
        vec![
            "https://encyclopaedia.example/wiki/Kestrel_Bridge",
            "https://news.example/kestrel",
            "https://history.example/1937-opened",
            "https://encyclopaedia.example/wiki/Kestrel_Bridge_timeline",
            "https://diary.example/bridge",
            "https://notes.example/eng",
            "https://example.org/b",
            "https://encyclopaedia.example/wiki/Kestrel_Bridge_awards",
            "https://encyclopaedia.example/wiki/Kestrel_Bridge_gallery",
        ],
        "the medium question did not cap the host at two and queue the rest"
    );
}

#[test]
fn the_v06_stuffing_draw_keeps_a_concise_answer_from_the_fifth_slot_on_top() {
    let doc = json("rank_v06.json");
    let query = doc["stuffing_query"].as_str().expect("a query");
    let draw = rows_of(&doc["stuffing_draw"]);
    assert_eq!(draw.len(), 13, "the draw is the fixture");
    assert!(util::is_natural_question(query), "the question read as keywords");
    // The answer carries one question term in its title and two engines; every tail row stuffs
    // six into its title and carries one.
    let answer = util::coverage(query, &draw[5]);
    let tail = util::coverage(query, &draw[12]);
    assert_eq!((answer.strong, answer.total), (1, 5), "the answer moved");
    assert_eq!((tail.strong, tail.total), (6, 6), "the tail moved");
    assert!(
        util::row_score(query, &draw[5]) > util::row_score(query, &draw[12]),
        "the capped title band did not hold"
    );
    // The fifth slot is inside the ten the engine order reaches, so the answer leads and every
    // stuffed page behind the twelfth slot follows it.
    let got = util::rank(query, draw);
    let urls: Vec<&str> = got.iter().map(|r| r.url.as_str()).collect();
    assert_eq!(
        urls,
        vec![
            "https://encyclopaedia.example/wiki/Kestrel_Bridge",
            "https://blog0.example/notes/x",
            "https://blog1.example/notes/x",
            "https://blog2.example/notes/x",
            "https://blog3.example/notes/x",
            "https://blog4.example/notes/x",
            "https://blog5.example/notes/x",
            "https://blog6.example/notes/x",
            "https://example0.org/about",
            "https://example1.org/about",
            "https://example2.org/about",
            "https://example3.org/about",
            "https://example4.org/about",
        ]
    );
}

#[test]
fn the_v06_diacritic_draw_answers_an_ascii_query() {
    let doc = json("rank_v06.json");
    let query = doc["diacritic_query"].as_str().expect("a query");
    let draw = rows_of(&doc["diacritic_draw"]);
    assert_eq!(draw.len(), 4, "the draw is the fixture");
    for row in &draw[..3] {
        assert_eq!(util::coverage(query, row).strong, 1, "{}", row.title);
        assert!(!util::script_mismatch(query, row), "{}", row.title);
    }
    // The pens page shares no term and drops out of the on-topic pool.
    assert_eq!(util::coverage(query, &draw[3]).total, 0);
    let kept = util::on_topic(query, &draw);
    let titles: Vec<&str> = kept.iter().map(|r| r.title.as_str()).collect();
    assert_eq!(
        titles,
        vec!["Weekly Shōnen Jump", "Montréal", "Antonín Dvořák"],
        "a folded title left the pool"
    );
}

#[test]
fn the_v06_search_results_page_loses_to_the_article_behind_it() {
    let doc = json("rank_v06.json");
    let query = doc["serp_query"].as_str().expect("a query");
    let draw = rows_of(&doc["serp_draw"]);
    assert_eq!(draw.len(), 2, "the draw is the fixture");
    let serp = &draw[0];
    assert!(util::coverage(query, serp).strong >= 5, "the echo is not an echo");
    // Same url and snippet, a title of its own: the echo is worth exactly four points less.
    let mut twin = serp.clone();
    twin.title = "Notes on engineer designed bridge carries road river".into();
    assert_eq!(
        util::row_score(query, serp),
        util::row_score(query, &twin) - 4
    );
    let got = util::rank(query, draw);
    let urls: Vec<&str> = got.iter().map(|r| r.url.as_str()).collect();
    assert_eq!(
        urls,
        vec![
            "https://encyclopaedia.example/wiki/Kestrel_Bridge",
            "https://engine.example/search/1",
        ]
    );
}

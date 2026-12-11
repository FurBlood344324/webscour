//! `wsc --self-test`: the offline checks over the captured payloads.
//!
//! The fixtures are compiled in with `include_str!` rather than read from `tests/fixtures`.
//! A released binary has no source tree next to it, and a self-test that needs the checkout is
//! a self-test that fails on the machine it is meant to reassure. The same files are what
//! `tests/fixtures_test.rs` reads, so the two paths cannot describe different payloads.

use crate::backends;
use crate::cache;
use crate::html;
use crate::net;
use crate::passages;
use crate::row::Row;
use crate::sources;
use crate::util;

pub const FIX_SEARXNG: &str = include_str!("../tests/fixtures/searxng.json");
pub const FIX_DDG_LITE: &str = include_str!("../tests/fixtures/ddg_lite.html");
pub const FIX_DDG_HTML: &str = include_str!("../tests/fixtures/ddg_html.html");
pub const FIX_BING: &str = include_str!("../tests/fixtures/bing.html");
pub const FIX_ANOMALY: &str = include_str!("../tests/fixtures/anomaly.html");
pub const FIX_GH_REPOS: &str = include_str!("../tests/fixtures/gh_repos.json");
pub const FIX_GH_ISSUES: &str = include_str!("../tests/fixtures/gh_issues.json");
pub const FIX_SO: &str = include_str!("../tests/fixtures/so.json");
pub const FIX_HN: &str = include_str!("../tests/fixtures/hn.json");
pub const FIX_ARXIV: &str = include_str!("../tests/fixtures/arxiv.xml");
pub const FIX_ARXIV_API: &str = include_str!("../tests/fixtures/arxiv_api.xml");
pub const FIX_DSC: &str = include_str!("../tests/fixtures/discourse.json");
pub const FIX_WIKIPEDIA: &str = include_str!("../tests/fixtures/wikipedia.json");
pub const FIX_WIKIDATA: &str = include_str!("../tests/fixtures/wikidata.json");
pub const FIX_OPENALEX: &str = include_str!("../tests/fixtures/openalex.json");
pub const FIX_CROSSREF: &str = include_str!("../tests/fixtures/crossref.json");
pub const FIX_EUROPEPMC: &str = include_str!("../tests/fixtures/europepmc.json");
pub const FIX_PUBMED: &str = include_str!("../tests/fixtures/pubmed.json");
pub const FIX_PYPI: &str = include_str!("../tests/fixtures/pypi.json");
pub const FIX_NPM: &str = include_str!("../tests/fixtures/npm.json");
pub const FIX_CRATES: &str = include_str!("../tests/fixtures/crates.json");
pub const FIX_DEVTO: &str = include_str!("../tests/fixtures/devto.json");
pub const FIX_WAYBACK: &str = include_str!("../tests/fixtures/wayback.json");
pub const FIX_RSS: &str = include_str!("../tests/fixtures/rss.xml");
pub const FIX_ATOM: &str = include_str!("../tests/fixtures/atom.xml");
pub const FIX_MDN: &str = include_str!("../tests/fixtures/mdn.json");
pub const FIX_ARCHWIKI: &str = include_str!("../tests/fixtures/archwiki.json");
pub const FIX_HF: &str = include_str!("../tests/fixtures/hf.json");
pub const FIX_MWMBL: &str = include_str!("../tests/fixtures/mwmbl.json");
pub const FIX_PURILI: &str = include_str!("../tests/fixtures/purili.json");
pub const FIX_RFC: &str = include_str!("../tests/fixtures/rfc.json");
pub const FIX_MAN: &str = include_str!("../tests/fixtures/man.json");
pub const FIX_RANK: &str = include_str!("../tests/fixtures/rank_v05.json");
pub const FIX_RANK06: &str = include_str!("../tests/fixtures/rank_v06.json");

fn json(text: &str) -> serde_json::Value {
    serde_json::from_str(text).expect("fixture is valid JSON")
}

/// A check either passes or names the assertion that failed.
type Check = (&'static str, fn() -> Result<(), String>);

fn want(condition: bool, detail: impl FnOnce() -> String) -> Result<(), String> {
    if condition {
        Ok(())
    } else {
        Err(detail())
    }
}

fn checks() -> Vec<Check> {
    vec![
        ("searxng parse", searxng),
        ("searxng google unwrap", google_unwrap),
        ("drift filter", drift_filter),
        ("rank order", rank_order),
        ("coverage gate", coverage_gate),
        ("clone collapse", clone_collapse),
        ("clone rules", clone_rules),
        ("consensus bonus", consensus_bonus),
        ("mirror demotion", mirror_demotion),
        ("bare root", bare_root),
        ("script mismatch", script_noise),
        ("host diversity", host_diversity),
        ("natural question rank", natural_rank),
        ("natural host spread", natural_spread),
        ("natural bands", natural_bands),
        ("medium question bands", medium_bands),
        ("natural docs guard", natural_doc_guard),
        ("diacritic folding", diacritic_folding),
        ("search page echo", serp_echo),
        ("grammar words", grammar_words),
        ("snippet band cap", snippet_cap),
        ("dedupe provenance", dedupe_provenance),
        ("fallback merge", fallback_merge),
        ("hostless url", hostless_url),
        ("ddg lite", ddg_lite),
        ("ddg html", ddg_html),
        ("bing", bing),
        ("bot-check detection", bot_check),
        ("github repos", gh_repos),
        ("github issues", gh_issues),
        ("stack overflow", so),
        ("hacker news", hn),
        ("arxiv atom", arxiv),
        ("discourse search", discourse_search),
        ("wikipedia", wikipedia),
        ("wikidata entities", wikidata_entities),
        ("cli flag shape", cli_flag_shape),
        ("cache ttl table", cache_ttl_table),
        ("answer shape bonus", answer_shape_bonus),
        ("long question decomp", long_question_decomp),
        ("local passage verify", local_passage_verify),
        ("openalex", openalex),
        ("crossref", crossref),
        ("arxiv api date", arxiv_api),
        ("europepmc", europepmc),
        ("pubmed", pubmed),
        ("pypi", pypi),
        ("npm", npm),
        ("crates", crates),
        ("devto", devto),
        ("wayback", wayback),
        ("mdn docs", mdn_docs),
        ("arch wiki", arch_wiki),
        ("hugging face", hugging_face),
        ("mwmbl index", mwmbl_index),
        ("purili index", purili_index),
        ("rfc documents", rfc_documents),
        ("manpage index", man_pages),
        ("arxiv query cleaning", arxiv_query_cleaning),
        ("query angles", query_angles),
        ("rrf fusion", rrf_fusion),
        ("query relaxation", query_relaxation),
        ("intent sources", intent_sources),
        ("answer cache", answer_cache),
        ("rss dates", rss),
        ("rss outlet dedupe", rss_outlet),
        ("atom feed", atom_feed),
        ("broken xml is empty", broken_xml),
        ("source table", source_table),
        ("pace guard", pace_guard),
        ("engine tag", engine_tag),
        ("row format", row_format),
        ("json row shape", row_json),
        ("month-only dates", dates),
        ("fresh merge", fresh_merge),
        ("research keys", research_keys),
        ("research fusion", research_fusion),
        ("code fusion", code_fusion),
    ]
}

/// Run every check; the caller prints. The boolean is "all passed".
pub fn run(out: &mut impl std::io::Write) -> bool {
    let mut passed = 0;
    let all = checks();
    for (name, f) in &all {
        match f() {
            Ok(()) => {
                passed += 1;
                let _ = writeln!(out, "PASS {}", name);
            }
            Err(why) => {
                let _ = writeln!(out, "FAIL {} :: {}", name, why);
            }
        }
    }
    let _ = writeln!(out, "SUMMARY pass={} fail={}", passed, all.len() - passed);
    passed == all.len()
}

// ------------------------------------------------------------------ the checks

fn searxng() -> Result<(), String> {
    let (rows, dead) = backends::parse_searxng(&json(FIX_SEARXNG));
    want(rows.len() == 2, || format!("{} rows", rows.len()))?;
    want(rows[0].title == "Asyncio task cancellation", || rows[0].title.clone())?;
    want(rows[0].engines == vec!["brave", "naver"], || format!("{:?}", rows[0].engines))?;
    want(rows[0].snippet == "How cancellation propagates.", || rows[0].snippet.clone())?;
    want(rows[1].engines == vec!["bing"], || format!("{:?}", rows[1].engines))?;
    want(dead == vec!["qwant", "mojeek"], || format!("{:?}", dead))?;
    want(util::related("asyncio cancellation", &rows[..1]), || "not related".into())?;
    want(!util::related("deepstream nvstreammux live-source", &rows[..1]), || {
        "unrelated query passed".into()
    })
}

fn rank_order() -> Result<(), String> {
    let rows = vec![
        Row::raw("blog", "https://blog.example.org/serde", ""),
        Row::raw("serde.rs", "https://serde.rs/attributes", ""),
        Row::raw("docs", "https://docs.rs/serde/latest/serde", ""),
        Row::raw("filler", "https://example.com/filler", ""),
    ];
    let got = util::rank("serde rename_all attribute", rows);
    let titles: Vec<&str> = got.iter().map(|r| r.title.as_str()).collect();
    // The serde.rs attributes page covers two query terms, the docs host one: the band decides.
    want(titles == vec!["serde.rs", "docs", "blog", "filler"], || {
        format!("{:?}", titles)
    })?;
    // the documentation host, the path mark and the host name are three, one and two
    want(util::rank_score("serde rename_all attribute", "https://docs.serde.rs/api/x") == 6, || {
        "the three rank weights do not add up".into()
    })
}

fn coverage_gate() -> Result<(), String> {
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
    let got = util::rank(q, rows.clone());
    let first = got.first().map(|r| r.url.as_str()).unwrap_or("");
    want(first.ends_with("/topics/migrations/"), || first.to_string())?;
    let last = got.last().map(|r| r.url.as_str()).unwrap_or("");
    want(last == "https://docs.djangoproject.com/", || last.to_string())?;
    // the install page still carries the old evidence score: the gate is the band, not a
    // rewrite of the documented weights
    want(util::rank_score(q, &rows[1].url) == 5, || "the weights moved".into())?;
    let band = util::coverage(q, &rows[1]);
    want(band.strong == 1 && band.distinct == 3, || format!("{:?}", band))
}

fn clone_collapse() -> Result<(), String> {
    let clones = || {
        vec![
            Row::raw("Migrations (ko)", "https://docs.djangoproject.com/ko/6.1/topics/migrations/", ""),
            Row::raw("Migrations (6.0)", "https://docs.djangoproject.com/en/6.0/topics/migrations/", ""),
            Row::raw("Migrations", "https://docs.djangoproject.com/en/6.1/topics/migrations/", "squash"),
        ]
    };
    let got = util::collapse_clones("django migrations squash", clones());
    want(got.len() == 1, || format!("{} clones survived", got.len()))?;
    want(
        got[0].url == "https://docs.djangoproject.com/en/6.1/topics/migrations/",
        || got[0].url.clone(),
    )?;
    // the finishing pass turns the three clones into one output row
    let out = util::refine("django migrations squash", clones(), 8);
    want(out.len() == 1, || format!("{} rows after the collapse", out.len()))?;
    // a path that is only a locale and a version is a page of its own, not a family root
    let roots = util::collapse_clones(
        "django",
        vec![
            Row::raw("docs", "https://docs.djangoproject.com/", ""),
            Row::raw("6.1 docs", "https://docs.djangoproject.com/en/6.1/", ""),
        ],
    );
    want(roots.len() == 2, || format!("{} front pages after the collapse", roots.len()))
}

fn clone_rules() -> Result<(), String> {
    let doc = json(FIX_RANK);
    let query = doc["clone_query"].as_str().unwrap_or("");
    let got = util::refine(query, drawn_rows(&doc["clone_draw"]), 8);
    want(got.len() == 1, || format!("{} rows after the collapse", got.len()))?;
    want(
        got[0].url == "https://docs.djangoproject.com/en/5.2/topics/migrations/",
        || got[0].url.clone(),
    )?;
    want(got[0].engines.len() == 4, || format!("{:?}", got[0].engines))?;
    // the pair table is the rule list: the index page, the path case, the docs host, the doc
    // roots, the docs.rs crate page, the release lines and the guards that keep pages apart
    let pairs = doc["clone_pairs"].as_array().cloned().unwrap_or_default();
    want(pairs.len() >= 24, || format!("{} pairs", pairs.len()))?;
    for pair in pairs {
        let a = pair["a"].as_str().unwrap_or("");
        let b = pair["b"].as_str().unwrap_or("");
        let rows = pair["rows"].as_u64().unwrap_or(1) as usize;
        let got = util::collapse_clones("guide", vec![Row::raw("a", a, ""), Row::raw("b", b, "")]);
        want(got.len() == rows, || format!("{} vs {} gave {} rows", a, b, got.len()))?;
        if let Some(win) = pair["win"].as_str() {
            let kept = if win == "b" { b } else { a };
            want(got[0].url == kept, || format!("the wrong side won: {} vs {}", a, b))?;
        }
    }
    Ok(())
}

fn consensus_bonus() -> Result<(), String> {
    let doc = json(FIX_RANK);
    let query = doc["consensus_query"].as_str().unwrap_or("");
    let draw = drawn_rows(&doc["consensus_draw"]);
    let Some(first) = draw.first().cloned() else {
        return Err("the consensus draw is empty".into());
    };
    let lone = first.clone().with_engines(vec!["brave".into()]);
    let two = first
        .clone()
        .with_engines(vec!["brave".into(), "bing".into()]);
    let base = util::row_score(query, &lone);
    want(util::row_score(query, &two) == base + 1, || "two engines did not add one".into())?;
    want(util::row_score(query, &first) == base + 2, || {
        "four engines did not cap at two".into()
    })?;
    // one engine is the baseline, and a bare root never collects the bonus
    let root = Row::raw("git worktree remove", "https://github.com/", "git worktree remove")
        .with_engines(vec!["brave".into(), "bing".into(), "duckduckgo".into()]);
    let one = root.clone().with_engines(vec!["brave".into()]);
    want(util::row_score(query, &root) == util::row_score(query, &one), || {
        "a bare root earned consensus".into()
    })?;
    let got = util::rank(query, draw);
    want(
        got.first().map(|r| r.url.as_str()) == Some("https://git-scm.com/docs/git-worktree"),
        || format!("{:?}", got.first().map(|r| r.url.clone())),
    )
}

fn mirror_demotion() -> Result<(), String> {
    let doc = json(FIX_RANK);
    let query = doc["mirror_query"].as_str().unwrap_or("");
    let draw = drawn_rows(&doc["mirror_draw"]);
    want(draw.len() == 2, || format!("{} mirror rows", draw.len()))?;
    let fr = util::row_score(query, &draw[0]);
    let org = util::row_score(query, &draw[1]);
    want(fr == org - 2, || format!("{} vs {}", fr, org))?;
    let got = util::rank(query, draw);
    want(got.len() == 2, || "the mirror was dropped".into())?;
    want(
        got.first().map(|r| r.url.as_str()) == Some("https://docs.example.org/guide/autovacuum"),
        || format!("{:?}", got.first().map(|r| r.url.clone())),
    )?;
    // a Turkish query is not a plain English one: its own mirror is not noise
    let tr = Row::raw("Django kurulumu", "https://docs.example.org/tr/rehber", "şğüöçı rehberi");
    let en = Row::raw("Django kurulumu", "https://docs.example.org/en/rehber", "şğüöçı rehberi");
    let q = "django şğüöçı istanbul rehberi";
    want(util::row_score(q, &tr) == util::row_score(q, &en), || {
        "a Turkish query paid the mirror penalty".into()
    })
}

/// One row of a drawn fixture, in the shape `tests/fixtures/rank_v05.json` carries.
fn drawn_row(v: &serde_json::Value) -> Option<Row> {
    let title = v.get("title")?.as_str()?;
    let url = v.get("url")?.as_str()?;
    let snippet = v.get("snippet").and_then(|s| s.as_str()).unwrap_or("");
    let engines = v
        .get("engines")
        .and_then(|e| e.as_array())
        .map(|a| a.iter().filter_map(|e| e.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    Some(Row::raw(title, url, snippet).with_engines(engines))
}

fn drawn_rows(draw: &serde_json::Value) -> Vec<Row> {
    draw.as_array()
        .map(|a| a.iter().filter_map(drawn_row).collect())
        .unwrap_or_default()
}

fn bare_root() -> Result<(), String> {
    let rows = vec![
        Row::raw("Velog", "https://velog.io/", "a blogging platform"),
        Row::raw("GitHub", "https://github.com/", "build software together"),
        Row::raw("django squash", "https://velog.io/@me/django-squash", "django migrations squash"),
    ];
    let got = util::rank("django migrations squash", rows);
    let urls: Vec<&str> = got.iter().map(|r| r.url.as_str()).collect();
    want(urls[0] == "https://velog.io/@me/django-squash", || format!("{:?}", urls))?;
    want(util::is_bare_root("https://velog.io/"), || "a root was not a root".into())?;
    want(!util::is_bare_root("https://velog.io/@me/x"), || "a deep url read as a root".into())
}

fn script_noise() -> Result<(), String> {
    let q = "django migrations squash";
    let hangul = Row::raw("장고 마이그레이션 정리", "https://velog.io/@me/1", "django migrations");
    want(util::script_mismatch(q, &hangul), || "a Hangul row passed a Latin query".into())?;
    want(
        util::script_mismatch(q, &Row::raw("Django", "https://docs.djangoproject.com/ko/6.1/x/", "")),
        || "a /ko/ clone passed a Latin query".into(),
    )?;
    want(
        !util::script_mismatch(q, &Row::raw("Django migrations", "https://example.org/en/6.1/x/", "squash")),
        || "a Latin row was flagged".into(),
    )?;
    let turkish = Row::raw("Django şğüöçı İstanbul", "https://example.org/tr/rehber", "şğüöçı rehberi");
    want(
        !util::script_mismatch("django şğüöçı istanbul rehberi", &turkish),
        || "a Turkish diacritic was read as another script".into(),
    )?;
    want(!util::script_mismatch("장고 마이그레이션", &hangul), || {
        "a Hangul query lost its own script".into()
    })
}

fn host_diversity() -> Result<(), String> {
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
    want(
        urls == vec![
            "https://one.example/p1",
            "https://one.example/p2",
            "https://two.example/django",
            "https://three.example/squash",
            "https://one.example/p3",
            "https://one.example/p4",
            "https://one.example/p5",
        ],
        || format!("{:?}", urls),
    )
}

/// The draw of `rank_v06.json`: a long question whose answer page is first in the engine order
/// and behind a prose page on the lexical score.
fn natural_rank() -> Result<(), String> {
    let doc = json(FIX_RANK06);
    let query = doc["natural_query"].as_str().unwrap_or("");
    let draw = drawn_rows(&doc["natural_draw"]);
    want(draw.len() == 6, || format!("{} rows", draw.len()))?;
    want(util::is_natural_question(query), || {
        "the question read as keywords".into()
    })?;
    let prose = util::row_score(query, &draw[3]);
    let answer = util::row_score(query, &draw[0]);
    want(prose > answer, || format!("{} vs {}", prose, answer))?;
    let got = util::rank(query, draw);
    let urls: Vec<&str> = got.iter().map(|r| r.url.as_str()).collect();
    want(
        urls.first().copied() == Some("https://encyclopaedia.example/wiki/Kestrel_Bridge"),
        || format!("{:?}", urls),
    )?;
    want(urls.get(5).copied() == Some("https://example.com/b"), || {
        format!("{:?}", urls)
    })?;
    // the fused route carries the caller's own order, so the position prior is not applied twice
    let fused = util::rank_with(query, drawn_rows(&doc["natural_draw"]), |_| 0);
    want(
        fused.first().map(|r| r.url.as_str()) == Some("https://blog.example/notes/bridge-engineering"),
        || format!("{:?}", fused.first().map(|r| r.url.clone())),
    )?;
    // a long question is read through the snippet, so the pool still holds the answer
    let pool = util::pick_on_topic(query, drawn_rows(&doc["natural_draw"]));
    want(pool.len() == 4, || format!("{} rows in the pool", pool.len()))?;
    want(pool.iter().any(|r| r.url.contains("Kestrel_Bridge")), || {
        "the on-topic pool dropped the answer page".into()
    })
}

/// Four articles of one host stay in the primary tier on a multi-hop question, and two on a
/// keyword query.
fn natural_spread() -> Result<(), String> {
    let doc = json(FIX_RANK06);
    let query = doc["diversity_query"].as_str().unwrap_or("");
    let short = doc["short_query"].as_str().unwrap_or("");
    let four = util::rank(query, drawn_rows(&doc["diversity_draw"]));
    let urls: Vec<&str> = four.iter().map(|r| r.url.as_str()).collect();
    want(urls.len() == 5, || format!("{} rows", urls.len()))?;
    want(
        urls.get(3).copied() == Some("https://one.example/treaty/4")
            && urls.get(4).copied() == Some("https://two.example/notes"),
        || format!("{:?}", urls),
    )?;
    let two = util::rank(short, drawn_rows(&doc["diversity_draw"]));
    let short_urls: Vec<&str> = two.iter().map(|r| r.url.as_str()).collect();
    want(short_urls.get(2).copied() == Some("https://two.example/notes"), || {
        format!("{:?}", short_urls)
    })
}

/// A long question's lexical bands are capped, so a concise answer at five leads the seven pages
/// that stuff six question words into their titles from the sixth slot on.
fn natural_bands() -> Result<(), String> {
    let doc = json(FIX_RANK06);
    let query = doc["stuffing_query"].as_str().unwrap_or("");
    let draw = drawn_rows(&doc["stuffing_draw"]);
    want(draw.len() == 13, || format!("{} rows", draw.len()))?;
    want(util::is_natural_question(query), || {
        "the question read as keywords".into()
    })?;
    let answer = util::coverage(query, &draw[5]);
    let tail = util::coverage(query, &draw[12]);
    want(answer.strong == 1, || format!("{:?}", answer))?;
    want(tail.strong >= 5, || format!("{:?}", tail))?;
    let concise = util::row_score(query, &draw[5]);
    let padded = util::row_score(query, &draw[12]);
    want(concise > padded, || format!("{} vs {}", concise, padded))?;
    let got = util::rank(query, draw);
    let urls: Vec<&str> = got.iter().map(|r| r.url.as_str()).collect();
    want(
        urls.first().copied() == Some("https://encyclopaedia.example/wiki/Kestrel_Bridge"),
        || format!("{:?}", urls),
    )
}

/// A medium question, five to seven content terms, is scored as its own band: the exact headline
/// at four is promoted over the row the engine put first, and one host is capped at two rows.
/// The long band of the same draw keeps four.
fn medium_bands() -> Result<(), String> {
    let doc = json(FIX_RANK06);
    let query = doc["medium_query"].as_str().unwrap_or("");
    let draw = drawn_rows(&doc["medium_draw"]);
    want(draw.len() == 9, || format!("{} rows", draw.len()))?;
    want(util::is_natural_question(query), || {
        "the question read as keywords".into()
    })?;
    let article = util::coverage(query, &draw[4]);
    let generic = util::coverage(query, &draw[0]);
    want((article.strong, article.total) == (4, 6), || {
        format!("{:?}", article)
    })?;
    want((generic.strong, generic.total) == (1, 2), || {
        format!("{:?}", generic)
    })?;
    let exact = util::row_score(query, &draw[4]);
    let loose = util::row_score(query, &draw[0]);
    want(exact > loose, || format!("{} vs {}", exact, loose))?;
    let got = util::rank(query, draw);
    let urls: Vec<&str> = got.iter().map(|r| r.url.as_str()).collect();
    want(
        urls.first().copied() == Some("https://encyclopaedia.example/wiki/Kestrel_Bridge"),
        || format!("{:?}", urls),
    )?;
    // the third and the fourth article of that host fell behind the other hosts of the draw
    want(urls.get(5).copied() == Some("https://notes.example/eng"), || {
        format!("{:?}", urls)
    })?;
    let rows = || {
        let mut rows = Vec::new();
        for i in 1..=4 {
            rows.push(Row::raw(
                &format!("Treaty of the conference {}", i),
                &format!("https://one.example/treaty/{}", i),
                "signed at the conference that ended the war",
            ));
        }
        rows.push(Row::raw("Something else", "https://two.example/notes", ""));
        rows
    };
    let medium = util::rank(
        "which treaties were signed at the conference that ended the war",
        rows(),
    );
    let medium_urls: Vec<&str> = medium.iter().map(|r| r.url.as_str()).collect();
    want(medium_urls.get(2).copied() == Some("https://two.example/notes"), || {
        format!("{:?}", medium_urls)
    })?;
    let long = util::rank(
        "which three treaties were signed at the peace conference that ended the war in the same european city",
        rows(),
    );
    let long_urls: Vec<&str> = long.iter().map(|r| r.url.as_str()).collect();
    want(long_urls.get(3).copied() == Some("https://one.example/treaty/4"), || {
        format!("{:?}", long_urls)
    })?;
    want(long_urls.get(4).copied() == Some("https://two.example/notes"), || {
        format!("{:?}", long_urls)
    })
}

/// A natural question in the medium or the long band reads the documentation host only on a row
/// that also carries a query term, and reads no documentation mark at all out of a host or a path
/// that merely shares a word with it.
fn natural_doc_guard() -> Result<(), String> {
    // the medium band and the long band read the same guard
    for q in [
        "which poet wrote the poem about the south station in the city during the war",
        "which poet wrote the poem about the south station in the city during the war in 1915",
    ] {
        want(util::is_natural_question(q), || {
            "the question read as keywords".into()
        })?;
        let row = |host: &str, path: &str| {
            Row::raw(
                "Poem of the south",
                &format!("https://{}{}", host, path),
                "the poem was written during the war in the city",
            )
        };
        let neutral = util::row_score(q, &row("example.org", "/notes/1"));
        for (host, path) in [
            ("poemhub.example", "/notes/1"),
            ("southcollege.example", "/notes/1"),
            ("example.org", "/api/1"),
            ("example.org", "/guide/1"),
        ] {
            let scored = util::row_score(q, &row(host, path));
            want(scored == neutral, || {
                format!("{}{} was scored {} against {}", host, path, scored, neutral)
            })?;
        }
        let docs = util::row_score(q, &row("docs.example.org", "/notes/1"));
        want(docs == neutral + 2, || format!("{} vs {}", docs, neutral))?;
        let notice = Row::raw("Site notice", "https://docs.example.org/notes/2", "");
        let scored = util::row_score(q, &notice);
        want(scored == 0, || {
            format!("an unrelated docs page scored {}", scored)
        })?;
    }
    let row = |host: &str, path: &str| {
        Row::raw(
            "Poem of the south",
            &format!("https://{}{}", host, path),
            "the poem was written during the war in the city",
        )
    };
    // a keyword query still reads both marks
    let short = "poem south station";
    want(
        util::row_score(short, &row("poemhub.example", "/notes/1"))
            > util::row_score(short, &row("example.org", "/notes/1")),
        || "a keyword query stopped reading the host".into(),
    )?;
    want(
        util::row_score(short, &row("example.org", "/api/1"))
            > util::row_score(short, &row("example.org", "/notes/1")),
        || "a keyword query stopped reading the path".into(),
    )
}

/// A title written with its diacritics answers the ASCII spelling of its name, and folding a title
/// never turns another script into Latin.
fn diacritic_folding() -> Result<(), String> {
    let doc = json(FIX_RANK06);
    let query = doc["diacritic_query"].as_str().unwrap_or("");
    let draw = drawn_rows(&doc["diacritic_draw"]);
    want(draw.len() == 4, || format!("{} rows", draw.len()))?;
    for row in draw.iter().take(3) {
        let cov = util::coverage(query, row);
        want(cov.strong == 1, || format!("{} {:?}", row.title, cov))?;
        want(!util::script_mismatch(query, row), || row.title.clone())?;
    }
    let kept = util::on_topic(query, &draw);
    want(kept.len() == 3, || {
        format!("{} rows in the on-topic pool", kept.len())
    })?;
    let hangul = Row::raw("주간 소년 점프", "https://velog.io/@me/jump", "주간 소년 점프");
    want(util::script_mismatch(query, &hangul), || {
        "a Hangul row passed a Latin query".into()
    })
}

/// A page titled `Search results for ...` is an echo of the query rather than an answer, and the
/// article behind it outranks it.
fn serp_echo() -> Result<(), String> {
    let doc = json(FIX_RANK06);
    let query = doc["serp_query"].as_str().unwrap_or("");
    let draw = drawn_rows(&doc["serp_draw"]);
    want(draw.len() == 2, || format!("{} rows", draw.len()))?;
    let mut twin = draw[0].clone();
    twin.title = "Notes on engineer designed bridge carries road river".into();
    want(util::coverage(query, &draw[0]).strong >= 5, || {
        "the echo is not an echo".into()
    })?;
    let echo = util::row_score(query, &draw[0]);
    let plain = util::row_score(query, &twin);
    want(echo + 4 == plain, || format!("{} vs {}", echo, plain))?;
    let got = util::rank(query, draw);
    want(
        got.first().map(|r| r.url.as_str())
            == Some("https://encyclopaedia.example/wiki/Kestrel_Bridge"),
        || format!("{:?}", got.first().map(|r| r.url.clone())),
    )
}

/// The grammar filter, as the two bands it is meant to serve: a short technical query keeps every
/// word that names its subject, and a question loses the words that do not.
fn grammar_words() -> Result<(), String> {
    for q in [
        "serde rename_all attribute",
        "git worktree add",
        "django migrations squash",
        "sql wal",
        "rust into trait",
        "nvv4l2decoder drop-frame-interval",
    ] {
        let terms = util::query_terms(q);
        let kept = util::content_terms(q);
        if q == "rust into trait" {
            want(kept == vec!["rust", "trait"], || format!("{:?}", kept))?;
        } else {
            want(kept == terms, || format!("{} lost a term: {:?}", q, kept))?;
        }
    }
    let q = "which of the following statements about the city is true";
    want(util::content_terms(q) == vec!["statements", "city", "true"], || {
        format!("{:?}", util::content_terms(q))
    })?;
    // a query made only of grammar words keeps them: the search still has words to look for
    let only = "what is that with from";
    want(util::content_terms(only) == util::query_terms(only), || {
        format!("{:?}", util::content_terms(only))
    })?;
    // Turkish is not English grammar, and `is` is not a word it has
    want(
        util::content_terms("django şğüöçı istanbul rehberi")
            == vec!["django", "istanbul", "rehberi"],
        || "a Turkish query lost a word".into(),
    )
}

/// A snippet is worth four points however much of a keyword query it repeats, and two on a long
/// question, where every word of the sentence can turn up in some page's prose.
fn snippet_cap() -> Result<(), String> {
    let question = "alpha bravo charlie delta echo foxtrot golf hotel india";
    let nine = Row::raw(
        "Notes",
        "https://example.org/notes",
        "delta and golf, bravo, hotel, india, echo, charlie, foxtrot, alpha",
    );
    let band = util::coverage(question, &nine);
    want(band.total == 9 && band.strong == 0, || format!("{:?}", band))?;
    let prose = util::row_score(question, &nine);
    want(prose == 2, || {
        format!("the long-question snippet band was worth {}", prose)
    })?;
    let titled = Row::raw("Alpha bravo charlie", "https://example.org/alpha-bravo", "");
    want(util::row_score(question, &titled) > prose, || {
        "a title hit lost to prose".into()
    })?;
    // A keyword query keeps the documented four-point cap even above four snippet terms.
    let q = "alpha bravo charlie delta echo foxtrot";
    let six = Row::raw(
        "Notes",
        "https://example.org/notes6",
        "foxtrot echo delta charlie bravo alpha",
    );
    let band = util::coverage(q, &six);
    want(band.total == 6 && band.strong == 0, || format!("{:?}", band))?;
    let kept = util::row_score(q, &six);
    want(kept == 4, || {
        format!("the snippet band was worth {}", kept)
    })
}

fn dedupe_provenance() -> Result<(), String> {
    let rows = vec![
        Row::raw("plain", "http://www.example.org/x/?utm_medium=m", "").with_engines(vec!["brave".into()]),
        Row::raw("clean", "https://example.org/x", "a snippet").with_engines(vec!["bing".into()]),
    ];
    let got = util::dedupe(rows);
    want(got.len() == 1, || format!("{} rows", got.len()))?;
    want(got[0].url == "https://example.org/x", || got[0].url.clone())?;
    want(got[0].snippet == "a snippet", || "the snippet was not kept".into())?;
    want(got[0].engines == vec!["brave", "bing"], || format!("{:?}", got[0].engines))?;
    // a tracking tail goes, an anchor stays, and two anchors of one page are still one row
    let anchored = util::dedupe(vec![
        Row::raw("install", "https://example.org/y?utm_source=x#install", "a snippet"),
        Row::raw("usage", "https://example.org/y#usage", ""),
    ]);
    want(anchored.len() == 1, || format!("{} anchored rows", anchored.len()))?;
    want(anchored[0].url == "https://example.org/y#install", || anchored[0].url.clone())
}

fn fallback_merge() -> Result<(), String> {
    // A thin searxng draw is merged, not swapped: the scraper row and the searxng row both land.
    let searx = vec![
        Row::raw("Migrations", "https://docs.djangoproject.com/en/6.1/topics/migrations/", "squash")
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
        Row::raw("Stack Overflow", "https://stackoverflow.com/q/7", "django migrations squash"),
    ];
    let merged = backends::merge_draws(searx, scraper);
    want(merged.len() == 3, || format!("{} rows after the merge", merged.len()))?;
    want(merged[0].engines == vec!["brave", "bing"], || format!("{:?}", merged[0].engines))?;
    let q = "django migrations squash";
    want(backends::thin_answer(q, &merged[..1], 8, ""), || {
        "one row was not thin".into()
    })?;
    // a caller that asked for one row is not told that one row is thin
    want(!backends::thin_answer(q, &merged[..1], 1, ""), || {
        "one row for a --limit 1 was read as thin".into()
    })?;
    want(!backends::thin_answer(q, &[], 8, "it"), || {
        "a category fell back to the scrapers".into()
    })
}

fn hostless_url() -> Result<(), String> {
    // brave's relative shells carry no authority: an empty url, which every caller drops
    for href in ["http:///go/v1/abc", "https:///go/v1/abc", "/go/v1/abc"] {
        want(net::unwrap_url(href).is_empty(), || format!("{} survived", href))?;
    }
    want(net::unwrap_url("https://example.net/b") == "https://example.net/b", || {
        "a real url was dropped".into()
    })
}

fn google_unwrap() -> Result<(), String> {
    let (mut rows, _) = backends::parse_searxng(&json(FIX_SEARXNG));
    rows.push(Row::raw(
        "x",
        "https://www.google.com/url?opi=1&q=https%3A%2F%2Fexample.com%2Freal&uoh=3",
        "",
    ));
    for r in &mut rows {
        r.url = net::unwrap_url(&r.url);
    }
    want(rows[0].url == "https://example.org/asyncio", || rows[0].url.clone())?;
    want(rows[2].url == "https://example.com/real", || rows[2].url.clone())
}

fn drift_filter() -> Result<(), String> {
    let rows = vec![
        Row::raw("About Get Help", "https://support.microsoft.com/x", ""),
        Row::raw("nvv4l2decoder drop-frame-interval", "https://example.com/a", ""),
        Row::raw("Interval to drop frames", "https://docs.nvidia.com/b", "drop-frame-interval=5"),
        Row::raw("unrelated", "https://example.org/c", "nvv4l2decoder note"),
    ];
    let got = util::prefer_on_topic("nvv4l2decoder drop-frame-interval", rows.clone(), 8);
    want(got.len() == 1 && got[0].url == "https://example.com/a", || {
        format!("{:?}", got.iter().map(|r| &r.url).collect::<Vec<_>>())
    })?;
    let mut dup = rows.clone();
    dup.push(rows[1].clone());
    want(util::dedupe(dup).len() == rows.len(), || "dedupe lost or kept a row".into())?;
    let nothing = vec![rows[0].clone(), rows[3].clone()];
    want(
        util::prefer_on_topic("nvv4l2decoder drop-frame-interval", nothing, 8).len() == 2,
        || "an all-off-topic set was pruned to nothing".into(),
    )
}

fn ddg_lite() -> Result<(), String> {
    let r = html::parse_ddg_lite(FIX_DDG_LITE);
    want(r.len() == 2, || format!("{} rows", r.len()))?;
    want(r[0].title == "RetinaFace detector", || r[0].title.clone())?;
    want(r[0].url == "https://example.com/a", || r[0].url.clone())?;
    want(r[0].snippet.contains("single-stage"), || r[0].snippet.clone())?;
    want(r[1].url == "https://example.com/b", || r[1].url.clone())
}

fn ddg_html() -> Result<(), String> {
    let r = html::parse_ddg_html(FIX_DDG_HTML);
    want(r.len() == 1, || format!("{} rows", r.len()))?;
    want(r[0].title == "Example title", || r[0].title.clone())?;
    want(r[0].url == "https://example.org/x", || r[0].url.clone())?;
    want(r[0].snippet.contains("Snippet text here."), || r[0].snippet.clone())
}

fn bing() -> Result<(), String> {
    let r = html::parse_bing(FIX_BING);
    want(r.len() == 2, || format!("{} rows", r.len()))?;
    want(r[0].title == "Bing hit", || r[0].title.clone())?;
    want(r[0].url == "https://example.net/b", || r[0].url.clone())?;
    want(r[0].snippet.contains("Some snippet."), || r[0].snippet.clone())
}

fn bot_check() -> Result<(), String> {
    want(util::blocked(FIX_ANOMALY), || "bot-check page not detected".into())?;
    want(!util::blocked(FIX_BING), || "real result page flagged as blocked".into())
}

fn gh_repos() -> Result<(), String> {
    let r = crate::search::parse_github_repos(&json(FIX_GH_REPOS));
    want(r[0].url == "https://github.com/serengil/retinaface", || r[0].url.clone())?;
    want(
        r[0].snippet.contains("Python") && r[0].snippet.contains("2100 stars"),
        || r[0].snippet.clone(),
    )
}

fn gh_issues() -> Result<(), String> {
    let r = crate::search::parse_github_issues(&json(FIX_GH_ISSUES));
    want(r[0].title == "x/y#12 How to drop frames", || r[0].title.clone())
}

fn so() -> Result<(), String> {
    let r = crate::search::parse_so(&json(FIX_SO));
    want(r[0].url == "https://stackoverflow.com/q/1", || r[0].url.clone())?;
    want(r[0].snippet.contains("answered"), || r[0].snippet.clone())
}

fn hn() -> Result<(), String> {
    let r = crate::search::parse_hn(&json(FIX_HN));
    want(r[0].url == "https://example.com/s", || r[0].url.clone())
}

fn arxiv() -> Result<(), String> {
    let r = crate::search::parse_arxiv(FIX_ARXIV);
    want(r[0].url == "http://arxiv.org/abs/1905.00641v1", || r[0].url.clone())?;
    want(r[0].title.starts_with("RetinaFace"), || r[0].title.clone())
}

fn discourse_search() -> Result<(), String> {
    let r = crate::search::parse_discourse_search(
        &json(FIX_DSC),
        "https://forums.developer.nvidia.com",
    );
    want(
        r[0].url == "https://forums.developer.nvidia.com/t/123456",
        || r[0].url.clone(),
    )?;
    want(r[0].snippet == "set live-source to 1", || r[0].snippet.clone())
}

fn wikipedia() -> Result<(), String> {
    let r = sources::parse_wikipedia(&json(FIX_WIKIPEDIA));
    want(
        r[0].url == "https://en.wikipedia.org/wiki/Transformer_(deep_learning)",
        || r[0].url.clone(),
    )?;
    want(!r[0].snippet.contains("span"), || r[0].snippet.clone())?;
    want(r[0].published.is_none(), || "a wiki article grew a publication date".into())
}

fn wikidata_entities() -> Result<(), String> {
    let r = sources::parse_wikidata(FIX_WIKIDATA, 5);
    want(r.len() == 3, || format!("{} rows", r.len()))?;
    want(r[0].title == "Marie Curie", || r[0].title.clone())?;
    want(r[0].url == "https://www.wikidata.org/wiki/Q7186", || r[0].url.clone())?;
    want(
        r.iter().all(|row| row.url.starts_with("https://")),
        || "a wikidata row kept a protocol-relative url".into(),
    )?;
    want(
        sources::clean_entity_query("Who was Marie Curie?") == "Marie Curie",
        || sources::clean_entity_query("Who was Marie Curie?"),
    )
}

fn cli_flag_shape() -> Result<(), String> {
    want(
        util::cli_shape("low-rank adaptation e-commerce").is_none(),
        || "internal hyphens triggered cli_shape".into(),
    )?;
    let shape = util::cli_shape("systemd journalctl --vacuum-time")
        .ok_or_else(|| "flag-shaped query missed cli_shape".to_string())?;
    want(shape.sanitized == "systemd journalctl", || shape.sanitized.clone())?;
    want(shape.commands == vec!["journalctl", "systemd"], || {
        format!("{:?}", shape.commands)
    })?;
    let terms = util::terms("rg --files-with-matches");
    want(terms.iter().any(|t| t == "rg"), || format!("rg dropped: {:?}", terms))?;
    want(
        terms.iter().any(|t| t == "files-with-matches"),
        || format!("flag stem missing: {:?}", terms),
    )
}

fn cache_ttl_table() -> Result<(), String> {
    want(cache::ttl_for("web", "news") == 300, || "news ttl changed".into())?;
    want(cache::ttl_for("man", "") == 604_800, || "man ttl changed".into())?;
    want(cache::ttl_for("wikidata", "") == 86_400, || "wikidata ttl changed".into())?;
    want(
        cache::resolve_ttl(Some(60), Some("999"), "man", "") == 60,
        || "cli ttl did not override env/table".into(),
    )
}

fn answer_shape_bonus() -> Result<(), String> {
    let row = Row::raw(
        "Marie Curie biography",
        "https://en.wikipedia.org/wiki/Marie_Curie",
        "Marie Curie won the Nobel Prize in 1903.",
    );
    want(
        util::answer_shape_bonus("When did Marie Curie win the Nobel Prize?", &row) >= 2,
        || "temporal + entity answer shape missed".into(),
    )?;
    want(
        util::answer_shape_bonus("marie curie nobel 1903", &row) == 0,
        || "keyword query got natural answer_shape_bonus".into(),
    )
}

fn long_question_decomp() -> Result<(), String> {
    let q = "As of July 2024, which city hosted the 1900 Olympics? And who won the first marathon held in Paris?";
    want(util::should_auto_decompose(q), || "multi-clause natural question did not trigger auto decomp".into())?;
    want(!util::should_auto_decompose("rust tokio select macro"), || "short keyword query triggered auto decomp".into())?;
    let angles = backends::decompose_query(q);
    want(angles.len() >= 2 && angles[0] == q, || format!("unexpected angles: {:?}", angles))
}

fn local_passage_verify() -> Result<(), String> {
    let html_doc = "<html><body><nav>Home Menu</nav><article><p>Intro filler text for the article body that is long enough to trust the article tag over navigation chrome.</p><p>Acme raised $45 million in Series B funding in 2025 to scale its Rust search engine.</p></article></body></html>";
    let text = html::extract_text(html_doc);
    want(!text.contains("Home Menu") && text.contains("$45 million"), || text.clone())?;
    let rows = vec![
        Row::raw("Acme overview", "https://example.org/a", "Learn more about Acme."),
        Row::raw("Acme funding", "https://example.org/b", "Company news archive."),
    ];
    let out = passages::rerank_with_passages(
        "How much funding did Acme raise in 2025?",
        rows,
        &[(0, "Welcome to our homepage.".into()), (1, text)],
    );
    want(
        out[0].url == "https://example.org/b" && out[0].snippet.contains("$45 million"),
        || format!("passage verify failed: {:?}", out[0]),
    )
}

fn openalex() -> Result<(), String> {
    let r = sources::parse_openalex(&json(FIX_OPENALEX));
    want(r[0].url == "https://doi.org/10.1016/j.cell.2015.12.041", || r[0].url.clone())?;
    want(r[0].snippet.contains("542 citations"), || r[0].snippet.clone())?;
    want(r[0].published.is_none(), || "a year was passed off as a date".into())
}

fn crossref() -> Result<(), String> {
    let r = sources::parse_crossref(&json(FIX_CROSSREF));
    want(r.len() == 1, || format!("{} rows (a titleless item survived)", r.len()))?;
    want(r[0].published.as_deref() == Some("2020-10-01"), || format!("{:?}", r[0].published))
}

fn arxiv_api() -> Result<(), String> {
    let r = sources::parse_arxiv_api(FIX_ARXIV_API);
    want(r[0].published.as_deref() == Some("2017-06-12"), || format!("{:?}", r[0].published))?;
    want(!r[0].snippet.contains('\n'), || "the summary kept a newline".into())
}

fn europepmc() -> Result<(), String> {
    let r = sources::parse_europepmc(&json(FIX_EUROPEPMC));
    want(r[0].url == "https://doi.org/10.1/a", || r[0].url.clone())?;
    want(r[1].url == "https://pubmed.ncbi.nlm.nih.gov/123/", || r[1].url.clone())
}

fn pubmed() -> Result<(), String> {
    let r = sources::parse_pubmed(&json(FIX_PUBMED));
    want(r[0].title == "Second" && r[1].title == "First", || format!("{:?}", r[0].title))?;
    want(r[0].published.as_deref() == Some("2026-11-13"), || format!("{:?}", r[0].published))?;
    want(r[1].published.as_deref() == Some("2026-11-01"), || format!("{:?}", r[1].published))
}

fn pypi() -> Result<(), String> {
    let r = sources::parse_pypi(&json(FIX_PYPI));
    want(r[0].title == "requests", || r[0].title.clone())?;
    want(r[0].published.as_deref() == Some("2026-05-14"), || format!("{:?}", r[0].published))
}

fn npm() -> Result<(), String> {
    let r = sources::parse_npm(&json(FIX_NPM));
    want(r[0].snippet.contains("DEPRECATED"), || r[0].snippet.clone())?;
    want(r[0].url == "https://github.com/x/old-thing", || r[0].url.clone())
}

fn crates() -> Result<(), String> {
    let r = sources::parse_crates(&json(FIX_CRATES));
    want(r[0].snippet.contains("downloads (90d)"), || r[0].snippet.clone())?;
    want(r[0].snippet.contains("yanked"), || r[0].snippet.clone())?;
    want(r[0].url == "https://github.com/serde-rs/serde", || r[0].url.clone())
}

fn devto() -> Result<(), String> {
    let r = sources::parse_devto(&json(FIX_DEVTO));
    want(r[0].published.as_deref() == Some("2026-11-12"), || format!("{:?}", r[0].published))?;
    want(r[0].snippet.contains("4 min read"), || r[0].snippet.clone())
}

fn wayback() -> Result<(), String> {
    let r = sources::parse_wayback(&json(FIX_WAYBACK));
    want(r[0].url.contains("/20261113195909id_/"), || r[0].url.clone())?;
    want(r[0].published.as_deref() == Some("2026-11-13"), || format!("{:?}", r[0].published))
}

fn mdn_docs() -> Result<(), String> {
    let r = sources::parse_mdn(&json(FIX_MDN));
    want(r.len() == 2, || format!("{} rows", r.len()))?;
    want(
        r[0].url == "https://developer.mozilla.org/en-US/docs/Web/CSS/Guides/Grid_layout",
        || r[0].url.clone(),
    )?;
    want(r[1].title == "grid CSS property", || r[1].title.clone())
}

fn arch_wiki() -> Result<(), String> {
    let r = sources::parse_archwiki(&json(FIX_ARCHWIKI));
    want(r[0].url == "https://wiki.archlinux.org/title/Systemd", || r[0].url.clone())?;
    want(r[1].url.ends_with("/Systemd/Journal"), || r[1].url.clone())?;
    want(!r[0].snippet.contains("span"), || r[0].snippet.clone())
}

fn hugging_face() -> Result<(), String> {
    let r = sources::parse_hf(&json(FIX_HF));
    want(r.len() == 2, || format!("{} rows", r.len()))?;
    want(
        r[0].url == "https://huggingface.co/meta-llama/Meta-Llama-3-8B-Instruct",
        || r[0].url.clone(),
    )?;
    want(
        r[0].snippet.contains("580023 downloads") && r[0].snippet.contains("6949 likes"),
        || r[0].snippet.clone(),
    )
}

fn mwmbl_index() -> Result<(), String> {
    let r = sources::parse_mwmbl(&json(FIX_MWMBL));
    want(r.len() == 3, || format!("{} rows", r.len()))?;
    want(r[0].url.starts_with("https://users.rust-lang.org/"), || r[0].url.clone())?;
    want(
        r[0].title.contains("Rust") && r[0].title.contains("serde"),
        || r[0].title.clone(),
    )?;
    want(r[0].snippet.is_empty(), || "an empty extract became text".into())?;
    want(r[1].snippet.contains("[package]"), || r[1].snippet.clone())
}

fn purili_index() -> Result<(), String> {
    let r = sources::parse_purili(&json(FIX_PURILI));
    want(r.len() == 3, || format!("{} rows", r.len()))?;
    want(r[2].url == "https://docs.rs/serde/1.0.168/serde", || r[2].url.clone())?;
    want(r[0].snippet.contains("REPL"), || r[0].snippet.clone())
}

fn rfc_documents() -> Result<(), String> {
    let r = sources::parse_rfc(&json(FIX_RFC));
    want(r.len() == 2, || format!("{} rows", r.len()))?;
    want(
        r[0].url == "https://datatracker.ietf.org/doc/html/rfc9438",
        || r[0].url.clone(),
    )?;
    want(
        r[0].title == "RFC 9438: CUBIC for Fast and Long-Distance Networks",
        || r[0].title.clone(),
    )?;
    want(r[0].published.as_deref() == Some("2026-05-20"), || {
        format!("{:?}", r[0].published)
    })?;
    want(!r[0].snippet.contains('\n'), || {
        "the abstract was not flattened".into()
    })?;
    // the filter is a number when the question names one, and one title term otherwise
    want(sources::rfc_params("rfc 9438") == "name=rfc9438", || {
        sources::rfc_params("rfc 9438")
    })?;
    want(
        sources::rfc_params("tcp congestion control cubic rfc") == "title__icontains=congestion",
        || sources::rfc_params("tcp congestion control cubic rfc"),
    )
}

fn man_pages() -> Result<(), String> {
    let r = sources::parse_man(&json(FIX_MAN));
    want(r.len() == 3, || format!("{} rows", r.len()))?;
    want(r[0].title == "systemd(1)", || r[0].title.clone())?;
    want(r[0].url == "https://www.mankier.com/1/systemd", || r[0].url.clone())?;
    want(r[1].title == "systemd.v(7)", || r[1].title.clone())?;
    want(
        sources::man_command("journalctl --vacuum-time").as_deref() == Some("journalctl"),
        || format!("{:?}", sources::man_command("journalctl --vacuum-time")),
    )
}

fn arxiv_query_cleaning() -> Result<(), String> {
    want(
        sources::clean_arxiv_query("attention is all you need transformer paper")
            == "attention is all you need transformer",
        || sources::clean_arxiv_query("attention is all you need transformer paper"),
    )?;
    // a question of nothing but meta words is not emptied
    want(
        sources::clean_arxiv_query("original paper") == "original paper",
        || sources::clean_arxiv_query("original paper"),
    )
}

fn query_angles() -> Result<(), String> {
    let comparison = backends::decompose_query("sqlite vs duckdb analytics");
    want(
        comparison
            == vec![
                "sqlite vs duckdb analytics",
                "sqlite duckdb analytics comparison benchmark",
                "sqlite duckdb analytics tradeoff",
            ],
        || format!("{:?}", comparison),
    )?;
    let flags = backends::decompose_query("rg --files-with-matches");
    want(flags.len() == 3 && flags[1] == "rg files-with-matches", || {
        format!("{:?}", flags)
    })?;
    let short = backends::decompose_query("serde");
    want(
        short == vec!["serde", "serde documentation reference"],
        || format!("{:?}", short),
    )
}

fn rrf_fusion() -> Result<(), String> {
    let first = vec![
        Row::raw("shared doc alpha", "https://alpha.example/shared-doc", "the manual"),
        Row::raw("shared doc beta", "https://beta.example/shared-doc", "the manual"),
    ];
    let second = vec![Row::raw(
        "shared doc beta",
        "https://beta.example/shared-doc",
        "the manual",
    )];
    let got = backends::rrf_merge("shared doc", vec![first, second], 5);
    want(got.len() == 2, || format!("{} rows", got.len()))?;
    want(got[0].url == "https://beta.example/shared-doc", || {
        got[0].url.clone()
    })?;
    // one page, one row, and every angle that found it is in the provenance
    let again = backends::rrf_merge(
        "shared doc",
        vec![
            vec![Row::raw("shared doc", "http://shared.example/doc/?utm_source=x", "")
                .with_engines(vec!["brave".into()])],
            vec![Row::raw("shared doc", "https://shared.example/doc", "the manual")
                .with_engines(vec!["bing".into()])],
        ],
        5,
    );
    want(again.len() == 1 && again[0].engines == vec!["brave", "bing"], || {
        format!("{:?}", again.iter().map(|r| r.engines.clone()).collect::<Vec<_>>())
    })
}

fn query_relaxation() -> Result<(), String> {
    // a flag token loses its hyphens and nothing else
    want(
        backends::relax_query("bash set -euo pipefail").as_deref() == Some("bash set euo pipefail"),
        || format!("{:?}", backends::relax_query("bash set -euo pipefail")),
    )?;
    want(
        backends::relax_query("rg --files-with-matches").as_deref()
            == Some("rg files-with-matches"),
        || format!("{:?}", backends::relax_query("rg --files-with-matches")),
    )?;
    want(
        backends::relax_query("python: (asyncio)").as_deref() == Some("python asyncio"),
        || format!("{:?}", backends::relax_query("python: (asyncio)")),
    )?;
    // a query with nothing to relax is not rewritten
    want(
        backends::relax_query("django migrations squash").is_none(),
        || "a clean query was relaxed".into(),
    )?;
    want(backends::relax_query("-- -").is_none(), || {
        "a query of flags became empty text".into()
    })
}

fn intent_sources() -> Result<(), String> {
    want(
        backends::augment_sources("bash set -euo pipefail", false).is_empty(),
        || "a shell incantation asked a specialist".into(),
    )?;
    want(
        backends::augment_sources("transformer paper", false) == vec!["arxiv"],
        || format!("{:?}", backends::augment_sources("transformer paper", false)),
    )?;
    want(
        backends::augment_sources("CSS flexbox gap", false) == vec!["mdn"],
        || format!("{:?}", backends::augment_sources("CSS flexbox gap", false)),
    )?;
    want(
        backends::augment_sources("systemd journalctl", false) == vec!["archwiki"],
        || format!("{:?}", backends::augment_sources("systemd journalctl", false)),
    )?;
    // whole words only: scss is not css
    want(
        backends::augment_sources("scss nesting", false).is_empty(),
        || "scss was read as css".into(),
    )?;
    // at most one source, first match wins
    want(
        backends::augment_sources("css systemd paper", false) == vec!["arxiv"],
        || "more than one source was added".into(),
    )?;
    // broad always adds github plus one more
    want(
        backends::augment_sources("css grid", true) == vec!["github", "mdn"],
        || format!("{:?}", backends::augment_sources("css grid", true)),
    )?;
    want(
        backends::augment_sources("how to cook rice", true) == vec!["github", "hn"],
        || format!("{:?}", backends::augment_sources("how to cook rice", true)),
    )
}

fn answer_cache() -> Result<(), String> {
    // An isolated directory under the system temp dir: the check never reads the caller's cache
    // and never leaves a file in it.
    let dir = std::env::temp_dir().join(format!("wsc-selftest-cache-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let key = cache::Key {
        source: "web",
        category: "",
        broad: false,
        deep: false,
        query: "asyncio cancellation",
    };
    let rows = vec![Row::raw(
        "Asyncio",
        "https://docs.example.org/asyncio/",
        "cancel a task",
    )];
    cache::put(&dir, &key, &cache::Entry::new(5, rows.clone(), None));
    let hit = cache::get(&dir, &key, 5);
    want(hit.as_ref().is_some_and(|h| h.rows == rows), || {
        "a written entry was missed".into()
    })?;
    // a stale entry is a miss, and the file does not stay behind
    cache::put_at(&dir, &key, &cache::Entry::new(5, rows, None), 0);
    want(
        cache::get_at(&dir, &key, 5, cache::TTL_SECONDS).is_none(),
        || "an expired entry answered".into(),
    )?;
    // the file name carries no query word
    let name = cache::path(&dir, &key)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    want(!name.contains("asyncio"), || {
        format!("the query reached the file name: {}", name)
    })?;
    let _ = std::fs::remove_dir_all(&dir);
    want(cache::off_flag(false, Some("1")), || {
        "1 did not switch the cache off".into()
    })?;
    // a deep answer is a different answer to the same words, so it never shares the file
    let deep = cache::Key { deep: true, ..key };
    let plain = cache::Key { deep: false, ..key };
    want(cache::hash(&deep) != cache::hash(&plain), || {
        "a deep answer shared the plain question's file".into()
    })
}

fn rss() -> Result<(), String> {
    let r = sources::parse_rss(FIX_RSS);
    want(
        r.len() == 2
            && r[0].published.as_deref() == Some("2026-11-14")
            && r[1].published.as_deref() == Some("2026-01-02"),
        || format!("{:?}", r.iter().map(|x| x.published.clone()).collect::<Vec<_>>()),
    )
}

fn rss_outlet() -> Result<(), String> {
    let r = sources::parse_rss(FIX_RSS);
    want(r[0].title == "Story one", || r[0].title.clone())?;
    want(r[0].snippet == "Outlet", || r[0].snippet.clone())?;
    want(r[0].snippet.matches("Outlet").count() == 1, || r[0].snippet.clone())
}

fn atom_feed() -> Result<(), String> {
    let r = sources::parse_rss(FIX_ATOM);
    want(r[0].url == "https://ex.com/a", || r[0].url.clone())?;
    want(r[0].published.as_deref() == Some("2026-03-04"), || format!("{:?}", r[0].published))
}

fn broken_xml() -> Result<(), String> {
    want(sources::parse_rss("<rss><channel><item>").is_empty(), || {
        "broken XML produced rows".into()
    })
}

fn source_table() -> Result<(), String> {
    let help = sources::sources_help();
    for name in sources::API_SOURCES {
        want(sources::fetcher(name).is_some(), || format!("{} has no fetcher", name))?;
        if name != "arxiv-api" {
            want(help.contains(name), || format!("{} missing from the help", name))?;
        }
    }
    Ok(())
}

fn pace_guard() -> Result<(), String> {
    want(util::pace_delay(0.0, 100.0) == 0.0, || "a stale stamp slept".into())?;
    want((util::pace_delay(99.5, 100.0) - 0.5).abs() < 1e-6, || "half a second was wrong".into())?;
    want(util::pace_delay(100.0, 100.0) == util::PACE_SECONDS, || "zero gap did not pace".into())
}

fn engine_tag() -> Result<(), String> {
    let tag = net::engine_tag(&["brave".into(), "naver".into()]);
    want(tag == "  [brave,naver]", || tag.clone())?;
    want(net::engine_tag(&[]).is_empty(), || "an empty engine list printed a tag".into())
}

fn row_format() -> Result<(), String> {
    let line = net::format_row(
        1,
        &Row::raw("t", "u", "s").with_engines(vec!["brave".into()]),
    );
    want(line == "1. t - u  [brave]\n   s\n", || line.escape_debug().to_string())?;
    let dated = net::format_row(2, &Row::dated("t", "u", "s", "2026-11-14"));
    want(dated == "2. t - u\n   [2026-11-14] s\n", || dated.escape_debug().to_string())
}

fn row_json() -> Result<(), String> {
    let v = Row::raw("t", "u", "s").to_json();
    want(v.get("engines").is_some(), || "the engines key is missing".into())?;
    want(v.get("published").is_none(), || "an empty date became a key".into())
}

fn fresh_merge() -> Result<(), String> {
    let rows = vec![
        Row::dated("old", "https://a/1", "", "2026-11-01"),
        Row::dated("new", "https://b/2", "", "2026-11-14"),
        Row::raw("undated", "https://c/3", ""),
    ];
    let got = sources::merge_fresh(rows.clone(), 5, "");
    want(
        got.iter().map(|r| r.title.as_str()).collect::<Vec<_>>() == vec!["new", "old"],
        || format!("{:?}", got.iter().map(|r| &r.title).collect::<Vec<_>>()),
    )?;
    want(sources::merge_fresh(rows, 5, "2026-11-11").len() == 1, || {
        "the since floor let an older row through".into()
    })
}

fn research_keys() -> Result<(), String> {
    let key = sources::research_dedupe_key;
    let v1 = key("https://arxiv.org/abs/1706.03762v1");
    let v7 = key("https://arxiv.org/abs/1706.03762v7");
    let pdf = key("http://export.arxiv.org/pdf/1706.03762");
    want(v1 == v7 && v7 == pdf, || format!("{} {} {}", v1, v7, pdf))?;
    want(
        key("https://doi.org/10.1016/j.cell.2015.12.041")
            == key("http://dx.doi.org/10.1016/j.cell.2015.12.041"),
        || "the two DOI hosts split one paper".into(),
    )?;
    want(
        key("https://doi.org/10.48550/arXiv.1706.03762") == v7,
        || "the arXiv DOI missed its landing page".into(),
    )?;
    want(key("https://example.org/a") != key("https://example.org/b"), || {
        "two different pages shared a key".into()
    })
}

fn research_fusion() -> Result<(), String> {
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
    want(got.len() == 1, || format!("{} rows", got.len()))?;
    want(got[0].engines == vec!["arxiv", "openalex", "crossref"], || {
        format!("{:?}", got[0].engines)
    })?;
    want(got[0].url.contains("doi.org"), || got[0].url.clone())
}

fn code_fusion() -> Result<(), String> {
    let pools = vec![
        sources::tag_source(
            vec![Row::raw("serde-rs/serde", "https://github.com/serde-rs/serde", "Rust · 9000 stars")],
            "github",
        ),
        sources::tag_source(
            vec![Row::raw(
                "How to rename a serde field",
                "https://stackoverflow.com/q/1",
                "answered · rust",
            )],
            "so",
        ),
        sources::tag_source(
            vec![Row::raw("Serde tricks", "https://example.org/serde", "serde rename")],
            "hn",
        ),
        Vec::new(),
    ];
    let got = sources::merge_bundle("serde rename", pools, 3);
    want(got.len() == 3, || format!("{} rows", got.len()))?;
    want(got.iter().all(|r| !r.engines.is_empty()), || {
        "a fused row lost its provenance".into()
    })?;
    want(sources::merge_bundle("serde rename", vec![], 5).is_empty(), || {
        "an empty bundle produced rows".into()
    })
}

fn dates() -> Result<(), String> {
    want(sources::iso_date("2026-11-10T21:50:21Z") == "2026-11-10", || "iso failed".into())?;
    want(sources::iso_date("2026/11/10") == "2026-11-10", || "slash date failed".into())?;
    want(sources::rfc822_date("Sat, 14 Nov 2026 19:43:32 GMT") == "2026-11-14", || {
        "rfc822 failed".into()
    })
}

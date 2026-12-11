//! Offline timing of the work `--verify` and the ranker do on the CPU, on fixed inputs.
//!
//! The live-search latency is the network's, so a wall-clock run of the CLI cannot show whether
//! this crate's own work got cheaper. This file holds the CPU side still: one large HTML page at
//! the read cap, one small page, and a 300-row draw for a long question. The shape assertions
//! run with the normal test suite; the timing loop is `#[ignore]`d because a timing test on a
//! shared machine is a measurement, not a pass/fail fact. Run it with:
//!
//!     cargo test --release --test perf_verify -- --ignored --nocapture
//!
//! Nothing here opens a socket: the page text is the page, already read, and the ranker only
//! sees rows.

use std::hint::black_box;
use std::time::Instant;

use webscour::html;
use webscour::passages;
use webscour::row::Row;
use webscour::util;

/// The read cap `--verify` applies to one page, so the fixture is the largest real input.
const PAGE_BYTES: usize = passages::MAX_PAGE_BYTES;

const QUERY: &str = "how does provisioned concurrency keep lambda cold starts away after a deploy";

/// A page shaped like the article the second stage reads: site furniture, a heading, an infobox
/// table, a long body of paragraphs with inline markup, a references list.
///
/// Built from an index, never from a clock or a random source, so every run measures the same
/// bytes.
fn large_page(target_bytes: usize) -> String {
    let mut page = String::with_capacity(target_bytes + 4096);
    page.push_str("<!DOCTYPE html><html lang=\"en\"><head><title>Provisioned concurrency</title>");
    page.push_str("<style>.infobox{float:right}.nav{margin:0}</style>");
    page.push_str("<script>var tracker=1;window.track=function(){return tracker};</script>");
    page.push_str("</head><body><header><div class=\"nav\">");
    for _ in 0..40 {
        page.push_str("<a href=\"/wiki/Serverless_computing\">Serverless computing</a> ");
    }
    page.push_str("</div></header><main><article>");
    page.push_str("<h1>Provisioned concurrency</h1>");
    page.push_str("<div class=\"infobox\"><table><tr><th>Type</th><td>Lambda feature</td></tr>");
    page.push_str("<tr><th>Billed</th><td>per GB-second while allocated</td></tr></table></div>");
    let bodies = [
        "Provisioned concurrency keeps a pool of initialized execution environments ready, so a request that lands on the pool does not pay for the runtime boot.",
        "A cold start happens when an invocation reaches an environment that has not finished initializing; the runtime, the layers and the init code all run before the handler.",
        "After a deploy, the new version starts cold unless the alias carries provisioned concurrency, and the old version drains while the new one warms.",
        "The concurrency is allocated to a version or an alias and is billed while it is allocated, whether or not a request arrives.",
        "Autoscaling can move the allocated concurrency with a schedule or with a target utilization policy, which is how a pool follows a known peak.",
        "A warm pool removes the cold start from the measured request, and it does not remove the connection handshake your init code opened before the request.",
        "For a latency-bound API the pool is the difference between a flat p99 and a tail that appears for a minute after every release.",
        "The price is a fixed line: memory times the number of environments times the seconds they are held, at the published per-GB-second rate.",
        "SnapStart snapshots an initialized runtime and restores it, which is a different way to the same end: keep the boot out of the request path.",
        "Reserved concurrency caps a function and is free; provisioned concurrency pre-warms environments and is billed, and the two limits are drawn from the same account pool.",
    ];
    let mut index = 0usize;
    while page.len() < target_bytes {
        let body = bodies[index % bodies.len()];
        page.push_str("<p>");
        for (word, token) in body.split(' ').enumerate() {
            if word % 11 == 3 {
                page.push_str("<b>");
                page.push_str(token);
                page.push_str("</b> ");
            } else if word % 17 == 5 {
                page.push_str("<a href=\"/wiki/");
                page.push_str(token.trim_matches(|c: char| !c.is_alphanumeric()));
                page.push_str("\">");
                page.push_str(token);
                page.push_str("</a> ");
            } else {
                page.push_str(token);
                page.push(' ');
            }
        }
        page.push_str("</p>");
        if index % 9 == 0 {
            page.push_str("<ul><li>Environment initialized before the request</li>");
            page.push_str("<li>Billed per GB-second while allocated</li></ul>");
        }
        if index % 23 == 0 {
            page.push_str("<div class=\"navbox\"><a href=\"/wiki/AWS_Lambda\">AWS Lambda</a></div>");
        }
        index += 1;
    }
    page.push_str("</article><aside>Related articles</aside></main>");
    page.push_str("<footer>This page was last edited on 1 January 2024.</footer>");
    page.push_str("</body></html>");
    page
}

/// A short page: the common case behind a search result, where the article is one screen.
fn small_page() -> String {
    "<html><body><nav>Home About</nav><article><h1>Cold starts</h1>\
     <p>Provisioned concurrency keeps a pool of initialized environments, so a request does not \
     pay for the runtime boot.</p><p>It is billed while it is allocated.</p></article>\
     <footer>Copyright</footer></body></html>"
        .to_string()
}

/// A draw of `count` rows for [`QUERY`]: docs hosts, clones, bare roots, other scripts, and a
/// stack of engines on a few rows, which is the mix the ranker sorts.
fn large_draw(count: usize) -> Vec<Row> {
    let hosts = [
        "docs.aws.amazon.com",
        "aws.amazon.com",
        "www.serverless.com",
        "lumigo.io",
        "example.engineering",
        "github.com",
        "stackoverflow.com",
        "reddit.com",
        "news.ycombinator.com",
        "zenn.dev",
        "example.com.tr",
        "medium.com",
        "theburningmonk.com",
        "cloudcost.example.io",
        "vantage.sh",
        "docs.djangoproject.com",
    ];
    let titles = [
        "Provisioned concurrency and cold starts",
        "AWS Lambda provisioned concurrency",
        "Keeping a Lambda pool warm after a deploy",
        "Lambda cold start latency measured",
        "Provisioned concurrency maliyeti",
        "Lambda のコールドスタート",
        "Warm pool pricing in practice",
        "Cold start or warm pool: the tradeoff",
    ];
    let mut rows = Vec::with_capacity(count);
    for index in 0..count {
        let host = hosts[index % hosts.len()];
        let title = titles[index % titles.len()];
        let url = format!(
            "https://{}/en/{}/page-{}/provisioned-concurrency",
            host,
            5 + index % 3,
            index
        );
        let snippet = format!(
            "Provisioned concurrency keeps {} environments initialized so a request after a \
             deploy does not pay for the runtime boot. Billed per GB-second while allocated, \
             which is why the schedule matters more than the memory size. Row {}.",
            index % 40 + 1,
            index
        );
        let mut row = Row::raw(&format!("{} {}", title, index), &url, &snippet);
        row = row.with_engines(
            ["google", "bing", "brave", "duckduckgo"]
                .iter()
                .take(index % 4 + 1)
                .map(|name| name.to_string())
                .collect(),
        );
        rows.push(row);
    }
    rows
}

/// One sample: `iters` calls of `f`, reported per call in milliseconds.
fn time<F: FnMut()>(iters: usize, samples: usize, mut f: F) -> (f64, f64, f64) {
    for _ in 0..iters {
        f();
    }
    let mut per_call: Vec<f64> = Vec::with_capacity(samples);
    for _ in 0..samples {
        let started = Instant::now();
        for _ in 0..iters {
            f();
        }
        per_call.push(started.elapsed().as_secs_f64() * 1000.0 / iters as f64);
    }
    per_call.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    (
        per_call[per_call.len() / 2],
        per_call[0],
        per_call[per_call.len() - 1],
    )
}

fn report(label: &str, iters: usize, samples: usize, median: f64, min: f64, max: f64) {
    println!(
        "{:<40} median {:9.4} ms  min {:9.4} ms  max {:9.4} ms  ({} x {} iterations)",
        label, median, min, max, iters, samples
    );
}

#[test]
fn the_timing_fixtures_have_the_shape_the_measurement_assumes() {
    let page = large_page(PAGE_BYTES);
    assert!(page.len() >= PAGE_BYTES, "{} bytes", page.len());
    assert!(page.len() < PAGE_BYTES + 8192, "{} bytes", page.len());
    let text = html::extract_text(&page);
    assert!(text.contains("Provisioned concurrency"), "{:?}", &text[..200]);
    assert!(text.contains("GB-second"), "the body text survived");
    assert!(!text.contains("tracker"), "the script did not");
    assert!(!text.contains("Related articles"), "the aside did not");
    let windows = passages::split_windows(&text, passages::PASSAGE_MAX_CHARS);
    assert!(windows.len() > 100, "{} windows", windows.len());
    assert!(windows.iter().all(|w| w.chars().count() <= passages::PASSAGE_MAX_CHARS));
    let rows = large_draw(300);
    assert_eq!(rows.len(), 300);
    assert!(rows[1].engines.len() >= 2);
    let refined = util::refine(QUERY, rows, 10);
    assert_eq!(refined.len(), 10);
}

#[test]
#[ignore = "timing run: cargo test --release --test perf_verify -- --ignored --nocapture"]
fn measure_the_verify_and_rank_hot_paths() {
    let page = large_page(PAGE_BYTES);
    let small = small_page();
    let large_text = html::extract_text(&page);
    let small_text = html::extract_text(&small);
    println!(
        "page {} bytes -> {} bytes of text; small page -> {} bytes",
        page.len(),
        large_text.len(),
        small_text.len()
    );

    let (median, min, max) = time(20, 7, || {
        black_box(html::extract_text(black_box(&page)));
    });
    report("html::extract_text 512KB page", 20, 7, median, min, max);

    let (median, min, max) = time(2000, 7, || {
        black_box(html::extract_text(black_box(&small)));
    });
    report("html::extract_text 300B page", 2000, 7, median, min, max);

    let (median, min, max) = time(100, 7, || {
        black_box(passages::split_windows(black_box(&large_text), passages::PASSAGE_MAX_CHARS));
    });
    report("passages::split_windows 512KB text", 100, 7, median, min, max);

    let (median, min, max) = time(200_000, 7, || {
        black_box(util::fold_latin_diacritics(black_box(
            "Provisioned concurrency keeps a pool of initialized execution environments ready",
        )));
    });
    report("util::fold_latin_diacritics 82 chars", 200_000, 7, median, min, max);

    let windows = passages::split_windows(&large_text, passages::PASSAGE_MAX_CHARS);
    let window = windows[windows.len() / 2].clone();
    let (median, min, max) = time(200_000, 7, || {
        black_box(passages::score_passage(black_box(QUERY), black_box(&window)));
    });
    report("passages::score_passage one window", 200_000, 7, median, min, max);

    let rows = large_draw(3);
    let fetched = vec![
        (0usize, large_text.clone()),
        (1usize, small_text.clone()),
        (2usize, large_text.clone()),
    ];
    let (median, min, max) = time(20, 7, || {
        black_box(passages::rerank_with_passages(
            black_box(QUERY),
            black_box(rows.clone()),
            black_box(&fetched),
        ));
    });
    report("passages::rerank_with_passages 3 pages", 20, 7, median, min, max);

    let draw = large_draw(300);
    let (median, min, max) = time(50, 7, || {
        black_box(util::refine(black_box(QUERY), black_box(draw.clone()), 10));
    });
    report("util::refine 300 rows, long question", 50, 7, median, min, max);

    let keyword = large_draw(300);
    let (median, min, max) = time(50, 7, || {
        black_box(util::refine(
            black_box("rust async runtime comparison"),
            black_box(keyword.clone()),
            10,
        ));
    });
    report("util::refine 300 rows, keyword query", 50, 7, median, min, max);
}

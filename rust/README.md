# webscour, binary `wsc`

Keyless search from the command line. One verb, `search`, and one source name per kind of question:
a local SearXNG first, then the scrapers, plus a free API for each shape of answer (a package, a
paper, a repository, a story, a feed). No API key, no account, no log. The crate is `webscour`,
the binary is `wsc`, and the direct dependency list is four crates.

`web` asks a **local** SearXNG (`127.0.0.1:8888`, `WEBSEARCH_SEARXNG` overrides) in parallel with
a narrow intent specialist when applicable (`arxiv`, `mdn`, `archwiki`, `rfc`), and merges, in
order,
`mwmbl`, `purili`, `lite.duckduckgo.com`, `html.duckduckgo.com`, and Bing when the answer is thin.
Lost backends are reported on stderr rather than hidden. Two parallel zero-credit bundles fuse
structured sources with `std::thread::scope`: `research` (`arxiv`, `openalex`, `crossref`, `github`
repos) and `code` (`github` repos, `so`, `hn`), while `--broad` widens `--source web` with GitHub
plus one source and `--deep` asks the same question from two or three angles and fuses the draws
by reciprocal rank. Every single structured API is also reachable directly: `github`, `so`, `hn`,
`arxiv`, `discourse:<base>`, `rss:<feed-url>`, `mdn`, `archwiki`, `man`, `rfc`, `hf`, `wikipedia`,
`openalex`, `crossref`, `arxiv-api`, `europepmc`, `pubmed`, `pypi`, `npm`, `crates`, `devto`,
`wayback`, `googlenews`, `bbc`.

The row shape, the clip lengths and the `--json` bytes are the contract: title, url, snippet,
engines, published. The page verbs (`fetch`, `pdf`, `map`, `crawl`) are not here; they live in
Firecrawl Local.

## Install

```bash
cargo install webscour     # puts `wsc` in ~/.cargo/bin
```

Rust 1.75 or newer. From a checkout: `cargo build --release && ./target/release/wsc --version`.
SearXNG is optional. Without it the scrapers answer, which from a residential IP mostly means
CAPTCHA; for the meta-search results, run one on loopback at `127.0.0.1:8888` or point
`WEBSEARCH_SEARXNG` at the instance you have.

## Usage

```
wsc search "<query>" [--source SRC] [--limit N] [--category C] [--broad] [--deep] [--no-cache]
                     [--fresh [--since D]] [--json]
wsc --self-test
wsc --version
```

`--source` is one of the names above, default `web`. `--limit` is the rows to keep, clamped to
1..30, default 8. `--category` is `general`, `it`, `science`, `news`, `images`, `files` or `social`,
and it means `--source web` only, because a scraper cannot be asked for a category. `--broad`
widens `--source web` with GitHub repos plus one extra source. `--deep` asks `--source web` the same
question from two or three angles and fuses the draws by reciprocal rank; it refuses `--fresh`,
`--category` and `--broad`, because each of those is a different question. `--no-cache` (or
`WSC_NO_CACHE=1`) bypasses the 20-minute hashed local answer cache. `--fresh`
restricts the answer to the freshness rows (Google News, BBC, SearXNG news), sorted by publication
date; it is its own source set, so `--source` beside it is a usage error. `--since YYYY-MM-DD` is a
floor for `--fresh`. `--json` prints the same rows as objects, one space of indent, keys in
insertion order.

Two queries, and what they answered from this machine. SearXNG's own answer rotates between calls,
so the rows, their order and the engine tags are one run; the shapes are what stay.

```bash
wsc search "rust async runtime" --limit 3
```

```
1. The State of Async Rust: Runtimes | corrode Rust Consulting - https://corrode.dev/blog/async/  [rawweb,abcnyheter,seznam]
   Recently, I found myself returning to a compelling series of blog posts titled Zero-cost futures in Rust by Aaron Turon about what would become the foundation of Rust’s async ecosystem and the Tokio…
2. Tokio - An asynchronous Rust runtime - https://tokio.rs/  [mwmbl,abcnyheter]
   Tokio is a runtime for writing reliable asynchronous applications with Rust. It provides async I/O, networking, scheduling, timers, and more.
3. GitHub - clice-io/kotatsu: A C++23 async runtime with reflection… - https://github.com/clice-io/kotatsu  [mwmbl]
   You signed in with another tab or window. Reload to refresh your session.…
```

```bash
wsc search --source github "ureq" --limit 3
```

```
1. algesten/ureq - https://github.com/algesten/ureq
   A simple, safe HTTP client · Rust · 2234 stars
2. solusipse/ureq - https://github.com/solusipse/ureq
   Micro C library for handling HTTP requests on low resource systems. · C · 656 stars
3. anodynos/uRequire - https://github.com/anodynos/uRequire
   The Ultimate JavaScript Module Builder & Automagical Task Runner. Convert AMD & CommonJS/NodeJS modules to UMD, AMD, CommonJS or bundle them as `combined.js` (rjs & almond, AMDclean soon) & automagic…
-- github rate limit remaining: 9
```

The rate-limit line is the unauthenticated GitHub budget, printed only when a call answered. Output
is the answer: stderr carries failures only.

## Exit codes

`0` the question was answered. `1` `wsc` with no verb: the usage text, on stdout. `2` a usage error
(unknown flag or source, bad `--since`, a category outside `web`) or no answer. A non-zero exit is a
real failure, never an empty result.

## Privacy

Only the query leaves the machine, to whichever engine or API answers it. No key, no account, no
cookie, no telemetry, no log file: the tool writes only its one-second pacing stamp in
`$XDG_CACHE_HOME/web/last-live` and 20-minute FNV-1a hashed cache files (no query text in filenames
or bodies) in `$XDG_CACHE_HOME/web/cache/`. `--no-cache` or `WSC_NO_CACHE=1` skips the cache.
This is not anonymity: your IP talks to whichever upstream engines are enabled, and a local proxy
does not change that. Send generic technical terms and keep private context out of a query.

## Behaviour, with the reason

The row shape is the contract. Where a choice looks odd, it is load-bearing: changing it would move
the output, not improve it.

- **`web` order.** SearXNG first (+ narrow intent source in parallel); on thin answers, Mwmbl,
  Purili, DDG lite, DDG html, then Bing, merged and ranked.
- **One live query per second, across processes**, through the shared pace stamp above.
- **Drift filter.** After the merge, rows with no query term in their title or url are dropped as
  soon as one on-topic row exists. With none at all the rows come back unchanged.
- **`[engine]` provenance** per row on the text path, `engines` in the JSON.
- **Two clipping styles.** Keyless sources clip with `...`, the renderer with `…`. Same lengths,
  different mark, both in the output.
- **JSON** is `indent=1` with non-ASCII left as UTF-8, key for key and space for space.

## Choices, with the reason

`ureq` because every command is one blocking request in front of a reader, and a runtime would be a
second event loop for nothing. `scraper` because a result page is HTML and a real HTML5 tree keeps a
`<b>` inside a snippet from breaking a row. `serde_json` with `preserve_order` because key order is
visible in `--json`. `roxmltree` because Atom and RSS then share one DOM walk. Hand-rolled argv
because one verb and six flags do not justify a proc-macro compile, and the exit codes are the
contract. No `tokio`, no `reqwest`: a runtime and a TLS stack for a handful of sequential calls.

## Tests

```
cargo test              # 215 tests: pure parsers, ranking, fusion + fixture suite (offline)
wsc --self-test         # 72 checks, compiled in, so a built binary proves itself
```

Fixtures live in `tests/fixtures/` and are the payload shapes the live endpoints returned.
`src/selftest.rs` embeds them with `include_str!`; `tests/fixtures_test.rs` reads them from disk, so
a fixture cannot drift into passing only one of the two paths.

The eval is a release-time measurement, not a gate. On 2026-12-10 (cold `--no-cache`), the 40-query
v1 suite measured 32/40 hit at 3 (80.0 %), 28/40 rank 1 (70.0 %), 100 % answered, median 1.07 s,
0 % bare roots, 0 % foreign-script noise, and the 30-query v2 suite (Turkish, comparison, research,
debugging) measured 23/30 hit at 3 (76.7 %), 100 % answered, median 1.15 s, 0 % bare roots, 0 %
foreign-script noise. Blind public retrieval results (`SimpleQA Verified`, `FRAMES`,
`OB-Company-News`, `OB-Code-WebSearch`) live in `benchmarks/README.md`. That is one machine on one
day, not a promise.

## Out of scope

`fetch`, `pdf`, `map`, `crawl`. Those verbs read pages rather than find them, and their destination
is Firecrawl Local.

## License

MIT. See [LICENSE](LICENSE).

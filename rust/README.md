# webscour, binary `wsc`

Keyless search from the command line. One verb, `search`, and one source name per kind of question:
a local SearXNG first, then the scrapers, plus a free API for each shape of answer (a package, a
paper, a repository, a story, a feed). No API key, no account, no log. The crate is `webscour`,
the binary is `wsc`, and the direct dependency list is four crates.

`web` asks a **local** SearXNG (`127.0.0.1:8888`, `WEBSEARCH_SEARXNG` overrides) in parallel with
a narrow intent specialist when applicable (`arxiv`, `mdn`, `archwiki`, `rfc`, and `wikipedia` on
narrow factual natural questions), and merges, in order, `mwmbl`, `purili`,
`lite.duckduckgo.com`, `html.duckduckgo.com`, and Bing when the answer is thin. A CLI-shaped
query also runs a parallel `man` lane, fused by reciprocal rank, and skips the slow scraper
fallbacks when a manpage hits. Lost backends are reported on stderr rather than hidden.
Two parallel zero-credit bundles fuse structured sources with `std::thread::scope`: `research`
(`arxiv`, `openalex`, `crossref`, `github` repos) and `code` (`github` repos, `so`, `hn`), while
`--broad` widens `--source web` with GitHub plus one source and `--deep` asks the same question
from two or three angles and fuses the draws by reciprocal rank. Every single structured API is
also reachable directly: `github`, `so`, `hn`, `arxiv`, `discourse:<base>`, `rss:<feed-url>`,
`mdn`, `archwiki`, `man`, `rfc`, `hf`, `wikipedia`, `wikidata`, `openalex`, `crossref`,
`arxiv-api`, `europepmc`, `pubmed`, `pypi`, `npm`, `crates`, `devto`, `wayback`, `googlenews`,
`bbc`. The keyless API table holds 20 names.

The row shape, the clip lengths and the `--json` bytes are the contract: title, url, snippet,
engines, published, plus the optional `passage` that only `--verify` writes. The page verbs
(`fetch`, `pdf`, `map`, `crawl`) are not here; they live in Firecrawl Local.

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
wsc search "<query>" [--source SRC] [--limit N] [--category C] [--broad] [--deep]
                     [--verify [--verify-top N]] [--cache-ttl SECS] [--no-cache]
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
`WSC_NO_CACHE=1`) bypasses the category-lifetime hashed answer cache (news 5 minutes, web 20
minutes, stable docs 1 day, manuals and RFCs 7 days); `--cache-ttl SECS` (or `WSC_CACHE_TTL`)
overrides that lifetime and is clamped to 30 s..30 d. `--` ends flag parsing, so
`wsc search rg -- --files-with-matches` keeps the flag-shaped token as query text, while the same
spelling before the query is still a usage error. `--fresh`
restricts the answer to the freshness rows (Google News, BBC, SearXNG news), sorted by publication
date; it is its own source set, so `--source` beside it is a usage error. `--since YYYY-MM-DD` is a
floor for `--fresh`. `--json` prints the same rows as objects, one space of indent, keys in
insertion order.

`--verify` reads the top pages of the answer after the draw, never instead of it. It works on any
source that returns urls: 3 pages by default, `--verify-top N` for 1 to 5, one page per host,
fetched in parallel with a 4 s budget and at most 512 KB of each page, behind a loopback and
private-IP guard and `max_redirects(0)`. A row gains a `passage` field only when its page yields
better evidence than the search snippet: up to two non-overlapping 280-character MMR passages,
capped at 620 characters in JSON and printed after the snippet as a `> ` line on the text path.
The snippet itself is never overwritten by a weaker passage; abstracts (`man`, `rfc`, `arxiv`),
binary urls (`.pdf` and the like) and pages behind a 403, 429 or timeout keep their row exactly as
it was. `passage` is omitted when `--verify` is off. It runs after the cache, so a plain run stays
untouched and a cached answer can still be upgraded.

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
`$XDG_CACHE_HOME/web/last-live` and category-lifetime FNV-1a hashed cache files (news 5 minutes,
web 20 minutes, docs 1 day, man/rfc 7 days; no query text in filenames or bodies) in
`$XDG_CACHE_HOME/web/cache/`. `--no-cache` or `WSC_NO_CACHE=1` skips the cache.
This is not anonymity: your IP talks to whichever upstream engines are enabled, and a local proxy
does not change that. Send generic technical terms and keep private context out of a query.

## Behaviour, with the reason

The row shape is the contract. Where a choice looks odd, it is load-bearing: changing it would move
the output, not improve it.

- **`web` order.** SearXNG first (+ narrow intent source in parallel); on thin answers, Mwmbl,
  Purili, DDG lite, DDG html, then Bing, merged and ranked. A flag-shaped query adds a parallel
  `man` lane and, when a manpage hits, does not wait for the slow scraper fallbacks.
- **CLI-shaped queries.** `TokenClass` and `cli_shape` keep short command tokens (`rg`, `df`, `du`,
  `ssh`) when the query also carries a flag, instead of treating the command word as noise.
- **Natural questions.** An answer-shape bonus (`0..=3`, temporal, monetary, count and Unicode
  proper-noun title shapes), a crossword URL echo penalty, and a deterministic second query angle
  for questions of 26 words or more or with two clauses (abbreviation and colon safe).
- **`--verify` is additive.** It runs after the draw and after any cache write; a page that fails
  to load leaves its row intact, and a row that already answered keeps rank 1 without positive page
  evidence against it.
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
cargo test              # 266 tests: 214 lib + 16 bin + 36 integration/fixtures (offline)
wsc --self-test         # 78 checks, compiled in, so a built binary proves itself
```

Fixtures live in `tests/fixtures/` and are the payload shapes the live endpoints returned.
`src/selftest.rs` embeds them with `include_str!`; `tests/fixtures_test.rs` reads them from disk, so
a fixture cannot drift into passing only one of the two paths.

The eval is a release-time measurement, not a gate. On 2026-12-10 (cold `--no-cache`), the 40-query
v1 suite measured 32/40 hit at 3 (80.0 %), 28/40 rank 1 (70.0 %), 100 % answered, median 1.07 s,
0 % bare roots, 0 % foreign-script noise, and the 30-query v2 suite (Turkish, comparison, research,
debugging) measured 23/30 hit at 3 (76.7 %), 100 % answered, median 1.15 s, 0 % bare roots, 0 %
foreign-script noise. On 2026-12-11 the same short suites measured v1 `Hit@3` `82.5 %` (`+2.5pp`),
v2 `Hit@3` `80.0 %` (`+3.3pp`) and v2 `Rank@1` `60.0 %` (`+3.3pp`), and
`rg --files-with-matches` went from a `40.02 s` miss to a `1.55 s` rank 1. On `SimpleQA Verified`
`dev` (`n=30`), the same-window A/B moved `URL@1` from `33.3 %` to `43.3 %` (`+10.0pp`) and
`URL Recall@10` from `39.2 %` to `41.7 %` (`+2.5pp`); the zero-noise paired A/B with identical
cached search rows moved `AR@1` from `26.7 %` to `36.7 %` and `AR@5` from `50.0 %` to `60.0 %`
under `--verify` for a median `550 ms` and `$0.00 / 1k`. Blind public retrieval results (`SimpleQA
Verified`, `FRAMES`, `OB-Company-News`, `OB-Code-WebSearch`) live in `benchmarks/README.md`; the
published cold held-out tables are the `0.6.0` baseline, and the full 300-query `0.7.0` cold sweep
is appended only after the residential IP cooldown. That is one machine on one day, not a promise.

## Out of scope

`fetch`, `pdf`, `map`, `crawl`. Those verbs read pages rather than find them, and their destination
is Firecrawl Local.

## License

MIT. See [LICENSE](LICENSE).

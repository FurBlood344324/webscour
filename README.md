<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/mark-dark.svg">
    <img src="assets/mark-light.svg" alt="webscour" width="112">
  </picture>
</p>

<p align="center">
  <b>webscour</b><br>
  A keyless web search CLI for agents.<br>
  One query in, numbered rows out. No API key. No account. No log.<br>
  <a href="https://furblood344324.github.io/webscour/">Website &amp; Interactive Benchmarks</a> &middot;
  <a href="benchmarks/README.md">Reproducible Evals</a> &middot;
  <a href="rust/README.md">CLI Reference</a>
</p>

<p align="center">
  <a href="https://crates.io/crates/webscour"><img src="https://img.shields.io/crates/v/webscour?color=black" alt="crates.io"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-black" alt="MIT"></a>
  <img src="https://img.shields.io/badge/rust-1.75%2B-black" alt="Rust 1.75+">
  <img src="https://img.shields.io/badge/platform-linux-black" alt="Linux">
  <img src="https://img.shields.io/badge/dependencies-4-black" alt="Four dependencies">
  <img src="https://img.shields.io/badge/cost-%240.00%20%2F%201k-c4381c" alt="$0.00 per 1,000 queries">
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/agent-demo-dark.gif">
    <img src="assets/agent-demo-light.gif" alt="Animated terminal recording of an agent running wsc search across web and RFC sources" width="840">
  </picture>
</p>

`wsc` (the command the `webscour` crate installs) asks a local SearXNG first, falls back to the
DuckDuckGo and Bing scrapers, and carries one free API for each kind of question: a package, a
paper, a repository, a story, a feed. It is one binary, four crates deep, keyless, and it prints
text sized for a terminal instead of raw HTML.

## Benchmarks (cold `--no-cache`, `$0.00 / 1k`)

Reproducible, LLM-free retrieval evals on frozen blind held-out splits (`seed = 20261209`,
`--limit 10`, `--pace 1.1`, single residential IP over local SearXNG `41017942`). Full tables,
scripts, SHA-256 split manifests, and published commercial API context (including Firecrawl Cloud,
Brave, Exa, Tavily, and Perplexity) live in [`benchmarks/README.md`](benchmarks/README.md) and on
the [interactive site](https://furblood344324.github.io/webscour/#benchmarks).

The held-out table below is the `0.6.0` cold baseline, kept exactly as published. The `0.7.0`
measured deltas follow it and use the protocols named in each table.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="benchmarks/charts/retrieval-overview-dark.svg">
    <img src="benchmarks/charts/retrieval-overview-light.svg" alt="webscour 0.6.0 retrieval quality across SimpleQA Verified, FRAMES, and OB-Company-News" width="860">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="benchmarks/charts/noise-and-cost-dark.svg">
    <img src="benchmarks/charts/noise-and-cost-light.svg" alt="webscour bare-root noise and cost per 1,000 queries vs commercial search APIs including Firecrawl Cloud" width="860">
  </picture>
</p>

| Suite | Split | Metric | `raw-searxng` | `wsc 0.5.0` | **`wsc 0.6.0`** | Bare / Foreign | Cost / 1k |
|---|---|---|---:|---:|---:|---:|---:|
| `SimpleQA Verified` | blind held-out, n=100 | `URL@1 / URL@5 / URL@10` | 46.0 / 73.0 / 79.0% | 23.0 / 62.0 / 75.0% | **57.0 / 80.0 / 84.0%** | **0.0 / 0.0%** | **$0.00** |
| `FRAMES` | blind held-out, n=100 | `URL@1 / URL@5 / URL@10` | 41.0 / 59.0 / 69.0% | 5.0 / 24.0 / 42.0% | **40.0 / 66.0 / 73.0%** | **0.0 / 0.0%** | **$0.00** |
| `OB-Company-News` | public, n=100 | `AR@1 / AR@5 / AR@10` | 33.0 / 78.0 / 90.0% | 55.0 / 78.0 / 89.0% | **47.0 / 80.0 / 92.0%** | **0.0 / 0.0%** | **$0.00** |

*Context:* On OpenBenchmarks' 300-question `OB-Company-News` board (different protocol: LLM
extractor + judge over 10 results), Firecrawl Cloud (`POST /v2/search`) scores `69.7% AR@1` /
`89.0% AR@5` (`91.7%` LLM accuracy) at `$5.00 / 1k` (`2 credits / 10 results` on Standard), Brave
scores `83.0% AR@1` / `95.0% AR@5` at `$5.00 / 1k`, and Exa fast scores `97.3% AR@1` / `100.0% AR@5`
at `$7.00 / 1k`. `wsc 0.6.0` reaches `92.0% AR@10` under stricter exact-substring matching with no
LLM synthesizer and `$0.00` API spend.

### `0.7.0` Measured Deltas

Measured on 2026-12-11 inside one change window, with no held-out inspection. The `0.6.0` cold
held-out table above remains the released baseline; the full 300-query cold held-out sweep for
`0.7.0` will be appended after the residential IP cooldown, and no `0.7.0` held-out number is
claimed before that run exists.

| Internal suite (cold `--no-cache`) | n | `0.6.0` | `0.7.0` | Delta |
|---|---:|---:|---:|---:|
| v1, 3-5 word tech/docs, `Hit@3` | 40 | 80.0% | **82.5%** | `+2.5pp` |
| v2, TR/comparison/research/debugging, `Hit@3` | 30 | 76.7% | **80.0%** | `+3.3pp` |
| v2, `Rank@1` | 30 | 56.7% | **60.0%** | `+3.3pp` |
| `rg --files-with-matches` | 1 | 40.02 s, MISS | **1.55 s, Rank 1** | |

| Same-window A/B, `SimpleQA Verified` dev | `0.6.0` plain | `0.7.0` plain | Delta |
|---|---:|---:|---:|
| `URL@1` (n=30) | 33.3% | **43.3%** | `+10.0pp` |
| `URL Recall@10` (n=30) | 39.2% | **41.7%** | `+2.5pp` |

| Zero-noise paired A/B, identical cached search rows | `0.7.0` plain | `0.7.0 --verify` | Delta |
|---|---:|---:|---:|
| `AR@1` (n=30) | 26.7% | **36.7%** | `+10.0pp` |
| `AR@5` (n=30) | 50.0% | **60.0%** | `+10.0pp` |
| `AR@10` (n=30) | 63.3% | **66.7%** | `+3.3pp` |
| `URL@1` (n=30) | 63.3% | **66.7%** | `+3.3pp` |
| Median overhead | | **550 ms** | |
| Cost / 1k | **$0.00** | **$0.00** | |

## Install

```bash
cargo install webscour         # the crate is `webscour`, the binary is `wsc`
```

Rust 1.75 or newer. On Arch, a PKGBUILD that builds the published crate is staged in
`packaging/aur/`; it is updated by hand per release and is not submitted to the AUR yet.

SearXNG is optional. Without it the scrapers answer, which from a residential IP mostly means
CAPTCHA; for the meta-search results, run one on loopback at `127.0.0.1:8888` or point
`WEBSEARCH_SEARXNG` at the instance you have. No system binary is required: no render engine, no
document converter, no package manager.

[`rust/README.md`](rust/README.md) has the flags, the source table and the behaviour in full.

## Check the install

```bash
wsc --version
wsc --self-test        # 78 offline checks, compiled into the binary
```

`--self-test` parses the bundled fixtures with the same code the live path uses, so a built binary
proves itself without a network call.

## Usage

```
wsc search "<query>" [--source SRC] [--limit N] [--category C] [--broad] [--deep]
                     [--verify [--verify-top N]] [--cache-ttl SECS] [--no-cache]
                     [--fresh [--since D]] [--json]
```

```bash
wsc search "ureq rust http client" --limit 3
```

```
1. Unsafe at Any Speed: Tradeoffs and values in the Rust ecosystem - https://bitbashing.io/rust-http.html  [rawweb]
2. GitHub - seanmonstar/reqwest: An easy and powerful Rust HTTP Client - https://github.com/seanmonstar/reqwest  [mwmbl]
3. Dragons' Den - Wikipedia - https://en.wikipedia.org/wiki/Dragons%27_Den  [bing]
```

Each row names the engines that produced it, so a result from one weak upstream is visible as such.
`--limit` clamps to 1..30, default 8. `--json` prints the same rows as objects, `indent=1`, keys in
insertion order.

`--verify` is a second stage over the same rows: it fetches the top 3 pages in parallel (1..=5
with `--verify-top N`), 512 KB and 4 s each, and adds a `passage` field of up to two
non-overlapping 280-character quotations, capped at 620 characters, when a page yields better
evidence than the search snippet. The key is absent when the flag is off, an existing snippet is
never overwritten by a weaker passage, and a page behind a 403, 429 or timeout leaves its row
exactly as it was. `--cache-ttl SECS` (or `WSC_CACHE_TTL`) overrides the category cache lifetime,
clamped to 30 s..30 d. `--` ends flag parsing, so a flag-shaped token after the query is kept as
query text.

`--fresh` restricts the answer to the freshness rows (Google News, BBC, SearXNG news), sorted by
publication date; it is its own source set, so `--source` beside it is a usage error. `--since
YYYY-MM-DD` is a floor for `--fresh`.

## Exit codes

`0` the question was answered. `1` `wsc` with no verb: the usage text, on stdout. `2` a usage error
(unknown flag or source, bad `--since`, a category outside `web`) or no answer. Output is the
answer: stderr carries failures only, and a non-zero exit is a real failure, never an empty result.

## Sources

| `--source` | Service | Notes |
|---|---|---|
| `web` (default) | local SearXNG (+ narrow intent source), then Mwmbl, Purili, DDG lite/html, Bing | each row tagged `[yahoo,naver web]`; relaxed retry on flag queries; parallel `man` lane fused by reciprocal rank on CLI-shaped queries; `--broad` fuses GitHub + 1 source; `--deep` fuses 2-3 query angles by reciprocal rank; thin answers merge fallbacks |
| `research` | parallel fusion: `arxiv`, `openalex`, `crossref`, `github` repos | zero-credit paper + code search; collapses arXiv versions and DOIs with merged provenance |
| `code` | parallel fusion: `github` repos, `so`, `hn` | zero-credit developer bundle; fails open per source |
| `github` | api.github.com repositories and issues | unauthenticated, 10 requests/min, remaining budget printed |
| `so` | Stack Exchange API, `site=stackoverflow` | answered/open, tags |
| `hn` | hn.algolia.com | story points, comment counts |
| `arxiv` | export.arxiv.org Atom | title, id URL, abstract |
| `discourse:<base>` | `<base>/search.json` | e.g. `discourse:https://forums.developer.nvidia.com` |
| `rss:<feed-url>` | any RSS or Atom feed | title, link, date |
| `mdn`, `archwiki`, `hf` | specialist docs & model indexes | MDN Web Docs, ArchWiki MediaWiki search, HuggingFace Hub models |
| `man`, `rfc` | Linux manpages and internet standards | Mankier manpage index (`name(section)`), IETF Datatracker RFC title and abstract |
| `wikipedia` | the MediaWiki API | plain text extract; asked in parallel for narrow factual natural questions |
| `wikidata` | Wikimedia `wbsearchentities` | entity lookup for `who is` and `what is`; question scaffolding removed first, item URLs normalized to HTTPS |
| `openalex`, `crossref`, `arxiv-api`, `europepmc`, `pubmed` | scholarly metadata | title, DOI or id, abstract |
| `pypi`, `npm`, `crates` | package registries | name, version, summary |
| `devto` | dev.to | tags, reactions |
| `wayback` | the Wayback Machine | the closest capture |
| `googlenews`, `bbc` | news feeds | publication date |

A source is a parser and one request in the same place. `--category` (`general`, `it`, `science`,
`news`, `images`, `files`, `social`) means `--source web` only, because a scraper cannot be asked
for a category. `--broad` widens `--source web` with GitHub repositories plus one specialist or HN
source in parallel; `--deep` asks the same question from two or three angles and fuses the draws
by reciprocal rank. `--no-cache` (or `WSC_NO_CACHE=1`) bypasses the category-lifetime hashed local
answer cache (news 5 minutes, web 20 minutes, stable docs 1 day, manuals and RFCs 7 days).

## Privacy

Only the query leaves the machine, to whichever engine or API answers it. No key, no account, no
cookie, no telemetry, no log file: the tool writes only its one-second pacing stamp in
`$XDG_CACHE_HOME/web/last-live` and category-lifetime FNV-1a hashed cache files (news 5 minutes,
web 20 minutes, docs 1 day, man/rfc 7 days; no raw query text in filenames or JSON bodies) in
`$XDG_CACHE_HOME/web/cache/`. `--no-cache` or `WSC_NO_CACHE=1` skips the cache completely.

This is not anonymity. Your IP talks to whichever upstream engines are enabled; a local proxy does
not change that. Send generic technical terms and keep private context out of a query.

## How it differs from Firecrawl Cloud, and from an MCP server

Firecrawl Cloud is a hosted, credit-metered service (`$5.00 / 1k` searches at 2 credits per 10
results on Standard) for crawl jobs, JS rendering farms, structured extraction, and API-keyed
search. `webscour` is the opposite shape: a local binary for one query, with no account, no
credits and no state, and it tells you which engine answered instead of hiding the plumbing. An MCP
server is a transport: it puts a tool behind a protocol, and then something still has to be
installed, run and authenticated. `wsc` is a plain executable that an agent, a shell script or a
human calls the same way, so no server has to be running for it to work. The page verbs (`fetch`,
`pdf`, `map`, `crawl`) are not here; they live in Firecrawl Local.

## Limitations

- **The scrapers degrade on residential IPs.** Measured on 2026-11-13 with 30 generic queries, per
  engine; a meta-search needs coverage (how often an engine helps) and precision (share of its rows
  that are on topic), kept means coverage >= 10 % and precision >= 60 %:

| engine | cover | prec | rows | | engine | cover | prec | rows |
|---|---|---|---|---|---|---|---|---|
| naver | 90.0 % | 80.1 % | 403 | | wikibooks | 20.0 % | 93.8 % | 16 |
| abcnyheter | 70.0 % | 95.3 % | 214 | | wiby | 13.3 % | 42.9 % | 21 (dropped) |
| rawweb | 53.3 % | 98.8 % | 82 | | wikiversity, wikiquote | <=6.7 % | 100 % | 1-2 (dropped) |
| bing | 36.7 % | 60.0 % | 180 | | encyclosearch, wikisource | 3.3 % | 50 % | 2-14 (dropped) |
| yacy | 30.0 % | 96.7 % | 90 | | brave | 0 % this pass | n/a | kept by name |

  duckduckgo, google, mojeek, qwant, startpage, searchmysite and yandex answered CAPTCHA, "access
  denied" or a parsing error from a residential IP and are not in the set. Median merged query 5.0 s.
  Kept: naver, abcnyheter, rawweb, bing, yacy, wikibooks, brave. The table is one machine on one
  day, not a promise.
- **Snippets are quotes from a scraped page.** Open the URL before relying on a claim, and treat a
  row whose title and url lack every query term as drift, which the tool drops.
- **GitHub is unauthenticated**: 10 requests/min per IP, and `--source github` makes two calls.
- **A local SearXNG is the difference between a good `web` answer and a CAPTCHA.** The crate does
  not install one; `WEBSEARCH_SEARXNG` points it at any instance you already run.

## Development

```bash
cd rust
cargo test --release              # 266 tests: pure parsers, ranking, fusion plus fixtures, offline
cargo clippy --release --all-targets -- -D warnings
./target/release/wsc --self-test  # 78 checks, compiled in
```

The eval is a release-time measurement, not a gate: 40 labelled queries (v1) + 30 labelled queries
(v2: Turkish, comparison, research, debugging) + blind public Hugging Face splits.
`rust/REPORT.md` holds the evidence and the decisions behind the dependency choices.

## Star History

<a href="https://www.star-history.com/#FurBlood344324/webscour&Date">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=FurBlood344324/webscour&type=Date&theme=dark" />
    <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/svg?repos=FurBlood344324/webscour&type=Date" />
    <img alt="Star History Chart" src="https://api.star-history.com/svg?repos=FurBlood344324/webscour&type=Date" width="800" />
  </picture>
</a>

## License

MIT. See [LICENSE](LICENSE).

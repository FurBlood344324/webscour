# Changelog

## 0.7.0 - 2026-12-11

Verified passages, a category-lifetime answer cache, CLI-shaped query routing, natural-question answer-shape scoring, and a Wikidata entity source, over the same four direct dependencies and output contract.

### Added

- `--verify` and `--verify-top N` (`1..=5`, default `3`): after the answer, the top pages are fetched in parallel by pure-Rust code (`ureq` + `scraper`), with a 512 KB read cap, a 4 s per-page timeout, a loopback/private-IP SSRF guard and `max_redirects(0)`. A verified row gains a dedicated optional `passage` field: up to two non-overlapping 280-character MMR passages, capped at 620 characters in JSON and printed as a `> ` line on the text path. A passage never overwrites a substantive search snippet, and the field is omitted entirely when `--verify` is off. Title-aware predicate weighting, Wikipedia/article chrome stripping and positive-evidence rank-1 protection keep an unrelated page from displacing a row that already answers.
- `--cache-ttl SECS` and `WSC_CACHE_TTL` overrides for the answer cache, clamped to `30 s..30 d` in both directions.
- Category-lifetime cache table: `news`, `googlenews` and `bbc` live 5 minutes (300 s); `web` lives 20 minutes (1200 s); stable docs, wiki, arXiv, packages and scholarly sources live 1 day (86400 s); `man`, `rfc`, `archwiki` and `mdn` live 7 days (604800 s).
- `--source wikidata`, the 20th keyless API source: Wikimedia `wbsearchentities` resolves a name to its entity with the question scaffolding removed first, and item URLs are normalized to HTTPS.
- Narrow factual `wikipedia` auto-parallel intent: only on non-CLI natural questions that carry factual markers, and only behind the existing four specialists (`arxiv`, `mdn`, `archwiki`, `rfc`) in the intent table, so a Wikipedia extract is asked for beside SearXNG instead of after it.
- Natural-question IR: `answer_shape_bonus` (`0..=3`, applied to natural questions only: temporal, monetary and count shapes plus a Unicode proper-noun title match), a crossword/wordplay URL echo penalty, and a deterministic auto two-angle RRF for natural questions of 26 words or more or with two clauses (abbreviation and colon safe).
- `benchmarks/run_public_bench.py` gains a `wsc-verify` backend that passes `--verify`, and reads a row's `passage` into the record's `content` field.

### Changed

- CLI-shaped query handling uses `TokenClass` plus `cli_shape`, so short command tokens (`rg`, `df`, `du`, `ssh`) survive on flag-shaped queries; the `man` lane runs in parallel and is fused by RRF, slow scraper fallbacks are skipped when `man` hits, and multi-word `--flag` text after the query is accepted as query text.
- `--` now ends flag parsing: `wsc search rg -- --files-with-matches` keeps the flag-shaped token, while the same spelling before the query remains a usage error.
- The answer cache moves to `KEY_EPOCH = "2"`, so rows produced by an older ranking or parsing shape are never served by a new binary.
- Wikimedia and archive requests send the honest tool user agent `webscour/0.7 (+https://github.com/FurBlood344324/webscour)` instead of the browser-shaped one, which avoids the archive's and Wikimedia's 429 responses.

### Fixed

- Removed the `eval = relaxed` raw-draw filtering bug that could drop a fallback row after the relaxed query rewrite.
- Fixed `named_draw("so")` so the Stack Overflow draw is named and fused like the other bundle sources.
- A backwards clock no longer keeps or drops a cache entry on the wrong side of its lifetime; the bounded 512-entry sweep (sampled on roughly 1 in 64 writes, with a 30 s mtime safety guard) collects dead files without a directory walk on the read path.

### Measured

- Internal short-query suites (cold `--no-cache`, 2026-12-11): v1 (`n=40`, 3-5 word tech/docs) `Hit@3` `80.0% -> 82.5%` (`+2.5pp`); v2 (`n=30`, Turkish/comparison/research/debugging) `Hit@3` `76.7% -> 80.0%` (`+3.3pp`) and `Rank@1` `56.7% -> 60.0%` (`+3.3pp`); `rg --files-with-matches` latency `40.02 s MISS -> 1.55 s Rank 1`.
- Same-window A/B on `SimpleQA Verified` `dev` (`n=30`, `0.6.0` vs `0.7.0` plain): `URL@1` `+10.0pp` (`33.3% -> 43.3%`), `URL Recall@10` `+2.5pp` (`39.2% -> 41.7%`).
- Zero-noise paired A/B on `SimpleQA Verified` `dev` (`n=30`, `0.7.0` plain vs `0.7.0 --verify`, identical cached search rows): `AR@1` `+10.0pp` (`26.7% -> 36.7%`), `AR@5` `+10.0pp` (`50.0% -> 60.0%`), `AR@10` `+3.3pp` (`63.3% -> 66.7%`), `URL@1` `+3.3pp` (`63.3% -> 66.7%`), median overhead `550 ms`, `$0.00 / 1k`.
- The cold blind held-out tables published for `0.6.0` remain the released baseline. A full 300-query cold held-out sweep for `0.7.0` is not claimed here; it will be appended after the residential IP cooldown.
- Offline suite: `266` Cargo tests (`214` lib + `16` bin + `36` integration/fixtures), `78` compiled-in `--self-test` checks (`pass=78 fail=0`), clippy clean (`-D warnings`), 4 direct dependencies unchanged, MSRV `1.75`.

## 0.6.0 - 2026-12-10

General natural-language IR ranking (`QuestionBand::Short | Medium | Long`), Latin diacritic folding, SERP-echo demotion, blind public retrieval benchmarks, benchmark chart generator, and the GitHub Pages documentation site, over the same four direct dependencies and output contract.

### Added

- `QuestionBand::{Short, Medium, Long}` in `rust/src/util.rs`: keeps short/keyword queries identical to `0.5.0`, while applying calibrated saturation caps (`4/3` for medium 5-7 content-term questions, `2/2` for long 8+ content-term questions), upstream SearXNG consensus rank priors, snippet-aware `on_topic` filtering, and multi-hop host diversity (`4` per host on long questions).
- Closed-class English stopword filter (`CONTENT_STOPWORDS`, `content_terms`) layered on top of unchanged `query_terms`, preventing function words from inflating verbose pages over concise entity/documentation pages.
- `fold_latin_diacritics`: folds Latin diacritics and strips Unicode combining marks (handling Turkish uppercase `İ` and NFD-decomposed characters cleanly) inside `coverage`, `on_topic`, `related`, and `phrase_bonus`, while leaving `script_mismatch` raw.
- `serp_echo_penalty` (`-4`): demotes mirrored `"Search results for ..."` / `"Results for ..."` SERP echo pages.
- Public retrieval benchmark results (`benchmarks/results/v0.6.0-summary.json`), SVG/PNG chart renderer (`benchmarks/render_charts.py`), animated agent demo GIF renderer (`assets/render_demo_gif.py`), and the static GitHub Pages monograph (`docs/`).

### Changed

- `merge_bundle` (`--source research` and `--source code`) now routes through `util::rank_with(..., |_| 0)` so static source-array ordering never receives an artificial upstream rank prior.
- `benchmarks/integrations/youdotcom_webscour_sampler.py` resolves `wsc` lazily at query time so registering `WebscourSampler` in CI without `wsc` on `PATH` does not fail at import time.
- Blind held-out retrieval (`--no-cache`, `--limit 10`, `--pace 1.1`, `$0.00 / 1k`):
  - `SimpleQA Verified` (100q held-out): `URL@1` `23.0% -> 57.0%` (`+11.0pp` vs `raw-searxng`), `URL@5` `62.0% -> 80.0%` (`+7.0pp`), `URL@10` `75.0% -> 84.0%`, `0.0%` bare/foreign.
  - `FRAMES` (100q held-out): `URL@1` `5.0% -> 40.0%` (`8x`), `URL@5` `24.0% -> 66.0%` (`+7.0pp` vs `raw-searxng`), `URL@10` `42.0% -> 73.0%`, `0.0%` bare/foreign.
  - `OB-Company-News` (100q public): `AR@1` `47.0%` (`+14.0pp` vs `raw-searxng`), `AR@5` `80.0%`, `AR@10` `92.0%`, `0.0%` bare/foreign.
  - Offline checks grow to `215` Cargo tests and `72` compiled-in `--self-test` checks.

## 0.5.0 - 2026-12-09

Clone collapse v2, coverage-gated multi-engine consensus, plain-English mirror demotion, `--source man` and `--source rfc`, and `--deep` multi-angle reciprocal rank fusion over the same four dependencies and output contract.

### Added

- Two keyless JSON sources: `--source man` (Mankier manpage index, title `name(section)` plus the
  one-line description, strict `http://`/`https://` URL check, retried once with the command word
  when a flag-heavy question finds no page) and `--source rfc` (IETF Datatracker: `name=rfcNNNN`
  when the question names a number including `rfc9438`, `rfc 9438` or `rfc-9438`, the most
  distinctive title term otherwise). `API_SOURCES` grows from 17 to 19.
- `--deep` on `--source web`: the question is decomposed into two or three angles (a comparison
  split, the relaxed flag spelling, the longest terms of a long question, a documentation angle
  for a short one; Unicode/Turkish safe), each angle runs the full web chain in its own thread,
  and the draws are fused by reciprocal rank (k = 60) summed across collapsed clone families
  (with per-draw deduplication) before the hybrid score. Refused with exit 2 beside `--fresh`,
  `--category` or `--broad`.
- `rfc` in the intent table: a query naming `rfc`, `ietf`, `quic`, `bgp`, `tls`, `http2`, `http3`
  or `tcp` asks the Datatracker in parallel with SearXNG.
- Multi-engine consensus bonus in `row_score`: `+1` for 2 distinct non-empty engines and `+2` for
  3+, gated on deep URLs with no script mismatch and at least one strong term hit (leaving
  `rank_score` 3/1/2 weights untouched).
- Plain-English foreign-mirror demotion (`-2` in `row_score`): demotes non-English doc mirrors
  (leading mirror locale on doc hosts/paths or non-English ccTLD on doc hosts) only when the query
  is plain ASCII English with no language word; 100% inert on Turkish diacritics and non-Latin
  queries.

### Changed

- Clone Collapse v2 and URL canonicalization: folds trailing `/index.html`, `/index.htm` and
  `/index.php`, lowercases path keys, handles doc roots (`doc`, `docs`, `pandas-docs`, `devdocs`,
  `projects/<name>`), interior versions and `<version>/<locale>` paths, orders version bands
  (`stable`/`latest`/`current` > unversioned > numbered including `N.M.x` > `master`/`main`/
  `dev`/`devdocs`/`next`/`nightly`), collapses `docs.rs` crate roots, and scopes cross-host
  `docs.` folding to versioned or doc-rooted pages so `docs.github.com/` and `github.com/` stay
  separate.
- arXiv is asked the query with its meta words (`paper`, `arxiv`, `preprint`, `study`,
  `original`, `pdf`) removed, in both the intent path and `--source research`, so a sentence like
  "lora low-rank adaptation original paper" no longer searches for "original" in an abstract.
- The keyless fallbacks are asked the relaxed query and validated against it, so a flag-heavy
  question (`rg --files-with-matches`) no longer discards every fallback row under the raw term.
- The answer cache key carries the route: normal, broad and deep answers never share a file.
- `util::pace` holds a process-wide mutex around its stamp, so parallel `--deep` angles still keep
  one live upstream query per second.

### Measured

- 40 labelled queries (v1 suite, cold `--no-cache`, 2026-12-09): 31/40 hit at 3 (77.5 %), 26/40
  rank 1 (65.0 %), 40/40 answered (100 %), median 1.28 s, 0/120 bare-root rows (0 %), 0/120
  foreign-script rows (0 %), 2.40 average distinct hosts in top 3.
- 30 labelled queries (v2 suite: Turkish, comparison, research, debugging; cold `--no-cache`,
  2026-12-09): 23/30 hit at 3 (76.7 %), 19/30 rank 1 (63.3 %), 30/30 answered (100 %), 0 %
  bare-root, 0 % foreign-script; Turkish 10/10 (8 rank 1), comparison 8/8 (7 rank 1), debugging
  3/6 (`rg --files-with-matches` and `tcp cubic rfc` at rank 1).
- Offline suite: 141 lib + 12 bin + 29 fixture tests (182 total), 63 compiled-in `--self-test`
  checks, clippy clean (`-D warnings`), 4 direct dependencies unchanged.

## 0.4.0 - 2026-12-09

Higher local index coverage, faster warm responses, and specialist zero-credit sources over the
same four dependencies and output contract.

### Added

- Local 20-minute hashed answer cache (`$XDG_CACHE_HOME/web/cache/`, `WSC_CACHE_DIR` overrides):
  FNV-1a hashed filenames and query-free JSON bodies, depth-gated serving, lazy expiry cleanup,
  atomic temp+rename writes, fail-open I/O, and `--no-cache` / `WSC_NO_CACHE=1` bypass.
- Three keyless specialist JSON sources: `--source mdn` (MDN Web Docs), `--source archwiki`
  (ArchWiki MediaWiki search), and `--source hf` (HuggingFace Hub models). `API_SOURCES` grows
  from 14 to 17.
- Keyless JSON web indexes (`mwmbl`, `purili`) added to the front of the web fallback chain
  (`mwmbl -> purili -> ddg-lite -> ddg-html -> bing`), paced and drift-filtered before HTML
  scrapers.
- `--broad` opt-in web mode (`--source web` only): fuses SearXNG with GitHub repositories plus one
  intent-matched specialist or Hacker News in parallel (`std::thread::scope`), spending at most one
  GitHub search on cache misses and never replaying stale rate-limit footers on cache hits.
- Narrow whole-word intent augmentation on plain `--source web`: automatically queries `arxiv`,
  `mdn`, or `archwiki` in parallel with SearXNG on unambiguous domain words without spending GitHub
  quota.

### Changed

- Query relaxation on SearXNG draw 2: when the first draw is short or off-topic, draw 2 strips
  operator punctuation (`:`, `;`, `"`, `(`, `)`) and leading flag hyphens (`-euo`,
  `--files-with-matches`) while preserving internal hyphens, merges both draws, and validates
  against the relaxed query so valid unflagged pages are kept.

### Measured

- 40 labelled queries, hit at 3, cold (`--no-cache`, 2026-12-09) against the Wave 3 SearXNG set
  (10 general engines including zero-patch `naver web` xpath, `purili`, and `duckduckgo`):
  32/40 (80 %), 40/40 answered (100 %), 0/120 bare-root rows (0 %), 0/120 foreign-script rows
  (0 %), 2.38 average distinct hosts in top 3, 4.05 average distinct engines confirming top 3;
  warm cache repeat latency ~2 ms.
- Offline suite: 106 lib + 11 bin + 24 fixture tests (141 total), 55 compiled-in `--self-test`
  checks, clippy clean (`-D warnings`), 4 direct dependencies unchanged.

## 0.3.0 - 2026-12-09

Search coverage, noise suppression, and zero-credit parallel multi-source fusion over the same
four dependencies and output contract.

### Added

- `--source research`: parallel zero-credit fusion across `arxiv`, `openalex`, `crossref` and
  `github` repositories via `std::thread::scope`, with arXiv version/route (`/abs/`, `/pdf/`,
  `/html/`, `10.48550/arXiv.*`) and DOI (`doi.org` / `dx.doi.org`) deduplication and provenance
  union (`[arxiv,openalex,crossref]`).
- `--source code`: parallel zero-credit fusion across `github` repositories, `so` and `hn`,
  ranked by the same coverage and host-diversity pass. Both bundles fail open per source.

### Changed

- Ranking upgraded to an additive hybrid score: lexical term coverage (`2 * strong + weak`,
  single-pass deduplicated query terms keeping 3-char technical tokens like `aws`, `sql`, `c++`,
  with 5-char stem matching for 6+ char words), coverage-gated documentation evidence (single-term
  matches capped so a homepage or install page never outranks the topic page), exact project-host
  signal (`sqlite.org`, `docs.docker.com`, `git-scm.com` over SEO compound domains), capped phrase
  tiebreak, and comparison-intent damping preserved.
- URL canonicalization and dedupe: normalizes scheme, `www.`, default ports, tracking parameters
  (`utm_*`, `fbclid`, `gclid`, `mc_*`, `ref_src`), scroll-to-text `#:~:text=` tails, and Stack
  Exchange `/questions/<id>` vs `/q/<id>` links while keeping normal `#anchor` fragments in output
  URLs; surviving rows keep the union of `engines` provenance.
- Version and locale documentation clones (`/en/6.1/`, `/en/6.0/`, `/ko/6.1/`) collapse to the
  query-matching locale and newest version while keeping root-level numbered pages distinct.
- Bare-root homepage suppression and Latin-vs-non-Latin script mismatch demotion (inert on Turkish
  diacritics and non-Latin queries), plus per-host diversity (`DIVERSITY_PER_HOST = 2`) in the
  primary tier.
- Thin SearXNG answers (fewer than `limit.min(3)` rows or clean rows) now merge the scraper
  fallback draw (`merge_draws` + `refine`) instead of discarding SearXNG rows.

### Measured

- 40 labelled queries, hit at 3, against the cleaned local SearXNG set (2026-12-09): 32/40 (80 %),
  40/40 answered (100 %), median 0.73 s, 0/120 bare-root rows (0 %), 0/120 foreign-script rows
  (0 %), 2.27 average distinct hosts in top 3.
- Offline suite: 85 lib + 9 bin + 22 fixture tests (116 total), 47 compiled-in `--self-test`
  checks, clippy clean (`-D warnings`).

## 0.2.1 - 2026-11-20

Search quality over the same contract: no flag, format or exit code changed.

### Changed

- The web draw is re-ranked by documentation evidence before truncation: a docs host is the
  strongest signal, a documentation path is a weak one, and a query term that begins a host
  label is a medium one. Engine counts are never a score; they were measured harmful.
- On comparison and opinion questions (13 whole-word markers, `vs` and `why` among them) the
  evidence score changes sign, so a one-sided page is counter-evidence and stops burying the
  pages that answer the question. Inert on every query without a marker.
- The two SearXNG draws are merged and deduped instead of the longer one discarding the other,
  so a rotating answer can no longer lose rows.
- Scraped draws are accepted row by row, the scraper fallback triggers on thin answers (fewer
  than three rows) and not only on empty ones, and the scraper path is paced like the rest.
- Hostless urls (a scraped relative link) are dropped.

### Dependencies

- `scraper` 0.29.

### Measured

- 40 queries, hit at 3, one session: 23 before, 33 and 35 after the first change, 32 and 34
  after the damp, no query falling to the change. Diagnostic and documentation queries probed
  live and unchanged.

## 0.2.0 - 2026-11-20

The crate is the project. `webscour` 0.2.0 is a keyless search CLI in one binary: a local SearXNG
first, three scraper fallbacks, and 19 structured sources, over four direct dependencies.

### Added

- `wsc search` with `--source`, `--limit`, `--category`, `--fresh`, `--since` and `--json`.
- The `web` chain: local SearXNG, then DDG lite, DDG html, Bing, with the fallback reported on
  stderr and one `[engine]` tag per row.
- Structured sources: `github`, `so`, `hn`, `arxiv`, `discourse:<base>`, `rss:<feed-url>`,
  `wikipedia`, `openalex`, `crossref`, `arxiv-api`, `europepmc`, `pubmed`, `pypi`, `npm`, `crates`,
  `devto`, `wayback`, `googlenews`, `bbc`.
- `--self-test`: 35 offline checks compiled into the binary, over the captured fixtures.
- `cargo install webscour` as the install path, plus a staged AUR PKGBUILD that builds the
  published crate.

### Changed

- The output shape is fixed: title, url, snippet, engines, published; `--json` uses one space of
  indent, insertion order, non-ASCII left as UTF-8.
- Exit codes are the contract: `0` answered, `1` help with no verb, `2` usage error or no answer.

### Removed

- The pre-0.2 tree: the earlier tool, its packaging, its docs, its tests and its CI. The repository
  now carries the crate, the AUR packaging and the license. Earlier notes are in git history.

# Changelog

## Unreleased

### Added

- Two keyless JSON sources: `--source man` (Mankier manpage index, title `name(section)` plus the
  one-line description, retried once with the command word when a flag-heavy question finds no
  page) and `--source rfc` (IETF Datatracker: `name=rfcNNNN` when the question names a number,
  the most distinctive title term otherwise). `API_SOURCES` grows from 17 to 19.
- `--deep` on `--source web`: the question is decomposed into two or three angles (a comparison
  split, the relaxed flag spelling, the longest terms of a long question, a documentation angle
  for a short one), each angle runs the full web chain in its own thread, and the draws are fused
  by reciprocal rank (k = 60) before the clone collapse and the hybrid score. Refused with exit 2
  beside `--fresh`, `--category` or `--broad`.
- `rfc` in the intent table: a query naming `rfc`, `ietf`, `quic`, `bgp`, `tls`, `http2`, `http3`
  or `tcp` asks the Datatracker in parallel with SearXNG.

### Changed

- arXiv is asked the query with its meta words (`paper`, `arxiv`, `preprint`, `study`,
  `original`, `pdf`) removed, in the intent path and in `--source research`, so a sentence like
  "lora low-rank adaptation original paper" no longer searches for "original" in an abstract.
- The keyless fallbacks are asked the relaxed query and validated against it, so a flag-heavy
  question (`rg --files-with-matches`) no longer discards every fallback row under the raw term.
- The answer cache key carries the route: normal, broad and deep answers never share a file.
- `util::pace` holds a lock around its stamp, so the parallel `--deep` angles still keep one live
  upstream query per second.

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

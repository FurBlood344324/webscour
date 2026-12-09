# Changelog

## Unreleased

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

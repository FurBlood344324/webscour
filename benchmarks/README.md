# Public Retrieval Benchmarks

Reproducible, zero-credit, blind retrieval benchmarks for `webscour` (`wsc`) against public,
non-gated Hugging Face datasets, paired with a direct `raw-searxng` baseline so every ranking and
fallback change is measured honestly.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="charts/retrieval-overview-dark.svg">
    <img src="charts/retrieval-overview-light.svg" alt="webscour retrieval quality across SimpleQA Verified, FRAMES, and OB-Company-News" width="100%">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="charts/noise-and-cost-dark.svg">
    <img src="charts/noise-and-cost-light.svg" alt="webscour bare-root noise and cost per 1,000 queries vs commercial APIs including Firecrawl Cloud" width="100%">
  </picture>
</p>

## Benchmaxxing Hygiene

1. **Frozen splits (`seed = 20261209`):** `prepare_splits.py` creates deterministic `dev` (30) and
   `heldout` (100) splits for `google/simpleqa-verified` and `google/frames-benchmark`, plus the
   full public splits of `openbenchmarks/OB-Company-News` (100) and
   `openbenchmarks/OB-Code-WebSearch` (30). SHA-256 digests are pinned in [`manifest.json`](manifest.json).
2. **Blind held-out rule:** Held-out questions are never inspected during feature development or
   scoring-rule changes. Error analysis uses `dev` splits or synthetic unit tests only; held-out
   runs are executed at release time.
3. **Strict, LLM-free retrieval metrics:**
   - **`AR@k` (Answer Recall):** strict word-boundary match of the normalized gold answer (plus
     conservative comma/currency/million equivalents) in the first `k` rows' title + snippet
     (and fetched markdown body for `wsc-read3`). No LLM synthesizer or judge is used, so `AR@k`
     is a conservative lower bound compared to LLM-synthesized end-to-end accuracy.
   - **`URL@k` & `URL Recall@10`:** canonicalized exact URL match against the dataset's gold
     source URLs (`urls` in SimpleQA Verified, `wiki_links` in FRAMES, `source_url` / `docs` in
     OB-Code-WebSearch).
   - **`Bare%` & `Foreign%`:** share of returned rows that are bare domain homepages or
     non-Latin script drift on English queries.
4. **Cold, paced runs:** Every run uses `--no-cache`, `--limit 10`, and `--pace 1.1` on a single
   residential IP over the local SearXNG set (commit `41017942`).

## Results: `webscour 0.6.0` vs `0.5.0` vs `raw-searxng` (2026-12-10)

Machine-readable summaries:
- [`results/v0.6.0-summary.json`](results/v0.6.0-summary.json) (measured on release candidate commit `8f41c3e`)
- [`results/v0.5.0-summary.json`](results/v0.5.0-summary.json)

### 1. `SimpleQA Verified` (100 blind `heldout` queries, factual QA + gold URLs)

| Backend | Answered | AR@1 | AR@5 | AR@10 | URL@1 | URL@5 | URL@10 | URL Recall@10 | Bare% | Foreign% | p50 | Cost / 1k |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `raw-searxng` | 100.0% | 33.0% | 52.0% | 63.0% | 46.0% | 73.0% | 79.0% | 39.42% | 0.8% | 0.6% | 5.00s | $0.00 |
| `wsc 0.5.0` | 100.0% | 24.0% | 45.0% | 54.0% | 23.0% | 62.0% | 75.0% | 37.83% | 0.0% | 0.0% | 5.08s | $0.00 |
| **`wsc 0.6.0`** | **100.0%** | **27.0%** | **46.0%** | **55.0%** | **57.0%** (+11.0 vs raw, +34.0 vs 0.5) | **80.0%** (+7.0 vs raw) | **84.0%** (+5.0 vs raw) | **40.83%** | **0.0%** | **0.0%** | 5.11s | **$0.00** |

### 2. `FRAMES` (100 blind `heldout` queries, multi-hop natural-language questions + gold Wikipedia URLs)

| Backend | Answered | AR@1 | AR@5 | AR@10 | URL@1 | URL@5 | URL@10 | URL Recall@10 | Bare% | Foreign% | p50 | Cost / 1k |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `raw-searxng` | 100.0% | 4.0% | 13.0% | 15.0% | 41.0% | 59.0% | 69.0% | 30.33% | 0.7% | 0.2% | 5.00s | $0.00 |
| `wsc 0.5.0` | 100.0% | 2.0% | 6.0% | 10.0% | 5.0% | 24.0% | 42.0% | 16.07% | 0.0% | 0.0% | 5.35s | $0.00 |
| **`wsc 0.6.0`** | **100.0%** | **3.0%** | **9.0%** | **12.0%** | **40.0%** (8x vs 0.5) | **66.0%** (+7.0 vs raw, +42.0 vs 0.5) | **73.0%** (+4.0 vs raw) | **30.62%** | **0.0%** | **0.0%** | 5.10s | **$0.00** |

### 3. `OB-Company-News` (100 public factual queries, recent company events)

| Backend | Answered | AR@1 | AR@5 | AR@10 | Bare% | Foreign% | p50 | Cost / 1k |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `raw-searxng` | 100.0% | 33.0% | 78.0% | 90.0% | 2.8% | 0.1% | 2.33s | $0.00 |
| `wsc 0.5.0` | 100.0% | 55.0% | 78.0% | 89.0% | 0.0% | 0.0% | 2.36s | $0.00 |
| **`wsc 0.6.0`** | **100.0%** | **47.0%** (+14.0 vs raw) | **80.0%** (+2.0 vs raw) | **92.0%** (+2.0 vs raw) | **0.0%** | **0.0%** | 3.71s | **$0.00** |

*Context vs commercial APIs (different measurement protocol):* On OpenBenchmarks' 300-question
`OB-Company-News` board (which uses an LLM answer extractor + judge over 10 results), commercial
search APIs report:
- **Firecrawl Cloud (`POST /v2/search`, default):** `91.7%` LLM accuracy, `69.7% AR@1`, `89.0% AR@5`, `$5.00 / 1k` (`2 credits / 10 results` on Standard at `$2.50 / 1k` credits).
- **Brave Search (`GET /res/v1/web/search`):** `96.7%` LLM accuracy, `83.0% AR@1`, `95.0% AR@5`, `$5.00 / 1k`.
- **Exa (`POST /search`, type=fast):** `100.0%` LLM accuracy, `97.3% AR@1`, `100.0% AR@5`, `$7.00 / 1k`.

Our `AR@k` above is stricter (exact word-boundary substring in snippets with no LLM extractor), and
`wsc 0.6.0` still reaches **`92.0% AR@10`** and **`80.0% AR@5`** at **`$0.00 / 1k`**. On
third-party `cloro-dev/web-search-api-benchmark` (Haiku reader + grader), Firecrawl Cloud reports
`88.6%` on SimpleQA Verified and `16.1%` on FRAMES. These protocols are not like-for-like; accuracy
is shown for context only while per-query list price is directly comparable.

### 4. `OB-Code-WebSearch` (30 public enterprise API tickets, single-shot retrieval baseline)

Note: OpenBenchmarks runs this suite as a 32-turn coding agent with up to 5 searches per ticket
(reporting 38-77% task completion across commercial APIs). Here we run a single mechanical query
built from the ticket's first sentence to measure zero-agent one-shot retrieval only.

| Backend | Answered | URL@5 | URL@10 | ReqTokens@5 | ReqTokens@10 | Bare% | Foreign% | p50 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `raw-searxng` | 100.0% | 3.33% | 3.33% | 3.33% | 3.33% | 4.33% | 0.33% | 2.56s |
| `wsc 0.5.0` | 100.0% | 6.67% | 6.67% | 3.33% | 3.33% | 0.0% | 0.0% | 3.65s |
| `wsc 0.5.0 (read3)` | 100.0% | 6.67% | 6.67% | 3.33% | 3.33% | 0.0% | 0.0% | 15.09s |
| **`wsc 0.6.0`** | **100.0%** | **0.0%** | **3.33%** | **3.33%** | **3.33%** | **0.33%** | **0.0%** | 5.11s |

## `0.7.0` Measured Deltas (2026-12-11)

The cold blind held-out tables above are the `0.6.0` release baseline and stay exactly as
published. The numbers below are the `0.7.0` deltas, measured inside one change window; none of
them is a held-out result. The full 300-query cold held-out sweep for `0.7.0` is not claimed here
and will be appended, with its own summary JSON, after the residential IP cooldown.

### 1. Internal labelled short-query suites (cold `--no-cache`)

| Suite | n | Metric | `0.6.0` | `0.7.0` | Delta |
|---|---:|---|---:|---:|---:|
| v1, 3-5 word tech/docs | 40 | `Hit@3` | 80.0% | **82.5%** | `+2.5pp` |
| v2, TR/comparison/research/debugging | 30 | `Hit@3` | 76.7% | **80.0%** | `+3.3pp` |
| v2, TR/comparison/research/debugging | 30 | `Rank@1` | 56.7% | **60.0%** | `+3.3pp` |
| `rg --files-with-matches` | 1 | latency / rank | 40.02 s, MISS | **1.55 s, Rank 1** | |

### 2. Same-window A/B: `0.6.0` vs `0.7.0` plain (`SimpleQA Verified` `dev`, n=30)

Both arms ran in the same window on the same residential IP against the same frozen `dev` split,
so the delta is the release, not the day.

| Metric | `0.6.0` plain | `0.7.0` plain | Delta |
|---|---:|---:|---:|
| `URL@1` | 33.3% | **43.3%** | `+10.0pp` |
| `URL Recall@10` | 39.2% | **41.7%** | `+2.5pp` |

### 3. Zero-noise paired A/B: `0.7.0` plain vs `0.7.0 --verify`

Both arms read the identical cached search rows for `SimpleQA Verified` `dev` (n=30), so the only
variable is the verify stage: same queries, same rows, same order before it runs.

| Metric | `0.7.0` plain | `0.7.0 --verify` | Delta |
|---|---:|---:|---:|
| `AR@1` | 26.7% | **36.7%** | `+10.0pp` |
| `AR@5` | 50.0% | **60.0%** | `+10.0pp` |
| `AR@10` | 63.3% | **66.7%** | `+3.3pp` |
| `URL@1` | 63.3% | **66.7%** | `+3.3pp` |
| Median latency overhead | | **550 ms** | |
| Cost / 1k | **$0.00** | **$0.00** | |

The verify stage fetches at most 3 pages by default (1..=5 with `--verify-top N`), one per host,
with a 4 s budget and a 512 KB read cap each, behind a loopback/private-IP guard and
`max_redirects(0)`, so the overhead is bounded by the pages, not by the answer size.

## What Moved from `0.5.0` to `0.6.0` (Zero Held-Out Inspection)

The `0.5.0` baseline exposed general IR weaknesses on long natural-language questions (`SimpleQA`,
`FRAMES`): English function-word pollution in `query_terms`, uncapped lexical scoring letting verbose
pages drown entity pages, discarded upstream SearXNG consensus rank, and `DIVERSITY_PER_HOST = 2`
crowding out multi-hop Wikipedia pages.

`0.6.0` fixes these with general, domain-agnostic IR primitives in `rust/src/util.rs`:
1. **Closed-class English stopword filter (`content_terms`)** on top of unchanged `query_terms`.
2. **Three-band natural-question scoring (`QuestionBand::{Short, Medium, Long}`):** short/keyword
   queries keep exact `0.5.0` scoring; medium (`5..=7` content terms) and long (`8+` content terms)
   questions apply saturation caps (`4/3` and `2/2`), calibrated upstream SearXNG rank priors,
   and multi-hop host diversity (`4` per host on long questions) while guarding multi-source merges
   (`--source research`, `--source code`, `--deep`) from artificial array-order priors.
3. **Latin diacritic folding** (stripping combining marks so Turkish `İ`, macrons, and accents match
   ASCII queries cleanly without affecting `script_mismatch`).
4. **SERP-echo hygiene (`-4`):** demotes mirrored `"Search results for ..."` pages.

On the blind held-out splits (never opened during development), `wsc 0.6.0` jumps from `23% -> 57%`
`URL@1` (`+11.0pp` over `raw-searxng`) and `84% URL@10` on SimpleQA Verified, and from `5% -> 40%`
`URL@1` (`8x`) and `24% -> 66%` `URL@5` (`+7.0pp` over `raw-searxng`) on FRAMES, while keeping
`0.0%` bare-root and `0.0%` foreign-script noise.

## What Moved from `0.6.0` to `0.7.0`

`0.6.0` treated a flag-shaped query as a bag of words and every cached answer as 20-minute truth.
`0.7.0` adds five general mechanisms, none of them suite-specific:
1. **`--verify` passages.** The top pages are fetched in parallel by pure Rust (`ureq` +
   `scraper`) and a row gains a `passage` field of up to two non-overlapping 280-character MMR
   passages (620-character cap in JSON, `> ` line in text) only when the page answers better than
   the search snippet. Title-aware predicate weighting, chrome stripping and positive-evidence
   rank-1 protection keep the pass additive: `AR@1` `+10.0pp`, `AR@5` `+10.0pp`, `URL@1` `+3.3pp`
   on the paired `dev` A/B, for a median `550 ms` and `$0.00 / 1k`.
2. **CLI-shaped routing.** `TokenClass` and `cli_shape` keep short command tokens (`rg`, `df`,
   `du`, `ssh`) on flag-shaped queries, a parallel `man` lane is fused by RRF and suppresses the
   slow scraper fallbacks when it hits, the `eval = relaxed` filtering bug is gone, and `--` ends
   flag parsing. This is what turns `rg --files-with-matches` from a `40.02 s` miss into a
   `1.55 s` rank 1.
3. **Category-lifetime cache.** News lives 5 minutes, the open web 20 minutes, stable docs and
   papers 1 day, manuals and RFCs 7 days; `--cache-ttl` and `WSC_CACHE_TTL` override it inside
   30 s..30 d. `KEY_EPOCH = "2"` retires rows from the old shape, a backwards clock no longer
   expires the wrong side of an entry's lifetime, and a bounded 512-entry sweep runs on roughly
   1 in 64 writes with a 30 s mtime guard.
4. **Wikidata and the factual Wikipedia intent.** `wikidata` is the 20th keyless API source
   (Wikimedia `wbsearchentities`, question scaffolding removed, HTTPS item URLs), and a narrow
   `wikipedia` extract is asked in parallel only for non-CLI natural questions with factual
   markers. Wikimedia and archive calls send the honest `webscour/0.7` user agent to avoid 429s.
5. **Natural-question IR.** `answer_shape_bonus` (`0..=3`: temporal, monetary, count, Unicode
   proper-noun title), a crossword/wordplay URL echo penalty, and a deterministic two-angle RRF
   for questions of 26 words or more or with two clauses (abbreviation and colon safe).

## Reproducing Locally

```bash
pip install datasets
python3 benchmarks/prepare_splits.py
python3 benchmarks/run_public_bench.py \
  --split benchmarks/splits/simpleqa-verified-heldout.jsonl \
  --backend wsc --pace 1.1 --out /tmp/simpleqa-wsc.json

# The verify stage: same runner, same --no-cache rule, passage into --json `content`
python3 benchmarks/run_public_bench.py \
  --split benchmarks/splits/simpleqa-verified-dev.jsonl \
  --backend wsc-verify --pace 1.1 --out /tmp/simpleqa-wsc-verify.json

# Regenerate the SVG + 2x PNG charts
python3 benchmarks/render_charts.py \
  --v05 benchmarks/results/v0.5.0-summary.json \
  --v06 benchmarks/results/v0.6.0-summary.json \
  --out-dir benchmarks/charts --theme both
```

`--backend wsc-verify` passes `--verify` (3 pages by default) and reads each row's `passage` into
the record's `content` field; `--backend wsc-read3` keeps the separate `web search --read 3` path.

## External Framework Integration (`youdotcom-oss/web-search-api-evals`)

[`integrations/youdotcom_webscour_sampler.py`](integrations/youdotcom_webscour_sampler.py) provides
a drop-in `WebscourSampler` (`BaseSDKSampler` subclass, zero extra Python dependencies, keyless,
CI-safe lazy binary resolution) compatible with
[youdotcom-oss/web-search-api-evals](https://github.com/youdotcom-oss/web-search-api-evals)
for end-to-end LLM-synthesized evaluation on SimpleQA, FRAMES, BrowseComp, DeepSearchQA and
FinSearchComp.

```bash
python3 benchmarks/integrations/youdotcom_webscour_sampler.py   # offline self-test
```

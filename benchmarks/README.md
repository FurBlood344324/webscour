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

## Reproducing Locally

```bash
pip install datasets
python3 benchmarks/prepare_splits.py
python3 benchmarks/run_public_bench.py \
  --split benchmarks/splits/simpleqa-verified-heldout.jsonl \
  --backend wsc --pace 1.1 --out /tmp/simpleqa-wsc.json

# Regenerate the SVG + 2x PNG charts
python3 benchmarks/render_charts.py \
  --v05 benchmarks/results/v0.5.0-summary.json \
  --v06 benchmarks/results/v0.6.0-summary.json \
  --out-dir benchmarks/charts --theme both
```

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

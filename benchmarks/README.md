# Public Retrieval Benchmarks

Reproducible, zero-credit, blind retrieval benchmarks for `webscour` (`wsc`) against public,
non-gated Hugging Face datasets, paired with a direct `raw-searxng` baseline so every ranking and
fallback change is measured honestly.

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

## Results: `webscour 0.5.0` (2026-12-10)

Machine-readable summary: [`results/v0.5.0-summary.json`](results/v0.5.0-summary.json).

### 1. `OB-Company-News` (100 public factual queries, recent company events)

| Backend | Answered | AR@1 | AR@5 | AR@10 | Bare% | Foreign% | p50 | Cost / 1k |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `raw-searxng` | 100.0% | 33.0% | 78.0% | 90.0% | 2.8% | 0.1% | 2.33s | $0.00 |
| **`wsc 0.5.0`** | **100.0%** | **55.0%** (+22.0) | **78.0%** | **89.0%** | **0.0%** | **0.0%** | **2.36s** | **$0.00** |

*Context vs commercial APIs (different measurement protocol):* On OpenBenchmarks' 300-question
`OB-Company-News` board (which uses an LLM answer extractor + judge over 10 results), commercial
search APIs report `AR@1` of `77-98%` and `AR@5` of `95-100%` at `$1.50-$7.00 / 1k` queries
(e.g., Brave web search: `83.0% AR@1`, `95.0% AR@5`, `$5.00 / 1k`; Exa fast: `97.3% AR@1`,
`100.0% AR@5`, `$7.00 / 1k`). Our `AR@k` above is stricter (exact substring in snippets without
LLM extraction), and still reaches `89.0% AR@10` at `$0.00 / 1k`.

### 2. `SimpleQA Verified` (100 blind `heldout` queries, factual QA + gold URLs)

| Backend | Answered | AR@1 | AR@5 | AR@10 | URL@1 | URL@5 | URL@10 | URL Recall@10 | Bare% | Foreign% | p50 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `raw-searxng` | 100.0% | 33.0% | 52.0% | 63.0% | 46.0% | 73.0% | 79.0% | 39.42% | 0.8% | 0.6% | 5.00s |
| **`wsc 0.5.0`** | **100.0%** | **24.0%** (-9.0) | **45.0%** (-7.0) | **54.0%** (-9.0) | **23.0%** (-23.0) | **62.0%** (-11.0) | **75.0%** (-4.0) | **37.83%** | **0.0%** | **0.0%** | 5.08s |

### 3. `FRAMES` (100 blind `heldout` queries, multi-hop natural-language questions + gold Wikipedia URLs)

| Backend | Answered | AR@1 | AR@5 | AR@10 | URL@1 | URL@5 | URL@10 | URL Recall@10 | Bare% | Foreign% | p50 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `raw-searxng` | 100.0% | 4.0% | 13.0% | 15.0% | 41.0% | 59.0% | 69.0% | 30.33% | 0.7% | 0.2% | 5.00s |
| **`wsc 0.5.0`** | **100.0%** | **2.0%** (-2.0) | **6.0%** (-7.0) | **10.0%** (-5.0) | **5.0%** (-36.0) | **24.0%** (-35.0) | **42.0%** (-27.0) | **16.07%** | **0.0%** | **0.0%** | 5.35s |

### 4. `OB-Code-WebSearch` (30 public enterprise API tickets, single-shot retrieval baseline)

Note: OpenBenchmarks runs this suite as a 32-turn coding agent with up to 5 searches per ticket
(reporting 38-77% task completion across commercial APIs). Here we run a single mechanical query
built from the ticket's first sentence to measure zero-agent one-shot retrieval only.

| Backend | Answered | URL@5 | URL@10 | ReqTokens@5 | ReqTokens@10 | Bare% | Foreign% | p50 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `raw-searxng` | 100.0% | 3.33% | 3.33% | 3.33% | 3.33% | 4.33% | 0.33% | 2.56s |
| **`wsc 0.5.0`** | **100.0%** | **6.67%** (2x) | **6.67%** | **3.33%** | **3.33%** | **0.0%** | **0.0%** | 3.65s |
| `wsc-read3` | 100.0% | 6.67% | 6.67% | 3.33% | 3.33% | 0.0% | 0.0% | 15.09s |

## Key Findings from the v0.5.0 Baseline

1. **Where `wsc 0.5.0` clearly wins:** On short keyword/factual queries (`OB-Company-News`) and
   technical documentation queries (`OB-Code-WebSearch`, plus our internal v1/v2 suites), `wsc`
   eliminates bare-root and foreign-script noise (`0.0%`) and lifts top-1 answer recall sharply
   (`+22.0pp` on `OB-Company-News`, `2x URL@5` on `OB-Code-WebSearch`).
2. **Real retrieval weakness exposed on long natural-language questions (`SimpleQA`, `FRAMES`):**
   `raw-searxng` already retrieves the gold Wikipedia page at `URL@1 = 41-46%` and
   `URL@5 = 59-73%`, yet `wsc 0.5.0` demotes those rows (`URL@1` drops to `23%` on SimpleQA and
   `5%` on FRAMES). This points directly to general IR flaws in `util.rs` for long natural-language
   questions rather than index coverage:
   - `query_terms` keeps high-frequency 4+ letter English question stopwords (`what`, `which`,
     `where`, `when`, `that`, `with`, `from`, `between`, `before`, `after`, `whose`, `first`, ...),
     letting verbose pages accumulate weak snippet hits over concise entity/Wikipedia pages.
   - `rank` discards upstream SearXNG consensus rank except as a tiebreaker, so noisy lexical counts
     on 25-word questions override strong upstream rank signals.
   - `DIVERSITY_PER_HOST = 2` pushes multi-hop Wikipedia pages (3rd+ Wikipedia result) into the
     overflow tier on multi-entity questions.

Fixing these general IR issues without touching any held-out question is the target for `0.6.0`.

## Reproducing Locally

```bash
pip install datasets
python3 benchmarks/prepare_splits.py
python3 benchmarks/run_public_bench.py \
  --split benchmarks/splits/ob-company-news-full.jsonl \
  --backend wsc --pace 1.1 --out /tmp/ob-news-wsc.json
```

## External Framework Integration (`youdotcom-oss/web-search-api-evals`)

[`integrations/youdotcom_webscour_sampler.py`](integrations/youdotcom_webscour_sampler.py) provides
a drop-in `WebscourSampler` (`BaseSDKSampler` subclass, zero extra Python dependencies, keyless)
compatible with [youdotcom-oss/web-search-api-evals](https://github.com/youdotcom-oss/web-search-api-evals)
for end-to-end LLM-synthesized evaluation on SimpleQA, FRAMES, BrowseComp, DeepSearchQA and
FinSearchComp.

```bash
python3 benchmarks/integrations/youdotcom_webscour_sampler.py   # offline self-test
```

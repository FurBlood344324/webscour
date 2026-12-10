#!/usr/bin/env python3
"""Download and freeze deterministic dev/heldout splits for public search benchmarks.

Benchmarks (all open, non-gated HuggingFace datasets):
- openbenchmarks/OB-Company-News (100 recent factual company questions)
- google/simpleqa-verified (1000 cleaned factual QA with gold URLs -> dev 30, heldout 100)
- google/frames-benchmark (824 multi-hop RAG questions with gold wiki_links -> dev 30, heldout 100)
- openbenchmarks/OB-Code-WebSearch (30 public enterprise API tickets with gold source_url + required tokens)

Benchmaxxing hygiene:
Held-out splits are frozen by SEED and sha256 in manifest.json. Never inspect held-out
questions during feature development or rule tuning; use dev splits for error analysis only.
"""

from __future__ import annotations

import ast
import hashlib
import json
import os
import random
import re
from pathlib import Path
from typing import Any

from datasets import load_dataset

SEED = 20261209
ROOT = Path(__file__).resolve().parent
SPLITS_DIR = ROOT / "splits"


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def parse_simpleqa_urls(raw: str) -> list[str]:
    if not raw:
        return []
    out: list[str] = []
    for part in re.split(r"[\s,]+", raw.strip()):
        cleaned = part.strip("()[]<>\"'.,;")
        if cleaned.startswith(("http://", "https://")) and cleaned not in out:
            out.append(cleaned)
    return out


def parse_frames_urls(row: dict[str, Any]) -> list[str]:
    out: list[str] = []
    raw_list = row.get("wiki_links")
    if isinstance(raw_list, str) and raw_list.strip().startswith("["):
        try:
            parsed = ast.literal_eval(raw_list)
            if isinstance(parsed, list):
                for u in parsed:
                    if isinstance(u, str) and u.startswith(("http://", "https://")) and u not in out:
                        out.append(u.strip())
        except Exception:
            pass
    for i in range(1, 12):
        key = f"wikipedia_link_{i}" if i <= 10 else "wikipedia_link_11+"
        val = row.get(key)
        if isinstance(val, str):
            for part in re.split(r"[\s,]+", val.strip()):
                cleaned = part.strip("()[]<>\"'.,;")
                if cleaned.startswith(("http://", "https://")) and cleaned not in out:
                    out.append(cleaned)
    return out


def write_jsonl(path: Path, rows: list[dict[str, Any]]) -> str:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", encoding="utf-8") as fh:
        for row in rows:
            fh.write(json.dumps(row, ensure_ascii=False) + "\n")
    return sha256_file(path)


def compact_ticket_query(vendor: str, ticket: str) -> str:
    """Pure mechanical query builder for OB-Code-WebSearch (first sentence, max 160 chars)."""
    text = " ".join((ticket or "").split())
    first = re.split(r"(?<=[.!?])\s+", text, maxsplit=1)[0]
    q = f"{vendor} API documentation {first}".strip()
    return q[:160].rstrip()


def main() -> None:
    SPLITS_DIR.mkdir(parents=True, exist_ok=True)
    manifest: dict[str, Any] = {
        "seed": SEED,
        "hygiene": "heldout splits are blind evaluation sets; do not inspect or tune rules on heldout items",
        "benchmarks": {},
    }

    # 1. OB-Company-News (full 100 public questions)
    ob_news = load_dataset("openbenchmarks/OB-Company-News", split="eval")
    news_rows = [
        {
            "id": f"ob-news-{idx:03d}",
            "benchmark": "ob-company-news",
            "query": str(row["question"]).strip(),
            "answer": str(row["answer"]).strip(),
            "gold_urls": [],
            "required_tokens": [],
        }
        for idx, row in enumerate(ob_news)
    ]
    p = SPLITS_DIR / "ob-company-news-full.jsonl"
    manifest["benchmarks"]["ob-company-news"] = {
        "source": "openbenchmarks/OB-Company-News",
        "total": len(news_rows),
        "splits": {"full": {"path": str(p.relative_to(ROOT)), "n": len(news_rows), "sha256": write_jsonl(p, news_rows)}},
    }

    # 2. SimpleQA Verified (1000 -> dev 30, heldout 100)
    sq = load_dataset("google/simpleqa-verified", split="eval")
    sq_idx = list(range(len(sq)))
    random.Random(SEED + 1).shuffle(sq_idx)
    sq_dev_idx = sorted(sq_idx[:30])
    sq_held_idx = sorted(sq_idx[30:130])

    def fmt_sq(indices: list[int]) -> list[dict[str, Any]]:
        out = []
        for idx in indices:
            r = sq[idx]
            out.append({
                "id": f"simpleqa-{int(r['original_index']):04d}",
                "benchmark": "simpleqa-verified",
                "query": str(r["problem"]).strip(),
                "answer": str(r["answer"]).strip(),
                "topic": str(r.get("topic") or ""),
                "answer_type": str(r.get("answer_type") or ""),
                "multi_step": bool(r.get("multi_step")),
                "gold_urls": parse_simpleqa_urls(str(r.get("urls") or "")),
                "required_tokens": [],
            })
        return out

    p_dev = SPLITS_DIR / "simpleqa-verified-dev.jsonl"
    p_held = SPLITS_DIR / "simpleqa-verified-heldout.jsonl"
    dev_rows, held_rows = fmt_sq(sq_dev_idx), fmt_sq(sq_held_idx)
    manifest["benchmarks"]["simpleqa-verified"] = {
        "source": "google/simpleqa-verified",
        "total": len(sq),
        "splits": {
            "dev": {"path": str(p_dev.relative_to(ROOT)), "n": len(dev_rows), "sha256": write_jsonl(p_dev, dev_rows)},
            "heldout": {"path": str(p_held.relative_to(ROOT)), "n": len(held_rows), "sha256": write_jsonl(p_held, held_rows)},
        },
    }

    # 3. FRAMES (824 -> dev 30, heldout 100)
    fr = load_dataset("google/frames-benchmark", split="test")
    fr_idx = list(range(len(fr)))
    random.Random(SEED + 2).shuffle(fr_idx)
    fr_dev_idx = sorted(fr_idx[:30])
    fr_held_idx = sorted(fr_idx[30:130])

    def fmt_fr(indices: list[int]) -> list[dict[str, Any]]:
        out = []
        for idx in indices:
            r = fr[idx]
            out.append({
                "id": f"frames-{idx:04d}",
                "benchmark": "frames",
                "query": str(r["Prompt"]).strip(),
                "answer": str(r["Answer"]).strip(),
                "reasoning_types": str(r.get("reasoning_types") or ""),
                "gold_urls": parse_frames_urls(r),
                "required_tokens": [],
            })
        return out

    p_fdev = SPLITS_DIR / "frames-dev.jsonl"
    p_fheld = SPLITS_DIR / "frames-heldout.jsonl"
    fdev_rows, fheld_rows = fmt_fr(fr_dev_idx), fmt_fr(fr_held_idx)
    manifest["benchmarks"]["frames"] = {
        "source": "google/frames-benchmark",
        "total": len(fr),
        "splits": {
            "dev": {"path": str(p_fdev.relative_to(ROOT)), "n": len(fdev_rows), "sha256": write_jsonl(p_fdev, fdev_rows)},
            "heldout": {"path": str(p_fheld.relative_to(ROOT)), "n": len(fheld_rows), "sha256": write_jsonl(p_fheld, fheld_rows)},
        },
    }

    # 4. OB-Code-WebSearch (30 public enterprise API tickets)
    ob_code = load_dataset("openbenchmarks/OB-Code-WebSearch", split="eval")
    code_rows = []
    for r in ob_code:
        gurls = []
        su = str(r.get("source_url") or "").strip()
        if su.startswith(("http://", "https://")):
            gurls.append(su)
        for d in (r.get("docs") or []):
            if isinstance(d, str) and d.startswith(("http://", "https://")) and d not in gurls:
                gurls.append(d)
        req_tokens = [str(t).strip() for t in (r.get("required") or []) if str(t).strip()]
        code_rows.append({
            "id": str(r["task_id"]),
            "benchmark": "ob-code-websearch",
            "vendor": str(r.get("vendor") or ""),
            "query": compact_ticket_query(str(r.get("vendor") or ""), str(r.get("ticket") or "")),
            "answer": "",
            "gold_urls": gurls,
            "required_tokens": req_tokens,
        })
    p_code = SPLITS_DIR / "ob-code-websearch-public.jsonl"
    manifest["benchmarks"]["ob-code-websearch"] = {
        "source": "openbenchmarks/OB-Code-WebSearch",
        "total": len(code_rows),
        "splits": {"public": {"path": str(p_code.relative_to(ROOT)), "n": len(code_rows), "sha256": write_jsonl(p_code, code_rows)}},
    }

    mpath = ROOT / "manifest.json"
    mpath.write_text(json.dumps(manifest, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"Wrote {mpath}")
    for name, info in manifest["benchmarks"].items():
        summary = ", ".join(f"{k}={v['n']}" for k, v in info["splits"].items())
        print(f"  {name}: total={info['total']} ({summary})")


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Deterministic, zero-credit public retrieval benchmark runner for webscour (wsc).

Evaluates search backends on frozen public benchmark splits (OB-Company-News,
SimpleQA Verified, FRAMES, OB-Code-WebSearch) without LLM judge bias:

- AR@1 / AR@5 / AR@10: strict word-boundary answer recall in title + snippet (+ fetched body in read mode)
- URL@1 / URL@5 / URL@10 + URL Recall@10: canonical gold source URL match
- ReqTokens@5 / ReqTokens@10: required API endpoint/token coverage (OB-Code-WebSearch)
- Answered%, p50/p95 latency, bare-root%, foreign-script%, distinct hosts, engine distribution
"""

from __future__ import annotations

import argparse
import json
import os
import re
import statistics
import subprocess
import sys
import time
import unicodedata
import urllib.parse
import urllib.request
from collections import Counter
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

SEARXNG_URL = os.environ.get("WEBSEARCH_SEARXNG", "http://127.0.0.1:8888").rstrip("/")
WEB_CLI = os.environ.get("WEB_CLI", "web")
TRACKING_PARAMS = {"fbclid", "gclid", "mc_cid", "mc_eid", "ref_src", "ref"}


def strip_accents(text: str) -> str:
    nfkd = unicodedata.normalize("NFKD", text)
    return "".join(ch for ch in nfkd if not unicodedata.combining(ch))


def norm_text(text: str) -> str:
    s = strip_accents(text or "").lower()
    s = s.replace("\u2014", "-").replace("\u2013", "-").replace("\u2019", "'").replace("\u2018", "'")
    s = re.sub(r"\s+", " ", s).strip()
    return s


def answer_variants(answer: str) -> list[str]:
    """Conservative equivalent spellings of a short factual answer (no fuzzy guessing)."""
    base = norm_text(answer)
    if not base:
        return []
    variants = {base}
    # Strip surrounding quotes or trailing punctuation
    stripped = base.strip(" \"'.,;:")
    if stripped:
        variants.add(stripped)
    # Remove thousands commas in numbers (120,000 -> 120000)
    no_comma = re.sub(r"(?<=\d),(?=\d{3}\b)", "", stripped)
    if no_comma:
        variants.add(no_comma)
    # Currency symbol spacing/omission for "$31.5 million" -> "31.5 million", "$31.5m", "31.5m"
    no_currency = re.sub(r"^[$€£¥]\s*", "", stripped).strip()
    if no_currency and len(no_currency) >= 3:
        variants.add(no_currency)
        variants.add(re.sub(r"(?<=\d),(?=\d{3}\b)", "", no_currency))
    m = re.match(r"^([$€£¥])?\s*(\d+(?:\.\d+)?)\s*(million|billion|thousand)\b", stripped)
    if m:
        sym, num, unit = m.group(1) or "", m.group(2), m.group(3)
        abbr = {"million": "m", "billion": "b", "thousand": "k"}[unit]
        variants.add(f"{sym}{num}{abbr}")
        variants.add(f"{num}{abbr}")
        variants.add(f"{num} {unit}")
    return [v for v in sorted(variants, key=len, reverse=True) if v]


def text_contains_answer(haystack_norm: str, variants: list[str]) -> bool:
    if not haystack_norm or not variants:
        return False
    hay_no_comma = re.sub(r"(?<=\d),(?=\d{3}\b)", "", haystack_norm)
    for v in variants:
        pat = r"(?<![a-z0-9])" + re.escape(v) + r"(?![a-z0-9])"
        if re.search(pat, haystack_norm) or re.search(pat, hay_no_comma):
            return True
    return False


def canonical_url(url: str) -> str:
    try:
        p = urllib.parse.urlsplit(url.strip())
    except Exception:
        return url.strip().lower()
    host = (p.hostname or "").lower()
    if host.startswith("www."):
        host = host[4:]
    if host == "en.m.wikipedia.org":
        host = "en.wikipedia.org"
    path = urllib.parse.unquote(p.path or "/").rstrip("/") or "/"
    path = re.sub(r"/index\.(?:html|htm|php)$", "", path, flags=re.IGNORECASE) or "/"
    q_pairs = [
        (k, v)
        for k, v in urllib.parse.parse_qsl(p.query, keep_blank_values=False)
        if not k.lower().startswith("utm_") and k.lower() not in TRACKING_PARAMS
    ]
    query = urllib.parse.urlencode(sorted(q_pairs))
    return f"{host}{path.lower()}" + (f"?{query.lower()}" if query else "")


def is_bare_root(url: str) -> bool:
    try:
        p = urllib.parse.urlsplit(url.strip())
        return (p.path or "/") in ("", "/") and not p.query
    except Exception:
        return False


def is_foreign_script(text: str) -> bool:
    non_latin = 0
    letters = 0
    for ch in text or "":
        if ch.isalpha():
            letters += 1
            cp = ord(ch)
            # Exclude Basic Latin, Latin-1 Supplement, Latin Extended A/B (Turkish diacritics safe)
            if cp > 0x024F:
                non_latin += 1
    return letters >= 4 and (non_latin / max(letters, 1)) >= 0.20


def run_raw_searxng(query: str, limit: int) -> tuple[list[dict[str, Any]], float, str]:
    t0 = time.monotonic()
    params = urllib.parse.urlencode({"q": query, "format": "json"})
    url = f"{SEARXNG_URL}/search?{params}"
    try:
        req = urllib.request.Request(url, headers={"User-Agent": "webscour-public-bench/1.0"})
        with urllib.request.urlopen(req, timeout=20) as resp:
            data = json.loads(resp.read().decode("utf-8", errors="replace"))
        dt = (time.monotonic() - t0) * 1000.0
        rows = []
        for item in (data.get("results") or [])[:limit]:
            rows.append({
                "title": str(item.get("title") or ""),
                "url": str(item.get("url") or ""),
                "snippet": str(item.get("content") or ""),
                "engines": list(item.get("engines") or []),
                "content": "",
            })
        return rows, dt, ""
    except Exception as exc:
        return [], (time.monotonic() - t0) * 1000.0, str(exc)


def run_wsc(query: str, limit: int, deep: bool = False, verify: bool = False) -> tuple[list[dict[str, Any]], float, str]:
    cmd = ["wsc", "search", query, "--limit", str(limit), "--no-cache", "--json"]
    if deep:
        cmd.append("--deep")
    if verify:
        cmd.append("--verify")
    t0 = time.monotonic()
    try:
        p = subprocess.run(cmd, capture_output=True, text=True, timeout=60)
        dt = (time.monotonic() - t0) * 1000.0
        err = (p.stderr or "").strip()
        if p.returncode != 0:
            return [], dt, err or f"exit {p.returncode}"
        raw = json.loads(p.stdout) if p.stdout.strip() else []
        rows = []
        for item in raw[:limit]:
            rows.append({
                "title": str(item.get("title") or ""),
                "url": str(item.get("url") or ""),
                "snippet": str(item.get("snippet") or ""),
                "engines": list(item.get("engines") or []),
                "content": str(item.get("passage") or ""),
            })
        return rows, dt, err
    except Exception as exc:
        return [], (time.monotonic() - t0) * 1000.0, str(exc)


def run_wsc_read(query: str, limit: int, read_n: int = 3, max_chars: int = 3000) -> tuple[list[dict[str, Any]], float, str]:
    cmd = [
        WEB_CLI, "search", query,
        "--limit", str(limit),
        "--read", str(read_n),
        "--max-chars", str(max_chars),
        "--no-cache", "--json",
    ]
    t0 = time.monotonic()
    try:
        p = subprocess.run(cmd, capture_output=True, text=True, timeout=120)
        dt = (time.monotonic() - t0) * 1000.0
        err = (p.stderr or "").strip()
        if p.returncode != 0:
            return [], dt, err or f"exit {p.returncode}"
        rows = []
        for line in (p.stdout or "").splitlines():
            line = line.strip()
            if not line:
                continue
            item = json.loads(line)
            rows.append({
                "title": str(item.get("title") or ""),
                "url": str(item.get("url") or ""),
                "snippet": str(item.get("snippet") or ""),
                "engines": list(item.get("engines") or []),
                "content": str(item.get("content") or ""),
            })
        return rows[:limit], dt, err
    except Exception as exc:
        return [], (time.monotonic() - t0) * 1000.0, str(exc)


def score_item(item: dict[str, Any], rows: list[dict[str, Any]]) -> dict[str, Any]:
    ans = item.get("answer") or ""
    variants = answer_variants(ans)
    gold_urls = [canonical_url(u) for u in (item.get("gold_urls") or []) if u]
    gold_set = set(gold_urls)
    req_tokens = [str(t) for t in (item.get("required_tokens") or []) if str(t)]

    ar_at = {1: False, 5: False, 10: False}
    url_at = {1: False, 5: False, 10: False}
    req_at = {5: 0.0, 10: 0.0}

    matched_gold_10: set[str] = set()
    bare_count = 0
    foreign_count = 0
    hosts_5: set[str] = set()
    engines_seen: list[str] = []

    cum_text = ""
    cum_raw = ""
    for idx, row in enumerate(rows[:10], start=1):
        title = row.get("title") or ""
        snippet = row.get("snippet") or ""
        content = row.get("content") or ""
        url = row.get("url") or ""
        if is_bare_root(url):
            bare_count += 1
        if is_foreign_script(title):
            foreign_count += 1
        if idx <= 5:
            h = (urllib.parse.urlsplit(url).hostname or "").lower()
            if h.startswith("www."):
                h = h[4:]
            if h:
                hosts_5.add(h)
        for eng in row.get("engines") or []:
            engines_seen.append(str(eng))

        piece = f" {title} {snippet} {content} "
        cum_text += " " + norm_text(piece)
        cum_raw += "\n" + piece + "\n" + url

        cu = canonical_url(url)
        if cu in gold_set:
            matched_gold_10.add(cu)

        for k in (1, 5, 10):
            if idx <= k:
                if variants and not ar_at[k] and text_contains_answer(cum_text, variants):
                    ar_at[k] = True
                if gold_set and cu in gold_set:
                    url_at[k] = True

        if req_tokens and idx in (5, 10):
            hit = sum(1 for tok in req_tokens if tok in cum_raw or tok.lower() in cum_raw.lower())
            req_at[idx] = hit / len(req_tokens)

    if req_tokens and len(rows) < 5:
        hit = sum(1 for tok in req_tokens if tok in cum_raw or tok.lower() in cum_raw.lower())
        req_at[5] = hit / len(req_tokens)
    if req_tokens and len(rows) < 10:
        hit = sum(1 for tok in req_tokens if tok in cum_raw or tok.lower() in cum_raw.lower())
        req_at[10] = hit / len(req_tokens)

    return {
        "n_rows": len(rows),
        "answered": len(rows) > 0,
        "ar_1": ar_at[1] if variants else None,
        "ar_5": ar_at[5] if variants else None,
        "ar_10": ar_at[10] if variants else None,
        "url_1": url_at[1] if gold_set else None,
        "url_5": url_at[5] if gold_set else None,
        "url_10": url_at[10] if gold_set else None,
        "url_recall_10": (len(matched_gold_10) / len(gold_set)) if gold_set else None,
        "req_tokens_5": req_at[5] if req_tokens else None,
        "req_tokens_10": req_at[10] if req_tokens else None,
        "bare_rows": bare_count,
        "foreign_rows": foreign_count,
        "distinct_hosts_5": len(hosts_5),
        "engines": sorted(set(engines_seen)),
    }


def summarize(records: list[dict[str, Any]]) -> dict[str, Any]:
    n = len(records)
    if n == 0:
        return {"n": 0}
    latencies = sorted(r["latency_ms"] for r in records)
    p50 = statistics.median(latencies)
    p95 = latencies[min(n - 1, int(round(0.95 * (n - 1))))]

    def pct(key: str) -> float | None:
        vals = [r["metrics"][key] for r in records if r["metrics"].get(key) is not None]
        if not vals:
            return None
        return round(100.0 * sum(1 for v in vals if v) / len(vals), 2)

    def avg_pct(key: str) -> float | None:
        vals = [r["metrics"][key] for r in records if r["metrics"].get(key) is not None]
        if not vals:
            return None
        return round(100.0 * sum(vals) / len(vals), 2)

    total_rows = sum(r["metrics"]["n_rows"] for r in records)
    bare_rows = sum(r["metrics"]["bare_rows"] for r in records)
    foreign_rows = sum(r["metrics"]["foreign_rows"] for r in records)
    eng_counts = Counter()
    for r in records:
        for e in r["metrics"]["engines"]:
            eng_counts[e] += 1

    return {
        "n": n,
        "answered_pct": round(100.0 * sum(1 for r in records if r["metrics"]["answered"]) / n, 2),
        "ar_1_pct": pct("ar_1"),
        "ar_5_pct": pct("ar_5"),
        "ar_10_pct": pct("ar_10"),
        "url_1_pct": pct("url_1"),
        "url_5_pct": pct("url_5"),
        "url_10_pct": pct("url_10"),
        "url_recall_10_pct": avg_pct("url_recall_10"),
        "req_tokens_5_pct": avg_pct("req_tokens_5"),
        "req_tokens_10_pct": avg_pct("req_tokens_10"),
        "p50_ms": round(p50, 1),
        "p95_ms": round(p95, 1),
        "bare_root_pct": round(100.0 * bare_rows / max(total_rows, 1), 2),
        "foreign_script_pct": round(100.0 * foreign_rows / max(total_rows, 1), 2),
        "avg_distinct_hosts_5": round(sum(r["metrics"]["distinct_hosts_5"] for r in records) / n, 2),
        "cost_per_1k_usd": 0.0,
        "top_engines": eng_counts.most_common(12),
    }


def print_summary(label: str, summary: dict[str, Any]) -> None:
    print(f"\n=== {label} (n={summary['n']}) ===")
    for k in (
        "answered_pct", "ar_1_pct", "ar_5_pct", "ar_10_pct",
        "url_1_pct", "url_5_pct", "url_10_pct", "url_recall_10_pct",
        "req_tokens_5_pct", "req_tokens_10_pct",
        "p50_ms", "p95_ms", "bare_root_pct", "foreign_script_pct",
        "avg_distinct_hosts_5", "cost_per_1k_usd",
    ):
        v = summary.get(k)
        if v is not None:
            print(f"  {k:22s}: {v}")
    if summary.get("top_engines"):
        top = ", ".join(f"{e}:{c}" for e, c in summary["top_engines"][:8])
        print(f"  {'top_engines':22s}: {top}")


def compare_files(path_a: Path, path_b: Path) -> None:
    da = json.loads(path_a.read_text(encoding="utf-8"))
    db = json.loads(path_b.read_text(encoding="utf-8"))
    sa, sb = da["summary"], db["summary"]
    print(f"Compare {da['backend']} ({path_a.name}) -> {db['backend']} ({path_b.name})")
    for k in (
        "answered_pct", "ar_1_pct", "ar_5_pct", "ar_10_pct",
        "url_1_pct", "url_5_pct", "url_10_pct", "url_recall_10_pct",
        "req_tokens_5_pct", "req_tokens_10_pct", "p50_ms", "bare_root_pct",
    ):
        va, vb = sa.get(k), sb.get(k)
        if va is None and vb is None:
            continue
        delta = (vb - va) if (va is not None and vb is not None) else 0.0
        sign = "+" if delta > 0 else ""
        print(f"  {k:22s}: {va} -> {vb} ({sign}{delta:.2f})")


def main() -> int:
    ap = argparse.ArgumentParser(description="Zero-credit public retrieval benchmark runner for webscour.")
    ap.add_argument("--split", help="Path to split JSONL file")
    ap.add_argument("--backend", choices=["raw-searxng", "wsc", "wsc-deep", "wsc-verify", "wsc-read3"], default="wsc")
    ap.add_argument("--limit", type=int, default=10)
    ap.add_argument("--max-items", type=int, default=0, help="0 = run all items in split")
    ap.add_argument("--pace", type=float, default=1.1, help="Seconds between queries")
    ap.add_argument("--out", help="Output JSON path (supports resuming if partial file exists)")
    ap.add_argument("--compare", nargs=2, metavar=("A", "B"), help="Compare two saved result JSON files")
    args = ap.parse_args()

    if args.compare:
        compare_files(Path(args.compare[0]), Path(args.compare[1]))
        return 0

    if not args.split or not args.out:
        ap.error("--split and --out are required unless --compare is used")

    split_path = Path(args.split)
    out_path = Path(args.out)
    out_path.parent.mkdir(parents=True, exist_ok=True)

    items = [json.loads(line) for line in split_path.read_text(encoding="utf-8").splitlines() if line.strip()]
    if args.max_items > 0:
        items = items[:args.max_items]

    # Resume support by item id
    existing: dict[str, dict[str, Any]] = {}
    if out_path.exists():
        try:
            prev = json.loads(out_path.read_text(encoding="utf-8"))
            if prev.get("backend") == args.backend and prev.get("split") == str(split_path.name):
                for rec in prev.get("records", []):
                    existing[rec["id"]] = rec
        except Exception:
            pass

    wsc_ver = ""
    try:
        wsc_ver = subprocess.run(["wsc", "--version"], capture_output=True, text=True, timeout=5).stdout.strip()
    except Exception:
        wsc_ver = "unknown"

    records: list[dict[str, Any]] = []
    for idx, item in enumerate(items, start=1):
        iid = item["id"]
        if iid in existing:
            records.append(existing[iid])
            continue

        q = item["query"]
        if args.backend == "raw-searxng":
            rows, dt_ms, err = run_raw_searxng(q, args.limit)
        elif args.backend == "wsc":
            rows, dt_ms, err = run_wsc(q, args.limit, deep=False)
        elif args.backend == "wsc-deep":
            rows, dt_ms, err = run_wsc(q, args.limit, deep=True)
        elif args.backend == "wsc-verify":
            rows, dt_ms, err = run_wsc(q, args.limit, verify=True)
        else:
            rows, dt_ms, err = run_wsc_read(q, args.limit, read_n=3, max_chars=3000)

        m = score_item(item, rows)
        records.append({
            "id": iid,
            "latency_ms": round(dt_ms, 1),
            "error": err[:300] if err else "",
            "metrics": m,
        })

        if idx % 10 == 0 or idx == len(items):
            payload = {
                "timestamp": datetime.now(timezone.utc).isoformat(),
                "wsc_version": wsc_ver,
                "backend": args.backend,
                "split": split_path.name,
                "limit": args.limit,
                "summary": summarize(records),
                "records": records,
            }
            out_path.write_text(json.dumps(payload, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
            s = payload["summary"]
            print(
                f"[{args.backend} | {split_path.name}] {idx}/{len(items)} "
                f"AR@1={s.get('ar_1_pct')} AR@5={s.get('ar_5_pct')} AR@10={s.get('ar_10_pct')} "
                f"URL@5={s.get('url_5_pct')} Req@5={s.get('req_tokens_5_pct')} p50={s.get('p50_ms')}ms",
                flush=True,
            )

        if idx < len(items) and args.pace > 0:
            time.sleep(args.pace)

    final_payload = {
        "timestamp": datetime.now(timezone.utc).isoformat(),
        "wsc_version": wsc_ver,
        "backend": args.backend,
        "split": split_path.name,
        "limit": args.limit,
        "summary": summarize(records),
        "records": records,
    }
    out_path.write_text(json.dumps(final_payload, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print_summary(f"{args.backend} on {split_path.name}", final_payload["summary"])
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

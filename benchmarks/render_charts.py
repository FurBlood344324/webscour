#!/usr/bin/env python3
"""Render the public benchmark charts from a summary JSON, with zero Python deps.

The SVG output is built from stdlib primitives only, so the charts regenerate on any
machine that has Python 3. A crisp 2x PNG is exported on a best-effort basis through the
first available backend, in this order:

    1. rsvg-convert   (librsvg, best SVG fidelity, subprocess)
    2. cairosvg       (python module)
    3. inkscape       (subprocess)
    4. matplotlib     (redraws the same layout primitives with Agg, no external binary)

Only the machine readable summary is read. Split JSONL files are never opened here: the
benchmarks README is the human readable companion and the summary is its frozen source.

Charts:
    retrieval-overview-{light,dark}.svg   grouped bars, two or three series
    noise-and-cost-{light,dark}.svg       bare root noise and list price per 1k

Usage:
    python3 benchmarks/render_charts.py --v05 benchmarks/results/v0.5.0-summary.json
    python3 benchmarks/render_charts.py --v05 ... --v06 ... --theme both --out-dir benchmarks/charts
    python3 benchmarks/render_charts.py --self-test
"""

from __future__ import annotations

import argparse
import json
import shutil
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
from pathlib import Path

EM_DASH = chr(0x2014)  # never emitted, checked on every generated file

HERE = Path(__file__).resolve().parent
REPO_ROOT = HERE.parent
DEFAULT_V05 = HERE / "results" / "v0.5.0-summary.json"
DEFAULT_OUT = HERE / "charts"
PNG_SCALE = 2

PAD = 56.0
MONO = "'JetBrains Mono','DejaVu Sans Mono',ui-monospace,monospace"
SANS = "'DejaVu Sans','Helvetica Neue',system-ui,sans-serif"
SERIF = "Georgia,'DejaVu Serif',serif"

# matplotlib needs concrete family names, aliases above do not resolve there
MPL_FAMILY = {MONO: "DejaVu Sans Mono", SANS: "DejaVu Sans", SERIF: "DejaVu Serif"}

PALETTES = {
    "light": {
        "bg": "#f5f2ea",
        "ink": "#161513",
        "muted": "#5e594f",
        "faint": "#6b6559",
        "rule": "#cfc8b8",
        "grid": "#e6dfd1",
        "signal": "#c4381c",
        "signal_edge": "#161513",
        "hatch": "#736b5e",
        "neutral": "#8d8475",
    },
    "dark": {
        "bg": "#171614",
        "ink": "#efece4",
        "muted": "#b4aea0",
        "faint": "#918b7e",
        "rule": "#3c3932",
        "grid": "#262420",
        "signal": "#e2763b",
        "signal_edge": "#171614",
        "hatch": "#8e887b",
        "neutral": "#7a7468",
    },
}

SUITE_ORDER = [
    ("simpleqa", "SimpleQA Verified", "blind held-out"),
    ("frames", "FRAMES", "blind held-out"),
    ("ob-news", "OB-Company-News", "public"),
]

# Commercial context prices: published list price per 1,000 queries at 10 results.
# Exa is a range across its fast and deep tiers, drawn as a floating bar.
COMMERCIAL_PRICES = [
    ("webscour (local SearXNG)", 0.0, 0.0, "$0.00", "ours"),
    ("Firecrawl Cloud (/v2/search)", 0.0, 5.0, "$5.00", "commercial"),
    ("Brave Search API", 0.0, 5.0, "$5.00", "commercial"),
    ("Exa (fast to deep tier)", 5.0, 7.0, "$5.00-7.00", "commercial"),
    ("Tavily", 0.0, 8.0, "$8.00", "commercial"),
    ("Perplexity API", 0.0, 5.0, "$5.00", "commercial"),
]


# --------------------------------------------------------------------------------------
# small helpers
# --------------------------------------------------------------------------------------


def up(value: str) -> str:
    return value.upper()


def esc(value: str) -> str:
    return (
        str(value)
        .replace("&", "&amp;")
        .replace("<", "&lt;")
        .replace(">", "&gt;")
        .replace('"', "&quot;")
    )


def num(value: float) -> str:
    """Geometry coordinate: one decimal at most, no trailing .0."""
    out = f"{float(value):.1f}"
    return out[:-2] if out.endswith(".0") else out


def val(value: float) -> str:
    """Data value shown next to a bar: always one decimal, tabular in mono."""
    return f"{float(value):.1f}"


def text_width(value: str, size: float, mono: bool = False) -> float:
    """Rough advance width, good enough to space legends and reserve gutters."""
    factor = 0.60 if mono else 0.545
    return len(value) * size * factor


def fmt_tick(value: float, kind: str) -> str:
    if kind == "usd":
        return "$" + f"{value:.0f}"
    return f"{value:.0f}"


def guard_input(path: Path) -> Path:
    """Refuse anything that is not a summary JSON (no split files, no JSONL)."""
    name = path.name.lower()
    if name.endswith(".jsonl") or "heldout" in name or "full" in name:
        raise SystemExit(
            f"refusing to read {path}: this renderer only reads benchmark summary JSON files"
        )
    return path


def load_summary(path: Path) -> dict:
    guard_input(path)
    with open(path, "r", encoding="utf-8") as handle:
        data = json.load(handle)
    if "runs" not in data or not isinstance(data["runs"], dict):
        raise SystemExit(f"{path} is not a benchmark summary: missing a 'runs' object")
    return data


def metric(summary: dict, suite: str, backend: str, key: str):
    run = summary.get("runs", {}).get(f"{suite}-{backend}")
    if not run:
        return None
    value = run.get("summary", {}).get(key)
    return None if value is None else float(value)


# --------------------------------------------------------------------------------------
# primitives (shared by the SVG writer and the matplotlib fallback)
# --------------------------------------------------------------------------------------


def rect(x, y, w, h, fill="none", stroke="none", sw=1.0, style=None, opacity=None):
    return {
        "t": "rect",
        "x": x,
        "y": y,
        "w": w,
        "h": h,
        "fill": fill,
        "stroke": stroke,
        "sw": sw,
        "style": style,
        "opacity": opacity,
    }


def line(x1, y1, x2, y2, stroke, sw=1.0):
    return {"t": "line", "x1": x1, "y1": y1, "x2": x2, "y2": y2, "stroke": stroke, "sw": sw}


def text(
    x,
    y,
    value,
    size,
    fill,
    family=SANS,
    weight="normal",
    anchor="start",
    spacing=None,
    opacity=None,
):
    return {
        "t": "text",
        "x": x,
        "y": y,
        "s": str(value),
        "size": size,
        "fill": fill,
        "family": family,
        "weight": weight,
        "anchor": anchor,
        "spacing": spacing,
        "opacity": opacity,
    }


def swatch_fill(style, palette):
    if style == "signal":
        return palette["signal"]
    if style == "ink":
        return palette["ink"]
    if style == "neutral":
        return palette["neutral"]
    return "none"


def swatch_stroke(style, palette):
    if style == "signal":
        return palette["signal_edge"]
    if style == "ink":
        return palette["ink"]
    if style == "neutral":
        return palette["rule"]
    return palette["rule"]


# --------------------------------------------------------------------------------------
# figure specs
# --------------------------------------------------------------------------------------


def series_specs(has_v06: bool):
    if has_v06:
        return [
            {"key": "raw", "name": "raw-searxng", "style": "hatch"},
            {"key": "v05", "name": "wsc 0.5.0", "style": "ink"},
            {"key": "v06", "name": "wsc 0.6.0", "style": "signal"},
        ]
    return [
        {"key": "raw", "name": "raw-searxng", "style": "hatch"},
        {"key": "v05", "name": "wsc 0.5.0", "style": "signal"},
    ]


def build_retrieval_figure(v05: dict, v06: dict | None, label: str) -> dict:
    series = series_specs(v06 is not None)
    editions = [("raw", v05, "raw-searxng")]
    editions.append(("v05", v05, "wsc"))
    if v06 is not None:
        editions.append(("v06", v06, "wsc"))

    rows = []
    for suite_key, suite_name, visibility in SUITE_ORDER:
        metrics = [("URL@1", "url_1_pct"), ("URL@10", "url_10_pct")]
        if suite_key == "frames":
            metrics = [
                ("URL@1", "url_1_pct"),
                ("URL@5", "url_5_pct"),
                ("URL@10", "url_10_pct"),
            ]
        elif suite_key == "ob-news":
            metrics = [("AR@1", "ar_1_pct"), ("AR@5", "ar_5_pct")]
        for metric_name, metric_key in metrics:
            cells = []
            for key, summary, backend in editions:
                value = metric(summary, suite_key, backend, metric_key)
                if value is None:
                    cells.append({"key": key, "text": "n/a", "skip": True})
                else:
                    cells.append(
                        {
                            "key": key,
                            "start": 0.0,
                            "end": value,
                            "text": val(value),
                            "skip": False,
                        }
                    )
            rows.append(
                {
                    "label": metric_name,
                    "suite": suite_name,
                    "suite_note": f"{visibility}, n=100",
                    "cells": cells,
                }
            )

    panel = {
        "mode": "v",
        "title": "",
        "caption": "",
        "axis": {
            "min": 0.0,
            "max": 100.0,
            "ticks": [0, 20, 40, 60, 80, 100],
            "kind": "pct",
            "unit": "percent",
        },
        "series": series,
        "rows": rows,
        "plot_h": 352.0,
    }

    return {
        "slug": "retrieval-overview",
        "width": 1120.0,
        "arrange": "stack",
        "kicker": "WEBSCOUR BENCHMARKS / " + label,
        "title": "Retrieval quality by suite",
        "subtitle": [
            "Strict answer and URL recall, n=100 per suite, blind held-out for SimpleQA Verified and FRAMES,",
            "public for OB-Company-News. Cold runs with --no-cache. All webscour numbers at $0.00 / 1k queries.",
        ],
        "legend": series,
        "panels": [panel],
        "footnotes": [
            "AR = gold answer present in result title plus snippet; URL = canonical gold URL match. Neither uses an LLM judge.",
            "raw-searxng and wsc share one protocol: --limit 10, --pace 1.1, single residential IP, local SearXNG commit 41017942.",
        ],
        "source": "source: benchmarks/results/v0.5.0-summary.json"
        + ("" if v06 is None else " and v0.6.0-summary.json"),
        "aria": "Grouped bar chart of retrieval recall by suite.",
    }


def build_noise_cost_figure(v05: dict, v06: dict | None, label: str) -> dict:
    series = series_specs(v06 is not None)

    noise_rows = []
    for suite_key, suite_name, _visibility in SUITE_ORDER:
        cells = []
        for key, summary, backend in [
            ("raw", v05, "raw-searxng"),
            ("v05", v05, "wsc"),
        ] + ([("v06", v06, "wsc")] if v06 is not None else []):
            value = metric(summary, suite_key, backend, "bare_root_pct")
            if value is None:
                cells.append({"key": key, "text": "n/a", "skip": True})
            else:
                cells.append(
                    {
                        "key": key,
                        "start": 0.0,
                        "end": value,
                        "text": val(value) + "%",
                        "skip": False,
                    }
                )
        noise_rows.append({"label": suite_name, "cells": cells})

    wsc_values = [
        float(cell["end"])
        for row in noise_rows
        for cell in row["cells"]
        if cell["key"] in ("v05", "v06") and not cell.get("skip")
    ]
    peak = max(wsc_values) if wsc_values else 0.0
    if peak <= 0.0:
        noise_note = "wsc returns 0.0% bare-root rows on every suite."
    else:
        noise_note = f"wsc peaks at {val(peak)}% bare-root across the three suites."

    noise_panel = {
        "mode": "h",
        "title": "Bare-root noise",
        "caption": "Share of returned rows that are bare domain homepages. Lower is better.",
        "axis": {"min": 0.0, "max": 3.0, "ticks": [0, 1, 2, 3], "kind": "pct", "unit": "percent"},
        "series": series,
        "rows": noise_rows,
        "label_w": 156.0,
        "bar_h": 12.0,
        "x_offset": 0.0,
        "w": 470.0,
        "pitch": 53.3,
        "note": noise_note,
    }

    cost_series = [
        {"key": "ours", "name": "webscour, self-hosted", "style": "signal"},
        {"key": "commercial", "name": "commercial list price", "style": "neutral"},
    ]
    cost_rows = []
    for name, start, end, shown, key in COMMERCIAL_PRICES:
        cost_rows.append(
            {
                "label": name,
                "cells": [
                    {
                        "key": key,
                        "start": start,
                        "end": end,
                        "text": shown,
                        "emphasis": key == "ours",
                        "skip": False,
                    }
                ],
            }
        )
    cost_panel = {
        "mode": "h",
        "title": "Cost per 1,000 queries",
        "caption": "Published list prices for a single query at 10 results. webscour runs locally.",
        "axis": {"min": 0.0, "max": 8.0, "ticks": [0, 2, 4, 6, 8], "kind": "usd", "unit": "USD"},
        "series": cost_series,
        "rows": cost_rows,
        "label_w": 196.0,
        "bar_h": 13.0,
        "x_offset": 510.0,
        "w": 498.0,
        "pitch": 27.0,
    }

    return {
        "slug": "noise-and-cost",
        "width": 1120.0,
        "arrange": "row",
        "kicker": "WEBSCOUR BENCHMARKS / " + label,
        "title": "Noise and cost",
        "subtitle": [
            "Bare-root noise across the three suites, and list price per 1,000 queries.",
            "n=100 per suite, cold runs with --no-cache. Every webscour run lands at $0.00 / 1k.",
        ],
        "legend": None,
        "panels": [noise_panel, cost_panel],
        "footnotes": [
            "Commercial prices are published list prices per 1,000 queries at 10 results (Firecrawl: 2 credits / 10 results on Standard; Exa: fast to deep).",
            "Commercial recall numbers come from an LLM-extracted, LLM-judged protocol, while our AR and URL are strict",
            "substring and canonical URL matches. Accuracy is not like for like; cost per query is. Noise is measured here only.",
        ],
        "source": "source: benchmarks/results/v0.5.0-summary.json"
        + ("" if v06 is None else " and v0.6.0-summary.json")
        + " plus published vendor list prices",
        "aria": "Two panel chart: bare root noise by suite, and cost per thousand queries.",
    }


# --------------------------------------------------------------------------------------
# layout: figure spec to drawing primitives
# --------------------------------------------------------------------------------------


def legend_items(prims, items, palette, x, y, size=11.0):
    cursor = x
    for item in items:
        style = item["style"]
        prims.append(
            rect(
                cursor,
                y - 9.6,
                11.0,
                11.0,
                fill=swatch_fill(style, palette),
                stroke=swatch_stroke(style, palette),
                sw=1.2,
                style=style,
            )
        )
        prims.append(text(cursor + 18.0, y, item["name"], size, palette["ink"], SANS))
        cursor += 18.0 + text_width(item["name"], size) + 26.0
    return cursor


def panel_header(panel, prims, palette, x, y, with_legend):
    prims.append(
        text(x, y + 10.0, up(panel["title"]), 10.8, palette["ink"], MONO, spacing=1.5)
    )
    y += 17.0
    if panel.get("caption"):
        prims.append(text(x, y + 10.0, panel["caption"], 11.0, palette["muted"], SANS))
        y += 19.0
    if with_legend and panel.get("series"):
        legend_items(prims, panel["series"], palette, x, y + 11.0, 10.8)
        y += 22.0
    return y + 12.0


def render_panel_v(panel, prims, palette, x, y, w, with_legend):
    axis = panel["axis"]
    series = panel["series"]
    rows = panel["rows"]
    top = y
    plot_h = float(panel.get("plot_h", 340.0))
    baseline = top + plot_h
    gutter = 46.0
    plot_x = x + gutter
    plot_w = w - gutter
    slot = plot_w / max(1, len(rows))
    span = float(axis["max"] - axis["min"])

    prims.append(
        text(
            plot_x + plot_w,
            top - 12.0,
            up(axis["unit"]),
            9.2,
            palette["muted"],
            MONO,
            anchor="end",
            spacing=1.4,
        )
    )
    for tick in axis["ticks"]:
        ty = baseline - (float(tick) - axis["min"]) / span * plot_h
        prims.append(line(plot_x, ty, plot_x + plot_w, ty, palette["grid"], 1.0))
        prims.append(
            text(
                plot_x - 14.0,
                ty + 3.6,
                fmt_tick(float(tick), axis["kind"]),
                10.1,
                palette["muted"],
                MONO,
                anchor="end",
            )
        )
    prims.append(line(plot_x, baseline, plot_x + plot_w, baseline, palette["rule"], 1.2))

    n = len(series)
    gap = 5.0
    band = slot * 0.66
    bar_w = max(9.0, (band - gap * (n - 1)) / n)

    for index, row in enumerate(rows):
        center = plot_x + slot * index + slot / 2.0
        start_x = center - (bar_w * n + gap * (n - 1)) / 2.0
        for j, spec in enumerate(series):
            cell = next((c for c in row["cells"] if c["key"] == spec["key"]), None)
            bx = start_x + j * (bar_w + gap)
            if cell is None or cell.get("skip"):
                prims.append(
                    text(
                        bx + bar_w / 2.0,
                        baseline - 8.0,
                        "n/a",
                        9.6,
                        palette["faint"],
                        MONO,
                        anchor="middle",
                    )
                )
                continue
            value = float(cell["end"])
            height = (value - axis["min"]) / span * plot_h
            height = max(2.4, height)
            by = baseline - height
            prims.append(
                rect(
                    bx,
                    by,
                    bar_w,
                    height,
                    fill=swatch_fill(spec["style"], palette),
                    stroke=swatch_stroke(spec["style"], palette),
                    sw=1.4,
                    style=spec["style"],
                )
            )
            prims.append(
                text(
                    bx + bar_w / 2.0,
                    by - 6.0,
                    cell["text"],
                    9.8,
                    palette["ink"],
                    MONO,
                    anchor="middle",
                )
            )
        prims.append(
            text(
                center,
                baseline + 21.0,
                row["label"],
                10.9,
                palette["ink"],
                MONO,
                anchor="middle",
            )
        )

    # suite bands under the metric labels
    band_start = 0
    for index in range(len(rows) + 1):
        end_of_band = index == len(rows)
        new_band = False
        if not end_of_band:
            new_band = index > 0 and rows[index]["suite"] != rows[band_start]["suite"]
        if end_of_band or new_band:
            sx = plot_x + slot * band_start
            sw = slot * (index - band_start)
            prims.append(line(sx + 8.0, baseline + 34.0, sx + sw - 8.0, baseline + 34.0, palette["rule"], 1.0))
            prims.append(
                text(
                    sx + sw / 2.0,
                    baseline + 51.0,
                    up(rows[band_start]["suite"]),
                    9.2,
                    palette["muted"],
                    MONO,
                    anchor="middle",
                    spacing=1.4,
                )
            )
            if rows[band_start].get("suite_note"):
                prims.append(
                    text(
                        sx + sw / 2.0,
                        baseline + 65.0,
                        rows[band_start]["suite_note"],
                        9.0,
                        palette["faint"],
                        MONO,
                        anchor="middle",
                    )
                )
            band_start = index

    return baseline + 76.0


def render_panel_h(panel, prims, palette, x, y, w):
    axis = panel["axis"]
    series = panel["series"]
    rows = panel["rows"]
    label_w = float(panel.get("label_w", 150.0))
    bar_h = float(panel.get("bar_h", 12.0))
    gap = 4.0
    n = len(series)
    span = float(axis["max"] - axis["min"])

    max_text = 0.0
    for row in rows:
        for cell in row["cells"]:
            max_text = max(max_text, text_width(cell["text"], 10.4, mono=True))
    gutter = max(44.0, max_text + 14.0)

    top = y
    plot_x = x + label_w
    plot_w = w - label_w - gutter

    total_rows_h = 0.0
    pitches = []
    fixed_pitch = float(panel.get("pitch", 0.0))
    for row in rows:
        used = len(row["cells"])
        pitch = fixed_pitch or (used * bar_h + (used - 1) * gap + 18.0)
        pitches.append(pitch)
        total_rows_h += pitch
    axis_y = top + total_rows_h + 8.0

    prims.append(
        text(
            plot_x + plot_w,
            top - 12.0,
            up(axis["unit"]),
            9.2,
            palette["muted"],
            MONO,
            anchor="end",
            spacing=1.4,
        )
    )
    for tick in axis["ticks"]:
        tx = plot_x + (float(tick) - axis["min"]) / span * plot_w
        prims.append(line(tx, top - 4.0, tx, axis_y, palette["grid"], 1.0))
        prims.append(
            text(
                tx + (2.0 if tick == axis["min"] else 0.0),
                axis_y + 16.0,
                fmt_tick(float(tick), axis["kind"]),
                10.1,
                palette["muted"],
                MONO,
                anchor="start" if tick == axis["min"] else "middle",
            )
        )
    prims.append(line(plot_x, axis_y, plot_x + plot_w, axis_y, palette["rule"], 1.2))

    cursor = top
    for index, row in enumerate(rows):
        pitch = pitches[index]
        cells = row["cells"]
        used = len(cells)
        block_h = used * bar_h + (used - 1) * gap
        block_top = cursor + (pitch - block_h) / 2.0
        emphasis = any(c.get("emphasis") for c in cells)
        prims.append(
            text(
                plot_x - 12.0,
                block_top + block_h / 2.0 + 4.0,
                row["label"],
                11.4,
                palette["ink"],
                SANS,
                weight="bold" if emphasis else "normal",
                anchor="end",
            )
        )
        if len(cells) == 1:
            cell = cells[0]
            spec = next(s for s in series if s["key"] == cell["key"])
            by = block_top
            bx = plot_x + (float(cell.get("start", 0.0)) - axis["min"]) / span * plot_w
            bw = max(2.6, (float(cell["end"]) - float(cell.get("start", 0.0))) / span * plot_w)
            if float(cell["end"]) <= 0.0:
                bw = 3.0
            prims.append(
                rect(
                    bx,
                    by,
                    bw,
                    bar_h,
                    fill=swatch_fill(spec["style"], palette),
                    stroke=swatch_stroke(spec["style"], palette),
                    sw=1.4,
                    style=spec["style"],
                )
            )
            prims.append(
                text(
                    bx + bw + 9.0,
                    by + bar_h - 2.8,
                    cell["text"],
                    10.4,
                    palette["ink"],
                    MONO,
                )
            )
        else:
            for j, cell in enumerate(cells):
                spec = next(s for s in series if s["key"] == cell["key"])
                by = block_top + j * (bar_h + gap)
                bx = plot_x + (float(cell.get("start", 0.0)) - axis["min"]) / span * plot_w
                bw = max(2.6, (float(cell["end"]) - float(cell.get("start", 0.0))) / span * plot_w)
                if float(cell["end"]) <= 0.0:
                    bw = 3.0
                prims.append(
                    rect(
                        bx,
                        by,
                        bw,
                        bar_h,
                        fill=swatch_fill(spec["style"], palette),
                        stroke=swatch_stroke(spec["style"], palette),
                        sw=1.3,
                        style=spec["style"],
                    )
                )
                prims.append(
                    text(
                        bx + bw + 8.0,
                        by + bar_h - 2.8,
                        cell["text"],
                        9.9,
                        palette["ink"],
                        MONO,
                    )
                )
        cursor += pitch

    bottom = axis_y + 30.0
    if panel.get("note"):
        prims.append(text(x, bottom + 16.0, panel["note"], 9.9, palette["muted"], MONO))
        bottom += 18.0
    return bottom


def build_layout(fig, theme):
    palette = PALETTES[theme]
    prims = []
    width = float(fig["width"])
    y = 44.0

    prims.append(
        text(PAD, y, up(fig["kicker"]), 10.0, palette["muted"], MONO, spacing=1.9)
    )
    y += 40.0
    prims.append(text(PAD, y, fig["title"], 33.0, palette["ink"], SERIF, weight="bold"))
    y += 26.0
    for line_text in fig["subtitle"]:
        prims.append(text(PAD, y, line_text, 12.3, palette["muted"], SANS))
        y += 18.0
    y += 4.0

    if fig.get("legend"):
        legend_items(prims, fig["legend"], palette, PAD, y + 11.0, 11.2)
        y += 26.0

    if fig.get("arrange") == "row":
        bottoms = []
        for panel in fig["panels"]:
            panel_x = PAD + float(panel.get("x_offset", 0.0))
            panel_w = float(panel["w"])
            py = panel_header(panel, prims, palette, panel_x, y, True)
            bottom = render_panel_h(
                panel,
                prims,
                palette,
                panel_x,
                py,
                panel_w,
            )
            bottoms.append(bottom)
        y = max(bottoms) + 22.0
    else:
        for panel in fig["panels"]:
            py = panel_header(panel, prims, palette, PAD, y, False) if panel.get("caption") else y
            y = render_panel_v(panel, prims, palette, PAD, py, width - 2 * PAD, False)
            y += 18.0

    y += 6.0
    prims.append(line(PAD, y, width - PAD, y, palette["rule"], 1.0))
    y += 22.0
    for note in fig["footnotes"]:
        prims.append(text(PAD, y, note, 10.0, palette["muted"], MONO))
        y += 15.5
    y += 12.0
    prims.append(text(PAD, y, fig["source"], 9.4, palette["faint"], MONO))
    height = float(round(y + 32.0))

    prims.insert(0, rect(0.0, 0.0, width, height, fill=palette["bg"]))
    return prims, height


# --------------------------------------------------------------------------------------
# SVG writer
# --------------------------------------------------------------------------------------


def write_svg(fig, prims, height, theme, path: Path):
    palette = PALETTES[theme]
    width = float(fig["width"])
    out = [
        '<?xml version="1.0" encoding="UTF-8"?>',
        (
            f'<svg xmlns="http://www.w3.org/2000/svg" width="{num(width)}" height="{num(height)}" '
            f'viewBox="0 0 {num(width)} {num(height)}" role="img" aria-label="{esc(fig["aria"])}">'
        ),
        "<defs>",
        (
            '<pattern id="hatch-diag" patternUnits="userSpaceOnUse" width="7" height="7" '
            'patternTransform="rotate(45)">'
        ),
        (
            f'<line x1="0" y1="0" x2="0" y2="7" stroke="{palette["hatch"]}" '
            'stroke-width="1.7" />'
        ),
        "</pattern>",
        "</defs>",
        f'<rect x="0" y="0" width="{num(width)}" height="{num(height)}" fill="{palette["bg"]}" />',
    ]

    for item in prims[1:]:
        if item["t"] == "rect":
            fill = 'url(#hatch-diag)' if item.get("style") == "hatch" else item["fill"]
            attrs = [
                f'x="{num(item["x"])}"',
                f'y="{num(item["y"])}"',
                f'width="{num(max(0.0, item["w"]))}"',
                f'height="{num(max(0.0, item["h"]))}"',
                f'fill="{esc(fill)}"',
            ]
            if item["stroke"] != "none":
                attrs.append(f'stroke="{esc(item["stroke"])}"')
                attrs.append(f'stroke-width="{num(item["sw"])}"')
            if item.get("opacity") is not None:
                attrs.append(f'opacity="{item["opacity"]}"')
            out.append("<rect " + " ".join(attrs) + " />")
        elif item["t"] == "line":
            out.append(
                "<line "
                + " ".join(
                    [
                        f'x1="{num(item["x1"])}"',
                        f'y1="{num(item["y1"])}"',
                        f'x2="{num(item["x2"])}"',
                        f'y2="{num(item["y2"])}"',
                        f'stroke="{esc(item["stroke"])}"',
                        f'stroke-width="{num(item["sw"])}"',
                    ]
                )
                + " />"
            )
        else:
            attrs = [
                f'x="{num(item["x"])}"',
                f'y="{num(item["y"])}"',
                f'font-family="{esc(item["family"])}"',
                f'font-size="{num(item["size"])}"',
                f'fill="{esc(item["fill"])}"',
                f'text-anchor="{item["anchor"]}"',
            ]
            if item["weight"] != "normal":
                attrs.append(f'font-weight="{item["weight"]}"')
            if item.get("spacing"):
                attrs.append(f'letter-spacing="{num(item["spacing"])}"')
            if item.get("opacity") is not None:
                attrs.append(f'opacity="{item["opacity"]}"')
            out.append("<text " + " ".join(attrs) + ">" + esc(item["s"]) + "</text>")

    out.append("</svg>")

    body = "\n".join(out) + "\n"
    if EM_DASH in body:
        raise SystemExit(f"refusing to write {path}: output contains a forbidden em dash")
    path.write_text(body, encoding="utf-8")
    return body


# --------------------------------------------------------------------------------------
# PNG backends
# --------------------------------------------------------------------------------------


def detect_png_backend():
    if shutil.which("rsvg-convert"):
        return "rsvg-convert"
    try:
        import cairosvg  # noqa: F401

        return "cairosvg"
    except Exception:
        pass
    if shutil.which("inkscape"):
        return "inkscape"
    try:
        import matplotlib  # noqa: F401

        return "matplotlib"
    except Exception:
        return None


def export_png_svg(svg_path: Path, png_path: Path, backend: str, width: float):
    if backend == "rsvg-convert":
        cmd = [
            "rsvg-convert",
            "--zoom",
            str(PNG_SCALE),
            "--width",
            str(int(round(width * PNG_SCALE))),
            "--output",
            str(png_path),
            str(svg_path),
        ]
    elif backend == "inkscape":
        cmd = [
            "inkscape",
            str(svg_path),
            "--export-type=png",
            f"--export-filename={png_path}",
            f"--export-dpi={96 * PNG_SCALE}",
        ]
    else:
        raise ValueError(backend)
    result = subprocess.run(cmd, capture_output=True, text=True)
    if result.returncode != 0 or not png_path.exists():
        raise RuntimeError(
            f"{backend} failed: {result.stderr.strip() or result.stdout.strip()}"
        )
    return png_path


def export_png_cairosvg(svg_path: Path, png_path: Path):
    import cairosvg

    cairosvg.svg2png(
        url=str(svg_path), write_to=str(png_path), scale=PNG_SCALE, background_color=None
    )
    return png_path


def export_png_matplotlib(fig, prims, height, theme, png_path: Path):
    import matplotlib

    matplotlib.use("Agg")
    import matplotlib.pyplot as plt
    from matplotlib.patches import Rectangle

    palette = PALETTES[theme]
    width = float(fig["width"])
    matplotlib.rcParams["hatch.linewidth"] = 1.0
    matplotlib.rcParams["svg.fonttype"] = "none"

    figure = plt.figure(
        figsize=(width / 100.0, height / 100.0),
        dpi=100 * PNG_SCALE,
        facecolor=palette["bg"],
    )
    axes = figure.add_axes([0.0, 0.0, 1.0, 1.0])
    axes.set_xlim(0.0, width)
    axes.set_ylim(height, 0.0)
    axes.axis("off")

    for item in prims[1:]:  # prims[0] is the canvas rect, the figure facecolor
        if item["t"] == "rect":
            style = item.get("style")
            if style == "hatch":
                axes.add_patch(
                    Rectangle(
                        (item["x"], item["y"]),
                        item["w"],
                        item["h"],
                        facecolor="none",
                        edgecolor=palette["hatch"],
                        hatch="///",
                        linewidth=0.0,
                        zorder=2,
                    )
                )
                axes.add_patch(
                    Rectangle(
                        (item["x"], item["y"]),
                        item["w"],
                        item["h"],
                        facecolor="none",
                        edgecolor=item["stroke"],
                        linewidth=item["sw"] * 0.72,
                        zorder=2.1,
                    )
                )
                continue
            axes.add_patch(
                Rectangle(
                    (item["x"], item["y"]),
                    item["w"],
                    item["h"],
                    facecolor=item["fill"],
                    edgecolor=item["stroke"],
                    linewidth=item["sw"] * 0.72 if item["stroke"] != "none" else 0.0,
                    zorder=2,
                )
            )
        elif item["t"] == "line":
            axes.plot(
                [item["x1"], item["x2"]],
                [item["y1"], item["y2"]],
                color=item["stroke"],
                linewidth=item["sw"] * 0.72,
                solid_capstyle="butt",
                zorder=1,
            )
        else:
            axes.text(
                item["x"],
                item["y"],
                item["s"],
                fontsize=item["size"] * 0.72,
                color=item["fill"],
                family=MPL_FAMILY.get(item["family"], "DejaVu Sans"),
                fontweight="bold" if item["weight"] == "bold" else "normal",
                ha={"start": "left", "middle": "center", "end": "right"}[item["anchor"]],
                va="baseline",
                zorder=3,
            )

    figure.savefig(
        str(png_path), dpi=100 * PNG_SCALE, facecolor=palette["bg"], format="png"
    )
    plt.close(figure)
    if not png_path.exists():
        raise RuntimeError("matplotlib produced no PNG")
    return png_path


# --------------------------------------------------------------------------------------
# orchestration
# --------------------------------------------------------------------------------------


def render_figure(fig, theme, out_dir: Path, backend, want_png: bool):
    prims, height = build_layout(fig, theme)
    svg_path = out_dir / f"{fig['slug']}-{theme}.svg"
    write_svg(fig, prims, height, theme, svg_path)
    written = [svg_path]
    if want_png and backend:
        png_path = out_dir / f"{fig['slug']}-{theme}.png"
        if backend == "cairosvg":
            export_png_cairosvg(svg_path, png_path)
        elif backend == "matplotlib":
            export_png_matplotlib(fig, prims, height, theme, png_path)
        else:
            export_png_svg(svg_path, png_path, backend, float(fig["width"]))
        written.append(png_path)
    return written


def render_all(v05: dict, v06: dict | None, out_dir: Path, theme: str, want_png: bool, backend):
    out_dir.mkdir(parents=True, exist_ok=True)
    label = "v0.5.0" if v06 is None else "v0.5.0 vs v0.6.0"
    themes = ["light", "dark"] if theme == "both" else [theme]
    figures = [
        build_retrieval_figure(v05, v06, label),
        build_noise_cost_figure(v05, v06, label),
    ]
    written = []
    for name in themes:
        for fig in figures:
            written.extend(render_figure(fig, name, out_dir, backend, want_png))
    return written


# --------------------------------------------------------------------------------------
# self-test
# --------------------------------------------------------------------------------------


def synthetic_run(n: int, url1, url5, url10, ar1, ar5, ar10, bare):
    return {
        "timestamp": "2026-01-01T00:00:00+00:00",
        "wsc_version": "synthetic",
        "backend": "synthetic",
        "split": "synthetic",
        "limit": 10,
        "summary": {
            "n": n,
            "answered_pct": 100.0,
            "ar_1_pct": ar1,
            "ar_5_pct": ar5,
            "ar_10_pct": ar10,
            "url_1_pct": url1,
            "url_5_pct": url5,
            "url_10_pct": url10,
            "url_recall_10_pct": 0.0,
            "req_tokens_5_pct": None,
            "req_tokens_10_pct": None,
            "p50_ms": 1000.0,
            "p95_ms": 2000.0,
            "bare_root_pct": bare,
            "foreign_script_pct": 0.0,
            "avg_distinct_hosts_5": 4.0,
            "cost_per_1k_usd": 0.0,
            "top_engines": [],
        },
    }


def synthetic_summary(tag: str) -> dict:
    if tag == "v05":
        return {
            "release": "webscour 0.5.0",
            "date": "2026-01-01",
            "notes": ["synthetic self-test fixture"],
            "runs": {
                "simpleqa-raw-searxng": synthetic_run(100, 40.0, 70.0, 78.0, 31.0, 50.0, 60.0, 2.5),
                "simpleqa-wsc": synthetic_run(100, 30.0, 60.0, 74.0, 22.0, 44.0, 53.0, 0.0),
                "frames-raw-searxng": synthetic_run(100, 20.0, 48.0, 65.0, 4.0, 12.0, 15.0, 0.5),
                "frames-wsc": synthetic_run(100, 9.0, 28.0, 41.0, 2.0, 6.0, 9.0, 0.0),
                "ob-news-raw-searxng": synthetic_run(100, None, None, None, 25.0, 60.0, 88.0, 0.3),
                "ob-news-wsc": synthetic_run(100, None, None, None, 50.0, 80.0, 90.0, 0.0),
            },
        }
    return {
        "release": "webscour 0.6.0",
        "date": "2026-01-02",
        "notes": ["synthetic self-test fixture"],
        "runs": {
            "simpleqa-raw-searxng": synthetic_run(100, 40.0, 70.0, 78.0, 31.0, 50.0, 60.0, 2.5),
            "simpleqa-wsc": synthetic_run(100, 55.0, 72.0, 80.0, 35.0, 52.0, 61.0, 0.0),
            "frames-raw-searxng": synthetic_run(100, 20.0, 48.0, 65.0, 4.0, 12.0, 15.0, 0.5),
            "frames-wsc": synthetic_run(100, 33.0, 51.0, 66.0, 7.0, 14.0, 18.0, 0.0),
            "ob-news-raw-searxng": synthetic_run(100, None, None, None, 25.0, 60.0, 88.0, 0.3),
            "ob-news-wsc": synthetic_run(100, None, None, None, 56.0, 82.0, 91.0, 0.0),
        },
    }


def check_svg(path: Path) -> str:
    raw = path.read_text(encoding="utf-8")
    if EM_DASH in raw:
        raise AssertionError(f"{path.name}: contains a forbidden em dash")
    try:
        root = ET.fromstring(raw)
    except ET.ParseError as exc:  # pragma: no cover - failure path
        raise AssertionError(f"{path.name}: not valid XML: {exc}") from exc
    if not root.tag.endswith("svg"):
        raise AssertionError(f"{path.name}: root element is {root.tag}")
    for attr in ("width", "height", "viewBox"):
        if attr not in root.attrib:
            raise AssertionError(f"{path.name}: missing {attr}")
    texts = [node.text or "" for node in root.iter() if node.tag.endswith("text")]
    if not texts:
        raise AssertionError(f"{path.name}: no text nodes")
    return "\n".join(texts)


def run_self_test() -> int:
    backend = detect_png_backend()
    failures = []
    checks = 0

    with tempfile.TemporaryDirectory(prefix="wsc-charts-selftest-") as tmp:
        tmpdir = Path(tmp)
        v05_path = tmpdir / "v05-summary.json"
        v06_path = tmpdir / "v06-summary.json"
        v05_path.write_text(json.dumps(synthetic_summary("v05")), encoding="utf-8")
        v06_path.write_text(json.dumps(synthetic_summary("v06")), encoding="utf-8")

        expected_common = [
            "Retrieval quality by suite",
            "SimpleQA Verified",
            "FRAMES",
            "OB-Company-News",
            "URL@1",
            "URL@5",
            "URL@10",
            "AR@1",
            "AR@5",
            "n=100",
            "--no-cache",
            "$0.00 / 1k",
            "raw-searxng",
            "wsc 0.5.0",
            "Bare-root noise",
            "Cost per 1,000 queries",
            "$0.00",
            "$8.00",
            "$5.00-7.00",
            "Firecrawl Cloud",
            "Tavily",
            "Perplexity API",
        ]
        expected_2 = ["40.0", "30.0", "48.0", "25.0", "2.5%", "0.5%", "0.3%"]
        expected_3 = ["55.0", "33.0", "56.0", "wsc 0.6.0"]

        for tag, extra, files_expect in [
            ("2-series", expected_2, 4),
            ("3-series", expected_3, 4),
        ]:
            out = tmpdir / tag
            v06 = None if tag == "2-series" else load_summary(v06_path)
            written = render_all(
                load_summary(v05_path), v06, out, "both", backend is not None, backend
            )
            svgs = [p for p in written if p.suffix == ".svg"]
            pngs = [p for p in written if p.suffix == ".png"]
            if len(svgs) != files_expect:
                failures.append(f"{tag}: expected {files_expect} SVGs, got {len(svgs)}")
            bundled = []
            for svg in svgs:
                bundled.append(check_svg(svg))
                checks += 1
            joined = "\n".join(bundled).lower()
            for needle in expected_common + extra:
                checks += 1
                if needle.lower() not in joined:
                    failures.append(f"{tag}: missing text {needle!r}")
            if backend:
                if len(pngs) != files_expect:
                    failures.append(
                        f"{tag}: expected {files_expect} PNGs from {backend}, got {len(pngs)}"
                    )
                for png in pngs:
                    checks += 1
                    head = png.read_bytes()[:8]
                    size = png.stat().st_size
                    if head != b"\x89PNG\r\n\x1a\n":
                        failures.append(f"{tag}: {png.name} has no PNG signature")
                    if size < 4096:
                        failures.append(f"{tag}: {png.name} is suspiciously small ({size} bytes)")
                    if png.stat().st_size < png.with_suffix(".svg").stat().st_size / 6:
                        failures.append(f"{tag}: {png.name} looks like a blank render")

    print(f"self-test: png backend = {backend or 'none (SVG only)'}")
    print(f"self-test: {checks} assertions")
    if failures:
        for item in failures:
            print(f"FAIL {item}")
        return 1
    print("self-test: OK (2-series and 3-series, both themes, SVG parse, text, PNG magic)")
    return 0


# --------------------------------------------------------------------------------------
# CLI
# --------------------------------------------------------------------------------------


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="render_charts.py",
        description=(
            "Render the webscour benchmark charts as dependency-free SVG, plus optional 2x PNG. "
            "Reads only benchmark summary JSON, never split JSONL files."
        ),
        epilog=(
            "examples:\n"
            "  python3 benchmarks/render_charts.py --v05 benchmarks/results/v0.5.0-summary.json\n"
            "  python3 benchmarks/render_charts.py --v05 ... --v06 benchmarks/results/v0.6.0-summary.json\n"
            "  python3 benchmarks/render_charts.py --self-test\n"
        ),
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    parser.add_argument(
        "--v05",
        type=Path,
        default=DEFAULT_V05,
        metavar="PATH",
        help=f"baseline summary JSON (default: {DEFAULT_V05.relative_to(REPO_ROOT)})",
    )
    parser.add_argument(
        "--v06",
        type=Path,
        default=None,
        metavar="PATH",
        help="optional newer summary JSON; adds a third series when present",
    )
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=DEFAULT_OUT,
        metavar="PATH",
        help=f"output directory (default: {DEFAULT_OUT.relative_to(REPO_ROOT)})",
    )
    parser.add_argument(
        "--theme",
        choices=["light", "dark", "both"],
        default="both",
        help="which themes to emit (default: both, for a README picture element)",
    )
    png_group = parser.add_mutually_exclusive_group()
    png_group.add_argument(
        "--png",
        dest="png",
        action="store_true",
        default=None,
        help="export 2x PNG (default: on when a PNG backend is available)",
    )
    png_group.add_argument(
        "--no-png",
        dest="png",
        action="store_false",
        help="write SVG only",
    )
    parser.add_argument(
        "--self-test",
        action="store_true",
        help="run offline checks against synthetic summaries, then exit",
    )
    return parser


def main(argv=None) -> int:
    args = build_parser().parse_args(argv)

    if args.self_test:
        return run_self_test()

    backend = detect_png_backend()
    want_png = backend is not None if args.png is None else args.png

    v05 = load_summary(args.v05)
    v06 = load_summary(args.v06) if args.v06 else None

    written = render_all(v05, v06, args.out_dir, args.theme, want_png, backend)

    print(f"series: {'raw-searxng, wsc 0.5.0' if v06 is None else 'raw-searxng, wsc 0.5.0, wsc 0.6.0'}")
    print(f"png backend: {backend if want_png and backend else 'disabled (SVG only)'}")
    for path in written:
        size = path.stat().st_size
        print(f"wrote {path} ({size / 1024.0:.1f} KB)")
    return 0


if __name__ == "__main__":
    sys.exit(main())

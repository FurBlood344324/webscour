#!/usr/bin/env python3
"""render_demo_gif.py: deterministic animated demo GIFs for webscour (`wsc`).

The story is one terminal session in which a coding agent uses wsc twice, once
against the local meta-search and once against the zero-credit IETF RFC source,
then answers from the rows it retrieved while the telemetry strip reports that
nothing was spent.

Every frame is drawn with Pillow from a fixed, hand-built palette, so the same
input yields the same bytes on any machine with the same font. No screen
capture, no browser, no network.

    python3 render_demo_gif.py --help
    python3 render_demo_gif.py --theme both --out-dir assets
    python3 render_demo_gif.py --self-test

Style rules kept on purpose: one signal colour, one depth language (2 px ink
border plus a hard offset shadow), an 8 px rhythm, no gradient, no glow, no
rounded corner, no second accent.
"""

from __future__ import annotations

import argparse
import hashlib
import shutil
import subprocess
import sys
import tempfile
from dataclasses import dataclass, field
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

# --------------------------------------------------------------------------
# Canvas geometry
# --------------------------------------------------------------------------

WIDTH = 900
HEIGHT = 500

FRAME_X0 = 22
FRAME_Y0 = 22
FRAME_X1 = 878
FRAME_Y1 = 478

BORDER = 2
SHADOW = 5

HEADER_H = 48
FOOTER_H = 42
BODY_X = FRAME_X0 + 32
LINE_H = 28
BODY_SIZE = 16
META_SIZE = 12
META_TRACKING = 0.6

HEADER_BOTTOM = FRAME_Y0 + HEADER_H
FOOTER_TOP = FRAME_Y1 - FOOTER_H
BODY_MID = (HEADER_BOTTOM + FOOTER_TOP) // 2

# One signal colour per theme, everything else a neutral at its temperature.
THEME_DARK = "dark"
THEME_LIGHT = "light"

GIF_NAME = "agent-demo-{theme}.gif"


@dataclass(frozen=True)
class Theme:
    """A surface, a neutral ramp and one signal colour."""

    name: str
    page: tuple[int, int, int]
    surface: tuple[int, int, int]
    border: tuple[int, int, int]
    rule: tuple[int, int, int]
    shadow: tuple[int, int, int]
    ink: tuple[int, int, int]
    dim: tuple[int, int, int]
    mute: tuple[int, int, int]
    signal: tuple[int, int, int]


THEMES: dict[str, Theme] = {
    THEME_DARK: Theme(
        name="dark",
        page=(12, 11, 10),
        surface=(26, 24, 20),
        border=(70, 62, 51),
        rule=(48, 43, 36),
        shadow=(0, 0, 0),
        ink=(237, 230, 218),
        dim=(181, 172, 158),
        mute=(146, 137, 124),
        signal=(226, 165, 78),
    ),
    THEME_LIGHT: Theme(
        name="light",
        page=(232, 226, 213),
        surface=(249, 246, 239),
        border=(42, 38, 32),
        rule=(196, 188, 174),
        shadow=(173, 165, 148),
        ink=(28, 25, 21),
        dim=(70, 65, 57),
        mute=(102, 95, 84),
        signal=(122, 76, 10),
    ),
}

STYLE = {
    "ink": ("ink", False),
    "dim": ("dim", False),
    "mute": ("mute", False),
    "sig": ("signal", False),
    "bold": ("ink", True),
    "bsig": ("signal", True),
}

# --------------------------------------------------------------------------
# Faithful content (one place, so the em dash check can walk all of it)
# --------------------------------------------------------------------------

HEADER_RUNS = [
    ("bold", "agent-session"),
    ("mute", "  |  "),
    ("dim", "webscour (wsc)"),
    ("mute", "  |  "),
    ("dim", "0 API keys"),
    ("mute", "  |  "),
    ("bsig", "$0.00 / 1k"),
]

S1_LINES = [
    [("sig", "> "), ("dim", "Task: "),
     ("ink", "Verify Rust tokio::select! cancellation safety and RFC 9438 CUBIC spec")],
    None,
    [("sig", "$ "), ("ink", 'wsc search "rust tokio select cancellation safety" --limit 3')],
    [],
    None,
    [("sig", "1."), ("ink", " Select | Tokio - An asynchronous Rust runtime")],
    [("mute", "   https://tokio.rs/tokio/tutorial/select"), ("dim", "  [yahoo, seznam]")],
    [("sig", "2."), ("ink", " tokio::select - Rust Docs")],
    [("mute", "   https://docs.rs/tokio/latest/tokio/macro.select.html"),
     ("dim", "  [purili, fynd]")],
    [("sig", "3."), ("ink", " Cancellation Safety in Async Rust")],
    [("mute", "   https://sunshowers.io/posts/cancelling-async-rust/"),
     ("dim", "  [abcnyheter]")],
]

S1_SPINNER_TEXT = "querying local SearXNG + ranking..."
S1_OK = [("dim", "  ok"), ("mute", "   local SearXNG answered in 0.38 s")]

S2_LINES = [
    [("sig", "$ "), ("ink", 'wsc search "rfc 9438" --source rfc --limit 2')],
    [],
    None,
    [("sig", "1."), ("ink", " RFC 9438: CUBIC for Fast and Long-Distance Networks")],
    [("mute", "   https://datatracker.ietf.org/doc/html/rfc9438"), ("dim", "  [rfc]")],
]

S2_SPINNER_TEXT = "one request, keyless, datatracker.ietf.org"
S2_OK = [("dim", "  ok"), ("mute", "   IETF Datatracker answered in 0.21 s")]

S3_LINES = [
    [("sig", "> "), ("dim", "Answer"), ("mute", "  grounded in the rows above")],
    None,
    [("ink", "  tokio::select! drops the losing branch: only futures that are")],
    [("ink", "  cancel-safe at their await points may be polled. CUBIC: RFC 9438.")],
    None,
    [("dim", "  sources  "), ("mute", "tokio.rs/tokio/tutorial/select")],
    [("dim", "           "), ("mute", "docs.rs/tokio/latest/tokio/macro.select.html")],
    [("dim", "           "), ("mute", "datatracker.ietf.org/doc/html/rfc9438")],
]

ROW_GAPS = {5: 8, 7: 8, 9: 8}

FOOTER_SEGS = [
    [("ink", "2 tool calls")],
    [("mute", "  |  "), ("ink", "0 bare roots")],
    [("mute", "  |  "), ("ink", "4 deps")],
    [("mute", "  |  "), ("ink", "0 API keys")],
    [("mute", "  |  "), ("sig", "$0.00 spent")],
]

# A dot meter that fills and empties again: one frame is legible on its own,
# which a single-dot rotation is not at 16 px.
SPINNERS = ["\u2801", "\u2803", "\u2807", "\u2847", "\u28c7", "\u28e7", "\u28f7", "\u28ff",
            "\u28f7", "\u28e7", "\u28c7", "\u2847", "\u2807", "\u2803"]
SPINNERS_ASCII = ["-", "\\", "|", "/"]

EM_DASH = "\u2014"


# --------------------------------------------------------------------------
# Fonts
# --------------------------------------------------------------------------

FONT_CANDIDATES = [
    ("/usr/share/fonts/TTF/JetBrainsMonoNerdFontMono-Regular.ttf",
     "/usr/share/fonts/TTF/JetBrainsMonoNerdFontMono-Bold.ttf"),
    ("/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Regular.ttf",
     "/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Bold.ttf"),
    ("/usr/share/fonts/TTF/MesloLGMDZNerdFontMono-Regular.ttf",
     "/usr/share/fonts/TTF/MesloLGMDZNerdFontMono-Bold.ttf"),
    ("/usr/share/fonts/TTF/DejaVuSansMono.ttf",
     "/usr/share/fonts/TTF/DejaVuSansMono-Bold.ttf"),
    ("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
     "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf"),
    ("/usr/share/fonts/liberation/LiberationMono-Regular.ttf",
     "/usr/share/fonts/liberation/LiberationMono-Bold.ttf"),
]


def font_paths() -> tuple[Path, Path]:
    """Return (regular, bold) font files, preferring a real terminal face."""
    for regular, bold in FONT_CANDIDATES:
        rp, bp = Path(regular), Path(bold)
        if rp.is_file():
            return rp, (bp if bp.is_file() else rp)
    match = shutil.which("fc-match")
    if match:
        try:
            out = subprocess.run(
                [match, "--format=%{file}", "monospace:style=Regular"],
                capture_output=True, text=True, timeout=10, check=True,
            ).stdout.strip()
            if out and Path(out).is_file():
                found = Path(out)
                candidates = list(found.parent.glob(found.stem + "*Bold*.ttf"))
                return found, (candidates[0] if candidates else found)
        except (OSError, subprocess.SubprocessError):
            pass
    raise SystemExit("no monospace font found; install DejaVu Sans Mono or JetBrains Mono")


def font_name(path: Path) -> str:
    stem = path.stem.replace("-Regular", "")
    stem = stem.replace("JetBrainsMono", "JetBrains Mono ")
    stem = stem.replace("NerdFontMono", "Nerd Font Mono").strip()
    return stem


def load_fonts() -> dict[tuple[int, bool], ImageFont.FreeTypeFont]:
    regular, bold = font_paths()
    fonts: dict[tuple[int, bool], ImageFont.FreeTypeFont] = {}
    for size in (BODY_SIZE, META_SIZE):
        fonts[(size, False)] = ImageFont.truetype(str(regular), size)
        fonts[(size, True)] = ImageFont.truetype(str(bold), size)
    return fonts


def glyph_supported(font: ImageFont.FreeTypeFont, char: str) -> bool:
    """A glyph is present when it does not render as the notdef box."""

    def mask(ch: str) -> bytes:
        canvas = Image.new("L", (32, 32), 0)
        ImageDraw.Draw(canvas).text((4, 4), ch, font=font, fill=255)
        return canvas.tobytes()

    if char == " ":
        return True
    return mask(char) != mask("\ue000")


def spinner_glyphs(font: ImageFont.FreeTypeFont) -> list[str]:
    if all(glyph_supported(font, c) for c in SPINNERS):
        return SPINNERS
    return SPINNERS_ASCII


# --------------------------------------------------------------------------
# Palette: built from the theme, never sampled from the frames, so it is
# identical on every run and every frame shares one global colour table.
# --------------------------------------------------------------------------


def mix(a: tuple[int, int, int], b: tuple[int, int, int], t: float) -> tuple[int, int, int]:
    return tuple(int(round(a[i] + (b[i] - a[i]) * t)) for i in range(3))  # type: ignore


def palette_colors(theme: Theme, levels: int = 10) -> list[tuple[int, int, int]]:
    backgrounds = [theme.surface, theme.page, theme.border]
    inks = [theme.ink, theme.dim, theme.mute, theme.signal, theme.rule,
            theme.shadow, theme.border]
    colors: list[tuple[int, int, int]] = []
    for bg in backgrounds:
        for ink in inks:
            for step in range(levels):
                color = mix(bg, ink, step / (levels - 1))
                if color not in colors:
                    colors.append(color)
    return colors


def palette_image(colors: list[tuple[int, int, int]]) -> Image.Image:
    entries = colors[:256]
    flat: list[int] = []
    for color in entries:
        flat.extend(color)
    flat.extend(list(entries[-1]) * (256 - len(entries)))
    image = Image.new("P", (1, 1))
    image.putpalette(flat)
    return image


# --------------------------------------------------------------------------
# Contrast, measured rather than assumed
# --------------------------------------------------------------------------


def luminance(color: tuple[int, int, int]) -> float:
    def channel(value: int) -> float:
        c = value / 255.0
        return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4

    r, g, b = (channel(v) for v in color)
    return 0.2126 * r + 0.7152 * g + 0.0722 * b


def contrast(a: tuple[int, int, int], b: tuple[int, int, int]) -> float:
    hi, lo = sorted((luminance(a), luminance(b)), reverse=True)
    return (hi + 0.05) / (lo + 0.05)


def contrast_report(theme: Theme) -> list[tuple[str, float]]:
    pairs = [
        ("ink", theme.ink),
        ("dim", theme.dim),
        ("mute", theme.mute),
        ("signal", theme.signal),
    ]
    return [(name, contrast(color, theme.surface)) for name, color in pairs]


# --------------------------------------------------------------------------
# State and rendering
# --------------------------------------------------------------------------


def runs_len(runs) -> int:
    return sum(len(text) for _, text in runs)


def reveal(runs, count: int):
    """Cut a run list down to its first count characters, keeping styles."""
    out = []
    left = count
    for style, text in runs:
        if left <= 0:
            break
        take = min(left, len(text))
        out.append((style, text[:take]))
        left -= take
    return out


@dataclass
class State:
    lines: list = field(default_factory=list)
    shown: list = field(default_factory=list)
    gaps: dict[int, int] = field(default_factory=dict)
    offsets: list = field(default_factory=list)
    top: int = 0
    cursor: tuple[int, int] | None = None
    cursor_on: bool = True
    footer: list = field(default_factory=list)
    footer_on: bool = False
    marker_signal: bool = True

    def load(self, template: list, gaps: dict[int, int] | None = None) -> None:
        self.lines = [None if line is None else list(line) for line in template]
        self.shown = [0 for _ in template]
        self.gaps = dict(gaps or {})
        self._layout()
        self.cursor = None
        self.cursor_on = True

    def _layout(self) -> None:
        """Place the block on the 28 px grid, with named 8 px group gaps."""
        self.offsets = []
        y = 0
        for index in range(len(self.lines)):
            y += self.gaps.get(index, 0)
            self.offsets.append(y)
            y += LINE_H
        height = y
        self.top = BODY_MID - height // 2

    def line_top(self, index: int) -> int:
        if 0 <= index < len(self.offsets):
            return self.top + self.offsets[index]
        return self.top

    def clear(self) -> None:
        self.lines = []
        self.shown = []
        self.offsets = []
        self.cursor = None
        self.footer = []
        self.footer_on = False

    def set_line(self, index: int, runs) -> None:
        self.lines[index] = list(runs)
        self.shown[index] = runs_len(runs)

    def show_line(self, index: int) -> None:
        line = self.lines[index]
        self.shown[index] = 0 if line is None else runs_len(line)

    def hide_line(self, index: int) -> None:
        self.shown[index] = 0


def role_colors(theme: Theme) -> dict[str, tuple[int, int, int]]:
    return {
        "ink": theme.ink,
        "dim": theme.dim,
        "mute": theme.mute,
        "signal": theme.signal,
    }


def draw_runs(draw: ImageDraw.ImageDraw, x: float, y: int, runs, fonts, size: int,
              colors: dict[str, tuple[int, int, int]], tracking: float = 0.0) -> float:
    """Draw styled runs on one baseline; return the pen x after the last glyph."""
    for style, text in runs:
        role, bold = STYLE[style]
        font = fonts[(size, bold)]
        draw.text((round(x), y), text, font=font, fill=colors[role], anchor="ls")
        x += font.getlength(text) + tracking * len(text)
    return x


def render_frame(state: State, theme: Theme, fonts) -> Image.Image:
    colors = role_colors(theme)
    image = Image.new("RGB", (WIDTH, HEIGHT), theme.page)
    draw = ImageDraw.Draw(image)

    # One depth language: ink border plus a hard offset shadow, no blur.
    draw.rectangle([FRAME_X0 + SHADOW, FRAME_Y0 + SHADOW,
                    FRAME_X1 + SHADOW, FRAME_Y1 + SHADOW], fill=theme.shadow)
    draw.rectangle([FRAME_X0, FRAME_Y0, FRAME_X1, FRAME_Y1], fill=theme.surface)
    draw.rectangle([FRAME_X0, FRAME_Y0, FRAME_X1, FRAME_Y1],
                   outline=theme.border, width=BORDER)

    header_cy = (FRAME_Y0 + HEADER_BOTTOM) // 2
    draw_runs(draw, BODY_X, header_cy, HEADER_RUNS, fonts, META_SIZE,
              colors, META_TRACKING)

    # One live cell, right aligned: the only chrome the header carries.
    cell = 6
    cell_x = FRAME_X1 - BORDER - 22
    cell_y = header_cy - cell // 2
    draw.rectangle([cell_x, cell_y, cell_x + cell, cell_y + cell],
                   fill=theme.signal)

    draw.line([(FRAME_X0 + BORDER, HEADER_BOTTOM),
               (FRAME_X1 - BORDER, HEADER_BOTTOM)], fill=theme.rule, width=1)
    draw.line([(FRAME_X0 + BORDER, FOOTER_TOP),
               (FRAME_X1 - BORDER, FOOTER_TOP)], fill=theme.rule, width=1)

    body = fonts[(BODY_SIZE, False)]
    ascent, descent = body.getmetrics()
    leading = (LINE_H - (ascent + descent)) // 2
    cell_w = body.getlength("M")

    for index, line in enumerate(state.lines):
        visible = state.shown[index] if index < len(state.shown) else 0
        if line is None or visible <= 0:
            continue
        baseline = state.line_top(index) + leading + ascent
        draw_runs(draw, BODY_X, baseline, reveal(line, visible), fonts, BODY_SIZE, colors)

    # Block cursor: after the revealed text of its line, or at that line's start.
    if state.cursor is not None and state.cursor_on:
        ci, count = state.cursor
        baseline = state.line_top(ci) + leading + ascent
        x = BODY_X
        if 0 <= ci < len(state.lines) and state.lines[ci] is not None and count > 0:
            x = BODY_X + sum(fonts[(BODY_SIZE, False)].getlength(text)
                             for _, text in reveal(state.lines[ci], count)) + 1
        draw.rectangle([round(x), baseline - ascent + 2,
                        round(x) + int(round(cell_w)) - 3, baseline + descent - 1],
                       fill=theme.ink)

    if state.footer_on and state.footer:
        footer_cy = (FOOTER_TOP + FRAME_Y1) // 2
        marker = theme.signal if state.marker_signal else theme.border
        draw.rectangle([BODY_X, footer_cy - 6, BODY_X + 2, footer_cy + 6], fill=marker)
        draw_runs(draw, BODY_X + 14, footer_cy, state.footer, fonts, META_SIZE,
                  colors, META_TRACKING * 0.5)

    return image


class Recorder:
    """Holds a state, renders on demand, and merges frames that repeat."""

    def __init__(self, theme: Theme, palette: Image.Image, fonts):
        self.theme = theme
        self.palette = palette
        self.fonts = fonts
        self.state = State()
        self.frames: list[Image.Image] = []
        self.durations: list[int] = []
        self._last: str | None = None

    def hold(self, delay_ms: int) -> None:
        assert delay_ms > 0, "every frame needs a positive duration"
        frame = render_frame(self.state, self.theme, self.fonts)
        quantized = frame.quantize(palette=self.palette, dither=Image.Dither.NONE)
        digest = hashlib.blake2b(quantized.tobytes(), digest_size=8).hexdigest()
        if digest == self._last:
            self.durations[-1] += delay_ms
            return
        self._last = digest
        self.frames.append(quantized)
        self.durations.append(delay_ms)

    def type_line(self, index: int, step: int = 2, delay_ms: int = 40) -> None:
        """Reveal a line glyph by glyph, carrying the cursor with it."""
        total = runs_len(self.state.lines[index])
        for count in range(step, total + 1, step):
            self.state.shown[index] = min(count, total)
            self.state.cursor = (index, self.state.shown[index])
            self.hold(delay_ms)
        self.state.shown[index] = total
        self.state.cursor = (index, total)
        self.hold(delay_ms)


def spinner_line(glyph: str, text: str) -> list:
    """Status gutter: indicator at column 2, its word at column 6."""
    return [("mute", "  "), ("sig", glyph), ("mute", "   " + text)]


def scene_pause(rec: Recorder, delay_ms: int = 160) -> None:
    rec.state.clear()
    rec.hold(delay_ms)


# --------------------------------------------------------------------------
# The storyboard
# --------------------------------------------------------------------------


def storyboard(rec: Recorder, fonts) -> None:
    spin = spinner_glyphs(fonts[(BODY_SIZE, False)])
    st = rec.state

    # ---------------- Scene 1: general web, keyless, three rows -------------
    st.load(S1_LINES, gaps=ROW_GAPS)
    st.cursor = (0, 0)
    rec.hold(420)
    st.cursor_on = False
    rec.hold(360)
    st.cursor_on = True
    rec.hold(300)

    rec.type_line(0, step=2, delay_ms=40)
    st.cursor = (1, 0)
    rec.hold(220)

    rec.type_line(2, step=3, delay_ms=40)
    st.cursor = None

    for index in range(12):
        st.set_line(3, spinner_line(spin[index % len(spin)], S1_SPINNER_TEXT))
        rec.hold(70)
    st.set_line(3, S1_OK)
    rec.hold(240)

    for index in (5, 6, 7, 8, 9, 10):
        st.show_line(index)
        rec.hold(170 if index % 2 == 1 else 150)
    rec.hold(700)

    # ---------------- Scene 2: zero-credit specialist source ----------------
    scene_pause(rec, 180)
    st.load(S2_LINES)
    st.cursor = (0, 0)
    rec.type_line(0, step=3, delay_ms=40)
    st.cursor = None

    for index in range(5):
        st.set_line(1, spinner_line(spin[index % len(spin)], S2_SPINNER_TEXT))
        rec.hold(80)
    st.set_line(1, S2_OK)
    rec.hold(200)

    for index in (3, 4):
        st.show_line(index)
        rec.hold(180 if index == 3 else 150)
    rec.hold(950)

    # ---------------- Scene 3: grounded answer plus telemetry ---------------
    scene_pause(rec, 180)
    st.load(S3_LINES)
    st.cursor = (0, 0)
    rec.type_line(0, step=3, delay_ms=30)
    st.cursor = (1, 0)
    rec.hold(200)
    rec.type_line(2, step=3, delay_ms=30)
    st.cursor = (3, 0)
    rec.hold(160)
    rec.type_line(3, step=3, delay_ms=30)
    st.cursor = None

    for index in (5, 6, 7):
        st.show_line(index)
        rec.hold(140)
    rec.hold(200)

    footer: list = []
    for segment in FOOTER_SEGS:
        footer = footer + list(segment)
        st.footer = list(footer)
        st.footer_on = True
        rec.hold(110)

    # Hold, with the marker pulsing, then a clean sweep back to an empty prompt.
    for _ in range(6):
        st.marker_signal = not st.marker_signal
        rec.hold(210)

    st.hide_line(7)
    st.hide_line(6)
    st.hide_line(5)
    rec.hold(80)
    st.hide_line(3)
    st.hide_line(2)
    st.hide_line(0)
    rec.hold(80)
    st.clear()
    rec.hold(90)
    # The closing frame must sit exactly where the opening frame does, or the
    # loop shows a jump: empty scene 1, hidden lines, cursor on its first line.
    st.load(S1_LINES, gaps=ROW_GAPS)
    st.cursor = (0, 0)
    st.cursor_on = True
    rec.hold(300)
    st.cursor_on = False
    rec.hold(220)


# --------------------------------------------------------------------------
# Build and write
# --------------------------------------------------------------------------


def build_frames(theme_name: str, fonts) -> tuple[list[Image.Image], list[int]]:
    theme = THEMES[theme_name]
    palette = palette_image(palette_colors(theme))
    rec = Recorder(theme, palette, fonts)
    storyboard(rec, fonts)
    return rec.frames, rec.durations


def write_gif(frames: list[Image.Image], durations: list[int], path: Path) -> int:
    path.parent.mkdir(parents=True, exist_ok=True)
    frames[0].save(
        path,
        format="GIF",
        save_all=True,
        append_images=frames[1:],
        duration=durations,
        loop=0,
        optimize=True,
        disposal=1,
    )
    return path.stat().st_size


def gif_header(path: Path) -> tuple[str, int, int]:
    raw = path.read_bytes()[:10]
    magic = raw[:6].decode("ascii", "replace")
    width = int.from_bytes(raw[6:8], "little")
    height = int.from_bytes(raw[8:10], "little")
    return magic, width, height


def validate_gif(path: Path, *, min_frames: int = 11, min_bytes: int = 10 * 1024) -> list[str]:
    problems: list[str] = []
    magic, width, height = gif_header(path)
    if magic != "GIF89a":
        problems.append(f"{path.name}: header is {magic!r}, expected GIF89a")
    if (width, height) != (WIDTH, HEIGHT):
        problems.append(f"{path.name}: {width}x{height}, expected {WIDTH}x{HEIGHT}")
    with Image.open(path) as image:
        frames = getattr(image, "n_frames", 1)
    if frames < min_frames:
        problems.append(f"{path.name}: {frames} frames, need at least {min_frames}")
    size = path.stat().st_size
    if size < min_bytes:
        problems.append(f"{path.name}: {size} bytes, need at least {min_bytes}")
    return problems


def all_text() -> list[str]:
    """Every string the renderer can draw, for the em dash audit."""
    texts = [S1_SPINNER_TEXT, S2_SPINNER_TEXT]
    for line in S1_LINES + S2_LINES + S3_LINES:
        if line:
            texts.extend(text for _, text in line)
    for segment in FOOTER_SEGS:
        texts.extend(text for _, text in segment)
    texts.extend(text for _, text in HEADER_RUNS)
    texts.extend(S1_OK + [t for _, t in S2_OK])
    return texts


def audit_source(path: Path) -> list[str]:
    problems: list[str] = []
    source = path.read_text(encoding="utf-8")
    hits = [index for index, char in enumerate(source) if char == EM_DASH]
    if hits:
        problems.append(f"{path.name}: {len(hits)} U+2014 em dash(es) at offsets {hits[:8]}")
    for text in all_text():
        if EM_DASH in text:
            problems.append(f"rendered text contains U+2014: {text!r}")
    return problems


def report(theme_name: str, path: Path, frames: list[Image.Image],
           durations: list[int], fonts_path: Path) -> None:
    size = path.stat().st_size
    seconds = sum(durations) / 1000.0
    magic, width, height = gif_header(path)
    print(f"theme      {theme_name}")
    print(f"file       {path}")
    print(f"format     {magic}  {width}x{height}")
    print(f"font       {font_name(fonts_path)}  {BODY_SIZE}px body, {META_SIZE}px meta")
    print(f"frames     {len(frames)}  ({seconds:.1f} s at {len(frames) / seconds:.1f} fps)")
    print(f"size       {size:,} bytes  ({size / 1024:.0f} KB)")
    for name, ratio in contrast_report(THEMES[theme_name]):
        print(f"contrast   {name:<7} {ratio:.2f}:1 on surface")


# --------------------------------------------------------------------------
# CLI
# --------------------------------------------------------------------------


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        prog="render_demo_gif.py",
        description="Render the wsc agent demo GIFs (dark, light, or both) from "
                    "a fixed palette. Deterministic: same input, same bytes.",
        formatter_class=argparse.RawDescriptionHelpFormatter,
        epilog="""examples:
  python3 render_demo_gif.py --theme both --out-dir assets
  python3 render_demo_gif.py --theme dark
  python3 render_demo_gif.py --self-test
""",
    )
    parser.add_argument("--theme", choices=["dark", "light", "both"], default="both",
                        help="which surface to render (default: both)")
    parser.add_argument("--out-dir", default="assets",
                        help="output directory, relative to this script (default: assets)")
    parser.add_argument("--self-test", action="store_true",
                        help="render one GIF into a temp dir and verify header, "
                             "size, frame count, text and palette")
    return parser.parse_args(argv)


def resolve_out_dir(value: str) -> Path:
    directory = Path(value).expanduser()
    if not directory.is_absolute():
        directory = Path(__file__).resolve().parent / directory
    return directory


def self_test() -> int:
    problems: list[str] = []
    script = Path(__file__).resolve()
    print(f"self-test  {script}")

    problems.extend(audit_source(script))
    if not problems:
        print("text       no U+2014 em dash in source or in any rendered string")

    fonts = load_fonts()
    regular, _ = font_paths()
    print(f"font       {font_name(regular)}")

    bar = ImageFont.truetype(str(regular), BODY_SIZE)
    if glyph_supported(bar, "\u280b"):
        print("spinner    braille glyphs present in the font")
    else:
        print("spinner    braille absent, ASCII spinner fallback selected")

    for theme_name in (THEME_DARK, THEME_LIGHT):
        theme = THEMES[theme_name]
        for name, ratio in contrast_report(theme):
            if ratio < 4.5:
                problems.append(f"{theme_name}: {name} at {ratio:.2f}:1 is under 4.5:1")
    if not problems:
        print("contrast   every text role is at or above 4.5:1 on its surface")

    overflow = []
    body = ImageFont.truetype(str(regular), BODY_SIZE)
    limit = FRAME_X1 - BORDER - BODY_X
    widest = 0.0
    for line in S1_LINES + S2_LINES + S3_LINES:
        if not line:
            continue
        width = width_of(body, line)
        widest = max(widest, width)
        if width > limit:
            overflow.append((width, text_of(line)))
    if overflow:
        for width, text in overflow:
            problems.append(f"line overflows the frame at {width:.0f}px: {text!r}")
    else:
        print(f"layout     body lines fit {limit}px, widest {widest:.0f}px")

    with tempfile.TemporaryDirectory(prefix="wsc-gif-") as tmp:
        out = Path(tmp)
        frames, durations = build_frames(THEME_DARK, fonts)
        path = out / GIF_NAME.format(theme=THEME_DARK)
        write_gif(frames, durations, path)
        problems.extend(validate_gif(path))
        size = path.stat().st_size
        print(f"render     {len(frames)} frames, {sum(durations) / 1000:.1f} s, "
              f"{size:,} bytes into {out}")
        if not problems:
            print(f"verify     GIF89a, {WIDTH}x{HEIGHT}, {len(frames)} frames, {size:,} bytes")

    if problems:
        print("\nFAIL")
        for problem in problems:
            print(f"  {problem}")
        return 1
    print("\nPASS")
    return 0


def text_of(line) -> str:
    return "".join(text for _, text in line)


def width_of(font, line) -> float:
    return sum(font.getlength(text) for _, text in line)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    if args.self_test:
        return self_test()

    fonts = load_fonts()
    regular, _ = font_paths()
    out_dir = resolve_out_dir(args.out_dir)
    themes = [THEME_DARK, THEME_LIGHT] if args.theme == "both" else [args.theme]

    hard_failures = 0
    for theme_name in themes:
        frames, durations = build_frames(theme_name, fonts)
        path = out_dir / GIF_NAME.format(theme=theme_name)
        write_gif(frames, durations, path)
        problems = validate_gif(path)
        report(theme_name, path, frames, durations, regular)
        print()
        for problem in problems:
            print(f"  FAIL {problem}")
        hard_failures += len(problems)

    return 1 if hard_failures else 0


if __name__ == "__main__":
    sys.exit(main())

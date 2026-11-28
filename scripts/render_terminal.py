#!/usr/bin/env python3
"""Render real terminal sessions of Forvi to SVG for the README.

Runs a command in a pseudo-terminal, emulates the screen with `pyte`
(`pip install pyte`) and writes what a terminal would show. Nothing is
edited by hand: every frame is the program's own output.

  scripts/render_terminal.py doctor OUT.svg [--cols 112]
  scripts/render_terminal.py tui OUT.svg [--cols 112 --rows 30]

Run inside the demo repository (`scripts/demo.sh up`). `forvi` must be on
PATH or given with --bin.
"""

import argparse
import fcntl
import html
import os
import pty
import select
import struct
import termios
import time

import pyte

PALETTE = {
    "default": "#d6dbe1",
    "black": "#3b4252",
    "red": "#ff6b6b",
    "green": "#7ee787",
    "yellow": "#f2cc60",
    "blue": "#79c0ff",
    "magenta": "#d2a8ff",
    "cyan": "#56d4dd",
    "white": "#e6edf3",
    "brightblack": "#7d8590",
    "brightred": "#ffa198",
    "brightgreen": "#a5f3a5",
    "brightyellow": "#f8e3a1",
    "brightblue": "#a5d6ff",
    "brightmagenta": "#e2c5ff",
    "brightcyan": "#a2eef3",
    "brightwhite": "#ffffff",
}
BG = "#0d1117"
CHAR_W, LINE_H, FONT = 8.4, 19, 14
PAD_X, PAD_TOP, PAD_BOTTOM = 20, 46, 18


def color(name, default):
    if name == "default":
        return default
    if name in PALETTE:
        return PALETTE[name]
    if len(name) == 6 and all(c in "0123456789abcdefABCDEF" for c in name):
        return "#" + name
    return default


class Session:
    def __init__(self, argv, cols, rows):
        self.screen = pyte.Screen(cols, rows)
        self.stream = pyte.ByteStream(self.screen)
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            os.environ["TERM"] = "xterm-256color"
            os.environ.pop("NO_COLOR", None)
            os.execvp(argv[0], argv)
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))

    def feed(self, data):
        self.stream.feed(data)

    def pump(self, seconds):
        end = time.time() + seconds
        while time.time() < end:
            ready, _, _ = select.select([self.fd], [], [], 0.05)
            if ready:
                try:
                    data = os.read(self.fd, 65536)
                except OSError:
                    return False
                if not data:
                    return False
                self.stream.feed(data)
        return True

    def send(self, keys):
        os.write(self.fd, keys)

    def wait(self):
        while self.pump(0.2):
            pass
        os.waitpid(self.pid, 0)

    def snapshot(self, rows=None):
        lines = []
        for y in range(rows if rows is not None else self.screen.lines):
            line = self.screen.buffer[y]
            lines.append([line[x] for x in range(self.screen.columns)])
        return lines


def used_rows(screen):
    last = 0
    for y in range(screen.lines):
        if "".join(screen.buffer[y][x].data for x in range(screen.columns)).strip():
            last = y
    return last + 1


def frame_svg(cells):
    """SVG elements for one screen: background runs, then text runs."""
    out = []
    for y, row in enumerate(cells):
        top = PAD_TOP + y * LINE_H
        x = 0
        while x < len(row):
            c = row[x]
            fg = color(c.fg, PALETTE["default"])
            bg = color(c.bg, None) if c.bg != "default" else None
            if c.reverse:
                fg, bg = (bg or BG), fg
            run_start, text = x, []
            while x < len(row):
                d = row[x]
                dfg = color(d.fg, PALETTE["default"])
                dbg = color(d.bg, None) if d.bg != "default" else None
                if d.reverse:
                    dfg, dbg = (dbg or BG), dfg
                if (dfg, dbg, d.bold) != (fg, bg, c.bold):
                    break
                text.append(d.data or " ")
                x += 1
            left = PAD_X + run_start * CHAR_W
            width = (x - run_start) * CHAR_W
            if bg:
                out.append(f'<rect x="{left:.1f}" y="{top:.1f}" width="{width:.1f}" height="{LINE_H}" fill="{bg}"/>')
            s = "".join(text)
            if s.strip():
                weight = ' font-weight="700"' if c.bold else ""
                out.append(
                    f'<text x="{left:.1f}" y="{top + LINE_H - 5:.1f}" fill="{fg}"{weight} '
                    f'textLength="{width:.1f}" lengthAdjust="spacingAndGlyphs">{html.escape(s)}</text>'
                )
    return out


def write_svg(path, frames, title, cols, rows, hold=3.0):
    width = PAD_X * 2 + cols * CHAR_W
    height = PAD_TOP + rows * LINE_H + PAD_BOTTOM
    parts = [
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{width:.0f}" height="{height:.0f}" '
        f'viewBox="0 0 {width:.0f} {height:.0f}" role="img" aria-label="{html.escape(title)}">',
        f"<title>{html.escape(title)}</title>",
        "<style>text{font-family:ui-monospace,SFMono-Regular,Menlo,Consolas,'Liberation Mono',monospace;"
        f"font-size:{FONT}px;white-space:pre}}",
    ]
    n = len(frames)
    if n > 1:
        total = hold * n
        for i in range(n):
            a, b = 100 * i / n, 100 * (i + 1) / n
            parts.append(
                f"@keyframes f{i}{{0%,{a:.2f}%{{opacity:0}}{a + 0.01:.2f}%,{b:.2f}%{{opacity:1}}"
                f"{b + 0.01:.2f}%,100%{{opacity:0}}}}"
                f".f{i}{{opacity:0;animation:f{i} {total:.1f}s step-end infinite}}"
            )
    parts.append("</style>")
    parts.append(f'<rect width="{width:.0f}" height="{height:.0f}" rx="10" fill="{BG}"/>')
    parts.append(f'<rect x="0.5" y="0.5" width="{width - 1:.0f}" height="{height - 1:.0f}" rx="10" fill="none" stroke="#30363d"/>')
    for i, c in enumerate(["#ff5f57", "#febc2e", "#28c840"]):
        parts.append(f'<circle cx="{20 + i * 20}" cy="20" r="6" fill="{c}"/>')
    parts.append(
        f'<text x="{width / 2:.0f}" y="25" fill="#7d8590" text-anchor="middle" '
        f'style="font-size:12px">{html.escape(title)}</text>'
    )
    for i, cells in enumerate(frames):
        cls = f' class="f{i}"' if n > 1 else ""
        parts.append(f"<g{cls}>")
        parts.extend(frame_svg(cells))
        parts.append("</g>")
    parts.append("</svg>")
    with open(path, "w") as f:
        f.write("\n".join(parts) + "\n")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("mode", choices=["doctor", "tui"])
    ap.add_argument("out")
    ap.add_argument("--bin", default="forvi")
    ap.add_argument("--cols", type=int, default=112)
    ap.add_argument("--rows", type=int, default=30)
    ap.add_argument("--title", default="forvi")
    a = ap.parse_args()

    if a.mode == "doctor":
        s = Session([a.bin, "doctor"], a.cols, 200)
        s.feed(b"\x1b[32m$\x1b[0m forvi doctor\r\n")
        s.wait()
        rows = used_rows(s.screen)
        write_svg(a.out, [s.snapshot(rows)], a.title, a.cols, rows)
    else:
        s = Session([a.bin, "tui"], a.cols, a.rows)
        s.pump(3.0)
        frames = [s.snapshot()]
        # The worktree inspector first, then the findings with evidence.
        for key in (b"2", b"j", b"j"):
            s.send(key)
            s.pump(0.6)
            frames.append(s.snapshot())
        s.send(b"q")
        s.wait()
        write_svg(a.out, frames, a.title, a.cols, a.rows)


if __name__ == "__main__":
    main()

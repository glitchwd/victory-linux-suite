#!/usr/bin/env python3
"""Render the Markdown docs in this folder to the static HTML used by GitHub Pages.

No third-party dependency: a small, deliberately limited Markdown subset.

    python3 docs/build-html.py

Supported: headings, paragraphs, fenced code blocks, GFM tables, ordered and unordered
lists (with an explicit `start` when a list resumes at a higher number), blockquotes,
horizontal rules, and inline `code`, **bold** and [links](url) / <autolinks>.

Pages produced: onboarding.html, troubleshooting.html, setup.html, audit.html.
index.html is hand-written.
"""
from __future__ import annotations

import html
import pathlib
import re

DOCS = pathlib.Path(__file__).resolve().parent

PAGES = [
    ("ONBOARDING.md", "onboarding.html", "Onboarding", "From a blank machine to playing."),
    ("TROUBLESHOOTING.md", "troubleshooting.html", "Troubleshooting", "Symptom → cause → fix."),
    ("SETUP.md", "setup.html", "Setup", "System packages, prefix, runtime, prepare."),
    ("AUDIT.md", "audit.html", "Audit", "Runtime compatibility contract and checks."),
]

NAV = [
    ("index.html", "Overview"),
    ("onboarding.html", "Onboarding"),
    ("troubleshooting.html", "Troubleshooting"),
    ("setup.html", "Setup"),
    ("audit.html", "Audit"),
]

REPO = "https://github.com/glitchwd/victory-linux-suite"

# Markdown docs are rendered as sibling HTML pages; rewrite those links.
DOC_LINKS = {
    "ONBOARDING.md": "onboarding.html",
    "TROUBLESHOOTING.md": "troubleshooting.html",
    "SETUP.md": "setup.html",
    "AUDIT.md": "audit.html",
}


def inline(text: str) -> str:
    text = html.escape(text, quote=False)
    # inline code first, so its content is not touched by the other rules
    text = re.sub(r"`([^`]+)`", r"<code>\1</code>", text)
    text = re.sub(r"\*\*([^*]+)\*\*", r"<strong>\1</strong>", text)
    text = re.sub(r"(?<!\*)\*([^*\n]+)\*(?!\*)", r"<em>\1</em>", text)
    text = re.sub(r"\[([^\]]+)\]\(([^)]+)\)", r'<a href="\2">\1</a>', text)
    text = re.sub(r"&lt;(https?://[^\s&]+)&gt;", r'<a href="\1">\1</a>', text)
    # Point doc cross-links at the generated HTML page.
    def fix_href(m: re.Match) -> str:
        href = m.group(1)
        path, _, frag = href.partition("#")
        base = path.rsplit("/", 1)[-1]
        if base in DOC_LINKS:
            href = DOC_LINKS[base] + (f"#{frag}" if frag else "")
        return f'href="{href}"'

    return re.sub(r'href="([^"]+\.md[^"]*)"', fix_href, text)


def split_row(line: str) -> list[str]:
    line = line.strip()
    if line.startswith("|"):
        line = line[1:]
    if line.endswith("|"):
        line = line[:-1]
    return [cell.strip() for cell in line.split("|")]


def render(md: str) -> str:
    out: list[str] = []
    lines = md.split("\n")
    i = 0
    n = len(lines)

    while i < n:
        line = lines[i]

        # fenced code
        if line.startswith("```"):
            i += 1
            block: list[str] = []
            while i < n and not lines[i].startswith("```"):
                block.append(lines[i])
                i += 1
            i += 1
            out.append("<pre><code>" + html.escape("\n".join(block)) + "</code></pre>")
            continue

        # horizontal rule
        if re.fullmatch(r"-{3,}", line.strip()):
            out.append("<hr />")
            i += 1
            continue

        # heading
        m = re.match(r"(#{1,6})\s+(.*)", line)
        if m:
            level = len(m.group(1))
            out.append(f"<h{level}>{inline(m.group(2))}</h{level}>")
            i += 1
            continue

        # blockquote
        if line.startswith(">"):
            quote: list[str] = []
            while i < n and lines[i].startswith(">"):
                quote.append(lines[i][1:].strip())
                i += 1
            out.append("<blockquote><p>" + inline(" ".join(quote)) + "</p></blockquote>")
            continue

        # table
        if line.strip().startswith("|") and i + 1 < n and re.fullmatch(
            r"\|?[\s:|-]+\|?", lines[i + 1].strip()
        ):
            header = split_row(line)
            i += 2
            rows: list[list[str]] = []
            while i < n and lines[i].strip().startswith("|"):
                rows.append(split_row(lines[i]))
                i += 1
            out.append("<table><thead><tr>")
            out += [f"<th>{inline(c)}</th>" for c in header]
            out.append("</tr></thead><tbody>")
            for row in rows:
                out.append("<tr>")
                out += [f"<td>{inline(c)}</td>" for c in row]
                out.append("</tr>")
            out.append("</tbody></table>")
            continue

        # lists
        if re.match(r"\s*([-*]|\d+\.)\s+", line):
            ordered = bool(re.match(r"\s*\d+\.\s+", line))
            tag = "ol" if ordered else "ul"
            start = None
            items: list[str] = []
            while i < n:
                cur = lines[i]
                m = re.match(r"\s*(\d+)\.\s+(.*)", cur)
                if ordered and m:
                    if start is None:
                        start = int(m.group(1))
                    items.append(m.group(2))
                    i += 1
                    continue
                m = re.match(r"\s*[-*]\s+(.*)", cur)
                if not ordered and m:
                    items.append(m.group(1))
                    i += 1
                    continue
                # continuation line (indented) belongs to the previous item
                if cur.strip() and cur.startswith("  ") and items:
                    items[-1] += " " + cur.strip()
                    i += 1
                    continue
                break
            attr = f' start="{start}"' if ordered and start and start != 1 else ""
            out.append(f"<{tag}{attr}>")
            out += [f"<li>{inline(item)}</li>" for item in items]
            out.append(f"</{tag}>")
            continue

        # blank
        if not line.strip():
            i += 1
            continue

        # paragraph
        para: list[str] = []
        while i < n and lines[i].strip() and not re.match(
            r"\s*(#{1,6}\s|```|>|\||[-*]\s|\d+\.\s)", lines[i]
        ) and not re.fullmatch(r"-{3,}", lines[i].strip()):
            para.append(lines[i].strip())
            i += 1
        out.append("<p>" + inline(" ".join(para)) + "</p>")

    return "\n".join(out)


def page(title: str, subtitle: str, body: str, current: str) -> str:
    nav = "\n".join(
        f'        <a{" class=\"active\"" if href == current else ""} href="{href}">{label}</a>'
        for href, label in NAV
    )
    return f"""<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="UTF-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1.0" />
  <title>VIctory Linux Suite — {html.escape(title)}</title>
  <link rel="stylesheet" href="style.css?v=3" />
</head>
<body>
  <div class="container">
    <header>
      <span class="badge">VICTORY // LINUX</span>
      <h1>glitchwd's VIctory Linux Suite</h1>
      <p class="subtitle">{html.escape(subtitle)}</p>
      <nav class="pills">
{nav}
      </nav>
    </header>
    <main>
{body}
    </main>
    <footer>
      <a class="repo-link" href="{REPO}" aria-label="GitHub repository: glitchwd / victory-linux-suite">
        <svg aria-hidden="true" focusable="false" viewBox="0 0 16 16" width="16" height="16" fill="currentColor">
          <path d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.9.87 2.37.66.07-.52.28-.87.51-1.07-1.81-.2-3.71-.91-3.71-4.04 0-.89.32-1.62.84-2.19-.08-.2-.36-1.01.08-2.1 0 0 .69-.22 2.26.84a7.8 7.8 0 0 1 4.12 0c1.57-1.06 2.26-.84 2.26-.84.44 1.09.16 1.9.08 2.1.52.57.84 1.29.84 2.19 0 3.14-1.91 3.84-3.73 4.04.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.01 8.01 0 0 0 16 8c0-4.42-3.58-8-8-8Z" />
        </svg>
        <span>glitchwd / victory-linux-suite</span>
      </a>
      <span>Copyright &copy; 2026 glitchwd &middot; GPL-3.0-only</span>
    </footer>
  </div>
</body>
</html>
"""


def main() -> None:
    for src, dst, title, subtitle in PAGES:
        path = DOCS / src
        if not path.exists():
            print(f"skip {src} (missing)")
            continue
        body = render(path.read_text(encoding="utf-8"))
        (DOCS / dst).write_text(page(title, subtitle, body, dst), encoding="utf-8")
        print(f"{src} -> {dst}")


if __name__ == "__main__":
    main()

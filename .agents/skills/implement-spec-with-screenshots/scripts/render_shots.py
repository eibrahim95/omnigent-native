#!/usr/bin/env python3
"""Render the Screenshots section of a PR body from a shots manifest.

usage:
  render_shots.py MANIFEST URLS.json                 print the section
  render_shots.py MANIFEST URLS.json --splice < BODY  print BODY with the section
                                                      replaced (or appended)
  ... --splice --js < BODY                            print, instead, a function for
                                                      chrome-devtools evaluate_script that
                                                      puts that body into the open editor

URLS.json maps each image's file name (without .png) to the
https://github.com/user-attachments/assets/... URL GitHub gave it when it was
uploaded through the PR page (see SKILL.md, "Upload").

File names in the shots folder:
  <id>__design__<theme>.png
  <id>__before__<lang>__<theme>.png
  <id>__after__<lang>__<theme>.png

For each shot the table has the columns Design, Before and After, minus any the
shot does not have: a new screen has no Before, and a screen without a design
has no Design. Rows are the themes in the first language; the other languages'
After images go in a collapsed block. A missing file is an error, never a gap.
"""

import argparse
import json
import sys
from pathlib import Path

START = "<!-- screenshots:start -->"
END = "<!-- screenshots:end -->"


def section(manifest, urls, folder):
    langs = manifest.get("langs", ["en", "ar"])
    themes = manifest.get("themes", ["light", "dark"])
    lines = [START, "## Screenshots", ""]
    lines.append(manifest.get("intro", (
        f"Design is the HTML prototype (`html-prototype/`), Before is `{manifest['base'][:7]}` on `main`, "
        f"After is `{manifest['head'][:7]}` on this branch. All at {manifest.get('size', '1440x900')}."
    )))
    lines.append("")
    missing = []

    def img(name, alt):
        url = urls.get(name.removesuffix(".png"))
        if not (folder / name).is_file() or not url:
            missing.append(name)
        return f"![{alt}]({url})"

    for shot in manifest["shots"]:
        sid = shot["id"]
        cols = [c for c in ("design", "before", "after") if c == "after" or shot.get(c)]
        lines += [f"### {shot['title']}", ""]
        if shot.get("note"):
            lines += [shot["note"], ""]
        lines.append("| | " + " | ".join(c.capitalize() for c in cols) + " |")
        lines.append("|---|" + "---|" * len(cols))
        for theme in themes:
            cells = []
            for c in cols:
                name = f"{sid}__design__{theme}.png" if c == "design" else f"{sid}__{c}__{langs[0]}__{theme}.png"
                cells.append(img(name, f"{shot['title']}, {c}, {theme}"))
            lines.append(f"| **{theme}** | " + " | ".join(cells) + " |")
        lines.append("")
        for lang in langs[1:]:
            lines += [f"<details><summary>After, {lang}</summary>", "", "| " + " | ".join(themes) + " |",
                      "|" + "---|" * len(themes),
                      "| " + " | ".join(img(f"{sid}__after__{lang}__{t}.png", f"{shot['title']}, {lang}, {t}") for t in themes) + " |",
                      "", "</details>", ""]
    lines.append(END)
    if missing:
        sys.exit("missing images or upload URLs: " + ", ".join(missing))
    return "\n".join(lines)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("manifest", type=Path)
    ap.add_argument("urls", type=Path)
    ap.add_argument("--shots", type=Path, help="folder holding the PNGs (default: the manifest's folder)")
    ap.add_argument("--splice", action="store_true")
    ap.add_argument("--js", action="store_true")
    args = ap.parse_args()
    manifest = json.loads(args.manifest.read_text())
    text = section(manifest, json.loads(args.urls.read_text()), args.shots or args.manifest.parent)
    if not args.splice:
        print(text)
        return
    body = sys.stdin.read()
    if START in body and END in body:
        head, rest = body.split(START, 1)
        body = head + text + rest.split(END, 1)[1]
    else:
        marker = "\n🤖 Generated with"
        at = body.find(marker)
        body = body + "\n\n" + text + "\n" if at < 0 else body[:at].rstrip() + "\n\n" + text + "\n" + body[at:]
    if args.js:
        sys.stdout.write(
            "() => {\n"
            f"  const body = {json.dumps(body)};\n"
            "  const box = [...document.querySelectorAll('textarea')].find((t) => t.value.includes('user-attachments/assets'));\n"
            "  if (!box) return 'no editor with uploads is open';\n"
            "  Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(box, body);\n"
            "  box.dispatchEvent(new Event('input', { bubbles: true }));\n"
            "  return box.value.length;\n"
            "}\n"
        )
        return
    sys.stdout.write(body)


if __name__ == "__main__":
    main()

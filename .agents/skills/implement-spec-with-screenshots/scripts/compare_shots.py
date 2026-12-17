#!/usr/bin/env python3
"""Put each Design next to its After and measure how far apart they are.

usage: compare_shots.py MANIFEST [--lang en] [--max PCT]

For every shot that has a Design image, and for each theme, writes
<id>__compare__<theme>.png next to the manifest: Design | After | difference
(changed pixels in red). It prints a table of the share of changed pixels and,
with --max, exits 1 when any pair is above PCT percent.

The number finds pairs to look at; it is not the verdict. Read every
compare image, and fix or give a reason for every difference you see.
Needs ImageMagick 7 (`magick`). Run it with `python3 -I`.
"""

import argparse
import json
import subprocess
import sys
from pathlib import Path


def changed_share(a, b):
    result = subprocess.run(
        ["magick", "compare", "-metric", "AE", "-fuzz", "6%", str(a), str(b), "null:"],
        capture_output=True, text=True,
    )
    pixels = float(result.stderr.split()[0])
    width, height = (int(n) for n in subprocess.run(
        ["magick", "identify", "-format", "%w %h", str(a)], capture_output=True, text=True, check=True,
    ).stdout.split())
    return 100.0 * pixels / (width * height)


def sheet(a, b, out):
    diff = out.with_suffix(".diff.png")
    subprocess.run(["magick", "compare", "-fuzz", "6%", "-highlight-color", "red", "-lowlight-color", "none",
                    str(a), str(b), str(diff)], capture_output=True)
    subprocess.run(["magick", str(a), str(b), str(diff), "+append", "-resize", "2160x", str(out)], check=True)
    diff.unlink(missing_ok=True)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("manifest", type=Path)
    ap.add_argument("--lang", default=None, help="After language to compare (default: the manifest's first)")
    ap.add_argument("--max", type=float, default=None)
    args = ap.parse_args()
    manifest = json.loads(args.manifest.read_text())
    folder = args.manifest.parent
    lang = args.lang or manifest.get("langs", ["en"])[0]
    worst = 0.0
    print("| shot | theme | changed % | compare image |\n|---|---|---|---|")
    for shot in manifest["shots"]:
        if not shot.get("design"):
            continue
        for theme in manifest.get("themes", ["light", "dark"]):
            design = folder / f"{shot['id']}__design__{theme}.png"
            after = folder / f"{shot['id']}__after__{lang}__{theme}.png"
            if not (design.is_file() and after.is_file()):
                print(f"| {shot['id']} | {theme} | missing | {design.name if not design.is_file() else after.name} |")
                worst = float("inf")
                continue
            share = changed_share(design, after)
            out = folder / f"{shot['id']}__compare__{theme}.png"
            sheet(design, after, out)
            worst = max(worst, share)
            print(f"| {shot['id']} | {theme} | {share:.2f} | {out.name} |")
    if args.max is not None and worst > args.max:
        sys.exit(f"a pair is above {args.max}% changed pixels")


if __name__ == "__main__":
    main()

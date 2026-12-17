#!/usr/bin/env python3
"""Capture every Before and After image a shots manifest lists.

usage: capture_manifest.py MANIFEST [--only ID]... [--skip-existing]

For each shot it starts the shot's stub server (if any), then runs capture_app.py:
After at `head` for every language and theme, and Before at `base` for the first
language and every theme when `"before": true`. Images go next to the manifest.
Fixture paths in a shot's `server` (tests/...) are read from `head` with git show,
so they need not exist in the current checkout. Design images are not captured
here; they come from the prototype through the chrome-devtools MCP.

Shot fields used:
  "steps":        list of capture_app.py steps for After (and Before by default)
  "before_steps": steps for Before when the base needs others
  "steps_<lang>": steps for After in that language, e.g. "steps_ar" when pointer
                  steps must click the mirrored layout
  "server":       "PORT stub_server.py-args", e.g. "47813 --all tests/fixtures/v0.24.0/x.http"
  "sql":          statements run on the app's fresh database before launch (capture_app.py --sql)
  "env":          ["NAME=value", ...] set on the app process (capture_app.py --env)
  "keychain":     {"service", "username", "secret"}: an OS keychain entry stored with
                  secret-tool before every capture and cleared after it, since the app
                  may delete or replace it while running
  "portal":       [paths]: the app gets a private D-Bus session whose file chooser
                  portal picks these files at once (file_chooser_portal.py), so a
                  "Files and images" step attaches them without a dialog
Run it with `python3 -I`.
"""

import argparse
import json
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent


def materialize(args, rev, tmp):
    def fetch(match):
        path = match.group(0)
        out = Path(tmp) / path.replace("/", "__")
        out.write_bytes(subprocess.run(["git", "show", f"{rev}:{path}"], check=True, capture_output=True).stdout)
        return str(out)
    return [re.sub(r"tests/\S+", fetch, token) for token in args]


def keychain(entry, store):
    attrs = ["service", entry["service"], "username", entry["username"]]
    if store:
        subprocess.run(["secret-tool", "store", "--label", f"capture {entry['username']}", *attrs],
                       input=entry["secret"].encode(), check=True)
    else:
        subprocess.run(["secret-tool", "clear", *attrs], check=False)


def portal_files(paths, rev, tmp):
    """The files a portal hands out, under their own names: repo paths (tests/...)
    are read from `rev`, other paths are used as they are."""
    folder = Path(tmp) / "portal-files"
    folder.mkdir(exist_ok=True)
    out = []
    for path in paths:
        if path.startswith("tests/"):
            target = folder / Path(path).name
            target.write_bytes(subprocess.run(["git", "show", f"{rev}:{path}"], check=True,
                                              capture_output=True).stdout)
            out.append(str(target))
        else:
            out.append(path)
    return out


def portal(paths, tmp):
    """Starts file_chooser_portal.py for `paths`; returns it and its bus address."""
    address = Path(tmp) / "portal-address"
    address.unlink(missing_ok=True)
    proc = subprocess.Popen([sys.executable, "-I", str(HERE / "file_chooser_portal.py"), str(address), *paths])
    for _ in range(100):
        if address.is_file():
            return proc, address.read_text()
        time.sleep(0.1)
    stop(proc)
    raise SystemExit("the file chooser portal did not start")


def stop(proc):
    """Stops `proc` with SIGTERM, so it can clean up after itself, and kills it
    if it has not ended within 5 s."""
    proc.terminate()
    try:
        proc.wait(timeout=5)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait()


def capture(rev, out, lang, theme, size, steps, shot, extra_env=()):
    cmd = [sys.executable, "-I", str(HERE / "capture_app.py"), "--rev", rev, "--out", str(out),
           "--lang", lang, "--theme", theme, "--size", size]
    for step in steps:
        cmd += ["--step", step]
    for statement in shot.get("sql", []):
        cmd += ["--sql", statement]
    for item in [*shot.get("env", []), *extra_env]:
        cmd += ["--env", item]
    entry = shot.get("keychain")
    if entry:
        keychain(entry, store=True)
    try:
        subprocess.run(cmd, check=True)
    finally:
        if entry:
            keychain(entry, store=False)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("manifest", type=Path)
    ap.add_argument("--only", action="append", default=[])
    ap.add_argument("--skip-existing", action="store_true")
    args = ap.parse_args()
    manifest = json.loads(args.manifest.read_text())
    folder = args.manifest.parent
    langs = manifest.get("langs", ["en", "ar"])
    themes = manifest.get("themes", ["light", "dark"])
    size = manifest.get("size", "1440x900")

    with tempfile.TemporaryDirectory() as tmp:
        for shot in manifest["shots"]:
            if args.only and shot["id"] not in args.only:
                continue
            jobs = [(manifest["head"], "after", lang, theme, shot.get(f"steps_{lang}", shot.get("steps", [])))
                    for lang in langs for theme in themes]
            if shot.get("before"):
                jobs += [(manifest["base"], "before", langs[0], theme, shot.get("before_steps", shot.get(f"steps_{langs[0]}", shot.get("steps", []))))
                         for theme in themes]
            server = None
            if shot.get("server"):
                port, *rest = shot["server"].split()
                server = subprocess.Popen([sys.executable, "-I", str(HERE / "stub_server.py"), port,
                                           *materialize(rest, manifest["head"], tmp)],
                                          stdout=subprocess.DEVNULL)
                time.sleep(0.5)
            chooser, extra_env = None, []
            try:
                if shot.get("portal"):
                    chooser, address = portal(portal_files(shot["portal"], manifest["head"], tmp), tmp)
                    extra_env = [f"DBUS_SESSION_BUS_ADDRESS={address}"]
                for rev, column, lang, theme, steps in jobs:
                    out = folder / f"{shot['id']}__{column}__{lang}__{theme}.png"
                    if args.skip_existing and out.is_file():
                        continue
                    capture(rev, out, lang, theme, size, steps, shot, extra_env)
            finally:
                for proc in (server, chooser):
                    if proc:
                        stop(proc)


if __name__ == "__main__":
    main()

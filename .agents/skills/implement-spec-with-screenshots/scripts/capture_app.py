#!/usr/bin/env python3
"""Screenshot the app at one git revision without touching the user's screen.

The app is built at --rev (cached per commit), started with a fresh data folder,
driven with key steps and captured with grim. By default it runs on a private
headless sway (`--display sway`): its own Wayland socket, no input devices and
no output on any screen, so nothing appears on or takes input from the user's
desktop. `--display hyprland` sends the window to a hidden Hyprland special
workspace instead (`grim -T` there has timed out on some setups). Run it with
`python3 -I`.

usage:
  capture_app.py --rev REV --out PNG [--lang en] [--theme light] [--size 1440x900]
                 [--step STEP]... [--steps FILE] [--sql SQL]... [--env K=V]...
                 [--display sway|hyprland] [--target-dir DIR]

Steps, one per --step or per line of --steps (blank lines and # comments ignored):
  wait SECONDS        sleep, e.g. `wait 1.5`
  key NAME [xN]       one key or chord, e.g. `key Return`, `key ctrl+a`, `key Left x7`
  hold CHORD [xN]     presses the chord's key N times with its modifiers held, and keeps them
                      held through the capture, e.g. `hold ctrl+Tab x2` (sway only)
  type TEXT           types TEXT literally (US layout), e.g. `type http://10.0.0.5:6767`
  move X Y            puts the (hidden) pointer at X,Y in the window, e.g. to show a hover
                      tooltip (sway only)
  click X Y           moves the pointer to X,Y and clicks the left button (sway only)

The app starts already sized; after the steps it waits --settle seconds, then captures.
Exit code 0 and the PNG path on success; non-zero with a reason otherwise.
"""

import argparse
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
from pathlib import Path

APP_ID = "io.github.eibrahim95.omnigent_native"
BIN_NAME = "omnigent_native"
WORKSPACE = "special:omnishots"

SHIFTED = {
    ":": "semicolon", "_": "minus", "?": "slash", "@": "2", "#": "3", "%": "5",
    "&": "7", "+": "equal", "~": "grave", "!": "1", "$": "4", "^": "6", "*": "8",
    "(": "9", ")": "0", "{": "bracketleft", "}": "bracketright", '"': "apostrophe",
    "<": "comma", ">": "period", "|": "backslash",
}
PLAIN = {
    ".": "period", "/": "slash", "-": "minus", " ": "space", "[": "bracketleft",
    "]": "bracketright", "=": "equal", ",": "comma", ";": "semicolon", "'": "apostrophe",
    "\\": "backslash", "`": "grave",
}


def run(cmd, **kw):
    return subprocess.run(cmd, check=True, text=True, capture_output=True, **kw).stdout


def hypr_eval(lua):
    out = run(["hyprctl", "eval", lua]).strip()
    if out and out != "ok":
        raise SystemExit(f"hyprctl eval failed: {out}")


def hypr_dispatch(lua):
    run(["hyprctl", "dispatch", lua])


def repo_root():
    return Path(run(["git", "rev-parse", "--show-toplevel"]).strip())


def main_checkout():
    common = Path(run(["git", "rev-parse", "--path-format=absolute", "--git-common-dir"]).strip())
    return common.parent


def binary_for(rev, work, target_dir):
    sha = run(["git", "rev-parse", "--verify", f"{rev}^{{commit}}"]).strip()
    cached = work / "bin" / sha / BIN_NAME
    if cached.is_file():
        return cached, sha
    src = work / f"src-{sha[:12]}"
    if not src.exists():
        run(["git", "worktree", "add", "--detach", str(src), sha])
    try:
        print(f"building {sha[:12]} (first build of a target dir takes minutes)", file=sys.stderr)
        subprocess.run(
            ["cargo", "build", "--locked", "--quiet"],
            cwd=src, check=True, env={**os.environ, "CARGO_TARGET_DIR": str(target_dir)},
        )
        cached.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(target_dir / "debug" / BIN_NAME, cached)
    finally:
        subprocess.run(["git", "worktree", "remove", "--force", str(src)], capture_output=True)
    return cached, sha


def prepare_data(binary, data, lang, theme, sql, env):
    data.mkdir(parents=True)
    subprocess.run([str(binary), "migrate"], check=True, capture_output=True,
                   env={**os.environ, **env, "APP_DATA_DIR": str(data)})
    db = sqlite3.connect(data / f"{BIN_NAME}.sqlite3")
    tables = {row[0] for row in db.execute("SELECT name FROM sqlite_master WHERE type='table'")}
    if "setting" in tables:
        db.executemany("INSERT OR REPLACE INTO setting (key, value) VALUES (?, ?)",
                       [("language", lang), ("theme", theme)])
    else:
        print("note: this revision has no setting table; language and theme are the defaults",
              file=sys.stderr)
    for statement in sql:
        db.execute(statement)
    db.commit()
    db.close()


def window_of(pid):
    for client in json.loads(run(["hyprctl", "clients", "-j"])):
        if client["pid"] == pid:
            return client
    return None


def press(address, chord):
    *mods, key = chord.split("+") if len(chord) > 1 else [chord]
    mods = " ".join(m.upper() for m in mods)
    hypr_dispatch(f'hl.dsp.send_shortcut({{ mods = "{mods}", key = "{key}", window = "address:{address}" }})')
    time.sleep(0.12)


def type_text(address, text):
    for ch in text:
        if ch in PLAIN:
            press(address, PLAIN[ch])
        elif ch in SHIFTED:
            press(address, f"shift+{SHIFTED[ch]}")
        elif ch.isascii() and ch.isalpha() and ch.isupper():
            press(address, f"shift+{ch.lower()}")
        elif ch.isascii() and ch.isalnum():
            press(address, ch)
        else:
            raise SystemExit(f"type: no key for {ch!r}")


def do_steps(display, steps):
    for raw in steps:
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        verb, _, rest = line.partition(" ")
        if verb == "wait":
            time.sleep(float(rest))
        elif verb == "key":
            parts = rest.split()
            times = int(parts[1][1:]) if len(parts) == 2 and parts[1].startswith("x") else 1
            for _ in range(times):
                display.press(parts[0])
        elif verb == "hold":
            parts = rest.split()
            times = int(parts[1][1:]) if len(parts) == 2 and parts[1].startswith("x") else 1
            display.hold(parts[0], times)
        elif verb == "type":
            display.type_text(rest)
        elif verb in ("move", "click"):
            x, y = rest.split()
            display.move(int(x), int(y))
            if verb == "click":
                time.sleep(0.4)
                display.click()
        else:
            raise SystemExit(f"unknown step: {line}")


def wait_for(condition, what, seconds=10):
    for _ in range(int(seconds * 10)):
        if condition():
            return
        time.sleep(0.1)
    raise SystemExit(f"{what} within {seconds} s")


class Sway:
    """A headless sway of our own: one output of the capture size, no borders,
    no cursor, no input devices. Keys go through wtype, captures through grim."""

    def __init__(self, work, width, height):
        self.width, self.height = width, height
        self.virtual_pointer = None
        self.runtime = Path(tempfile.mkdtemp(prefix="sway-", dir=work))
        self.runtime.chmod(0o700)
        config = self.runtime / "config"
        config.write_text(
            f"output HEADLESS-1 resolution {width}x{height} position 0 0 scale 1\n"
            "default_border none\ndefault_floating_border none\n"
            "seat * hide_cursor 100\nfocus_follows_mouse no\n"
        )
        env = {k: v for k, v in os.environ.items() if k not in ("WAYLAND_DISPLAY", "DISPLAY", "SWAYSOCK")}
        env.update(XDG_RUNTIME_DIR=str(self.runtime), WLR_BACKENDS="headless",
                   WLR_RENDERER="pixman", WLR_LIBINPUT_NO_DEVICES="1")
        self.proc = subprocess.Popen(["sway", "--config", str(config)], env=env,
                                     stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                     start_new_session=True)
        self.socket = self.runtime / "wayland-1"
        wait_for(lambda: self.socket.exists() or self.proc.poll() is not None, "sway did not start")
        if self.proc.poll() is not None:
            raise SystemExit(f"sway exited with {self.proc.returncode}")

    def app_env(self):
        env = {k: v for k, v in os.environ.items() if k not in ("DISPLAY", "SWAYSOCK")}
        return {**env, "WAYLAND_DISPLAY": str(self.socket)}

    def window_appeared(self, proc):
        if proc.poll() is not None:
            raise SystemExit(f"the app exited with {proc.returncode} before opening a window")
        ipc = next(self.runtime.glob("sway-ipc.*.sock"), None)
        if not ipc:
            return False
        stack = [json.loads(run(["swaymsg", "-s", str(ipc), "-t", "get_tree", "-r"]))]
        while stack:
            node = stack.pop()
            if node.get("pid") == proc.pid and node.get("visible"):
                return True
            stack += node.get("nodes", []) + node.get("floating_nodes", [])
        return False

    def press(self, chord):
        *mods, key = chord.split("+") if len(chord) > 1 else [chord]
        cmd = ["wtype", "-s", "400"]
        for mod in mods:
            cmd += ["-M", mod.lower()]
        cmd += ["-k", key]
        for mod in reversed(mods):
            cmd += ["-m", mod.lower()]
        run(cmd, env=self.app_env())
        time.sleep(0.12)

    def hold(self, chord, times):
        *mods, key = chord.split("+")
        cmd = ["wtype", "-s", "400"]
        for mod in mods:
            cmd += ["-M", mod.lower()]
        for _ in range(times):
            cmd += ["-k", key, "-s", "300"]
        cmd += ["-s", "60000"]
        subprocess.Popen(cmd, env=self.app_env(), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        time.sleep(0.4 + 0.3 * times)

    def type_text(self, text):
        run(["wtype", "-s", "400", "-d", "20", text], env=self.app_env())

    def move(self, x, y):
        self.pointer(f"move {x} {y}")

    def click(self):
        self.pointer("click")

    def pointer(self, command):
        if self.virtual_pointer is None:
            self.virtual_pointer = subprocess.Popen(
                [sys.executable, "-I", str(Path(__file__).resolve().parent / "virtual_pointer.py"),
                 str(self.width), str(self.height)],
                env=self.app_env(), stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.virtual_pointer.stdin.write(command + "\n")
        self.virtual_pointer.stdin.flush()
        if self.virtual_pointer.stdout.readline().strip() != "ok":
            raise SystemExit(f"virtual pointer: {command} failed")
        time.sleep(0.12)

    def capture(self, out):
        run(["grim", str(out)], env=self.app_env())

    def close(self):
        if self.virtual_pointer:
            self.virtual_pointer.kill()
            self.virtual_pointer.wait()
        self.proc.kill()
        self.proc.wait()
        shutil.rmtree(self.runtime, ignore_errors=True)


class Hyprland:
    """A floating window on a hidden Hyprland special workspace."""

    def __init__(self, width, height):
        self.size = (width, height)
        self.address = self.stable_id = None
        # Revisions before the app set its Wayland app id have an empty class, so the rule
        # also matches an empty class. It is live only between launch and capture.
        hypr_eval(
            "if _G.omnishots_rule then _G.omnishots_rule:set_enabled(false) end "
            f'_G.omnishots_rule = hl.window_rule({{ match = {{ class = "^({APP_ID.replace(".", "\\\\.")})?$" }}, '
            f'workspace = "{WORKSPACE} silent", float = true, size = {{ {width}, {height} }}, '
            "focus_on_activate = false, render_unfocused = true })"
        )

    def app_env(self):
        return dict(os.environ)

    def window_appeared(self, proc):
        if proc.poll() is not None:
            raise SystemExit(f"the app exited with {proc.returncode} before opening a window")
        client = window_of(proc.pid)
        if not client:
            return False
        if not client["workspace"]["name"].startswith("special:"):
            raise SystemExit(f"window landed on visible workspace {client['workspace']['name']}; killed")
        self.address, self.stable_id = client["address"], client["stableId"]
        width, height = self.size
        hypr_dispatch(f'hl.dsp.window.resize({{ x = {width}, y = {height}, window = "address:{self.address}" }})')
        return True

    def press(self, chord):
        press(self.address, chord)

    def type_text(self, text):
        type_text(self.address, text)

    def move(self, x, y):
        raise SystemExit("move, click: only the sway display can place the pointer")

    def capture(self, out):
        run(["grim", "-T", str(self.stable_id), str(out)])

    def close(self):
        hypr_eval("if _G.omnishots_rule then _G.omnishots_rule:set_enabled(false) end")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--rev", required=True)
    ap.add_argument("--out", required=True, type=Path)
    ap.add_argument("--lang", default="en")
    ap.add_argument("--theme", default="light", choices=["light", "dark", "system"])
    ap.add_argument("--size", default="1440x900")
    ap.add_argument("--step", action="append", default=[])
    ap.add_argument("--steps", type=Path)
    ap.add_argument("--sql", action="append", default=[])
    ap.add_argument("--env", action="append", default=[])
    ap.add_argument("--settle", type=float, default=1.5)
    ap.add_argument("--work", type=Path, default=Path(os.environ.get("CLAUDE_JOB_DIR", tempfile.gettempdir())) / "tmp" / "app-shots")
    ap.add_argument("--target-dir", type=Path, default=os.environ.get("CARGO_TARGET_DIR"),
                    help="cargo target dir; default: $CARGO_TARGET_DIR, else the main checkout's target/")
    ap.add_argument("--display", default="sway", choices=["sway", "hyprland"])
    args = ap.parse_args()

    os.chdir(repo_root())
    width, height = (int(n) for n in args.size.split("x"))
    env = dict(item.split("=", 1) for item in args.env)
    steps = list(args.step) + (args.steps.read_text().splitlines() if args.steps else [])
    work = args.work.resolve()
    work.mkdir(parents=True, exist_ok=True)
    binary, sha = binary_for(args.rev, work, Path(args.target_dir or main_checkout() / "target").resolve())

    data = Path(tempfile.mkdtemp(prefix="data-", dir=work))
    shutil.rmtree(data)
    prepare_data(binary, data, args.lang, args.theme, args.sql, env)

    display = Sway(work, width, height) if args.display == "sway" else Hyprland(width, height)
    proc = None
    try:
        proc = subprocess.Popen([str(binary)], env={**display.app_env(), **env, "APP_DATA_DIR": str(data)},
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
        wait_for(lambda: display.window_appeared(proc), "no window appeared")
        time.sleep(1.5)
        do_steps(display, steps)
        time.sleep(args.settle)
        args.out.parent.mkdir(parents=True, exist_ok=True)
        display.capture(args.out)
        print(f"{args.out} ({sha[:12]}, {args.lang}, {args.theme}, {args.size})")
    finally:
        if proc:
            proc.kill()
            proc.wait()
        display.close()
        shutil.rmtree(data, ignore_errors=True)

if __name__ == "__main__":
    main()

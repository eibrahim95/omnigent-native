#!/usr/bin/env python3
"""A tiny HTTP server that puts the app in a screen state for a screenshot.

usage:
  stub_server.py PORT --route /v1/info=tests/fixtures/v0.24.0/v1_info_single_user.http ...
  stub_server.py PORT --all tests/fixtures/v0.24.0/synthetic_502_bad_gateway.http
  stub_server.py PORT --hang      accept and never answer (a "Connecting…" state)
  stub_server.py PORT --route /v1/info=... --hang-on /auth/login   never answer one path
  stub_server.py PORT --route ... --hang-on POST:/v1/sessions   never answer one method on it
  stub_server.py PORT --reset     accept and reset the connection
  stub_server.py PORT --route T=first.http --then T=later.http   answer T once with
                  first.http, then always with later.http (a refresh that fails)
  stub_server.py PORT --stream T=sse.http   answer T with an event-stream capture and
                  keep the connection open, as a session stream stays open between
                  turns (its body is read until the connection closes)
  stub_server.py PORT --stream T=sse.http --drop-stream T=SECONDS   a connection to
                  stream T closes SECONDS after its body, without [DONE], as a lost
                  connection; one opened within 20 s of the last dropped one (the app
                  reconnecting) stays open, so each app run loses its first stream
  stub_server.py PORT --stream T=sse.http --drop-stream T=SECONDS --refuse-stream T=404.http
                  as above, but each reconnect is answered with 404.http and closed (a
                  stream that never opens again); each refusal keeps the 20 s window open

A fixture file is a raw HTTP response; leading `#` comment lines are dropped and
Content-Length is recomputed. Unrouted paths get a 404. Binds 127.0.0.1 only.
Run it with `python3 -I`, in the background, and kill it after the capture.
"""

import argparse
import socket
import struct
import threading
import time
from pathlib import Path


def load(path):
    lines = Path(path).read_bytes().split(b"\n")
    while lines and lines[0].startswith(b"#"):
        lines.pop(0)
    raw = b"\n".join(lines)
    head, sep, body = raw.partition(b"\r\n\r\n")
    if not sep:
        head, sep, body = raw.partition(b"\n\n")
    head_lines = [l.rstrip(b"\r") for l in head.split(b"\n")]
    head_lines = [l for l in head_lines if not l.lower().startswith((b"content-length:", b"connection:", b"transfer-encoding:"))]
    head_lines += [b"content-length: " + str(len(body)).encode(), b"connection: close"]
    return b"\r\n".join(head_lines) + b"\r\n\r\n" + body


def load_stream(path):
    """A capture's head without its length, then its body: an open-ended stream."""
    lines = Path(path).read_bytes().split(b"\n")
    while lines and lines[0].startswith(b"#"):
        lines.pop(0)
    raw = b"\n".join(lines)
    head, sep, body = raw.partition(b"\r\n\r\n")
    if not sep:
        head, sep, body = raw.partition(b"\n\n")
    head_lines = [l.rstrip(b"\r") for l in head.split(b"\n")]
    head_lines = [l for l in head_lines if not l.lower().startswith((b"content-length:", b"connection:", b"transfer-encoding:"))]
    return b"\r\n".join(head_lines) + b"\r\n\r\n" + body


NOT_FOUND = b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"


ANSWERED = set()
# When each --drop-stream path last had a connection picked to drop: one
# picked within DROP_QUIET seconds of the last is a reconnect and stays open,
# so every app run against one server gets its own first stream dropped.
DROPPED = {}
DROP_QUIET = 20.0
ANSWERED_LOCK = threading.Lock()


def answer(target, path, routes, later):
    """The exact request target (query included) wins; the bare path is the fallback."""
    key = target if target in routes or target in later else path
    with ANSWERED_LOCK:
        repeat = key in ANSWERED
        ANSWERED.add(key)
    if repeat and key in later:
        return later[key]
    return routes.get(key) or later.get(key, NOT_FOUND)


def handle(conn, args, routes, later, everything, streams, drops, refusals):
    try:
        if args.hang:
            threading.Event().wait()
        if args.reset:
            conn.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
            return
        request = b""
        while b"\r\n\r\n" not in request and len(request) < 65536:
            chunk = conn.recv(4096)
            if not chunk:
                return
            request += chunk
        method, target = (part.decode(errors="replace") for part in request.split(b" ", 2)[:2])
        path = target.split("?")[0]
        if {path, target, f"{method}:{path}", f"{method}:{target}"} & set(args.hang_on):
            threading.Event().wait()
        stream = streams.get(target) or streams.get(path)
        refusal = refusals.get(target, refusals.get(path))
        if stream is not None and refusal is not None:
            with ANSWERED_LOCK:
                now = time.monotonic()
                again = now - DROPPED.get(path, -DROP_QUIET) < DROP_QUIET
                if again:
                    DROPPED[path] = now
            if again:
                conn.sendall(refusal)
                return
        if stream is not None:
            conn.sendall(stream)
            drop = drops.get(target, drops.get(path))
            if drop is not None:
                with ANSWERED_LOCK:
                    now = time.monotonic()
                    first = now - DROPPED.get(path, -DROP_QUIET) >= DROP_QUIET
                    if first:
                        DROPPED[path] = now
                if first:
                    threading.Event().wait(drop)
                    conn.shutdown(socket.SHUT_RDWR)
                    return
            threading.Event().wait()
        conn.sendall(everything or answer(target, path, routes, later))
    finally:
        conn.close()


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("port", type=int)
    ap.add_argument("--route", action="append", default=[], help="TARGET=FIXTURE (a path, or a path with its exact query string)")
    ap.add_argument("--then", action="append", default=[], help="TARGET=FIXTURE: the answer after TARGET's first one")
    ap.add_argument("--all", help="answer every path with this fixture")
    ap.add_argument("--hang", action="store_true")
    ap.add_argument("--hang-on", action="append", default=[], help='never answer this path, or METHOD:path')
    ap.add_argument("--reset", action="store_true")
    ap.add_argument("--stream", action="append", default=[], help="TARGET=FIXTURE: an event stream left open")
    ap.add_argument("--drop-stream", action="append", default=[], help="TARGET=SECONDS: close the first connection to this stream after SECONDS")
    ap.add_argument("--refuse-stream", action="append", default=[], help="TARGET=FIXTURE: answer each reconnect to a --drop-stream stream with FIXTURE")
    args = ap.parse_args()
    # Split at the LAST "=": a query-string target has its own "=" signs.
    routes = {target: load(file) for target, _, file in (r.rpartition("=") for r in args.route)}
    later = {target: load(file) for target, _, file in (r.rpartition("=") for r in args.then)}
    everything = load(args.all) if args.all else None
    streams = {target: load_stream(file) for target, _, file in (r.rpartition("=") for r in args.stream)}
    refusals = {target: load(file) for target, _, file in (r.rpartition("=") for r in args.refuse_stream)}
    drops = {target: float(seconds) for target, _, seconds in (r.rpartition("=") for r in args.drop_stream)}
    server = socket.socket()
    server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    server.bind(("127.0.0.1", args.port))
    server.listen(16)
    print(f"listening on 127.0.0.1:{args.port}", flush=True)
    while True:
        conn, _ = server.accept()
        threading.Thread(target=handle, args=(conn, args, routes, later, everything, streams, drops, refusals), daemon=True).start()


if __name__ == "__main__":
    main()

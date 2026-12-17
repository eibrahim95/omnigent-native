#!/usr/bin/env python3
"""A virtual pointer on the capture's private sway, for hover and click steps.

usage: virtual_pointer.py WIDTH HEIGHT   (with WAYLAND_DISPLAY set to sway's socket)

Reads commands from stdin, one per line, and answers "ok" after each:
  move X Y    puts the pointer at X,Y (output pixels)
  click       presses and releases the left button where the pointer is

The headless sway has no input devices, so its seat has no pointer. This
creates one through zwlr_virtual_pointer_manager_v1, speaking the Wayland
wire protocol directly (no client library needed). The pointer lives as long
as the process. Run it with `python3 -I`.
"""

import os
import socket
import struct
import sys
import time

BTN_LEFT = 0x110


class Wire:
    def __init__(self):
        path = os.path.join(os.environ["XDG_RUNTIME_DIR"], os.environ["WAYLAND_DISPLAY"]) \
            if not os.environ["WAYLAND_DISPLAY"].startswith("/") else os.environ["WAYLAND_DISPLAY"]
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.connect(path)
        self.buffer = b""
        self.next_id = 2

    def new_id(self):
        self.next_id += 1
        return self.next_id - 1

    def send(self, obj, opcode, payload=b""):
        size = 8 + len(payload)
        self.sock.sendall(struct.pack("<II", obj, (size << 16) | opcode) + payload)

    def events(self):
        while True:
            while len(self.buffer) >= 8:
                obj, word = struct.unpack_from("<II", self.buffer)
                size, opcode = word >> 16, word & 0xFFFF
                if len(self.buffer) < size:
                    break
                body = self.buffer[8:size]
                self.buffer = self.buffer[size:]
                yield obj, opcode, body
            chunk = self.sock.recv(65536)
            if not chunk:
                raise SystemExit("sway closed the connection")
            self.buffer += chunk

    def roundtrip(self, on_event=lambda *_: None):
        callback = self.new_id()
        self.send(1, 0, struct.pack("<I", callback))
        for obj, opcode, body in self.events():
            if obj == callback:
                return
            if obj == 1 and opcode == 0:
                raise SystemExit(f"wayland error: {body!r}")
            on_event(obj, opcode, body)


def string(value):
    data = value.encode() + b"\0"
    return struct.pack("<I", len(data)) + data + b"\0" * (-len(data) % 4)


def read_string(body, at):
    (length,) = struct.unpack_from("<I", body, at)
    text = body[at + 4:at + 4 + length - 1].decode()
    return text, at + 4 + length + (-length % 4)


def main():
    width, height = int(sys.argv[1]), int(sys.argv[2])
    wire = Wire()
    registry = wire.new_id()
    wire.send(1, 1, struct.pack("<I", registry))
    globals_ = {}

    def on_global(obj, opcode, body):
        if obj == registry and opcode == 0:
            (name,) = struct.unpack_from("<I", body)
            interface, at = read_string(body, 4)
            (version,) = struct.unpack_from("<I", body, at)
            globals_[interface] = (name, version)

    wire.roundtrip(on_global)
    if "zwlr_virtual_pointer_manager_v1" not in globals_:
        raise SystemExit("this compositor has no zwlr_virtual_pointer_manager_v1")

    def bind(interface, version):
        name, _ = globals_[interface]
        new = wire.new_id()
        wire.send(registry, 0, struct.pack("<I", name) + string(interface) + struct.pack("<II", version, new))
        return new

    seat = bind("wl_seat", 1)
    manager = bind("zwlr_virtual_pointer_manager_v1", 1)
    pointer = wire.new_id()
    wire.send(manager, 0, struct.pack("<II", seat, pointer))
    wire.roundtrip()

    def now():
        return int(time.monotonic() * 1000) & 0xFFFFFFFF

    for line in sys.stdin:
        verb, *args = line.split()
        if verb == "move":
            x, y = (int(n) for n in args)
            wire.send(pointer, 1, struct.pack("<IIIII", now(), x, y, width, height))
            wire.send(pointer, 4)
        elif verb == "click":
            for state in (1, 0):
                wire.send(pointer, 2, struct.pack("<III", now(), BTN_LEFT, state))
                wire.send(pointer, 4)
                wire.roundtrip()
                time.sleep(0.05)
        wire.roundtrip()
        print("ok", flush=True)


if __name__ == "__main__":
    main()

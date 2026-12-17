#!/usr/bin/env python3
"""A private D-Bus session whose file chooser portal picks given files at once.

usage: file_chooser_portal.py ADDRESS_FILE PATH...

Starts its own dbus-daemon (never the user's session bus) and serves
org.freedesktop.portal.FileChooser on it as org.freedesktop.portal.Desktop:
every OpenFile answers at once with PATH... as file:// URIs. The bus address is
written to ADDRESS_FILE once the portal is up; give it to the app as
DBUS_SESSION_BUS_ADDRESS, so "Files and images" gets those files without a
dialog on anyone's screen. Other portal calls fail as on a desktop without them.
Runs until it gets SIGTERM or SIGINT, then stops its dbus-daemon and removes
its bus folder. Run it with `python3 -I`.
"""

import shutil
import signal
import subprocess
import sys
import tempfile
from pathlib import Path
from urllib.parse import quote

from gi.repository import Gio, GLib, GLibUnix

XML = """
<node>
  <interface name="org.freedesktop.portal.FileChooser">
    <method name="OpenFile">
      <arg type="s" name="parent_window" direction="in"/>
      <arg type="s" name="title" direction="in"/>
      <arg type="a{sv}" name="options" direction="in"/>
      <arg type="o" name="handle" direction="out"/>
    </method>
    <property name="version" type="u" access="read"/>
  </interface>
</node>
"""

BUS_CONFIG = """<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>{address}</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"""


def main():
    if len(sys.argv) < 3:
        raise SystemExit(__doc__)
    address_file = Path(sys.argv[1])
    uris = ["file://" + quote(str(Path(p).resolve())) for p in sys.argv[2:]]
    folder = Path(tempfile.mkdtemp(prefix="portal-bus-"))
    daemon = None
    try:
        # A bus with no service directories, so nothing (gvfs, at-spi) is activated on it.
        config = folder / "bus.conf"
        config.write_text(BUS_CONFIG.format(address=f"unix:path={folder / 'bus'}"))
        daemon = subprocess.Popen(
            ["dbus-daemon", f"--config-file={config}", "--nofork", "--nopidfile", "--print-address=1"],
            stdout=subprocess.PIPE, text=True)
        address = daemon.stdout.readline().strip()
        serve(address, address_file, uris)
    finally:
        if daemon:
            daemon.terminate()
            try:
                daemon.wait(timeout=5)
            except subprocess.TimeoutExpired:
                daemon.kill()
                daemon.wait()
        shutil.rmtree(folder, ignore_errors=True)


def serve(address, address_file, uris):
    """Serves the portal on the bus at `address` until SIGTERM or SIGINT."""
    bus = Gio.DBusConnection.new_for_address_sync(
        address,
        Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT | Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION,
        None, None)
    interface = Gio.DBusNodeInfo.new_for_xml(XML).interfaces[0]

    def on_call(connection, sender, path, iface, method, params, invocation):
        options = params.unpack()[2]
        token = options.get("handle_token", "t")
        handle = "/org/freedesktop/portal/desktop/request/{}/{}".format(
            sender.lstrip(":").replace(".", "_"), token)
        invocation.return_value(GLib.Variant("(o)", (handle,)))

        def respond():
            results = {"uris": GLib.Variant("as", uris)}
            connection.emit_signal(sender, handle, "org.freedesktop.portal.Request", "Response",
                                   GLib.Variant("(ua{sv})", (0, results)))
            return False

        GLib.timeout_add(100, respond)

    def on_property(connection, sender, path, iface, name):
        return GLib.Variant("u", 4)

    bus.register_object("/org/freedesktop/portal/desktop", interface, on_call, on_property, None)

    def owned(*_):
        address_file.write_text(address)

    Gio.bus_own_name_on_connection(bus, "org.freedesktop.portal.Desktop",
                                   Gio.BusNameOwnerFlags.NONE, owned, None)
    loop = GLib.MainLoop()
    def quit():
        loop.quit()
        return False

    for signum in (signal.SIGTERM, signal.SIGINT):
        GLibUnix.signal_add(GLib.PRIORITY_DEFAULT, signum, quit)
    loop.run()


if __name__ == "__main__":
    main()

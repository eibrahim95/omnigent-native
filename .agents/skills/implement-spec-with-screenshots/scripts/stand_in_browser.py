#!/usr/bin/env -S python3 -I
"""A stand-in for the system browser that comes straight back to the app.

usage (as the app's $BROWSER; the app appends the login URL):
  BROWSER="<abs path>/stand_in_browser.py deny"   the provider declined
  BROWSER="<abs path>/stand_in_browser.py code"   a code the stub server's
                                                  /auth/native-token judges

It reads native_redirect_uri and native_state from the login URL and requests
the app's loopback listener as the v0.24.0 server would send the browser
there (`auth_callback_native_denied.http`, `auth_callback_native_code.http`).
It never opens a real browser.
"""

import sys
import urllib.error
import urllib.parse
import urllib.request

DENIAL = "Sign-in was cancelled or declined at the identity provider."


def main() -> int:
    if len(sys.argv) != 3 or sys.argv[1] not in ("deny", "code"):
        print(__doc__, file=sys.stderr)
        return 2
    mode, login_url = sys.argv[1], sys.argv[2]
    query = dict(urllib.parse.parse_qsl(urllib.parse.urlsplit(login_url).query))
    redirect, state = query["native_redirect_uri"], query["native_state"]
    if mode == "deny":
        params = {"error": "access_denied", "error_description": DENIAL, "state": state}
    else:
        params = {"code": "stand-in-code", "state": state}
    try:
        urllib.request.urlopen(f"{redirect}?{urllib.parse.urlencode(params)}", timeout=10)
    except urllib.error.HTTPError:
        pass
    return 0


if __name__ == "__main__":
    sys.exit(main())

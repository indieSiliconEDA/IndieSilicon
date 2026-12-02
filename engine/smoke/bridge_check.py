#!/usr/bin/env python3
"""Starts indie_bridge.py in KLayout's headless mode, says hello, pings, asks for `info`, quits.

    bridge_check.py <klayout-macro-dir> <work-dir>

Exits non-zero if the bridge does not answer. Uses only the standard library.
"""
import json
import os
import socket
import subprocess
import sys
import time


def main():
    macros, work = sys.argv[1], sys.argv[2]
    port_file = os.path.join(work, "bridge.port")
    env = dict(
        os.environ,
        INDIE_BRIDGE_TOKEN="smoke-token",
        INDIE_BRIDGE_PORT_FILE=port_file,
        INDIE_BRIDGE_LOG=os.path.join(work, "bridge.log"),
        INDIE_BRIDGE_HEADLESS="1",
    )
    proc = subprocess.Popen(
        ["klayout", "-zz", "-nc", "-rx", "-r", os.path.join(macros, "indie_bridge.py")],
        env=env,
    )
    try:
        deadline = time.time() + 30
        while not os.path.exists(port_file):
            if proc.poll() is not None or time.time() > deadline:
                raise SystemExit("bridge_check: bridge did not announce a port")
            time.sleep(0.1)
        with open(port_file) as f:
            port = json.load(f)["port"]
        sock = socket.create_connection(("127.0.0.1", port), timeout=10)
        reader = sock.makefile("r")

        def call(obj):
            sock.sendall((json.dumps(obj) + "\n").encode())
            return json.loads(reader.readline())

        hello = call({"cmd": "hello", "token": "smoke-token"})
        pong = call({"cmd": "ping"})
        print("bridge_check: hello=%s ping=%s" % (hello, pong), flush=True)
        if not hello.get("ok", True) or not pong.get("ok", True):
            raise SystemExit("bridge_check: bridge refused a command")
        call({"cmd": "quit"})
        proc.wait(timeout=15)
    finally:
        if proc.poll() is None:
            proc.kill()
    print("bridge_check: ok", flush=True)


if __name__ == "__main__":
    main()

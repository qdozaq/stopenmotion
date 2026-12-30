#!/usr/bin/env python3
"""Makes sure that a packed app runs: takes frames with the simulated camera and exports them.

  try.py VERSION PROGRAM...
"""
import json, socket, subprocess, sys, tempfile, time, urllib.error, urllib.request
from pathlib import Path

version, program = sys.argv[1], sys.argv[2:]
said = subprocess.run([*program, "--version"], capture_output=True, text=True, timeout=120)
assert said.stdout.strip() == f"stopenmotion {version}", said

with socket.socket() as s:
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]


def ask(path, body=None):
    data = None if body is None else json.dumps(body).encode()
    try:
        with urllib.request.urlopen(urllib.request.Request(f"http://127.0.0.1:{port}{path}", data=data), timeout=120) as answer:
            return json.loads(answer.read())
    except urllib.error.HTTPError as e:
        raise SystemExit(f"{path} {body}: {json.loads(e.read())['errors']}")


with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
    app = subprocess.Popen([*program, "--headless", "--control", str(port), "--data-dir", folder])
    try:
        for _ in range(300):
            assert app.poll() is None, "it ended"
            try:
                if ask("/state")["camera"]["status"] == "running":
                    break
            except OSError:
                pass
            time.sleep(0.2)
        film = Path(folder) / "film.mp4"
        ask("/action", [{"type": "capture"}] * 3)
        for _ in range(300):
            if len(ask("/state")["project"]["frames"]) == 3:
                break
            time.sleep(0.2)
        ask("/action", {"type": "export", "format": "mp4", "out": str(film)})
        for _ in range(300):
            if not ask("/state")["jobs"]:
                break
            time.sleep(0.2)
        state = ask("/state")
        assert len(state["project"]["frames"]) == 3, state["notices"]
        assert film.exists() and film.stat().st_size > 1000, state["notices"]
        ask("/quit", {})
        assert app.wait(30) == 0
    finally:
        app.kill()
print(f"stopenmotion {version} runs, takes frames and exports them")

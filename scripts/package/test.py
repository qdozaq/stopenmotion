#!/usr/bin/env python3
"""Runs all tests, and once more by itself each one that failed.

Some have to be quick, such as "it is cancelled at once", and the computers of GitHub are now and then too slow for
that. One that fails three times in a row by itself is broken.
"""
import os, re, subprocess, sys

ALL = ["cargo", "test", "--workspace", "--locked", "--no-fail-fast"]


def run(command, **env):
    process = subprocess.Popen(command, stdout=subprocess.PIPE, text=True, encoding="utf-8", errors="replace", env={**os.environ, **env})
    failed = set()
    listed = False
    for line in process.stdout:
        print(line, end="", flush=True)
        # The names are in a list at the end, one in a line.
        if line.strip() == "failures:":
            listed = True
        elif listed and (name := re.fullmatch(r"    (\S+)\s*", line)):
            failed.add(name.group(1))
        elif line.strip():
            listed = False
    return process.wait(), failed


status, failed = run(ALL)
if status and not failed:
    sys.exit("The tests did not run.")
for name in sorted(failed):
    for _ in range(3):
        status, again = run([*ALL, "--", "--exact", name], RUST_TEST_THREADS="1")
        if not status:
            print(f"{name} passes by itself", flush=True)
            break
    else:
        print(f"::error::{name} fails", flush=True)
        continue
    failed = failed - {name}
sys.exit(1 if failed else 0)

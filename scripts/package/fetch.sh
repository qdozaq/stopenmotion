#!/bin/sh
# Downloads a file and makes sure that it is the one we know: fetch.sh URL SHA256 FILE
set -eu
curl -fsSL --retry 3 "$1" -o "$3"
if ! echo "$2  $3" | sha256sum -c - >/dev/null 2>&1; then
  echo "$1 is not the file that was expected: $(sha256sum "$3")" >&2
  rm -f "$3"
  exit 1
fi

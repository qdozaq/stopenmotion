#!/bin/sh
# The library that finds words on Linux and Windows comes built, and its crate downloads it without a check. It becomes
# part of the app, so this gets it first: speech-library.sh linux|windows FOLDER, with SHERPA_ONNX_ARCHIVE_DIR=FOLDER
# for the build after it.
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
version=2.0.4
case $1 in
  linux) name=linux-x64-static-lib sum=26b2dcc7d07885bf3d0662c656bd6f8bdd24f83dad024fead68b1571aba052ed ;;
  windows) name=win-x64-static-MT-Release-lib sum=e20324f24f74efd6977b7b17bd21f0304e019c49f57f03fc81b40302c29a2be3 ;;
esac
if ! tr -d '\r' < "$root/Cargo.lock" | grep -A1 '^name = "sherpa-onnx-sys"$' | grep -qx "version = \"$version\""; then
  echo "Cargo.lock has another version of sherpa-onnx-sys than $version: change it and the sums in $0" >&2
  exit 1
fi
mkdir -p "$2"
file=sherpa-onnx-v$version-$name.tar.bz2
"$root/scripts/package/fetch.sh" "https://github.com/k2-fsa/sherpa-onnx/releases/download/v$version/$file" "$sum" "$2/$file"

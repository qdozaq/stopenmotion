#!/bin/sh
# Packs target/release/stopenmotion as an AppImage: appimage.sh OUT
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
out=$1
work=$(mktemp -d)

fetch() { # URL SHA256 FILE
  curl -fsSL --retry 3 "$1" -o "$3"
  echo "$2  $3" | sha256sum -c - >/dev/null
}
fetch https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage \
  ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0 "$work/appimagetool"
fetch https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64 \
  2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d "$work/runtime"
chmod +x "$work/appimagetool"

app="$work/stopenmotion.AppDir"
mkdir -p "$app/usr/bin"
cp "$root/target/release/stopenmotion" "$app/usr/bin/"
strip "$app/usr/bin/stopenmotion"
ln -s usr/bin/stopenmotion "$app/AppRun"
cp "$root/crates/app/assets/icon.png" "$app/stopenmotion.png"
ln -s stopenmotion.png "$app/.DirIcon"
cat > "$app/stopenmotion.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=stopenmotion
Comment=Stop motion animation
Exec=stopenmotion
Icon=stopenmotion
Categories=AudioVideo;Video;
DESKTOP
# It needs no FUSE that way.
APPIMAGE_EXTRACT_AND_RUN=1 ARCH=x86_64 "$work/appimagetool" --no-appstream --runtime-file "$work/runtime" "$app" "$out"
rm -r "$work"

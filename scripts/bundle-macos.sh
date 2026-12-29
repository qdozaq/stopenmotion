#!/bin/sh
# Builds dist/stopenmotion.app. macOS only lets an app use the camera if its bundle says why.
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
app="$root/dist/stopenmotion.app"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/crates/app/Cargo.toml" | head -1)

if ! command -v cmake >/dev/null; then
  echo "The speech recognition needs cmake to build. Install it with: brew install cmake" >&2
  exit 1
fi
cargo build --release --manifest-path "$root/Cargo.toml" -p stopenmotion

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$root/target/release/stopenmotion" "$app/Contents/MacOS/"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>stopenmotion</string>
  <key>CFBundleDisplayName</key><string>stopenmotion</string>
  <key>CFBundleIdentifier</key><string>org.stopenmotion.app</string>
  <key>CFBundleExecutable</key><string>stopenmotion</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSCameraUsageDescription</key><string>stopenmotion takes the pictures of your animation with the camera.</string>
  <key>NSMicrophoneUsageDescription</key><string>stopenmotion uses the microphone to record voice-overs, and to capture a frame when you say a word, if you turn that on. It stays on this Mac.</string>
  <key>NSLocalNetworkUsageDescription</key><string>stopenmotion uses this to receive pictures from phones and network cameras on your Wi-Fi.</string>
  <key>NSCameraReactionEffectGesturesEnabledDefault</key><false/>
  <key>NSCameraUseContinuityCameraDeviceType</key><true/>
</dict>
</plist>
PLIST
codesign --force --sign - "$app"
echo "Built $app"

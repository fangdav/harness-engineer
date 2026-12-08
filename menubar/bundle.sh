#!/bin/sh
# Builds the app and wraps it in a bundle, so it has no Dock icon and can be a Login Item.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
if [ $# -ne 0 ]; then
  echo "bundle.sh takes no argument: it always builds ~/Applications/Harness.app" >&2
  exit 2
fi
if pgrep -x HarnessMenuBar >/dev/null; then
  echo "Harness is running: quit the running app first, then run this again" >&2
  exit 1
fi
app="$HOME/Applications/Harness.app"
swift build --package-path "$here" -c release
bin=$(swift build --package-path "$here" -c release --show-bin-path)
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp "$bin/HarnessMenuBar" "$app/Contents/MacOS/HarnessMenuBar"
mkdir -p "$app/Contents/Resources"
cp "$here/AppIcon.icns" "$app/Contents/Resources/AppIcon.icns"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>com.harness-engineer.menubar</string>
  <key>CFBundleName</key><string>Harness</string>
  <key>CFBundleExecutable</key><string>HarnessMenuBar</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>LSUIElement</key><true/>
</dict>
</plist>
PLIST
echo "built $app"

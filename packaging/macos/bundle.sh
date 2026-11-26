#!/usr/bin/env bash
# Builds Tonearm.app (a universal binary for Apple silicon and Intel) and a zip of it.
# Run on a Mac from the repository root: packaging/macos/bundle.sh
# Set SIGN_IDENTITY="Developer ID Application: …" to sign for distribution; otherwise the app
# is signed ad hoc, which runs on the Mac that built it (and elsewhere after right-click → Open).
set -euo pipefail

PROFILE="${PROFILE:-dist}"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
OUT="target/macos"
APP="$OUT/Tonearm.app"

rustup target add aarch64-apple-darwin x86_64-apple-darwin >/dev/null
export MACOSX_DEPLOYMENT_TARGET=11.0
# A packaged app looks for updates (src/update.rs); development builds don't.
export TONEARM_UPDATES=1
cargo build --profile "$PROFILE" --target aarch64-apple-darwin
cargo build --profile "$PROFILE" --target x86_64-apple-darwin

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
lipo -create \
  "target/aarch64-apple-darwin/$PROFILE/tonearm" \
  "target/x86_64-apple-darwin/$PROFILE/tonearm" \
  -output "$APP/Contents/MacOS/tonearm"
sed "s/__VERSION__/$VERSION/g" packaging/macos/Info.plist > "$APP/Contents/Info.plist"
cp packaging/Tonearm.icns "$APP/Contents/Resources/Tonearm.icns"
cp packaging/THIRD-PARTY-LICENSES.txt "$APP/Contents/Resources/THIRD-PARTY-LICENSES.txt"
cp LICENSE "$APP/Contents/Resources/LICENSE.txt"
printf 'APPL????' > "$APP/Contents/PkgInfo"

if [[ -n "${SIGN_IDENTITY:-}" ]]; then
  codesign --force --options runtime --timestamp --sign "$SIGN_IDENTITY" "$APP"
else
  codesign --force --sign - "$APP"
fi

(cd "$OUT" && rm -f "Tonearm-$VERSION-macos.zip" && ditto -c -k --keepParent Tonearm.app "Tonearm-$VERSION-macos.zip")
echo "Built $APP and $OUT/Tonearm-$VERSION-macos.zip"

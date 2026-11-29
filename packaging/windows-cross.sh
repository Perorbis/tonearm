#!/usr/bin/env bash
# Builds the same Windows downloads as windows-package.ps1, but on Linux: Tonearm.exe, a zip of
# it, and the bare executable that installed copies update from. Needs cargo-xwin, clang, lld,
# llvm (llvm-rc embeds the icon) and zip; the first run downloads the Windows SDK and CRT
# (cargo xwin accepts Microsoft's license for them).
#   packaging/windows-cross.sh
set -euo pipefail
cd "$(dirname "$0")/.."
# A packaged app looks for updates (src/update.rs); development builds don't.
export TONEARM_UPDATES=1
profile="${PROFILE:-dist}"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)"
target=x86_64-pc-windows-msvc
cargo xwin build --profile "$profile" --target "$target"
out=target/windows
mkdir -p "$out"
cp "target/$target/$profile/tonearm.exe" "$out/Tonearm.exe"
cp packaging/THIRD-PARTY-LICENSES.txt "$out/THIRD-PARTY-LICENSES.txt"
cp LICENSE "$out/LICENSE.txt"
rm -f "$out/Tonearm-$version-windows-x64.zip"
(cd "$out" && zip -q -X "Tonearm-$version-windows-x64.zip" Tonearm.exe LICENSE.txt THIRD-PARTY-LICENSES.txt)
cp "$out/Tonearm.exe" "$out/Tonearm-$version-windows-x64.exe"
echo "Built $out/Tonearm.exe, $out/Tonearm-$version-windows-x64.zip and $out/Tonearm-$version-windows-x64.exe"

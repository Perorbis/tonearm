# Builds Tonearm.exe and a zip of it. Run from the repository root in PowerShell:
#   powershell -ExecutionPolicy Bypass -File packaging/windows-package.ps1
$ErrorActionPreference = "Stop"
$profile = if ($env:PROFILE) { $env:PROFILE } else { "dist" }
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"' | Select-Object -First 1).Matches.Groups[1].Value
cargo build --profile $profile --target x86_64-pc-windows-msvc
$out = "target/windows"
New-Item -ItemType Directory -Force -Path $out | Out-Null
Copy-Item "target/x86_64-pc-windows-msvc/$profile/tonearm.exe" "$out/Tonearm.exe" -Force
Copy-Item "packaging/THIRD-PARTY-LICENSES.txt" "$out/THIRD-PARTY-LICENSES.txt" -Force
Compress-Archive -Path "$out/Tonearm.exe", "$out/THIRD-PARTY-LICENSES.txt" -DestinationPath "$out/Tonearm-$version-windows-x64.zip" -Force
Write-Host "Built $out/Tonearm.exe and $out/Tonearm-$version-windows-x64.zip"

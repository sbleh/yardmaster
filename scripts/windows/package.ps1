# Build dist/yardmaster-windows-x86_64.zip: the program, the license, the readme.
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "../..")
cargo build --release --locked -p ym-app
if ($LASTEXITCODE) { exit $LASTEXITCODE }
$out = "dist/yardmaster-windows-x86_64"
Remove-Item -Recurse -Force $out -ErrorAction Ignore
New-Item -ItemType Directory -Force $out | Out-Null
Copy-Item target/release/yardmaster.exe, LICENSE, README.md $out
Compress-Archive -Force -Path $out -DestinationPath "$out.zip"
Write-Output "$out.zip"

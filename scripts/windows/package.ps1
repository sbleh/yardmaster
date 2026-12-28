# Build dist/yardmaster-windows-x86_64.zip: the program, the license, the readme.
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "../..")
# Link the C runtime in, so the program also starts on PCs without the
# Visual C++ redistributable.
$target = "x86_64-pc-windows-msvc"
$env:RUSTFLAGS = "-C target-feature=+crt-static"
cargo build --release --locked -p ym-app --target $target
if ($LASTEXITCODE) { exit $LASTEXITCODE }
$exe = "target/$target/release/yardmaster.exe"
if ([Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes((Resolve-Path $exe))) -match "VCRUNTIME140\w*\.dll") {
    Write-Error "yardmaster.exe needs the Visual C++ redistributable"
}
$out = "dist/yardmaster-windows-x86_64"
Remove-Item -Recurse -Force $out -ErrorAction Ignore
New-Item -ItemType Directory -Force $out | Out-Null
Copy-Item $exe, LICENSE, README.md $out
Compress-Archive -Force -Path $out -DestinationPath "$out.zip"
Write-Output "$out.zip"

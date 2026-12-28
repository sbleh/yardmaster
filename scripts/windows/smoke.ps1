# Start the packaged app on a real repository, check that it stays up without
# errors, and take a screenshot. For CI: it replaces the user's settings.
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "../..")
$repo = Join-Path $env:RUNNER_TEMP "shop"
git init -q -b main $repo
git -C $repo config user.name alice
git -C $repo config user.email alice@example.com
Set-Content "$repo/notes.md" "one"
git -C $repo add . ; git -C $repo commit -qm "feat: first commit"
git -C $repo switch -qc alice/checkout-redesign
Set-Content "$repo/notes.md" "two"
git -C $repo commit -qam "feat(checkout): redesign"
git -C $repo switch -q main

$cfg = Join-Path $env:APPDATA "yardmaster"
New-Item -ItemType Directory -Force $cfg | Out-Null
$json = @{ repositories = @(@{ path = $repo }); fetch = @{ auto_fetch = $false; fetch_on_open = $false } } | ConvertTo-Json -Depth 5
[IO.File]::WriteAllText((Join-Path $cfg "settings.json"), $json)

$env:RUST_LOG = "warn"
$p = Start-Process dist/yardmaster-windows-x86_64/yardmaster.exe -PassThru -RedirectStandardError dist/stderr.txt
Start-Sleep 20
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$b = [Windows.Forms.Screen]::PrimaryScreen.Bounds
$img = New-Object Drawing.Bitmap $b.Width, $b.Height
[Drawing.Graphics]::FromImage($img).CopyFromScreen($b.Location, [Drawing.Point]::Empty, $b.Size)
$img.Save((Join-Path (Get-Location) "dist/screenshot-windows.png"))
Get-Content dist/stderr.txt
$p.Refresh()
if ($p.HasExited) { Write-Error "Yardmaster exited with code $($p.ExitCode)" }
Write-Output "Running, window title: '$($p.MainWindowTitle)'"
if (-not $p.MainWindowTitle) { Write-Error "No window" }
Stop-Process $p

#!/usr/bin/env bash
# Install dist/yardmaster-macos.tar.gz through a throw-away Homebrew tap and
# start it, as a user would. For CI: it changes the machine's Homebrew.
set -euo pipefail
cd "$(dirname "$0")/../.."
tarball="$PWD/dist/yardmaster-macos.tar.gz"
export HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_ASK=1
brew --version
brew tap-new --no-git yardmaster-test/local >/dev/null
tap=$(brew --repository yardmaster-test/local)
mkdir -p "$tap/Formula"
packaging/formula.sh "$1" "file://$tarball" "$(shasum -a 256 "$tarball" | cut -d' ' -f1)" > "$tap/Formula/yardmaster.rb"
brew style "$tap/Formula/yardmaster.rb"
brew install --formula yardmaster-test/local/yardmaster
brew test yardmaster-test/local/yardmaster

app="$(brew --prefix)/opt/yardmaster/Yardmaster.app"
echo "Gatekeeper: $(spctl --status 2>&1 || true)"
if find "$app/" -exec xattr {} \; | grep -q com.apple.quarantine; then
  echo "The installed app is quarantined: macOS would block it" >&2; exit 1
fi
yardmaster
sleep 10
pgrep -fl "Yardmaster.app/Contents/MacOS/yardmaster" || { echo "Not running after 'yardmaster'" >&2; exit 1; }
screencapture -x dist/screenshot-macos.png || true
pkill -f "Yardmaster.app/Contents/MacOS/yardmaster"
brew uninstall yardmaster; brew untap yardmaster-test/local

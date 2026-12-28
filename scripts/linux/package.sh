#!/usr/bin/env bash
# Build dist/yardmaster-<version>-linux-<arch>.tar.gz: the binary, a desktop
# entry, the icon and an installer for ~/.local.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd); cd "$root"
version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -1)
name="yardmaster-$version-linux-$(uname -m)"
cargo build --release --locked -p ym-app
out="dist/$name"; rm -rf "$out"; mkdir -p "$out"
install -m755 target/release/yardmaster "$out/"
install -m644 assets/icon/AppIcon.png "$out/dev.getyardmaster.app.png"
install -m644 LICENSE README.md "$out/"
cat > "$out/dev.getyardmaster.app.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=Yardmaster
Comment=See where every branch of your git repositories stands
Exec=yardmaster
Icon=dev.getyardmaster.app
StartupWMClass=dev.getyardmaster.app
Categories=Development;RevisionControl;
Terminal=false
DESKTOP
cat > "$out/install.sh" <<'INSTALL'
#!/bin/sh
# Installs Yardmaster for the current user (PREFIX, default ~/.local).
set -e
cd "$(dirname "$0")"
p="${PREFIX:-$HOME/.local}"
mkdir -p "$p/bin" "$p/share/applications" "$p/share/icons/hicolor/1024x1024/apps"
install -m755 yardmaster "$p/bin/yardmaster"
install -m644 dev.getyardmaster.app.png "$p/share/icons/hicolor/1024x1024/apps/"
sed "s|^Exec=.*|Exec=$p/bin/yardmaster|" dev.getyardmaster.app.desktop > "$p/share/applications/dev.getyardmaster.app.desktop"
echo "Installed to $p/bin/yardmaster"
INSTALL
chmod +x "$out/install.sh"
tar -C dist -czf "dist/$name.tar.gz" "$name"
echo "dist/$name.tar.gz"

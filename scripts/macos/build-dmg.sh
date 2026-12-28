#!/usr/bin/env bash
# Build "Yardmaster.app" and a drag-to-Applications .dmg on macOS.
#
#   scripts/macos/build-dmg.sh
#
# Output: dist/Yardmaster.app and dist/Yardmaster-<version>.dmg
#
# By default the binary is universal (Apple Silicon + Intel) and ad-hoc signed,
# which is enough on the Mac that built it. Options via env:
#
#   ARCHS="aarch64"            only build for Apple Silicon (faster); or "x86_64"
#   SIGN_IDENTITY="Developer ID Application: Name (TEAMID)"
#                              sign with a real certificate (hardened runtime)
#   NOTARY_PROFILE=profile     also notarize + staple, using credentials stored via
#                              `xcrun notarytool store-credentials profile ...`
#   NOTARY_KEY=AuthKey.p8 NOTARY_KEY_ID=... NOTARY_ISSUER_ID=...
#                              the same with an App Store Connect API key (CI)
#   SPARKLE_PUBLIC_KEY=...     embed Sparkle for in-app updates (default: the
#                              key in packaging/sparkle-public-key.txt; without
#                              one the app only links to new releases)
#   SKIP_DMG=1                 only build the .app
set -euo pipefail

[[ "$(uname)" == "Darwin" ]] || { echo "This script must run on macOS." >&2; exit 1; }

APP_NAME="Yardmaster"
BUNDLE_ID="dev.getyardmaster.app" # permanent: identifies the app to macOS and Sparkle
BIN_NAME="yardmaster"
MIN_MACOS="11.0"

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -1)
[[ -n "$version" ]] || { echo "could not read the version from Cargo.toml" >&2; exit 1; }
build_number=$(git rev-list --count HEAD 2>/dev/null || echo 1)

dist="$root/dist"
app="$dist/$APP_NAME.app"
archs=${ARCHS:-"aarch64 x86_64"}

echo "==> $APP_NAME $version ($build_number), archs: $archs"

sparkle_key=${SPARKLE_PUBLIC_KEY:-$(cat packaging/sparkle-public-key.txt 2>/dev/null || true)}
feed="https://github.com/sbleh/yardmaster/releases/latest/download/appcast.xml"

notary=()
if [[ -n "${NOTARY_PROFILE:-}" ]]; then
  notary=(--keychain-profile "$NOTARY_PROFILE")
elif [[ -n "${NOTARY_KEY:-}" ]]; then
  notary=(--key "$NOTARY_KEY" --key-id "${NOTARY_KEY_ID:?}" --issuer "${NOTARY_ISSUER_ID:?}")
fi
if [[ ${#notary[@]} -gt 0 && -z "${SIGN_IDENTITY:-}" ]]; then
  echo "Notarizing needs SIGN_IDENTITY." >&2; exit 1
fi

# 1. Compile ---------------------------------------------------------------
export MACOSX_DEPLOYMENT_TARGET="$MIN_MACOS"
binaries=()
for arch in $archs; do
  target="$arch-apple-darwin"
  rustup target add "$target" >/dev/null
  echo "==> cargo build --release --target $target"
  cargo build --release --locked -p ym-app --target "$target"
  binaries+=("$root/target/$target/release/$BIN_NAME")
done

# 2. Bundle ----------------------------------------------------------------
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
if [[ ${#binaries[@]} -gt 1 ]]; then
  lipo -create -output "$app/Contents/MacOS/$BIN_NAME" "${binaries[@]}"
else
  cp "${binaries[0]}" "$app/Contents/MacOS/$BIN_NAME"
fi

# Icon: the ready-made .icns, else 1024px PNG -> .icns (a missing/broken icon
# only costs the icon, not the build)
src_icns="$root/assets/icon/AppIcon.icns"
src_icon="$root/assets/icon/AppIcon.png"
icon_key=""
if [[ -f "$src_icns" ]]; then
  cp "$src_icns" "$app/Contents/Resources/AppIcon.icns"
  icon_key="<key>CFBundleIconFile</key>             <string>AppIcon</string>"
elif [[ -f "$src_icon" ]] && sips -g pixelWidth "$src_icon" >/dev/null 2>&1; then
  iconset_dir=$(mktemp -d)
  iconset="$iconset_dir/AppIcon.iconset"
  mkdir -p "$iconset"
  for size in 16 32 128 256 512; do
    sips -z $size $size "$src_icon" --out "$iconset/icon_${size}x${size}.png" >/dev/null
    sips -z $((size * 2)) $((size * 2)) "$src_icon" --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
  done
  if iconutil -c icns "$iconset" -o "$app/Contents/Resources/AppIcon.icns"; then
    icon_key="<key>CFBundleIconFile</key>             <string>AppIcon</string>"
  else
    echo "warning: iconutil failed; building without an app icon" >&2
  fi
  rm -rf "$iconset_dir"
else
  echo "warning: $src_icon missing or unreadable; building without an app icon" >&2
fi

# Sparkle, for in-app updates
sparkle_plist=""
if [[ -n "$sparkle_key" ]]; then
  sparkle_dir=$(scripts/macos/fetch-sparkle.sh)
  mkdir -p "$app/Contents/Frameworks"
  ditto "$sparkle_dir/Sparkle.framework" "$app/Contents/Frameworks/Sparkle.framework"
  # The XPC services are only for sandboxed apps.
  rm -rf "$app/Contents/Frameworks/Sparkle.framework/XPCServices" \
         "$app/Contents/Frameworks/Sparkle.framework/Versions/B/XPCServices"
  sparkle_plist="<key>SUFeedURL</key><string>$feed</string>
  <key>SUPublicEDKey</key><string>$sparkle_key</string>
  <key>SUEnableAutomaticChecks</key><true/>
  <key>SUVerifyUpdateBeforeExtraction</key><true/>"
else
  echo "==> no Sparkle key: building without in-app updates"
fi

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>                 <string>$APP_NAME</string>
  <key>CFBundleDisplayName</key>          <string>$APP_NAME</string>
  <key>CFBundleIdentifier</key>           <string>$BUNDLE_ID</string>
  <key>CFBundleExecutable</key>           <string>$BIN_NAME</string>
  $icon_key
  <key>CFBundlePackageType</key>          <string>APPL</string>
  <key>CFBundleShortVersionString</key>   <string>$version</string>
  <key>CFBundleVersion</key>              <string>$build_number</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>LSMinimumSystemVersion</key>       <string>$MIN_MACOS</string>
  <key>LSApplicationCategoryType</key>    <string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key>      <true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
  <key>NSHumanReadableCopyright</key>     <string>MIT License</string>
  $sparkle_plist
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist" >/dev/null

# 3. Sign ------------------------------------------------------------------
# Inside out: nested code first, the app last.
sign=(codesign --force --sign "${SIGN_IDENTITY:--}")
[[ -n "${SIGN_IDENTITY:-}" ]] && sign+=(--timestamp --options runtime)
echo "==> codesign (${SIGN_IDENTITY:-ad-hoc})"
fw="$app/Contents/Frameworks/Sparkle.framework"
if [[ -d "$fw" ]]; then
  "${sign[@]}" "$fw/Versions/B/Autoupdate"
  "${sign[@]}" "$fw/Versions/B/Updater.app"
  "${sign[@]}" "$fw"
fi
"${sign[@]}" "$app"
codesign --verify --deep --strict "$app"

if [[ ${#notary[@]} -gt 0 ]]; then
  echo "==> notarizing the app"
  zip="$dist/notarize.zip"
  ditto -c -k --keepParent "$app" "$zip"
  xcrun notarytool submit "$zip" "${notary[@]}" --wait
  rm -f "$zip"
  xcrun stapler staple "$app"
fi

[[ -n "${SKIP_DMG:-}" ]] && { echo "==> done: $app"; exit 0; }

# 4. DMG -------------------------------------------------------------------
dmg="$dist/Yardmaster-$version.dmg"
staging=$(mktemp -d)
ditto "$app" "$staging/$APP_NAME.app"
ln -s /Applications "$staging/Applications"
rm -f "$dmg"
echo "==> hdiutil create $dmg"
hdiutil create -volname "$APP_NAME" -srcfolder "$staging" -fs HFS+ -format UDZO -ov "$dmg" >/dev/null
rm -rf "$staging"

if [[ -n "${SIGN_IDENTITY:-}" ]]; then
  codesign --force --timestamp --sign "$SIGN_IDENTITY" "$dmg"
fi

# 5. Notarize (optional) ---------------------------------------------------
if [[ ${#notary[@]} -gt 0 ]]; then
  echo "==> notarizing the DMG"
  xcrun notarytool submit "$dmg" "${notary[@]}" --wait
  xcrun stapler staple "$dmg"
  spctl --assess --type open --context context:primary-signature --verbose "$dmg"
fi

echo "==> done"
echo "    app: $app"
echo "    dmg: $dmg"

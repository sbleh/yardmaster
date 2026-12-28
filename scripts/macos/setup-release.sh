#!/usr/bin/env bash
# One-time release setup, run on the maintainer's Mac. Checks your Apple
# certificate and notarization key, creates the update-signing key, and stores
# everything as secrets of the "release" environment on GitHub (usable only by
# v* tags). See RELEASING.md for how to get the two files it asks for.
#
#   scripts/macos/setup-release.sh
set -euo pipefail
[[ "$(uname)" == Darwin ]] || { echo "Run this on your Mac." >&2; exit 1; }
cd "$(dirname "$0")/../.."
die() { echo; echo "✗ $*" >&2; exit 1; }
ok() { echo "✓ $*"; }
ask() { local v; read -r -p "$1: " v; v="${v%\"}"; v="${v#\"}"; v="${v%\'}"; v="${v#\'}"; v="${v//\\ / }"; v="${v/#\~/$HOME}"; printf '%s' "${v%"${v##*[![:space:]]}"}"; }

command -v gh >/dev/null || die "Install the GitHub CLI first: brew install gh"
gh auth status >/dev/null 2>&1 || die "Sign in first: gh auth login"
repo=$(gh repo view --json nameWithOwner --jq .nameWithOwner)
ok "GitHub: $repo"
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT

echo; echo "1/3  Developer ID certificate"
echo "     Drag the exported .p12 file into this window and press Enter."
p12=$(ask "     .p12 file"); [[ -f "$p12" ]] || die "No file at $p12"
read -r -s -p "     Its password: " p12pw; echo
security create-keychain -p x "$tmp/check.keychain-db"
security import "$p12" -k "$tmp/check.keychain-db" -P "$p12pw" -T /usr/bin/codesign >/dev/null 2>&1 \
  || { security delete-keychain "$tmp/check.keychain-db"; die "Couldn't open the .p12 file. Is the password right?"; }
identity=$(security find-identity -p codesigning "$tmp/check.keychain-db" | sed -n 's/.*"\(Developer ID Application: .*\)".*/\1/p' | head -1)
security delete-keychain "$tmp/check.keychain-db"
[[ -n "$identity" ]] || die "That file has no \"Developer ID Application\" certificate with its private key. In Keychain Access, export the certificate from \"My Certificates\"."
ok "$identity"

echo; echo "2/3  Notarization key"
p8=$(ask "     AuthKey_….p8 file (drag it in)"); [[ -f "$p8" ]] || die "No file at $p8"
guess=$(basename "$p8" .p8); guess=${guess#AuthKey_}
read -r -p "     Key ID [$guess]: " key_id; key_id=${key_id:-$guess}
issuer=$(ask "     Issuer ID")
xcrun notarytool history --key "$p8" --key-id "$key_id" --issuer "$issuer" >/dev/null 2>"$tmp/err" \
  || { cat "$tmp/err" >&2; die "Apple didn't accept this key. Check the Key ID and Issuer ID."; }
ok "Apple accepts the key"

echo; echo "3/3  Update-signing key"
sparkle=$(scripts/macos/fetch-sparkle.sh)
echo "     macOS may ask to let generate_keys use your keychain: allow it."
"$sparkle/bin/generate_keys" --account yardmaster >/dev/null
public=$("$sparkle/bin/generate_keys" --account yardmaster -p)
"$sparkle/bin/generate_keys" --account yardmaster -x "$tmp/sparkle.key" >/dev/null
[[ -s "$tmp/sparkle.key" && -n "$public" ]] || die "Couldn't create the Sparkle key"
if [[ -s packaging/sparkle-public-key.txt && "$(cat packaging/sparkle-public-key.txt)" != "$public" ]]; then
  die "packaging/sparkle-public-key.txt has a different key. Replacing it would cut off updates for everyone who installed an earlier version. Use the Mac (or keychain) that holds the original key."
fi
echo "$public" > packaging/sparkle-public-key.txt
ok "Key saved in your login keychain (keep a backup); public part in packaging/sparkle-public-key.txt"

echo; echo "Saving to GitHub…"
gh api -X PUT "repos/$repo/environments/release" --input - >/dev/null <<< '{"deployment_branch_policy":{"protected_branches":false,"custom_branch_policies":true}}'
gh api "repos/$repo/environments/release/deployment-branch-policies" --jq '.branch_policies[].name' | grep -qx 'v\*' \
  || gh api -X POST "repos/$repo/environments/release/deployment-branch-policies" -f name='v*' -f type=tag >/dev/null
put() { gh secret set "$1" --repo "$repo" --env release; }
base64 -i "$p12" | tr -d '\n' | put MACOS_CERTIFICATE_P12
printf '%s' "$p12pw" | put MACOS_CERTIFICATE_PASSWORD
put NOTARY_KEY_P8 < "$p8"
printf '%s' "$key_id" | put NOTARY_KEY_ID
printf '%s' "$issuer" | put NOTARY_ISSUER_ID
tr -d '\n' < "$tmp/sparkle.key" | put SPARKLE_PRIVATE_KEY

echo; ok "Done. Last step, publish the public key:"
echo
echo "  git add packaging/sparkle-public-key.txt && git commit -m \"Update-signing key\" && git push"

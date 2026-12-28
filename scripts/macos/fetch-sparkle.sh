#!/usr/bin/env bash
# Download the pinned Sparkle release (https://sparkle-project.org, MIT) into
# target/sparkle and print its folder. Contains Sparkle.framework and the
# signing tools in bin/.
set -euo pipefail
VERSION=2.11.1
SHA256=d1ab0b72bb04127d1bc3c530a65521a69399149c772d18937e4b5a18a73ade98

root=$(cd "$(dirname "$0")/../.." && pwd)
dir="$root/target/sparkle/$VERSION"
if [[ ! -d "$dir/Sparkle.framework" ]]; then
  mkdir -p "$dir"
  curl -fsSL --retry 3 -o "$dir.tar.xz" \
    "https://github.com/sparkle-project/Sparkle/releases/download/$VERSION/Sparkle-$VERSION.tar.xz"
  echo "$SHA256  $dir.tar.xz" | shasum -a 256 -c - >&2
  tar -xJf "$dir.tar.xz" -C "$dir"
  rm "$dir.tar.xz"
fi
echo "$dir"

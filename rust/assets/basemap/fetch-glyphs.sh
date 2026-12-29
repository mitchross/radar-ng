#!/bin/sh
# Download the glyph ranges the bundled styles use, at image build time, so
# clients load fonts from the tile server instead of protomaps.github.io.
# One archive of the pinned commit: 256 requests for the range files got HTTP 503 from GitHub.
# Usage: fetch-glyphs.sh <basemaps-assets commit> <output dir> "<font>"...
set -eu

commit="$1"
out="$2"
shift 2

archive=$(mktemp)
curl -fsSL --retry 5 --retry-all-errors \
  "https://github.com/protomaps/basemaps-assets/archive/$commit.tar.gz" -o "$archive"
mkdir -p "$out"
for font in "$@"; do
  tar -xzf "$archive" -C "$out" --strip-components=2 "basemaps-assets-$commit/fonts/$font"
  count=$(find "$out/$font" -name '*.pbf' | wc -l)
  if [ "$count" -ne 256 ]; then
    echo "fetch-glyphs: $font has $count range files, expected 256" >&2
    exit 1
  fi
done
rm -f "$archive"

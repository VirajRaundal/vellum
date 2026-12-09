#!/usr/bin/env bash
set -euo pipefail

# Subsets bundled Literata and Inter variable fonts to Basic Latin, Latin-1
# Supplement, and General Punctuation (~250-350 KB per font instead of ~1.5 MB).
# Requires fonttools: `pip install fonttools brotli`

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
FONTS_DIR="${1:-$SCRIPT_DIR/../assets/fonts}"
UNICODES="U+0020-00FF,U+2000-206F"

if ! command -v pyftsubset >/dev/null 2>&1; then
  echo "error: pyftsubset not found. Install fonttools first (pip install fonttools)." >&2
  exit 1
fi

mkdir -p "$FONTS_DIR"

shopt -s nullglob
ttf_files=("$FONTS_DIR"/Literata*.ttf "$FONTS_DIR"/Inter*.ttf)
shopt -u nullglob

if [ ${#ttf_files[@]} -eq 0 ]; then
  echo "No Literata/Inter .ttf fonts found in $FONTS_DIR (nothing to subset)."
  exit 0
fi

for font in "${ttf_files[@]}"; do
  tmp_out="${font}.subset.tmp"
  before_bytes=$(wc -c < "$font")
  pyftsubset "$font" \
    --unicodes="$UNICODES" \
    --layout-features="kern,liga,clig,calt,smcp" \
    --output-file="$tmp_out"
  mv "$tmp_out" "$font"
  after_bytes=$(wc -c < "$font")
  echo "Subsetted $(basename "$font"): $((before_bytes / 1024)) KB -> $((after_bytes / 1024)) KB"
done

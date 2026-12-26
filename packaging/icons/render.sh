#!/usr/bin/env bash
# render.sh <out_dir> <size>...: scales the product icon, Icon.png, to <out_dir>/icon-<size>.png.
set -euo pipefail
here="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
out="$1"; shift
mkdir -p "$out"
source="$here/../../Icon.png"
if ! command -v magick >/dev/null 2>&1 && command -v rsvg-convert >/dev/null 2>&1; then
    # rsvg-convert reads only SVG, and refuses linked files outside its folder.
    wrapper="$(mktemp)"
    trap 'rm -f "$wrapper"' EXIT
    {
        printf '<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 1 1"><image width="1" height="1" xlink:href="data:image/png;base64,'
        base64 <"$source" | tr -d '\n'
        printf '"/></svg>'
    } >"$wrapper"
fi
for size in "$@"; do
    if [[ -n "${wrapper:-}" ]]; then
        rsvg-convert --unlimited -w "$size" -h "$size" "$wrapper" -o "$out/icon-$size.png"
    elif command -v magick >/dev/null 2>&1; then
        magick "$source" -resize "${size}x${size}" "$out/icon-$size.png"
    else
        echo 'install librsvg (rsvg-convert) or ImageMagick to render icons' >&2; exit 1
    fi
done

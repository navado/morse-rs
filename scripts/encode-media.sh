#!/bin/sh
# Turn the raw captures of scripts/capture-media.mjs into the files the docs
# embed: docs/media/<name>.webp (screenshot), <name>.mp4 (H.264, 960 px wide,
# no audio) and a small looping GIF of the light link for the README.
#
#   scripts/encode-media.sh [RAW_DIR]     (default docs/media/raw)
#
# Needs ffmpeg (FFMPEG to override) and cwebp (optional; PNG kept otherwise).
set -e
cd "$(dirname "$0")/.."
RAW=${1:-docs/media/raw}
OUT=docs/media
FF=${FFMPEG:-ffmpeg}
# name:start:duration (seconds of the recording to keep)
CLIPS="playground:1:16 light-camera:4:24 live:1:20 band-view:2:26 rig:0:8"
for c in $CLIPS; do
  n=${c%%:*}; r=${c#*:}; ss=${r%%:*}; t=${r#*:}
  [ -f "$RAW/$n.webm" ] || { echo "missing $RAW/$n.webm" >&2; continue; }
  "$FF" -v error -y -ss "$ss" -t "$t" -i "$RAW/$n.webm" -an \
    -vf "scale='min(960,iw)':-2:flags=lanczos,fps=25" -c:v libx264 -preset slow -crf 30 \
    -pix_fmt yuv420p -movflags +faststart "$OUT/$n.mp4"
  if command -v cwebp >/dev/null 2>&1; then
    cwebp -quiet -q 82 "$RAW/$n.png" -o "$OUT/$n.webp"
  else
    cp "$RAW/$n.png" "$OUT/$n.png"
  fi
done
# README GIF: the camera page decoding the blinking lamp (preview and text
# only), 10 s, 720 px, 8 fps
"$FF" -v error -y -ss 10 -t 10 -i "$RAW/light-camera.webm" \
  -vf "crop=1064:470:108:146,fps=8,scale=720:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=96:stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=4" \
  "$OUT/light-camera.gif"
ls -l "$OUT"
du -sh "$OUT"

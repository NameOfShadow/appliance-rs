#!/usr/bin/env bash
set -euo pipefail

raw=evidence/appliance-v0.3.0-contrast-raw.mp4
palette=evidence/contrast/palette.png
output=appliance-v0.3.0-contrast.gif
filter=fps=16
# Optional pairs identify frozen intervals in the raw capture.
if (( $# % 2 != 0 )); then
    printf '%s\n' 'Usage: optimize-contrast.sh [idle-start-seconds idle-end-seconds]...' >&2
    exit 2
fi
cuts=()
while (( $# )); do
    cuts+=("between(t,$1,$2)")
    shift 2
done
if (( ${#cuts[@]} )); then
    ranges=$(IFS=+; printf '%s' "${cuts[*]}")
    filter="select='not($ranges)',setpts=N/FRAME_RATE/TB,fps=16"
fi
ffmpeg -v error -y -threads 2 -filter_threads 2 -i "$raw" \
    -vf "$filter,palettegen=stats_mode=diff:max_colors=160" -frames:v 1 -update 1 "$palette"
ffmpeg -v error -y -threads 2 -filter_complex_threads 2 -i "$raw" -i "$palette" \
    -filter_complex "[0:v]${filter}[video];[video][1:v]paletteuse=dither=none:diff_mode=rectangle" \
    -gifflags +offsetting+transdiff -loop 0 "$output"
ffprobe -v error -show_entries stream=width,height,duration,nb_frames -of json "$output"

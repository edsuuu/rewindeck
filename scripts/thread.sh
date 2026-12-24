#!/bin/sh
# O fio de ponta a ponta, pelo binário: 10 s a 60 quadros viram 600 números, conferidos com ffprobe e ffmpeg.
set -eu
cd "$(dirname "$0")/.."

CARGO_BUILD_JOBS=2 cargo build --quiet --locked -p rewindeck-cli
folder=$(mktemp -d /private/tmp/rewindeck-XXXXXX)
trap 'rm -r "$folder"' EXIT
video="$folder/thread.mp4"

target/debug/rewindeck-cli record --source sim --seconds 10 --fps 60 --out "$video"
target/debug/rewindeck-cli check "$video" --frames 600

stream=$(ffprobe -v error -count_packets -select_streams v \
  -show_entries stream=codec_name,width,height,r_frame_rate,duration,nb_read_packets -of csv=p=0 "$video")
echo "ffprobe: $stream"
[ "$stream" = "h264,320,192,60/1,10.000000,600" ]

ffmpeg -nostdin -v error -i "$video" -fps_mode passthrough -vf crop=32:16:0:0 -f rawvideo -pix_fmt gray "$folder/frames"
python3 -I scripts/numbers.py 600 < "$folder/frames"

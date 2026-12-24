#!/bin/sh
# Espera o CI do commit atual e confere aqui, com ffprobe e ffmpeg, o que o Windows gravou.
set -eu
cd "$(dirname "$0")/.."

commit=$(git rev-parse HEAD)
run=
# O GitHub leva alguns segundos para conhecer um workflow novo, e até lá o gh responde 404: também é esperar.
for _ in 1 2 3 4 5 6 7 8 9 10 11 12; do
  run=$(gh run list --workflow ci.yml --commit "$commit" --limit 1 --json databaseId --jq '.[0].databaseId // empty' || true)
  [ -n "$run" ] && break
  sleep 5
done
if [ -z "$run" ]; then
  echo "nenhuma execução do CI para $commit: falta o push?" >&2
  exit 1
fi
gh run watch "$run" --exit-status --interval 20 > /dev/null

folder=$(mktemp -d /private/tmp/rewindeck-XXXXXX)
trap 'rm -r "$folder"' EXIT
gh run download "$run" --name rewindeck-windows --dir "$folder"
cat "$folder/proof/report.md"

for program in rewindeck.exe rewindeck-cli.exe; do
  if [ "$(head -c 2 "$folder/target/release/$program")" != MZ ]; then
    echo "$program não veio no artefato" >&2
    exit 1
  fi
done
for video in sim-test sim-mf; do
  stream=$(ffprobe -v error -count_packets -select_streams v \
    -show_entries stream=codec_name,width,height,r_frame_rate,duration,nb_read_packets -of csv=p=0 "$folder/proof/$video.mp4")
  echo "ffprobe $video: $stream"
  [ "$stream" = "h264,320,192,60/1,10.000000,600" ]
  ffmpeg -nostdin -y -v error -i "$folder/proof/$video.mp4" -map 0:v -fps_mode passthrough -vf crop=32:16:0:0 -f rawvideo -pix_fmt gray "$folder/frames"
  python3 -I scripts/numbers.py 600 < "$folder/frames"
done

# Critério 6: o AAC do Windows, com o atraso do codificador fora do que toca.
sound=$(ffprobe -v error -select_streams a -show_entries stream=codec_name,profile,sample_rate,channels,duration -of csv=p=0 "$folder/proof/sim-mf.mp4")
echo "ffprobe sim-mf, som: $sound"
[ "$sound" = "aac,LC,48000,2,10.000000" ]
ffmpeg -nostdin -y -v error -i "$folder/proof/sim-mf.mp4" -map 0:a -af 'pan=mono|c0=c0' -f f32le "$folder/sound"
python3 -I scripts/clicks.py 10 < "$folder/sound"

for what in nvenc media-foundation aac hevc som sincronia janela-glow janela-wgpu; do
  if ! grep "^$what: " "$folder/proof/report.md"; then
    echo "o relatório não diz como foi: $what" >&2
    exit 1
  fi
done

# Critério 16: a máquina do CI pode não capturar, mas o relatório tem de dizer o que aconteceu com cada método.
diagnose=$(awk '/^## / { inside = ($0 == "## diagnose") } inside' "$folder/proof/report.md")
if ! echo "$diagnose" | grep '^erro: ' && ! { echo "$diagnose" | grep '^Windows Graphics Capture$' && echo "$diagnose" | grep '^Desktop Duplication$'; }; then
  echo "o relatório não diz o que o diagnose mostrou" >&2
  exit 1
fi

# Critério 42: só vale se a máquina veio sem o Media Foundation e o programa abriu mesmo assim.
if grep '^media-foundation-antes: instalado' "$folder/proof/report.md"; then
  echo "critério 42 não testado: a imagem do CI já traz o Media Foundation"
elif ! grep '^probe-sem-media-foundation: abriu e avisou' "$folder/proof/report.md"; then
  echo "o relatório não diz que o probe abriu sem o Media Foundation" >&2
  exit 1
fi
echo "ci: ok"

#!/bin/sh
# Critérios 15h, 24, 30, 31 e 33 no aplicativo: a sessão roteirizada da demonstração, com o motor, os arquivos e a tela de
# verdade e a captura simulada. Aceita, liga o replay, salva, grava, corta na galeria e vê a troca de método no diagnóstico.
# Uso: demo.sh [pasta]. Com a pasta, os quadros da janela e os vídeos ficam nela.
set -eu
cd "$(dirname "$0")/.."

limit=300
# Em release: sem otimização, desenhar a cena e a interface não acompanha o relógio.
CARGO_BUILD_JOBS=2 cargo build --quiet --release --locked -p rewindeck
folder=$(mktemp -d /private/tmp/rewindeck-XXXXXX)
app=
finish() {
  if [ -n "$app" ]; then kill -9 "$app" 2>/dev/null || true; fi
  rm -r "$folder"
}
trap finish EXIT
trap 'exit 1' INT TERM

fail() {
  echo "falhou: $1" >&2
  exit 1
}

target/release/rewindeck --film "$folder/film" --data "$folder/data" &
app=$!
waited=0
while kill -0 "$app" 2>/dev/null; do
  [ "$waited" -lt "$limit" ] || fail "o aplicativo não fechou em $limit s"
  sleep 1
  waited=$((waited + 1))
done
wait "$app" || fail "o aplicativo saiu com erro $?"
app=
echo "o processo fechou sozinho em $waited s"

videos="$folder/data/videos"
[ "$(find "$videos" -type f | wc -l | tr -d ' ')" = 3 ] || fail "deviam ser três vídeos: $(ls "$videos")"

# Todo quadro decodifica sem aviso, há som, e a miniatura está pronta. Deixa `seconds`.
check_video() {
  name=$(basename "$1")
  stream=$(ffprobe -v error -count_packets -select_streams v -show_entries stream=codec_name,width,height,duration,nb_read_packets -of csv=p=0 "$1")
  sound=$(ffprobe -v error -select_streams a -show_entries stream=codec_name,channels,duration -of csv=p=0 "$1")
  case "$stream" in
    h264,640,352,*) ;;
    *) fail "$name: $stream" ;;
  esac
  [ -n "$sound" ] || fail "$name não tem som"
  ffmpeg -nostdin -y -v error -i "$1" -map 0 -f null - 2> "$folder/errors"
  if [ -s "$folder/errors" ]; then fail "o ffmpeg reclamou de $name: $(cat "$folder/errors")"; fi
  thumbnail=$(ffprobe -v error -show_entries stream=codec_name,width,height -of csv=p=0 "$folder/data/local/miniaturas/$name.png")
  [ "$thumbnail" = "png,160,90" ] || fail "miniatura de $name: $thumbnail"
  seconds=$(echo "$stream" | cut -d, -f4)
  echo "$name: $stream | $sound | miniatura $thumbnail"
}

# O nome é a hora em que cada um começou a ser escrito: o replay, a gravação e o corte.
ls "$videos" > "$folder/names"
check_video "$videos/$(sed -n 1p "$folder/names")"
awk -v seconds="$seconds" 'BEGIN { exit !(seconds >= 5) }' || fail "o replay tem $seconds s"
check_video "$videos/$(sed -n 2p "$folder/names")"
whole=$seconds
awk -v seconds="$whole" 'BEGIN { exit !(seconds >= 5) }' || fail "a gravação tem $whole s"
check_video "$videos/$(sed -n 3p "$folder/names")"
awk -v seconds="$seconds" -v whole="$whole" 'BEGIN { exit !(seconds > 0 && seconds < whole) }' || fail "o corte tem $seconds s, e o original $whole s"

python3 -I - "$folder/data/ajustes/config.json" <<'PYTHON' || fail "o config.json não guardou o método bom"
import json, sys
config = json.load(open(sys.argv[1], encoding="utf-8"))
good = config["capture"]["last_good"]
print("config.json: método bom por monitor", good)
sys.exit(list(good.values()) != ["Dda"])
PYTHON
[ "$(find "$folder/data/temporarios" -mindepth 1 | wc -l | tr -d ' ')" = 0 ] || fail "sobrou arquivo na pasta temporária"
frames=$(find "$folder/film" -name '*.png' | wc -l | tr -d ' ')
[ "$frames" -ge 100 ] || fail "o filme tem só $frames quadros"
echo "filme: $frames quadros de $(ffprobe -v error -show_entries stream=width,height -of csv=p=0 "$folder/film/quadro-0001.png")"

if [ -n "${1:-}" ]; then
  mkdir -p "$1"
  cp "$folder"/film/*.png "$videos"/*.mp4 "$1"
fi
echo "demo: ok"

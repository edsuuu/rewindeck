#!/bin/sh
# Critérios 4 e 41, pelo binário e em tempo real: pedir conserto durante a gravação não muda nada,
# e o arquivo de um processo morto abre, tem quase tudo e é consertado.
set -eu
cd "$(dirname "$0")/.."

CARGO_BUILD_JOBS=2 cargo build --quiet --locked -p rewindeck-cli
rewindeck=target/debug/rewindeck-cli
folder=$(mktemp -d /private/tmp/rewindeck-XXXXXX)
recorder=
finish() {
  if [ -n "$recorder" ]; then kill -9 "$recorder" 2>/dev/null || true; fi
  rm -r "$folder"
}
trap finish EXIT

fail() {
  echo "falhou: $1" >&2
  exit 1
}

now() {
  python3 -I -c 'import time; print(time.time())'
}

# Grava em segundo plano e volta quando o arquivo existe.
start() {
  "$rewindeck" record --source sim --audio sim --realtime --fps 60 --seconds "$2" --out "$1" > "$folder/recorder.txt" &
  recorder=$!
  tries=0
  while [ ! -s "$1" ]; do
    tries=$((tries + 1))
    [ "$tries" -lt 200 ] || fail "a gravação não começou"
    sleep 0.05
  done
}

must_be_in_use() {
  if answer=$("$rewindeck" check "$1" --repair 2>&1); then fail "o conserto aceitou um arquivo em gravação"; fi
  case $answer in
    *"em uso"*) echo "conserto durante a gravação: $answer" ;;
    *) fail "resposta errada durante a gravação: $answer" ;;
  esac
}

# Todos os quadros decodificam sem aviso, e cada número é o do instante em que aparece.
check_numbers() {
  ffprobe -v error -select_streams v -show_entries packet=pts_time -of csv=p=0 "$1" > "$folder/times"
  ffmpeg -nostdin -y -v error -i "$1" -map 0:v -fps_mode passthrough -vf crop=32:16:0:0 -f rawvideo -pix_fmt gray "$folder/frames" \
    -map 0:a -f null - 2> "$folder/errors"
  if [ -s "$folder/errors" ]; then fail "o ffmpeg reclamou: $(cat "$folder/errors")"; fi
  python3 -I scripts/numbers.py "$folder/times" < "$folder/frames"
}

hashes() {
  ffmpeg -nostdin -v error -i "$1" -map 0 -fps_mode passthrough -c copy -f streamhash -hash sha256 -
}

must_be_finished() {
  boxes=$("$rewindeck" check "$1" | sed -n 's/^caixas: //p' | sed 's/ [0-9][0-9]*//g')
  [ "$boxes" = "ftyp, mdat, moov" ] || fail "caixas de topo: $boxes"
}

echo "1. gravação que termina, com pedidos de conserto no meio"
start "$folder/live.mp4" 4
sleep 1
must_be_in_use "$folder/live.mp4"
sleep 1.5
must_be_in_use "$folder/live.mp4"
wait "$recorder" || fail "a gravação não terminou bem"
recorder=
cat "$folder/recorder.txt"
frames=$(sed -n 's/.*: \([0-9]*\) quadros.*/\1/p' "$folder/recorder.txt")
"$rewindeck" check "$folder/live.mp4" --frames "$frames" > /dev/null
must_be_finished "$folder/live.mp4"
check_numbers "$folder/live.mp4"

echo "2. processo morto aos 5 segundos"
killed="$folder/killed.mp4"
before=$(now)
start "$killed" 60
sleep 3
must_be_in_use "$killed"
sleep 2
kill -9 "$recorder"
after=$(now)
wait "$recorder" 2>/dev/null || true
recorder=

ffprobe -v error -show_entries stream=codec_name,duration -of csv=p=0 "$killed"
check_numbers "$killed"
# `before` é de antes de o gravador abrir, então a perda de verdade é menor que a mostrada.
tail -1 "$folder/times" | tr -d , | awk -v before="$before" -v after="$after" '{
  lost = after - before - $1 - 1 / 60
  printf "morto depois de %.2f s, perdeu no máximo %.2f s\n", after - before, lost
  exit lost > 2
}' || fail "perdeu mais de 2 segundos"

hashes "$killed" > "$folder/before"
"$rewindeck" check "$killed" --repair
hashes "$killed" > "$folder/after"
cmp "$folder/before" "$folder/after" || fail "o conserto mudou os dados"
must_be_finished "$killed"
check_numbers "$killed"
"$rewindeck" check "$killed" --repair | grep "já estava inteiro" > /dev/null || fail "o segundo conserto mexeu num arquivo inteiro"
echo "kill: ok"

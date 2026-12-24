#!/bin/sh
# Critérios 7 a 14 e 40, pelo binário e em tempo real: replay de 15 s salvo duas vezes durante uma gravação manual,
# um corte e a limpeza do que um processo morto deixou. Os arquivos são conferidos com ffprobe e ffmpeg.
set -eu
cd "$(dirname "$0")/.."

CARGO_BUILD_JOBS=2 cargo build --quiet --locked -p rewindeck-cli
rewindeck=target/debug/rewindeck-cli
folder=$(mktemp -d /private/tmp/rewindeck-XXXXXX)
replay=
finish() {
  if [ -n "$replay" ]; then kill -9 "$replay" 2>/dev/null || true; fi
  rm -r "$folder"
}
trap finish EXIT
mkdir "$folder/temporary" "$folder/videos"
mkfifo "$folder/commands"
log="$folder/log.txt"

fail() {
  echo "falhou: $1" >&2
  exit 1
}

# Os comandos entram pelo descritor 3.
start() {
  "$rewindeck" replay --source sim --audio sim --fps 60 --seconds 15 --temporary "$folder/temporary" --videos "$folder/videos" \
    < "$folder/commands" > "$log" &
  replay=$!
  exec 3> "$folder/commands"
  wait_for 1 "replay ligado"
}

# Espera a quantidade de linhas com o texto.
wait_for() {
  tries=0
  while [ "$(grep -c "$2" "$log")" -lt "$1" ]; do
    tries=$((tries + 1))
    [ "$tries" -lt 200 ] || fail "faltou \"$2\" em: $(cat "$log")"
    sleep 0.05
  done
}

quit() {
  echo sair >&3
  exec 3>&-
  wait "$replay" || fail "o replay não terminou bem: $(cat "$log")"
  replay=
}

leftovers() {
  find "$folder/temporary" -mindepth 1 | wc -l | tr -d ' '
}

# Todos os quadros decodificam sem aviso, e cada número é o do instante em que aparece. Deixa `first`, `last` e `count`.
check_numbers() {
  ffprobe -v error -select_streams v -show_entries packet=pts_time -of csv=p=0 "$1" > "$folder/times"
  ffmpeg -nostdin -y -v error -i "$1" -map 0:v -fps_mode passthrough -vf crop=32:16:0:0 -f rawvideo -pix_fmt gray "$folder/frames" \
    -map 0:a -f null - 2> "$folder/errors"
  if [ -s "$folder/errors" ]; then fail "o ffmpeg reclamou: $(cat "$folder/errors")"; fi
  python3 -I scripts/numbers.py "$folder/times" < "$folder/frames" > "$folder/numbers" || fail "numeração de $(basename "$1")"
  read -r count _ _ first _ last _ < "$folder/numbers"
  last=${last%,}
}

duration() {
  ffprobe -v error -select_streams "$2" -show_entries stream=duration -of csv=p=0 "$1"
}

# Começa em quadro-chave, o som acaba com a imagem e só faltam os quadros que o programa disse ter pulado.
check_video() {
  check_numbers "$1"
  case $(ffprobe -v error -select_streams v -read_intervals '%+#1' -show_entries packet=flags -of csv=p=0 "$1") in
    K*) ;;
    *) fail "$(basename "$1") não começa em quadro-chave" ;;
  esac
  missing=$((last - first + 1 - count))
  [ "$missing" -le "$skipped" ] || fail "$(basename "$1"): faltam $missing quadros, e só $skipped foram pulados"
  echo "$(basename "$1"): $(duration "$1" v) s de imagem, $(duration "$1" a) s de som, $(cat "$folder/numbers"), $missing pulados"
  awk -v video="$(duration "$1" v)" -v sound="$(duration "$1" a)" -v least="$2" -v most="$3" \
    'BEGIN { gap = video - sound; exit !(video >= least && video <= most && gap < 0.05 && gap > -0.05) }' ||
    fail "duração de $(basename "$1") fora de $2 a $3 s, ou som de outro tamanho"
}

echo "1. replay de 15 s salvo duas vezes durante uma gravação manual"
start
echo gravar >&3
sleep 17
echo salvar >&3
wait_for 1 "^replay de"
sleep 10
echo salvar >&3
wait_for 2 "^replay de"
sleep 1
echo parar >&3
wait_for 1 "^gravação salva"
quit
cat "$log"
skipped=$(sed -n 's/.*repetidos, \([0-9]*\) pulados$/\1/p' "$log")
recording=$(sed -n 's/^gravação salva em //p' "$log")
older=$(sed -n 's/^replay de .* salvo em //p' "$log" | sed -n 1p)
newer=$(sed -n 's/^replay de .* salvo em //p' "$log" | sed -n 2p)
[ "$(leftovers)" = 0 ] || fail "sobrou arquivo na pasta temporária"
[ "$(find "$folder/videos" -type f | wc -l | tr -d ' ')" = 3 ] || fail "deviam ser três vídeos: $(ls "$folder/videos")"

check_video "$older" 15 16.1
older_first=$first older_last=$last
check_video "$newer" 15 16.1
newer_first=$first newer_last=$last
check_video "$recording" 27 32
# Os dois replays se sobrepõem, e a gravação tem os dois inteiros: nada se perdeu no salvamento.
[ "$older_first" -lt "$newer_first" ] && [ "$newer_first" -lt "$older_last" ] || fail "há um buraco entre os dois replays"
[ "$first" -le "$older_last" ] && [ "$newer_last" -le "$last" ] || fail "a gravação não passa por cima dos replays"

echo "2. corte do replay salvo"
original=$(shasum -a 256 "$newer")
"$rewindeck" trim "$newer" --from 3.5 --to 6.25 --out "$folder/cut.mp4"
check_video "$folder/cut.mp4" 3.2 3.3
[ "$first" = $((newer_first + 180)) ] || fail "o corte começou no quadro $first"
[ "$original" = "$(shasum -a 256 "$newer")" ] || fail "o corte mudou o original"

echo "3. o que um processo morto deixou sai na abertura seguinte"
start
sleep 1
kill -9 "$replay"
wait "$replay" 2>/dev/null || true
replay=
exec 3>&-
[ "$(leftovers)" -gt 0 ] || fail "o processo morto devia ter deixado a pasta dele"
before=$(ls "$folder/temporary")
start
case $(ls "$folder/temporary") in
  *"$before"*) fail "a sobra continua lá" ;;
esac
quit
[ "$(leftovers)" = 0 ] || fail "sobrou arquivo na pasta temporária"
echo "replay: ok"

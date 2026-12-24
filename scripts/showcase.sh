#!/bin/sh
# Abre a janela da demonstração, salva um PNG de cada tela e fecha.
# Uso, na raiz do projeto: showcase.sh [pasta] [opções do exemplo, como --width 3840 --only menu,galeria --wgpu]
set -eu

output="docs/evidencias/design/1920x1080"
case "${1:-}" in
    "" | --*) ;;
    *) output="$1"; shift ;;
esac
limit=600

cargo build -p rewindeck-ui --example showcase --locked
mkdir -p "$output"

"${CARGO_TARGET_DIR:-target}/debug/examples/showcase" --output "$output" "$@" &
window=$!
trap 'kill "$window" 2>/dev/null || true' EXIT INT TERM

# A janela fecha sozinha no fim. Se travar, sai pelo PID.
waited=0
while kill -0 "$window" 2>/dev/null; do
    if [ "$waited" -ge "$limit" ]; then
        echo "showcase: a janela não terminou em ${limit}s" >&2
        exit 1
    fi
    sleep 1
    waited=$((waited + 1))
done
trap - EXIT
wait "$window"

"""Lê da entrada padrão um canal de som em f32le a 48 kHz e confere o estalo que a fonte simulada toca em cada segundo cheio.

Uso: ffmpeg ... -af 'pan=mono|c0=c0' -f f32le - | python3 clicks.py SEGUNDOS
"""
import array
import sys

RATE = 48_000
# 1 ms. O AAC borra a borda, mas um atraso errado passa muito disso.
TOLERANCE = 48

samples = array.array("f", sys.stdin.buffer.read())
seconds = int(sys.argv[1])
gaps = []
for second in range(seconds):
    click = second * RATE
    window = range(max(0, click - RATE // 2), min(len(samples), click + RATE // 2))
    heard = next((at for at in window if abs(samples[at]) > 0.45), None)
    if heard is None or abs(heard - click) > TOLERANCE:
        where = "nenhum" if heard is None else f"a {(heard - click) / 48:.1f} ms do lugar"
        sys.exit(f"estalo do segundo {second}: {where}")
    gaps.append(heard - click)
print(f"{seconds} estalos no lugar, com erro de {min(gaps)} a {max(gaps)} amostras")

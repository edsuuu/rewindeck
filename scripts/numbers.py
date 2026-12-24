"""Lê da entrada padrão quadros cinza de 32 x 16 e confere o número desenhado em cada um.

Uso: ffmpeg ... -vf crop=32:16:0:0 -f rawvideo -pix_fmt gray - | python3 numbers.py QUANTIDADE
No lugar da quantidade pode vir o arquivo com o instante de cada quadro, em segundos, de uma gravação a 60 quadros.
"""
import sys

WIDTH, HEIGHT = 32, 16


def number(frame: bytes) -> int:
    value = 0
    for bit in range(32):
        x, y = bit // 16 * 16 + bit % 4 * 4 + 2, bit % 16 // 4 * 4 + 2
        value = value << 1 | (frame[y * WIDTH + x] > 128)
    return value


data = sys.stdin.buffer.read()
size = WIDTH * HEIGHT
numbers = [number(data[start : start + size]) for start in range(0, len(data), size)]
if not numbers:
    sys.exit("nenhum quadro")
if sys.argv[1].isdigit():
    expected = list(range(int(sys.argv[1])))
else:
    with open(sys.argv[1]) as times:
        expected = [numbers[0] + round(float(time.rstrip(",\n")) * 60) for time in times]
if numbers != expected:
    wrong = next((i for i, (a, b) in enumerate(zip(numbers, expected)) if a != b), min(len(numbers), len(expected)))
    sys.exit(f"numeração errada: {len(numbers)} quadros, primeiro erro na posição {wrong}")
print(f"{len(numbers)} quadros, de {numbers[0]} a {numbers[-1]}, em ordem")

# scripts

Scripts de CI, verificação e demonstração. Rodam a partir da raiz do projeto
(cada um faz `cd` para lá). Os `.sh` são sh POSIX; `.ps1` é PowerShell; os `.py`
leem quadros/som da entrada padrão para conferência.

## Verificação e CI

- `check-rules.sh` — confere por máquina as regras do projeto; falha na
  primeira quebrada.
- `ci.sh` — espera o CI do commit atual e confere aqui, com ffprobe/ffmpeg, o que
  o Windows gravou.
- `ci-windows.ps1` — roda no CI (após `cargo build --release`): escreve
  `proof/*.mp4`, `proof/diagnose` e `proof/report.md` (lido por `ci.sh`).

## Fio de ponta a ponta (pelo binário, em tempo real)

- `thread.sh` — 10 s a 60 quadros viram 600 números, conferidos com ffprobe/ffmpeg.
- `replay.sh` — replay de 15 s salvo duas vezes durante uma gravação, um corte e a
  limpeza do que um processo morto deixou.
- `kill.sh` — pedir conserto durante a gravação não muda nada, e o arquivo de um
  processo morto abre, tem quase tudo e é consertado.
- `demo.sh [pasta]` — a sessão roteirizada da demonstração (replay,
  salvar, gravar, cortar, troca de método no diagnóstico).
- `showcase.sh [pasta] [opções]` — abre a demo, salva um PNG de cada tela e fecha
  (gera `docs/evidencias/design/...`).

## Conferência de sinais (filtros auxiliares)

- `clicks.py SEGUNDOS` — confere o estalo que a fonte simulada toca a cada segundo
  (entrada: um canal f32le 48 kHz).
- `numbers.py QUANTIDADE` — confere o número desenhado em cada quadro cinza 32×16.

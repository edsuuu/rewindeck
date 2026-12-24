# docs

Documentação do rewindeck.

- [arquitetura.md](arquitetura.md) — visão por crate (`core`, `engine`, `win`,
  `ui`, `driver`, `app`, `cli`), grafo de dependências, pipeline de captura→codificação e
  dívidas técnicas marcadas.
- [nvfbc.md](nvfbc.md) — captura por NvFBC: estado, implementação ativa, ABI,
  seleção no Switcher, o defeito em aberto do relógio e como validar.
- [evidencias/](evidencias/) — provas de execução:
  - `design/{1280x720,1920x1080,3840x2160}/*.png` — capturas de cada tela em cada
    estado (geradas por `scripts/showcase.sh`).
- [prototipos/](prototipos/) — protótipos descartáveis em Python que validaram
  ideias antes do código Rust:
  - `boxes.py` — lista as caixas de topo de um MP4.
  - `h264mini.py` — codificador H.264 mínimo (I_PCM + P_Skip) para testes.
  - `ler.py` — lê o número desenhado em quadros 64×48 (fio de ponta a ponta).

## Instalador e ícone

- `installer/build.ps1` compila o aplicativo e monta `Rewindeck-setup-<versão>.exe` com o NSIS
  (`winget install NSIS.NSIS`). A versão vem do `Cargo.toml` e o arquivo fica em `target/`.
  Na Área de Trabalho fica só o atalho que a instalação cria.
- Instala só para a pessoa atual e faz o programa abrir com o Windows, direto na bandeja. Uma versão maior entra por cima da instalada; uma menor pede
  confirmação. Com o aplicativo aberto, o instalador pede para fechá-lo.
- O ícone é desenhado em `crates/app/src/icon.rs`. Depois de mudar o desenho, refaça o arquivo:
  `REWINDECK_WRITE_ICON=1 cargo test -p rewindeck icon`.

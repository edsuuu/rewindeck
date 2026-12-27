# Arquitetura do rewindeck

Gravador de tela e *instant replay* para Windows, em Rust
(edição 2024). A interface é egui/eframe; a captura e a codificação usam as APIs
do Windows e da NVIDIA diretamente.

O princípio que organiza tudo: **cada responsabilidade encapsulada no seu
próprio tipo**, e o motor fala com o mundo externo só por *traits*. Toda a
lógica pura e determinística fica no `core`; o `unsafe` fica no `win`
e, para as chamadas que só ele usa, no `driver`.

## Grafo de dependências

```
                 core  (contrato + lógica pura, sem SO/UI/disco/thread)
                /  |  \
               /   |   \
          engine   |    ui          (egui; fala com o SO por traits Shell/Player)
          /  \     |   /  \
         /    \    |  /    \
       win    cli  | /      (demo falsa de Shell)
        \      \   |/
         \      \  |
          \      \ |
           `----- app  (binário rewindeck: junta ui+engine+win)
```

- `core` não depende de nenhum outro crate do workspace.
- `engine` depende de `core`.
- `win` depende de `core` + `engine` (implementa as *traits* com APIs do Windows).
- `ui` depende de `core` + `egui` apenas — **não** conhece `engine` nem `win`;
  a fronteira com o SO é o *trait* `Shell`/`Player`.
- `cli` e `app` dependem de `core`, `engine`, `win` (e `app` também de `ui`).
- `driver` não depende de nenhum outro crate do workspace; só o `app`, no Windows, o usa.

## crates/core — contrato e lógica pura

Vocabulário e algoritmos determinísticos compartilhados. `#![forbid(unsafe_code)]`,
sem disco, relógio, thread, Windows nem UI.

| Arquivo | Responsabilidade |
|---|---|
| `contract.rs` | `Config` (config.json) e auxiliares; `Method` (Wgc/Dda/**NvFbc**), `MethodChoice`; `Request`, `Event`, `Notice`; `Packet`, `Probe`, `CaptureStatus`, `Snapshot`; `Error`; `Tick`/`SECOND`. |
| `audio.rs` | `Mixer`/`PcmBlock`: som de cada dispositivo em blocos AAC exatos (48 kHz, 1024 amostras), com correção de drift e mixagem sistema+mic. |
| `black.rs` | `Verdict`, `Grid`, `Decider`, `compare`/`shrink`: compara sondas dos métodos e decide quando trocar (buraco preto / tela preta / conteúdo protegido). |
| `pacing.rs` | Cadência de quadros: índice↔tique, próximo índice pelo relógio, quadro-chave por segundo, descarte. |
| `ring.rs` | `Ring<F>`: índice do buffer circular do replay (não abre arquivo). |
| `size.rs` | `Quality`, `Resolution` (`fit` mantém proporção, lados pares), estimativas de espaço. |
| `hotkeys.rs` | `Action`, `Combo` (nomes W3C), atalhos padrão. |
| `text.rs` | `Language` (PT/EN). |

**Nota de atrito:** a comparação de métodos é binária — `CaptureStatus.probes`
é documentado como "a do WGC e a do Desktop Duplication, nesta ordem". O NvFBC
não entra nesse esquema de duas sondas (ver `nvfbc.md`).

## crates/engine — o motor

Laço captura→codificação→disco, buffer de replay em anel, independente de
plataforma. `#![forbid(unsafe_code)]`. Tudo do SO entra por *traits* (`sources.rs`),
cada uma com uma implementação real (`win`) e uma simulada (`sim.rs`).

| Arquivo | Responsabilidade |
|---|---|
| `sources.rs` | *Traits* `Clock`, `VideoSource`, `Encoder`, `AudioSource`, `AudioEncoder`, `Output`, `GpuImage`; tipos `Frame`/`Image` (Nv12/Bgra/Gpu); conversão BGRA→NV12. |
| `capture.rs` | Métodos de captura e o `Switcher` (ver abaixo); `fit`/`inner_area`. |
| `session.rs` | `Engine`: laço `step()`, requests, reinício em falha, snapshot. |
| `disk.rs` | Thread dona dos arquivos (fila em bytes + thread de cópias). |
| `recording.rs` | Gravação manual: trava, pacotes, `repair`/`rescue`. |
| `replay.rs` | Buffer de replay em anel no disco, salvamento do corte, `clean`. |
| `partial.rs` | `.mp4.partial` que só vira nome final quando inteiro (`publish`). |
| `take.rs` | Som de um destino: alinha blocos ao início, encoda por trilha. |
| `excerpt.rs` | `Excerpt`: um trecho de um vídeo pronto, copiado como está ou, com `Rewrite`, com a imagem refeita e o som copiado. |
| `trim.rs` | Corte sem recodificar, por cima de `Excerpt`. |
| `voice.rs` | `Voice`: o filtro do microfone. `LowCut` (graves), `Denoiser` (RNNoise, pelo crate `nnnoiseless`) e `Gate` (silêncio entre as falas), em quadros de 10 ms, sem atrasar a voz. |
| `sim.rs` | Fontes de mentira (Mac/CI/testes): `SimClock`, `NumberedSource`, etc. |
| `mp4/` | MP4 híbrido (fragmentado ao gravar, comum ao terminar): `write`, `read`, `copy`, `codec`. |

**`VideoSource`** é a interface central: `latest(until) -> Result<Option<Frame>>`
(`None` = tela não mudou), `resend()`, `size()`, `select()`, `take_notices()`,
`status()`. Falha de captura **nunca** encerra a gravação: o `Engine` vira um
`Notice::CaptureFailed`, repete a última imagem e segue (`CaptureRecovered` ao
voltar). Mudança de resolução no meio vira `Error::Capture`, porque o codificador
nasceu num tamanho só.

### O Switcher (3 slots, NvFBC primeiro)

`slots: [Slot; 3]` na ordem `[Wgc, Dda, nvfbc]`; o índice é `method as usize`
(Wgc=0, Dda=1, NvFbc=2). `Setup.nvfbc: Option<Open>` — quando `None`, o terceiro
slot devolve `Err("NvFBC indisponível nesta fonte")`.

- **NvFBC primeiro:** com `Setup.nvfbc` presente (placa NVIDIA), `Auto` começa por
  ele. `fall_back()` passa para o último método bom do Windows depois de falhas
  seguidas ou de silêncio no começo, e `come_back()` devolve a vez ao NvFBC, na mesma
  gravação, quando `Setup.nvfbc_blocked` diz que a tela está livre e ele entrega imagem.
  `Fixed(NvFbc)`, só pela linha de comando, não tem reserva.
- **Fora da comparação por sonda:** `next()` tem um ramo no topo — se o ativo é
  NvFbc, só faz `poll`/`frame` e retorna, sem tocar em `probes`/`seen`. A
  comparação WGC×DDA opera sobre `probes: [_; 2]`; o índice 2 nunca é usado.
- **`select()`:** ao sair de NvFBC fecha o slot NvFBC; ao entrar fecha WGC/DDA e
  zera `probes`/`verdict`; voltar a `Auto` numa placa NVIDIA volta ao NvFBC.

> ⚠️ **Invariante frágil:** `probes[active as usize]` tem só 2 posições. A
> segurança de não estourar com NvFbc=2 depende inteiramente do *return*
> antecipado em `next()`. Um refator que o remova exporia índice fora de limites
> — vale uma `assert`/comentário reforçando isso.

## crates/win — a borda do Windows

Implementa as *traits* do motor com D3D11/DXGI, WGC, DDA, NvFBC, NVENC, Media
Foundation, WASAPI e ETW. Fora o `driver`, todo o `unsafe` do projeto mora aqui.

| Arquivo | Responsabilidade |
|---|---|
| `lib.rs` | `start()`: recusa Windows antigo, DPI per-monitor, COM. |
| `assemble.rs` | Fábricas para o motor: `screen()` (monta o `Switcher`), `encoder()` (NVENC/MF com `Notice` de fallback), `sound_encoder()` (AAC/PCM). |
| `device.rs` | Enumera placas/monitores; `find()`, `is_nvidia()`, `create_device()`. |
| `clock.rs` | `SystemClock` sobre QPC; impl `Clock`. |
| `window.rs` | Janelas do app: tira da captura, sem borda, sem roubar foco, sem lampejo branco ao abrir. As pequenas, escondidas, ficam também com `cloak`: sem isso o Windows pode deixar um retângulo branco na tela. A pintura da moldura é engolida: numa janela com região, o Windows desenha a barra de título antiga por conta própria. Nenhuma passa do tamanho que a placa desenha: numa troca de monitor com outra escala, a janela pedia mais de 8192 pontos e o programa parava de responder. |
| `game.rs` | `GameWatch`: o nome do jogo aberto, pela loja de onde ele veio ou por encher a tela. É a pasta em que o vídeo fica. |
| `startup.rs`, `elevation.rs` | `LogonTask`: a tarefa do Agendador que abre o programa como administrador, no começo da sessão ou pelo ícone, sem perguntar. Criá-la exige administrador uma vez, na instalação. |
| `player.rs` | `SystemPlayer` via IMFMediaEngine (galeria). |
| `export/` | `Export`: exporta um trecho exato, com ou sem som, original ou 9:16. `Decoder` → `Framing` (com `Layout` e `Scaler`) → codificador → `Rewrite`. `Filmstrip` tira as miniaturas da faixa do editor. |
| `audio.rs` | Captura WASAPI (sistema ou mic), 48 kHz estéreo; impl `AudioSource`. |
| `blink.rs` | Diagnóstico de sincronia A/V (pisca + bipe no mesmo instante). |
| `fps.rs` | `PresentCounter` via ETW (quadros apresentados), sem injetar no jogo. |
| `capture/mod.rs` | Fachada `open(Method,…)` → wgc / dda / **nvfbc_keylase**. |
| `capture/wgc.rs` | Windows Graphics Capture; impl `CaptureMethod`. |
| `capture/dda.rs` | Desktop Duplication; trata abertura preta e conteúdo protegido. |
| `capture/nvfbc_keylase.rs` | Backend NvFBC ativo (ver `nvfbc.md`). |
| `capture/nvfbc_driver.rs` | `NvFbcDriver`: diz se o driver deixa usar o NvFBC, e o liga a pedido da pessoa. |
| `capture/nvfbc_keylase_abi.rs` | ABI x64 do Capture SDK 5.0 (structs, vtable, códigos). |
| `capture/convert.rs` | `Converter` BGRA→NV12 na GPU (ID3D11VideoProcessor, BT.709 faixa limitada). |
| `capture/readback.rs` | `Reader`: textura→memória; `Converted` (NV12 que fica na GPU); `save_png`. |
| `capture/affinity.rs` | Lista janelas que pediram para não ser capturadas, e diz se alguma impede o NvFBC. |
| `encode/nvenc.rs` | Encoder NVENC direto no driver (nvEncodeAPI 12.1). |
| `encode/mf.rs`, `mft.rs` | Encoder via Media Foundation (qualquer placa ou CPU). |
| `encode/aac.rs` | Encoder AAC-LC 48 kHz estéreo. |
| `encode/nvenc_sys.rs` | Bindings gerados do header NVENC (ver `tools/nvenc-bindgen`). |

### Pipeline de captura → codificação

Todos os backends entregam **BGRA numa `ID3D11Texture2D`**. O `Reader`
(`readback.rs`), se há *video processor* e um tamanho alvo, cria um `Converter`
que faz BGRA→NV12 + escala numa só `VideoProcessorBlt` (letterbox, BT.709
limitada) e devolve `Frame { image: Image::Gpu(Converted) }` — NV12 que fica na
placa. O NVENC (`nvenc.rs::fill`) faz `CopyResource` GPU→GPU direto quando o
quadro vem do mesmo device; senão usa `nv12()` + `UpdateSubresource`. Sem video
processor (CI), cai para `Image::Bgra` e o motor converte na CPU.

## crates/ui — a interface (egui)

A sobreposição (`Screen`) e a janela do programa (`Desk`), desenhadas a cada quadro a
partir de um `Snapshot`, devolvendo `Vec<Request>`. `#![forbid(unsafe_code)]`. Depende só de `core` + `egui`; a
fronteira com o SO é o *trait* `Shell`/`Player` (a única impl aqui é a falsa, em
`demo/`).

- `kit.rs` — widgets de baixo nível sobre egui (botões, tiles, sliders, foco
  acessível via AccessKit), coordenadas de um desenho de 1920×1080. Passar o mouse dá
  o foco, então há um contorno só na tela.
- `screen/` — `Screen` + 11 páginas (`menu`, `settings`, `options`, `gallery`,
  `textures`).
- `desk/` — a janela: `gallery` (vídeos), `editor` (cortar, tirar o som,
  vertical 9:16), `driver`, `logs` e `settings`. Os ajustes mudam o mesmo `Config` da
  sobreposição, mas têm desenho próprio: `sheet.rs` arruma os cartões em uma ou duas
  colunas, pela largura da janela.
- `draft.rs` e `hotkey_entry.rs` — o que os dois lados têm em comum: transformar o
  `Config` editado em `Request` e ler uma combinação nova de teclas.
- `toast.rs` — o aviso de driver novo, no canto de baixo.
- `theme.rs` — cores, fontes, escala do monitor, contraste WCAG. O destaque é um
  só, `ACCENT` (`#76B900`), e não se escolhe.
- `shell.rs` — *traits* `Shell`/`Player`, os da janela (`DeskShell`, `Exporter`, `Driver`, `Journal`) e tipos `Video`, `Library`, `Fps`, etc.
- `scene.rs` — cena procedural (estrada ao amanhecer) para fundo/demonstração.
- `badges.rs`, `notices.rs`, `icons.rs`, `text.rs` — indicadores (20×20),
  avisos, glifos e ícones próprios, PT/EN.

NvFBC na UI: a tela de diagnóstico (`screen/settings.rs`) diz quando ele está em uso;
nome do método em `text.rs`.

O NvFBC não captura enquanto houver na tela uma janela protegida contra captura
(`WDA_EXCLUDEFROMCAPTURE`), de qualquer programa. Por isso, no automático com placa
NVIDIA, as janelas do Rewindeck nunca são protegidas, nem com a reserva em uso: os
indicadores e avisos aparecem no vídeo, e nada nosso impede a volta dele.

## crates/driver — o driver da NVIDIA

Só no Windows. `DriverCenter` diz qual driver está instalado, procura o mais recente no
serviço da NVIDIA, baixa para uma pasta do programa e abre o instalador. O arquivo só ganha
o nome final depois de conferida a assinatura digital, que é conferida de novo, com o
arquivo trancado, antes de abrir. Nada é instalado sem a pessoa pedir. Uma thread procura
de tempos em tempos e guarda a novidade ainda não mostrada, que o `app` tira com
`take_news`. Com o driver em dia, o instalador baixado é apagado.

## crates/update — a versão nova do Rewindeck

Sem nada do Windows: compila igual no Linux, onde só falta haver o que publicar. `Updater` procura a última release do
GitHub de hora em hora, numa thread, com o `curl` do sistema. Se ela é mais nova e a cópia veio do instalador, baixa o arquivo
e só dá o nome final a ele se o SHA-256 for o publicado. O endereço do download é montado aqui, e não lido da resposta. A pasta é
`update`, junto do programa, em Arquivos de Programas: o que está nela roda como administrador, e só um administrador escreve lá.

O clique no aviso é com o `app` (`update.rs`): ele guarda a seção, o vídeo aberto e o lugar da janela em `volta.json`, abre uma
cópia do programa como ajudante (`startup.rs`, `update-install`) e fecha. O ajudante espera a trava, roda o instalador em silêncio
e abre o programa, tenha a troca dado certo ou não.

O instalador aberto à mão, com o programa aberto, faz o mesmo: pede à janela principal que feche, espera o programa guardar o
estado e terminar a gravação, e o abre de novo no fim. Ele não é assinado: quem controla as releases controla o que é instalado.

## crates/app — o binário `rewindeck`

Junta ui + engine + win numa janela de sobreposição, com bandeja, atalhos
globais, indicadores e um modo demonstração (`demo.rs`) que roda em qualquer SO.

- `bridge.rs` — **o coração:** uma thread dona do motor e dos ajustes. A UI manda
  `Command` (Request/Toggle/Watch/Tell/Quit) por canal; recebe um `Update`
  (snapshot + avisos + backdrop + fps) por `Arc<Mutex>`. O motor só existe
  enquanto há trabalho (instanciado sob demanda, descartado ocioso). Se a pessoa escolhe
  outro monitor, ou o principal muda, o motor é refeito nele: o Replay volta sozinho, e a gravação em curso
  termina e continua em outro arquivo.
- `system.rs` — monta o motor real no Windows via `rewindeck_win::assemble`.
- `desk.rs` — a janela do programa, numa *viewport* à parte. O ícone e a bandeja abrem
  esta; Alt+Z abre a sobreposição.
- `startup.rs` — `AdminStartup`: começar com o Windows, e entregar o clique no ícone à
  tarefa que abre como administrador. `Errand` são os recados do instalador.
- `rescue.rs` — `Rescue`: se a placa é reiniciada, ou a janela para, abre o programa de novo.
- `filmstrip.rs` — lê as miniaturas do editor numa thread.
- `clips.rs` — faz um clipe por vez numa thread, com andamento e cancelamento.
- `driver.rs` — liga o `DriverCenter` à aba do driver.
- `overlay.rs` — as janelas `eframe` (sobreposição + 4 janelinhas sempre-no-topo);
  modos `--staged`, `--smoke`, `--film`.
- `shell.rs` — impl do `Shell` da UI (vídeos, tocador, diálogos do SO).
- `hotkeys.rs`, `tray.rs`, `library.rs`, `places.rs`, `settings.rs`, `log.rs`,
  `journal.rs`, `film.rs` — atalhos globais, bandeja, arquivos/miniaturas, caminhos,
  config.json atômico, log rotacionado em `%APPDATA%\Rewindeck\logs`, a leitura dele
  para a página "Logs", sessão roteirizada da demo.

## crates/cli — a linha de comando `rewindeck-cli`

Mesmo motor, por subcomandos clap: `record`, `replay`, `check`, `trim`, `probe`,
`diagnose`, `sync-test`. `--method {auto|wgc|dda|nvfbc}` em `record`/`replay`.
`#![forbid(unsafe_code)]`; toda a especificidade de Windows vem de `win`.

> `probe` e `diagnose` ainda cobrem só WGC+DDA (`report::METHODS` é `[Wgc, Dda]`);
> estender ao NvFBC é um próximo passo natural.

## Dívidas técnicas marcadas (`ponytail:`)

Comentários `ponytail:` sinalizam dívidas conhecidas e deliberadas (não bugs):
- `engine/capture.rs` — `fit`/`inner_area` reescalam por vizinho na CPU quando a
  placa não entrega no tamanho certo.
- `engine/disk.rs`, `engine/partial.rs` — detalhes de cópia e rename.
- `app/bridge.rs` — o corte remonta o motor para reaproveitar a thread de cópia.

# Captura por NvFBC

NvFBC (NVIDIA Framebuffer Capture) captura o monitor **dentro do driver** da
NVIDIA, com latência muito baixa. É um terceiro método de captura, ao lado do
WGC e do Desktop Duplication. É o **primeiro no
modo automático** quando o monitor está numa placa NVIDIA. Se falhar três vezes
seguidas, ou não entregar imagem no começo, a gravação passa para WGC/DDA só para o
vídeo não parar, e o NvFBC retoma sozinho, na mesma gravação, assim que voltar a
entregar imagem. Enquanto houver na tela uma janela que pede para não ser capturada,
ele nem é tentado: o driver recusa (-4). A tela é conferida a cada segundo. Sem janela
dessas e ainda com falha, o intervalo entre as tentativas dobra até um minuto.

## Estado

- **Captura e replay funcionam** no desktop real desta máquina (RTX 5070 Ti,
  driver 32.0.16.2147). Verificado com gravação, replay e áudio do sistema.
- Teste de hardware (`nvfbc_hardware_smoke`): 120 quadros a 1920×1080, **mediana
  1,78 ms, p95 2,07 ms** — ou seja, folga de sobra para 60 fps.
- Replay: ~954 quadros em ~15,97 s (~59,75 fps), decodificado inteiro sem erros.
- `cargo check --workspace` e o teste de hardware passam na árvore unificada.

> **Defeito em aberto:** no arquivo gravado aberto **em tela cheia**, o relógio
> do Windows no canto inferior direito aparece "apagado". Ver a seção abaixo.

## Como funciona a implementação ativa

Arquivos: `crates/win/src/capture/nvfbc_keylase.rs` (o `CaptureMethod`) e
`crates/win/src/capture/nvfbc_keylase_abi.rs` (a ABI). O encaminhamento é
`capture::open(Method::NvFbc, …)` → `nvfbc_keylase::NvFbc::open(…)` em
`capture/mod.rs`.

- Carrega `NvFBC64.dll` de **System32** (`LoadLibraryExW` + `SEARCH_SYSTEM32`);
  **não** substitui arquivos do driver. Pega `NvFBC_CreateEx`.
- Passa a chave de **dados privados do wrapper keylase** (`GEFORCE_DATA`) em
  `CreateParams` — é o que libera NvFBC numa GeForce de consumo.
- Resolve o índice do monitor por **Direct3D9** (`ordinal()`), porque o ordinal
  D3D9 ≠ índice DXGI. (A feature `Win32_Graphics_Direct3D9` é habilitada no
  `Cargo.toml` do `win` só para isso.)
- `NvFBCToSysSetUp` com formato ARGB (= BGRA em memória) e com o cursor desenhado; guarda o
  ponteiro do buffer num `Box` estável até `Release`.
- Copia o BGRA do buffer para uma `ID3D11Texture2D` e usa o mesmo `Reader`/
  `Converter` GPU→NV12 e os encoders existentes (NVENC/MF).
- Na abertura, chama `RedrawWindow` + `DwmFlush` (pintura inicial do desktop,
  sem mudar foco) e usa `WAIT_WITH_TIMEOUT` de 16 ms até o primeiro quadro;
  depois `NOWAIT` seguindo o relógio do motor. O SDK documenta saída preta após
  ~1 s sem atualização da tela na abertura.
- Não aceita o primeiro buffer preto como prova de abertura (mesmo critério do
  DDA): sem imagem verificável, informa falha em vez de salvar um clip preto.
- `NVFBC_ERROR_PROTECTED_CONTENT` (-4) é **falha**: conteúdo protegido/HDCP não
  grava, e o desbloqueio GeForce não altera isso. `recreate`/mudança de tamanho
  vira `INVALIDATED_SESSION` (-3). `Drop` chama `release` antes de liberar a DLL.

### ABI (Windows Capture SDK 5.0)

`INvFBCToSys_v3`, interface `0x1204`, byte de versão `0x50`. Layouts conferidos
em x64 (ver os testes em `nvfbc_keylase_abi.rs`):

| Estrutura | Revisão | Bytes |
|---|---:|---:|
| `CreateParams` | 2 | 512 |
| `SetupParams` | 2 | 504 |
| `GrabParams` | 1 | 512 |
| `GrabInfo` | — | 108 |

> Não trocar só o byte `0x50` por `0x70` sem conferir a ABI correspondente, e não
> usar os headers Linux para estas chamadas Windows. A ordem da vtable é
> `setup, grab, cursor, sleep, release` (sem destrutor virtual).

## Ligado ou desligado no driver

O driver guarda se o NvFBC pode ser usado, e trocar de driver costuma desligá-lo: a
criação da captura passa a responder **-5**, em qualquer programa. `NvFbcDriver`
(`win/src/capture/nvfbc_driver.rs`) lê esse estado com `NvFBC_GetStatusEx`, que só
consulta, e a interface mostra `NvFbcState`.

> ⚠️ `NvFBC_Enable` **reinicia a placa de vídeo**: a tela pisca, e jogos e programas
> podem fechar. Por isso ele nunca é chamado sozinho. Só o botão "Ligar o NvFBC", depois
> de uma pergunta, abre o ajudante (`rewindeck nvfbc-on`), que espera o programa fechar,
> liga e abre de novo.

## Seleção e o Switcher

Ver `arquitetura.md` (seção do Switcher). Em resumo: `slots: [Slot; 3]`
(`[Wgc, Dda, nvfbc]`), o `Auto` começa pelo NvFBC numa placa NVIDIA, e ele
fica fora da comparação por sonda WGC×DDA.

**Diagnóstico de tela preta** diz como ele está e deixa voltar a ele. Na CLI, `record` e `replay` aceitam `--method nvfbc`, que não tem reserva.

## O defeito do relógio apagado (em aberto)

**Sintoma:** ao abrir `target/desktop-inteiro-com-audio.mp4` em tela cheia, o
relógio do Windows no canto inferior direito parece apagado.

**O que já se sabe (sem correção aplicada):**
- O quadro de diagnóstico (`nvfbc_clock_snapshot`) salva o mesmo quadro em BGRA e
  em NV12; o relógio ficou legível nos dois (média de brilho dos ~304 pixels de
  texto caiu pouco, de 198,7 para 197,0 na conversão).
- Na região `x=1830 y=1038 w=70 h=16` do MP4, ao longo dos 15 s, o brilho dos
  pixels claros ficou estável (~204/255, pico 255): **não há fade temporal** no
  arquivo.
- Estabilidade de brilho **não exclui** perda estática de nitidez nem
  escurecimento/escala aplicados pelo player em tela cheia.
- O pipeline de cor é BT.709 faixa limitada (`tv`), consistente entre
  `convert.rs`, `nvenc.rs::configure` e `mf.rs::media_type` — uma causa plausível
  é a reprodução/escala no player, não a captura, mas isso ainda é hipótese.

**Próximo passo:** reproduzir o arquivo exato no player do usuário, em tela cheia,
com o defeito visível; comparar com o quadro decodificado na mesma escala
(inclusive depois de sumirem os controles do player); separar perda no arquivo de
processamento na reprodução; só então corrigir o estágio responsável e gerar um
clip novo de validação, preservando o arquivo e o áudio originais.

## Reproduzir / validar

```bash
cargo check --workspace --offline
cargo test -p rewindeck-engine --test capture_switcher --offline
cargo test -p rewindeck-win nvfbc_hardware_smoke --offline -- --ignored --nocapture
cargo run --release -p rewindeck-cli -- record --method nvfbc --audio system --seconds 15 --fps 60 --bitrate 50 --out target/nvfbc-validacao.mp4
./target/release/rewindeck-cli.exe check target/nvfbc-validacao.mp4
```

Os comandos de gravação criam arquivos novos e recusam sobrescrever. FFmpeg
portátil para a conferência fica em
`target/verification-tools/ffmpeg-9.1-essentials_build/bin`.

## Diagnóstico de viabilidade (`tools/nvfbc-probe`)

Ferramenta separada que carrega `NvFBC64.dll` e chama `GetSDKVersion` e
`GetStatusEx` para dizer se o driver libera NvFBC para um processo comum. Nesta
máquina: SDK `0x70`, `bIsCapturePossible` e `bCanCreateNow` verdadeiros. Só com `--ligar` ela chama
`NvFBC_Enable`, que reinicia a placa.

## Fontes de referência da ABI

- keylase/nvidia-patch — `win/nvfbcwrp/nvfbcdefs.h` e `nvfbcwrp_main.cpp`
  (ABI e dados privados de criação em GeForce).
- joelngwt/CloudyNvCapture — `inc/NvFBC` (headers Windows do Capture SDK 5.0).
- NVIDIA Capture SDK 7.1 Programming Guide (comportamento de saída preta na
  abertura).

Os headers da NVIDIA são proprietários: só fatos de ABI foram usados, nenhum
trecho foi copiado para o repositório.

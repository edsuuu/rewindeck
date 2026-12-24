# Resultados no Windows

23/12/2026. Windows 11 Pro, build 26300. i7-13700K, 64 GB, RTX 5070 Ti, driver 621.47. Rust 1.100.0. Primeira rodada com a `main` em `f120980`; a gravação real, com `f405282`.

Um monitor só, 1920 × 1080, ligado na RTX. Nenhuma placa integrada aparece na lista do Windows. Teste em 1440p ou 4K aqui só pode ser com imagem sintética ou ampliada.

## Uso da placa

A placa é dividida com outros trabalhos. Medida com `nvidia-smi`, uma vez por segundo, durante cerca de 8 segundos:

| Hora | Uso | Codificador | Memória | Decisão |
|---|---|---|---|---|
| 12:23 | 85 a 91% | 0% | 15,2 de 16,3 GB | Testes com a placa adiados |
| 12:28 | 1 a 6% | 0% | 7,8 de 16,3 GB | Livre naquele momento; falta o dono liberar a tela |
| Rodada seguinte | 87 a 92% | 0% | 15,3 de 16,3 GB | Adiados de novo, inclusive o teste curto de NVENC |
| 12:55, começo | 1 a 2% | 0% | 5,7 a 12,1 GB, subindo | Rodaram `tamanho` e `wgc` |
| 12:55, em seguida | 23 a 89% | 0% | 15,1 de 16,3 GB | Os outros testes foram adiados |
| 12:57 a 13:05 | 1 a 100% | 0% antes de cada teste | 2,8 a 15,4 GB | O dono autorizou os testes curtos mesmo com a placa ocupada. Servem para a imagem, não para desempenho |

## T5: codificação pela placa e som na `main` `71a6188`

Windows 11 Pro 10.0.26300, RTX 5070 Ti, driver 621.47, monitor 1920 × 1080. O `probe` diz: NVENC com H.264, HEVC e AV1; Media Foundation com os codificadores da NVIDIA e os de software; AAC com 1024 amostras de atraso; som padrão em 48000 Hz com 2 canais.

Outro programa ocupava a placa em parte do tempo (90% de uso e cerca de 1,3 GB livres). As gravações só começaram com mais de 4 GB livres e menos de 60% de uso.

### Som do sistema e codecs

Gravação com `--audio system`, com a janela do `sync-test` piscando e tocando o bipe ao mesmo tempo. Uma rodada de cada. A última coluna foi medida **no arquivo**, com passo de um quadro (16,7 ms); positivo é som depois da imagem.

| Comando | Quadros | Repetidos | Pulados | Codec no arquivo | Som no arquivo | Som menos imagem |
|---|---|---|---|---|---|---|
| 30 s, codificador automático | 1798 | 196 | 6 | H.264 | 30,0 s, AAC | média 24 ms, pior 39 ms, 26 pares |
| 30 s, `--encoder nvenc --codec h264` | 1799 | 196 | 6 | H.264 | 30,0 s, AAC | média 24 ms, pior 35 ms, 26 pares |
| 30 s, `--encoder nvenc --codec hevc` | 1799 | 194 | 5 | HEVC | 30,0 s, AAC | média 15 ms, pior 28 ms, 26 pares |
| 10 s, `--encoder nvenc --codec av1` | 598 | 64 | 6 | AV1 | 10,0 s, AAC | média 27 ms, pior **41 ms**, 6 pares |

- Todos com `60/1`, `bt709`, `tv`, `check` certo e `ffmpeg` sem erro.
- Sem `--encoder` não saiu aviso de queda e o codificador da placa trabalhou, então a escolha foi NVENC. O programa não escreve qual codificador usou: isso é dedução.
- Os 41 ms do AV1 passam do limite de 40, mas a diferença é menor que o passo da medida.

`sync-test`, medido pelo motor:

| Rodada | Começo | Meio | Fim | Pior |
|---|---|---|---|---|
| 10 s | 27,2 ms | 8,2 ms | 8,2 ms | 27,2 ms |
| 10 s | 18,0 ms | 26,2 ms | 25,3 ms | 28,4 ms |
| 26 s, durante a gravação automática | 13,3 ms | 12,0 ms | 28,5 ms | 29,3 ms |

### Replay com som no caso do Widevine

`replay --seconds 120 --audio system`, YouTube com som num Chrome do zero, Widevine, navegador fechado e janela com `WDA_MONITOR` por 5 s:

| Rodada | Vídeo salvo | Quadros | Pulados na sessão | Som | Resultado |
|---|---|---|---|---|---|
| 1 | 61,25 s | 3662 | 21 | 61,23 s | **Continuou** |
| 2 | 61,40 s | 3682 | 11 | 61,38 s | **Continuou** |

O som aparece só no trecho em que o YouTube tocou, e o resto é silêncio. Só a janela protegida sai preta, com aviso. `check` e `ffmpeg` sem erro, nenhuma sobra na pasta temporária. No fim das duas, a placa já estava em 98%, com cerca de 700 MB livres.

### Não testado na T5

Microfone, duas trilhas, troca de dispositivo de som, `--encoder mf`, cor, gravação de 10 minutos, `sync-test` de 10 e 30 minutos, replay longo, fala acompanhando a boca e os testes de `rewindeck-win` desta versão.

## Replay, `record` e telas na `main` `b724b66`

Windows 11 Pro 10.0.26300, RTX 5070 Ti, driver 621.47, monitor 1920 × 1080. A placa estava entre 9 e 13% antes e depois, com uma partida de treino do LoL aberta em janela sem borda.

### O caso em que o NVIDIA App para

YouTube num Chrome aberto do zero, Widevine carregado, navegador fechado e, depois, uma janela com `WDA_MONITOR` por 5 s. Uma rodada de cada:

| Comando | Duração | Quadros no arquivo | Pulados | Resultado |
|---|---|---|---|---|
| `replay --seconds 120`, salvo aos 62 s | 61,4 s | 3680 | 36 na sessão | **Continuou.** `check` e `ffmpeg` sem erro, nenhuma sobra na pasta temporária |
| `record --seconds 40` | 40 s | 2398 | 33 | **Continuou.** `check` e `ffmpeg` sem erro |

Imagem conferida a olho, um quadro a cada 4 s: só a janela protegida sai preta. O aviso com o título dela saiu em menos de 1 s nos dois. O NVIDIA App não foi ligado nestas rodadas: a parada dele foi medida antes, no mesmo caso.

### Sobreposição: com `glow`, a janela transparente não aparece

As imagens que o `showcase` salva saem certas nos dois renderizadores, porque vêm de dentro do programa. A tela de verdade, fotografada por fora, mostra outra coisa:

| Janela | `glow` (o padrão) | `wgpu` |
|---|---|---|
| `showcase`, clique passando | **não aparece** | aparece |
| `showcase --clickable` | **não aparece** | aparece |
| `showcase --probe` | **não aparece**, e o programa diz que passou | aparece, e o jogo se vê através dela |
| `rewindeck`, janela comum e opaca | aparece | não testado |

- Com `glow` foram 34 fotos em 14 s, nenhuma com a sobreposição. O `diagnose` pelo Windows Graphics Capture também não a viu. A janela existia, visível e no topo.
- Nos dois casos fica à vista uma linha fina e uma sombra no contorno da janela.
- Causa não descoberta. Testado só por cima do LoL.
- Sugestão: `wgpu` como padrão da sobreposição no Windows, e uma prova que olhe a tela por fora.

### Testes

| O que | Resultado |
|---|---|
| `core`, `engine`, `cli` | passaram; 6 testes da `engine` estão marcados para não rodar |
| `win` | 5 de 5 |
| `app` | não tem testes; `rewindeck --smoke` sai com 0 |
| `ui` | 18 de 18, mas **na primeira rodada o processo caiu** (`0xC0000005` em `d3d10warp.dll`, o desenho por software do Windows). O mesmo executável passou nas 6 rodadas seguintes. Naquela hora havia outra compilação e captura rodando; se isso causou, não sei |

### `provas/interrupcao`

| Caso | Resultado |
|---|---|
| A captura devolve erro | Corrigido: 600 quadros, finalizado, com aviso na hora |
| A captura se cala no meio | Vai até o fim com 600 quadros, 270 repetidos, **ainda sem aviso**. Para o motor, é igual a uma tela parada |

### Som

A `main` ainda não capta som real no Windows: `--audio system` responde que não está pronto. Os vídeos saem sem trilha de som.

## O que passou

| Teste | Comando | Resultado |
|---|---|---|
| Compilação | `cargo build --release --locked` | Certo, em 2 min 31 s. Só avisos de dependência ainda não usada |
| Testes de `core`, `engine` e `cli` | `cargo test -p rewindeck-core -p rewindeck-engine -p rewindeck-cli --release --locked` | Todos passaram |
| Consulta | `rewindeck-cli probe` | Windows Graphics Capture e Desktop Duplication: sim. Media Foundation: sim |
| Gravação simulada de 10 s | `rewindeck-cli record --source sim --encoder test --seconds 10` | 600 quadros no `check` e no `ffprobe`; o `ffmpeg` decodificou sem erro |

Codificadores H.264 que o Media Foundation lista: NVIDIA H.264 Encoder MFT, Microsoft AVC DX12 Encoder e H264 Encoder MFT. Som: 3 saídas e 3 entradas, padrão em 48000 Hz com 2 canais.

## A gravação que para

Prova com fonte e relógio simulados, em `provas/interrupcao`. Pede 10 segundos e estraga a captura aos 5,5:

| Caso | O laço | O arquivo |
|---|---|---|
| Sem falha | Termina certo | 600 quadros, 10 s |
| A captura devolve erro | Para no primeiro erro | 300 quadros, 5 s. Abre, mas fica fragmentado e perde os 30 quadros do trecho aberto |
| A captura se cala | Termina como se estivesse certo | 600 quadros, 10 s, com 270 repetidos: a imagem congela e ninguém é avisado |

### Depois da correção (`f405282`)

| Caso | O laço | O arquivo |
|---|---|---|
| A captura devolve erro | **Corrigido.** Vai até o fim | 600 quadros, finalizado, 270 repetidos |
| A captura se cala | **Não corrigido.** Termina sem aviso | 600 quadros, 270 repetidos |

Lido no código novo, não provado:

- `WgcSource` continua com o tamanho antigo e não é recriado. Depois de uma mudança de resolução, a gravação seguiria até o fim com a última imagem congelada.
- `Engine::capture` trata `Ok(None)` como volta da captura. Entre dois quadros com erro, avisaria que voltou sem ter voltado.

### Antes da correção

O que levava a isso em `f120980`:

- `crates/cli/src/record.rs:107`: `engine.step()?` sai sem mandar `StopRecording`, então o arquivo não é finalizado.
- `crates/engine/src/session.rs:100`: o erro de `latest` sobe sem nova tentativa.
- `crates/win/src/capture/wgc.rs:100`: mudar a resolução vira erro. Um jogo em tela cheia que troca a resolução encerraria a gravação. Isto foi lido no código, não provado com jogo.
- `crates/engine/src/session.rs:102`: o silêncio da captura só soma em `repeated`. Tela parada dá o mesmo sinal, então o contador sozinho não separa os dois casos.

**Isto não prova a causa do que o dono viu.** Falta saber qual gravador ele usava.

## Gravação real com um site abrindo no meio

`rewindeck-cli record --seconds 30`, com o Chrome em perfil temporário abrindo um vídeo do YouTube aos 6 s:

| Rodada | Resultado |
|---|---|
| Site aberto até o fim | 30 s, 1772 quadros, 188 repetidos, 28 pulados. Imagem certa |
| Site fechado aos 18,5 s | 30 s, 1725 quadros, 196 repetidos, 75 pulados. Imagem certa antes, durante e depois |

A gravação **não parou** e nenhum aviso de falha apareceu. Os arquivos passaram no `check` e o `ffmpeg` os leu. Os quadros pulados foram medidos com a placa ocupada por outro trabalho.

### Teste principal: navegador, YouTube e tela cheia

No NVIDIA App do dono, abrir o navegador e entrar no YouTube encerrava a gravação. Aqui o `record` de 30 s começa na área de trabalho, o Chrome abre do zero aos 3 s, o vídeo toca, vai para tela cheia, volta, e o navegador fecha perto dos 20 s.

| Rodada | Duração | Quadros | Repetidos | Pulados | Imagem |
|---|---|---|---|---|---|
| 1 | 30 s | 1728 | 205 | 72 | certa em todas as etapas |
| 2 | 30 s | 1776 | 306 | 24 | certa em todas as etapas |
| 3 | 30 s | 1771 | 300 | 29 | certa em todas as etapas |

**As três saíram inteiras.** Uma gravação à parte, com o site já aberto, entrando e saindo da tela cheia, também: 1789 quadros, 11 pulados. A imagem foi conferida a olho, num quadro a cada 3 s. A placa variou de 2 a 99% de uso por outro trabalho.

O `record` usa o codificador por software da Microsoft: o processo carrega `mfh264enc.dll`, e `MfEncoder` só pede codificadores síncronos. O processador codifica, não a placa.

### Por que o NVIDIA App parava

**Causa reproduzida.** A Repetição Instantânea foi ligada pelo atalho do próprio aplicativo, a pedido do dono, e o uso do codificador da placa foi medido a cada segundo, com driver 621.47.

| Situação | Repetição Instantânea |
|---|---|
| YouTube tocando, em janela, em tela cheia e fechando | continua |
| Página inicial da Netflix, sem login | continua |
| Chrome carrega o Widevine (módulo de vídeo protegido), sem tocar nada, na página da Netflix | para em cerca de 2 s |
| O mesmo, na página do YouTube | para em cerca de 1 s |
| Janela visível que pede para não ser capturada (`WDA_MONITOR`) | para |
| Spotify aberto, com o Widevine carregado | continua |

- O aplicativo avisa que um programa protegido impede a captura e, com o Chrome, diz o nome dele. Não volta sozinho depois que o navegador ou a janela fecha. Com uma janela dessas aberta, também não liga.
- Basta o módulo estar carregado: nenhum vídeo protegido tocou em nenhum dos testes.
- **O Rewindeck gravou os 30 s inteiros no mesmo teste em que a NVIDIA parou** (1796 quadros, 4 pulados, imagem certa), com o `rewindeck-cli` compilado em `f405282`, antes da troca automática de método.
- Não provado: qual página ou aba carregou o Widevine no navegador do dono. O YouTube comum, num perfil novo do Chrome, não carregou.
- Não testado: filme da Netflix tocando, porque exige login, e outros navegadores.

## Fase 0: a causa do preto

O programa `provas/captura` roda cada método sozinho ou os dois juntos, salva um PNG por segundo, compara os dois numa grade de 32 × 18 e continua depois de uma falha, anotando a hora.

```
prova-captura wgc|dda|ambos <segundos> <pasta fora do repositório>
prova-captura janela livre|protegida <segundos>
prova-captura tamanho
```

`tamanho` captura só uma janela nossa e muda o tamanho dela duas vezes, para ver o Windows Graphics Capture informar a mudança no meio da captura. Resultado:

| Pedido | O que a captura informou |
|---|---|
| 1280 × 720 aos 2003 ms | de 946 × 533 para 1266 × 713 aos 2023 ms |
| 640 × 360 aos 4002 ms | de 1266 × 713 para 626 × 353 aos 4020 ms |

- A captura informa o tamanho novo e segue depois de `Recreate`, sem precisar encerrar.
- O quadro que avisa a mudança ainda vem na textura do tamanho antigo.
- Chegaram só 3 quadros em 6 s. Depois do segundo `Recreate` não veio quadro novo, porque a janela estava parada: a última imagem ficou em 1266 × 713. Quem corrigir a `main` não pode contar com um quadro novo logo depois de recriar.
- Isto é captura de janela. A mudança de resolução do monitor pelo `WgcSource` da `main` continua **não testada**.

No teste da área de trabalho vieram de 19 a 34 quadros por segundo. Não é medida de desempenho: a tela estava quase parada. Os 234 blocos pretos de 576 são do papel de parede escuro; para procurar buraco, só a comparação entre os dois métodos vale.

| Situação | Windows Graphics Capture | Desktop Duplication |
|---|---|---|
| Área de trabalho limpa | certo | certo, com paradas curtas; ver abaixo |
| Janela nossa sem proteção | certo | certo |
| Janela nossa com `WDA_MONITOR` | escondida, captura segue | escondida, captura segue |
| YouTube em janela, aceleração ligada | certo | certo |
| YouTube em janela, com `--disable-gpu` | certo | certo |
| YouTube em tela cheia, aceleração ligada, juntos e cada um sozinho | certo | certo |
| YouTube em tela cheia, com `--disable-gpu`, juntos e cada um sozinho | certo | certo |
| Vídeo pausado em tela cheia | certo, 1 quadro e espera | certo, 1 quadro e espera |
| Minecraft em janela, sem bordas e tela cheia | não testado | não testado |
| HDR ligado | não testado | não testado |
| Dois monitores | não se aplica: só há um | não se aplica: só há um |

- **Nenhum caso até agora em que um método sai preto e o outro sai certo.** A tela preta do dono ainda não foi reproduzida.
- **Paradas da Desktop Duplication**, só quando ela roda sozinha na área de trabalho: 5 s sem imagem na primeira vez; depois, cerca de 1 s sem quadro novo em 1 de 8 rodadas de 3 s, e no fim de uma de 20 s. A captura não dá erro, só a espera vence. Em 20 s com os dois métodos juntos não aconteceu, nem com a placa entre 69 e 98%. Causa não provada. Tela parada explica ficar sem quadro novo, mas não a primeira vez: com tela parada, ela entregou a imagem inicial nas duas tentativas.
- A Desktop Duplication marcou `ProtectedContentMaskedOut` por um instante ao começar e ao fechar a janela protegida, e não durante. Sozinho, esse sinal não basta para avisar.
- Com os dois ligados, a única diferença constante é a borda que o Windows desenha em volta da tela durante a Windows Graphics Capture. A Desktop Duplication a enxerga. Uma sonda que compare os dois precisa ignorar a beira.
- O Chrome informou composição e vídeo ligados num caso e por software no outro. A tela cheia foi conferida pela página, em 1920 × 1080.

Netflix é conteúdo protegido e não será contornado. A janela com `WDA_MONITOR` faz o papel dela.

## Fase 1: NVENC

Só um teste curto, com o `ffmpeg` 9.1 e imagem sintética: 30 s de 1920 × 1080 a 60 quadros, pedindo 50 Mbps.

| Codec | Quadros | Tempo | Codificador da placa |
|---|---|---|---|
| H.264 | 1800 | 3,9 s | até 47% |
| HEVC | 1800 | 4,2 s | até 47% |
| AV1 | 1800 | 3,8 s | até 47% |
| HEVC, 10 bits | 1800 | 4,2 s | até 47% |

A placa aceita os quatro. Isto não passa pelo Rewindeck, que ainda não tem NVENC.

Não testado: 10 minutos em 60 e 120 quadros, 1440p e 4K, e perda de FPS em jogo.

## Sobreposição por cima do jogo

`provas/overlay`: janela nossa, sempre no topo, translúcida, sem foco e que deixa o clique passar. Não toca no processo do jogo.

Testada numa partida de treino do League of Legends contra um bot, em janela sem borda, com o Vanguard ligado:

- apareceu por cima do jogo durante os 8 s;
- o jogo continuou em foco, e o Windows confirma que o clique naquele ponto vai para a janela de baixo;
- o `record` de 15 s ao mesmo tempo saiu inteiro: 897 quadros, 3 pulados. O aviso aparece no vídeo.

Para decidir: esconder o aviso do vídeo com `WDA_EXCLUDEFROMCAPTURE` tem um custo. Janelas visíveis com esse pedido, de outra ferramenta, impediram a Repetição Instantânea da NVIDIA de ligar neste PC.

O Blitz faz de outro jeito: injeta uma DLL no processo do jogo e desenha dentro de cada quadro dele. As regras deste projeto não permitem isso.

Não testado: tela cheia exclusiva, onde uma janela externa não deve aparecer, partida longa e perda de FPS.

## Também não testado

- Mudança de resolução do monitor durante a gravação e HDR: mudam ajuste do Windows.
- Minecraft: não estava aberto.

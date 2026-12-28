# Rewindeck

[English](README.en.md)

Gravador de tela para Windows, feito em Rust. Ele guarda os últimos minutos da tela, até 30, e você decide depois se quer o vídeo.

![Menu do Rewindeck aberto sobre a cena de demonstração, com o Replay ligado e 4:07 guardados](site/assets/menu.webp)

A imagem vem do modo de demonstração, com uma cena desenhada no lugar do jogo.

## O que faz

- **Replay:** guarda de 15 segundos a 30 minutos em disco e salva quando você pede.
- **Gravação:** tela inteira em MP4, a 30, 60 ou 120 quadros por segundo e de 10 a 130 Mbps.
- **Galeria e corte:** toca os vídeos, e a sobreposição corta sem perder qualidade. O editor da janela acerta o quadro exato, tira o som ou deixa em pé (9:16). Se o começo não cair num quadro-chave, ou se o formato mudar, a imagem é recodificada em H.264.
- **Pastas por jogo:** cada vídeo vai para a pasta do jogo aberto, e a galeria separa por jogo. Fora de um jogo, vai para "Área de trabalho".
- **Som:** sistema e microfone, juntos ou em trilhas separadas, com filtro de ruído no microfone.
- **FPS:** um contador no canto. O Windows só deixa contar os quadros do jogo para administrador ou para quem está no grupo de log de desempenho. Nas outras contas, o número vem da captura e só aparece com o Replay ou a gravação ligados.
- **Driver NVIDIA:** avisa quando sai um novo. Só baixa e abre o instalador se você pedir.
- **Atualização:** a versão nova do Rewindeck é baixada sozinha e aparece em cima do número da versão, na janela. Um clique fecha, instala e abre de novo como estava.

| Atalho padrão | Ação |
| --- | --- |
| Alt+Z | Abrir ou fechar a sobreposição |
| Alt+F10 | Salvar o Replay |
| Alt+Shift+F10 | Ligar ou desligar o Replay |
| Alt+F9 | Começar ou parar a gravação |
| Alt+F12 | Mostrar ou esconder o FPS |

Cada um pode ser trocado, inclusive por uma tecla sozinha, como End. Sozinha, ela vale também com Shift ou Ctrl segurados, para funcionar no meio do jogo.

Ao salvar o Replay, o contador volta a zero, e o próximo vídeo começa de onde esse terminou.

## Limites conhecidos

- Só grava no Windows. Ainda não há versão para Linux: lá o programa só abre em demonstração, compilado da fonte.
- Atualizar fecha o programa por alguns segundos, e o Replay perde os minutos guardados.
- Um monitor é gravado por vez: o principal, ou o que você escolher nas Configurações. Se ele mudar durante uma gravação, ela termina e outra começa no novo.
- Trocar o driver da NVIDIA pode desligar o NvFBC. O Diagnóstico mostra isso e tem o botão para ligar, que reinicia a placa de vídeo.
- Vídeo protegido, como streaming com DRM, sai preto. O programa avisa e continua gravando o resto.
- Em placas NVIDIA, os avisos e o sinal do Rewindeck aparecem no vídeo.
- Num vídeo gravado em placa NVIDIA e aberto em tela cheia, o relógio do Windows apareceu apagado. A causa ainda não foi encontrada.
- A interface está em português e inglês. O instalador e alguns erros, como os da busca de driver, estão só em português.
- Os testes em computador de verdade foram feitos num PC só: Windows 11, i7-13700K, RTX 5070 Ti e um monitor de 1920 × 1080. Ali ainda não foram testados HDR, mudar a resolução do monitor durante a gravação e a sobreposição em jogo de tela cheia exclusiva.

## Baixar

- **Windows:** [Rewindeck-setup.exe](https://github.com/edsuuu/rewindeck/releases/latest/download/Rewindeck-setup.exe), na [última versão publicada](https://github.com/edsuuu/rewindeck/releases/latest). Ele não é assinado, então o Windows pode avisar que não conhece o programa: em "Mais informações", escolha "Executar assim mesmo".
- **Linux:** ainda não disponível.

Quem compila e publica o instalador é o [GitHub Actions](.github/workflows/ci.yml), a cada versão nova.

## Requisitos

- Windows 11, ou Windows 10 versão 2004 ou mais nova, de 64 bits. O Windows N precisa do Media Feature Pack.
- Placa NVIDIA é opcional. Com ela, o vídeo é codificado pelo NVENC. Sem ela, pelo Media Foundation.
- Espaço em disco para o Replay: a 50 Mbps, cerca de 1,9 GB para 5 minutos e 11,3 GB para 30. É conta pela taxa de vídeo, sem o som.

## Compilar e testar

Instale o [Rust](https://rustup.rs) 1.97 ou mais novo, com as ferramentas de C++ do Visual Studio.

```powershell
git clone https://github.com/edsuuu/rewindeck
cd rewindeck
cargo build --release --locked -p rewindeck
.\target\release\rewindeck.exe
```

Instalador, criado em `target\`. Ele não é assinado, instala em Arquivos de Programas e pede administrador uma vez. Depois disso o Rewindeck abre junto com o Windows, como administrador e sem perguntar. Dá para desligar nas Preferências:

```powershell
winget install NSIS.NSIS
.\installer\build.ps1
```

Testes:

```sh
cargo test --workspace --locked
```

Parte deles confere os vídeos com `ffprobe` e `ffmpeg`. Sem os dois, defina `REWINDECK_NO_FFPROBE=1`.

Fora do Windows, `cargo run -p rewindeck` abre a interface em demonstração, sem gravar a tela.

O teste da página fica em [`site-tests/`](site-tests/README.md).

## Privacidade

Vídeos, ajustes e registro ficam no computador. Não há conta nem telemetria. O programa só usa a internet para duas buscas, e hoje não há ajuste para desligá-las:

- **Versão nova do Rewindeck:** 1 minuto depois de abrir e a cada hora, nas releases deste repositório. Nada sobre você ou o computador vai no pedido. Na versão instalada, a nova é baixada e só fica se o SHA-256 for o que o GitHub publicou.
- **Driver:** só em PC com placa NVIDIA, 2 minutos depois de abrir e a cada 6 horas, com o modelo da placa, a versão do Windows (10 ou 11) e o idioma.

## Estrutura

| Pasta | Conteúdo |
| --- | --- |
| `crates/core` | Tipos, contratos e contas que não dependem do sistema |
| `crates/engine` | Gravação, Replay, MP4 e corte |
| `crates/win` | Captura, som e codificação no Windows |
| `crates/driver` | Busca, download e conferência do driver NVIDIA |
| `crates/update` | Busca, download e conferência das versões novas do Rewindeck |
| `crates/ui` | Desenho da sobreposição e da janela |
| `crates/app` | O programa `rewindeck` |
| `crates/cli` | O programa `rewindeck-cli`, para gravar e diagnosticar pelo terminal |
| `installer` | Instalador NSIS |
| `docs` | Arquitetura e resultados dos testes |
| `site` | Página do projeto |

## Licença

[Apache 2.0](LICENSE). O material de terceiros está em [NOTICE](NOTICE). Para contribuir, veja [CONTRIBUTING.md](CONTRIBUTING.md). Para falhas de segurança, [SECURITY.md](SECURITY.md).

NVIDIA e GeForce são marcas da NVIDIA Corporation. O Rewindeck é um projeto independente, sem ligação com ela.

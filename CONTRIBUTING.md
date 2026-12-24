# Como contribuir

1. Para mudança grande, abra uma [issue](https://github.com/edsuuu/rewindeck/issues) antes e conte o que quer fazer.
2. Crie uma branch a partir da `main` e faça uma mudança por pull request.
3. Rode antes de enviar:

   ```sh
   cargo fmt --all --check
   cargo clippy --workspace --all-targets --locked
   cargo test --workspace --locked
   ```

4. No pull request, diga em que Windows e em que placa testou. Se não testou no Windows, diga também.

Código e nomes ficam em inglês. Textos da interface ficam em português e em inglês.

Ao relatar um defeito, conte a versão do Rewindeck, a do Windows, a placa de vídeo e os passos. Antes de anexar um vídeo ou registro, confira se ele não mostra algo pessoal.

As contribuições entram sob a [Apache 2.0](LICENSE).

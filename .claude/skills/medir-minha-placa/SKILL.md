---
name: medir-minha-placa
description: Mede o Frankenstein na placa de vídeo da própria pessoa e propõe a linha dela em perfis/placas.json por pull request. Use quando alguém quiser um perfil para a sua placa, disser que o jogo está lento ou feio nela, ou quiser ajudar com números de uma placa que ainda não está no arquivo.
---

# Medir a minha placa

`perfis/placas.json` guarda o que se sabe de cada placa. O jogo lê isso na compilação: quem tem uma placa com `"source": "measured"` já começa com esses valores, sem mexer em nada, se ainda não escolheu os seus.

**Meta:** a imagem mais nítida que fique em 30 FPS ou mais na rua cheia, sem gerar quadros.

1. **Veja se a placa já está no arquivo.** O nome é o que o driver dá, sem a marca: `RTX 3060`, `RX 580`. `RTX 3060 Ti` e `RTX 3060 Laptop GPU` são outras placas. Em `vram_gb` vai a memória em GB; deixe `""` se ela só existe de um tamanho.
2. **Peça licença para abrir o jogo** e diga quantas aberturas serão. O PC tem de ficar livre: sem navegador, sem sobreposição, sem compilar nada.
3. **Meça uma opção por vez**, na ordem abaixo, e pare quando passar de 30 FPS com folga. Use a skill `medir-desempenho`.
   1. `upscaler_mode`: `native`, `quality`, `balanced`, `performance`.
   2. `resolution`: a do monitor, depois a de baixo.
   3. `texture_detail`: desça só se o registro mostrar a memória da placa no limite.
   4. `draw_distance`, `crowd_density`, `traffic_density`: por último. Ajudam mais quando quem segura é o processador.
   5. `console`: `series-s` só se o resto não bastar.
4. **Meça a escolha final de novo**, com pelo menos duas aberturas, na rua cheia de dia e de noite, e olhe as fotos.
5. **Escreva a entrada.** `"measured"` só se os números são desta placa; senão, `"estimated"`, que não liga sozinho. Em `note`, o FPS, a cena e o processador, em uma frase.
6. **Confira:** `cargo test -p suspect-pc rig::` dentro de `native/`. Um nome de opção errado nem compila; um valor que o menu não tem falha no teste.
7. **Proponha por pull request**, com a tabela das medições, a versão do jogo e a do driver. Não mande o registro inteiro, nem caminhos com o nome do usuário, nem arquivos do jogo.

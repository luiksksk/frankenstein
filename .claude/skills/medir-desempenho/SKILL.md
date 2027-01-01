---
name: medir-desempenho
description: Mede se uma mudança deixou o Frankenstein mais rápido ou mais lento, com a ferramenta medir-ab.ps1. Use antes de dizer, escrever ou publicar qualquer ganho ou perda de FPS, ao comparar duas versões ou opções, e ao decidir se algo vem ligado por padrão.
---

# Medir desempenho

Nenhum ganho de FPS é anunciado sem o veredito de `tools/medicao/medir-ab.ps1`.

1. **Peça licença para abrir o jogo** e diga quantas aberturas serão (uma volta são quatro, uns 25 minutos) e que o PC tem de ficar livre.
2. **Escreva o plano** com uma mudança só entre A e B. O formato está em `tools/medicao/LEIAME.md`. Em `prova`, ponha o texto do registro que mostra que a opção ligou.
3. **Rode com `-SoConferir`** e leia a lista de opções de cada lado. Uma opção que não aparece ali não vai para o jogo.
4. **Rode de verdade.** Não compile nada enquanto isso.
5. **Repita o veredito como ele saiu.** "Não dá para saber" não é ganho. "Parece que ganhou" pede mais voltas antes de virar padrão.
6. **Registre a tabela na issue**, com placa, processador, resolução e versão. Aberturas que não contaram ficam na tabela, com o motivo.

Uma mudança só vem ligada por padrão na marca de placa em que ganhou, e depois de olhar se a imagem continua igual.
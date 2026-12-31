# Pedido de análise: shaders de computação do Frankenstein

> **AINDA NÃO ENVIAR.** Falta uma medição: cerca de 190 chamadas por quadro estão sem tempo próprio, e o último shader medido de cada lista grande leva o tempo delas.

Você vai analisar o custo dos shaders de computação de um jogo que roda em um motor D3D12 escrito em Rust. O código do motor é público: https://github.com/luiksksk/frankenstein (branch `main`, pasta `native/crates/suspect-pc/src/render`).

## Situação
- Placa: AMD RX 6600M, 8 GB (RDNA 2). Tela 1920x1080, jogo desenhado em 1280x720 e ampliado com FSR.
- O quadro leva de 35 a 39 ms, e a placa é o limite.
- Divisão aproximada: computação 19 a 21 ms, desenho 10 a 12 ms, ampliador 2,4 ms, resto 2 ms.
- Meta: 33,3 ms por quadro, sem perda visível de imagem.

## Arquivo anexo: `shaders.csv`
Uma linha por shader, em duas cenas paradas: `dia90` e `noite`. O nome do shader é um código de 16 letras e números.

| Coluna | Significado |
|---|---|
| `ordem` | posição da primeira chamada no quadro |
| `chamadas` | chamadas por quadro |
| `indiretas` | quantas usam ExecuteIndirect, uma chamada por comando |
| `vazias` | indiretas que chegaram com zero grupos |
| `grupos` | total de grupos por quadro |
| `ms_corrido` | tempo por quadro com o trabalho sobreposto |
| `ms_separado` | tempo por quadro com uma barreira antes de cada troca de shader |
| `citado_em` | arquivo do motor que já trata esse shader |

## Cuidados ao ler os tempos
- `ms_corrido` engana: quando vários shaders rodam ao mesmo tempo, o último recebe a espera de todos. Um valor alto com poucos grupos quase sempre é espera, não custo próprio.
- `ms_separado` isola melhor cada shader, mas a soma passa do tempo real do quadro. Use para ordenar, não para prometer ganho.
- Chamadas, vazias e grupos vêm de um único quadro. Os tempos são a média de 300 quadros.
- Campo vazio quer dizer "sem medida", não zero.

## O que eu quero
1. Os 15 melhores alvos, ordenados por ganho provável **dividido pelo esforço**.
2. Os grupos de shaders que parecem formar uma etapa só (ordem vizinha, mesmo número de chamadas) e o que cada grupo parece fazer.
3. O que fazer com as chamadas vazias, que são cerca de 60% das indiretas: vale agrupar, pular ou usar predicação? Considere o custo de cada opção em D3D12 e em RDNA 2.
4. Onde o motor coloca barreiras que impedem trabalho em paralelo, com arquivo e linha.
5. O que mover para a fila de computação assíncrona, com os riscos. O CSV não diz em que fila cada shader roda; confira no código.

## Regras
- Separe o que é **fato** (está no CSV ou no código, com a linha) do que é **suposição**.
- Não invente a função de um shader. Se não der para saber, escreva "não sei".
- Não invente números de ganho. Diga como medir cada ideia.
- Não proponha reduzir a qualidade da imagem sem avisar.
- Responda em português do Brasil.
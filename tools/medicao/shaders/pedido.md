# Análise dos shaders de computação do Frankenstein

Você vai analisar o custo dos shaders de computação de um jogo que roda em um motor Direct3D 12 escrito em Rust. O arquivo `2-shaders.csv`, em anexo, traz as medidas.

O código do motor é público: https://github.com/luiksksk/frankenstein (branch `main`, pasta `native/crates/suspect-pc/src/render`). Se você não conseguir abrir o repositório, diga isso no começo e analise só o CSV. Não suponha o que está no código.

## Situação
- Placa: AMD RX 6600M, 8 GB (RDNA 2). Windows 10.
- Saída em 1920x1080; o jogo é desenhado em 1280x720 e ampliado com FSR 3.1.6.
- O quadro leva de 36 a 38 ms, e a placa é o limite.
- Meta: 33,3 ms por quadro, sem perda visível de imagem.
- Divisão aproximada do quadro: computação 20 ms, desenho 13 a 14 ms, ampliador 1,1 ms, resto 2 ms.

## O arquivo
São 823 shaders, um por linha. O nome é um código de 16 letras e números. Há duas cenas com a câmera parada: `dia90` e `noite`. Cada coluna abaixo aparece uma vez por cena, por exemplo `dia90_chamadas` e `noite_chamadas`.

| Coluna | Significado |
|---|---|
| `ordem` | posição da primeira chamada no quadro |
| `chamadas` | chamadas no quadro |
| `indiretas` | quantas usam ExecuteIndirect, com um comando cada |
| `vazias` | indiretas que chegaram com zero grupos |
| `grupos` | total de grupos no quadro |
| `ms_corrido` | tempo por quadro no funcionamento normal, com trabalhos sobrepostos |
| `ms_separado` | tempo por quadro com uma barreira antes de cada troca de shader |

A última coluna, `citado_em`, diz qual arquivo do motor já trata aquele shader.

## Como ler os números
- `ms_corrido` soma cerca de 20 ms e corresponde ao custo real do conjunto. Mas, quando dois shaders rodam juntos, o tempo comum pode ir para o vizinho. Por isso ele pode errar shader a shader.
- `ms_separado` mostra melhor o peso de cada um, mas soma cerca de 33 ms, porque a barreira impede a sobreposição. Use para ordenar, nunca para prometer ganho.
- Um shader com `ms_separado` bem maior que `ms_corrido` provavelmente já aproveita a sobreposição.
- Chamadas, vazias e grupos vêm de um único quadro. Os tempos são médias de 300 quadros.
- Célula vazia significa "sem medida" ou "não apareceu nessa cena". Não é zero.
- O custo é espalhado: nenhum shader passa de 0,9 ms, e os 10 maiores somam só uns 5 ms no modo separado.

## O que já se sabe
- Cerca de 60% das chamadas indiretas chegam vazias. Os shaders que só tiveram chamadas vazias somam de 0,5 a 0,8 ms por quadro no modo normal.
- O jogo não entrega ao FSR a máscara reativa, nem a de transparência, nem a exposição.

## O que eu quero
1. Os 15 melhores alvos, ordenados por ganho provável dividido pelo esforço. Considere também grupos de shaders, não só shaders isolados.
2. Os grupos que parecem formar uma etapa só, por ordem vizinha e número parecido de chamadas, com o custo somado de cada grupo.
3. O que fazer com as chamadas vazias: agrupar comandos, pular ou usar predicação. Compare o custo de cada opção em D3D12 e em RDNA 2.
4. Shaders com muito tempo e poucos grupos, e o que isso pode indicar.
5. Se conseguir abrir o código: onde há barreiras que impedem trabalho em paralelo, com arquivo e linha.
6. Se conseguir abrir o código: o que poderia ir para a fila de computação assíncrona, com os riscos.

## Regras
- Separe FATO (está no CSV, ou no código com arquivo e linha) de SUPOSIÇÃO.
- Não invente a função de um shader. Se não der para saber, escreva "não sei".
- Não invente números de ganho. Para cada ideia, diga como medir.
- Avise se uma ideia puder piorar a imagem.
- Cite sempre o código completo do shader, com as 16 letras e números.
- Responda em português do Brasil. Comece com um resumo de até 10 linhas.

O repositório abriu (main, native/crates/suspect-pc/src/render). O quadro está uns 3 a 5 ms acima da meta e a computação está espalhada: no modo separado, 59 a 63 shaders fazem metade dos cerca de 33 ms, e os 10 maiores somam cerca de 5 ms. Nenhum shader sozinho fecha os 33,3 ms. O melhor custo por esforço é um mecanismo só, no gravador: não emitir ExecuteIndirect de zero grupos e, quando o zero só existe na GPU, usar count buffer. A etapa que mais repete isso são quatro chamadas indiretas seguidas, ordens 114–186 de dia e 591–680 de noite: cerca de 7,5 ms no separado e cerca de 1,3 ms no corrido de dia. O ganho possível cabe nesse corrido. Pular só os shaders que não tiveram nenhum grupo cabe em 0,55–0,76 ms corrido. Há outra faixa, ordem ~1300 de dia e ~855 de noite, em que corrido e separado coincidem: ali o tempo é trabalho, não lançamento. As barreiras SYNC_ALL / ACCESS_COMMON estão no código e podem cortar paralelismo; o custo delas nesta RX 6600M não foi medido. As filas de compute já existem. O CSV não diz em qual fila cada shader rodou.

ms_separado ordena. Não é milissegundo de quadro. Onde o corrido é bem menor que o separado, o trabalho já se esconde atrás do vizinho. Onde o corrido passa de cerca de 1,35 vezes o separado, o relógio pode ter entregue ao shader o tempo do que veio depois. Célula vazia é “não apareceu”, não zero. Chamadas, vazias e grupos são um quadro; os tempos são média de 300 quadros.

FATO está no CSV ou no código, com arquivo e linha. SUPOSIÇÃO é leitura. HEURÍSTICA é a ordem dos alvos: primeiro o que um ponto do motor alcança nas duas cenas; depois o que está alto no corrido e no separado ao mesmo tempo; shader de função desconhecida fica atrás, porque o esforço é achar o HLSL. Nenhum número abaixo é ganho prometido.

1. Quinze alvos

Como medir qualquer um: repetir dia90, noite e um plano com a câmera andando. Comparar o tempo de GPU do quadro e o ms_corrido do shader ou do bloco, mais o do shader seguinte. Não somar ms_separado.

1. Não emitir a indireta de zero grupos. FATO: de dia, 753 de 1272 indiretas vieram vazias (59%); de noite, 856 de 1344 (64%). Shaders em que toda chamada foi vazia: 220 de dia, soma corrido 0,554 ms e separado 1,554 ms; 260 de noite, 0,761 ms e 1,915 ms. O gravador sempre chama ExecuteIndirect com um comando e sem count buffer (recorder.rs 1521–1543). A assinatura de dispatch é só DISPATCH, stride 12 (recorder.rs 287–292). SUPOSIÇÃO: um dispatch (0,0,0) ainda ocupa o processador de comandos. Se a CPU já sabe que são zero grupos antes de gravar, o comando não precisa existir. Se foi um shader anterior que escreveu o zero, o caminho é count buffer, sem ler o valor de volta. Risco de imagem: uma chamada vazia nestas duas câmeras paradas pode ter grupos quando a câmera anda. Antes de apagar o shader, meça um plano em movimento. O teste what_calls_with_nothing_to_do_cost (indirect_cost.rs 11–12) mede 2000 indiretas vazias nesta placa; o resultado não está no repositório.

2. A etapa de quatro chamadas, como um bloco. FATO, de dia, três faixas coladas, cada membro com 4 chamadas e 4 indiretas:
   • ordens 114–139, 26 shaders, separado 2,277 ms, corrido 0,579 ms, 1305 grupos, 78 vazias
   • ordens 141–161, 21 shaders, 2,147 ms, 0,319 ms, 669 grupos, 59 vazias
   • ordens 163–186, 22 shaders, 3,092 ms, 0,381 ms, 2824 grupos, 48 vazias

   Soma de dia: 69 shaders, separado 7,516 ms, corrido 1,279 ms, 4798 grupos, 185 vazias. De noite as mesmas famílias deslocam: 591–619 (separado 2,415, corrido 0,698), 621–646 (2,234 e 0,240), 648–680 (2,660 e 0,708). Os três somam separado 7,309 ms e corrido 1,646 ms. O histograma de dia tem 71 shaders com exatamente 4 chamadas e 7,589 ms de separado no total; quase todos estão nessas faixas. SUPOSIÇÃO: é uma etapa só, repetida por shader. Não sei a função. 06bb6e728c7c99bf (estimate.rs 52, papel Misses: dá a luz do céu a reflexos que não acharam nada) está na terceira faixa de dia e, de noite, num resto pequeno nas ordens 682–686 (separado 0,138 ms, corrido 0,020 ms). O próprio Misses é barato (separado 0,055 e 0,054 ms). O membro que foge do padrão à noite é 0926a680fc26dcba: de dia 4 grupos, corrido 0,036 ms, separado 0,200 ms; de noite 78 grupos, corrido 0,434 ms, separado 0,445 ms. Como medir: o corrido do bloco inteiro e o do shader seguinte, não os 7,5 ms. Risco: compactar o argumento errado derruba dispatch que tinha grupos.

3. Várias indiretas de dispatch na mesma ExecuteIndirect. FATO: hoje MaxCommandCount é 1 (recorder.rs 1543). A assinatura não troca root signature, que é o caminho rápido descrito no guia público da AMD para RDNA. SUSPECT_NATIVE_INDIRECT_BATCH não é lido nesta build (PARITY.md 81; docs/environment-variables.md 624). Fora da etapa de quatro, os que mais chamam e ainda aparecem no corrido:
   • 9146291b38ea9ce1 (list.rs), ordem 8 nas duas cenas. Dia: 53 chamadas, 37 indiretas, 0 vazias, 758 grupos, corrido 0,326 ms, separado 0,361 ms. Noite: 36 e 24, 561 grupos, 0,216 e 0,323 ms.
   • 4fb416369fc50b6e (list.rs). Dia: 14 indiretas, 4 vazias, 9897 grupos, 0,388 e 0,415 ms. Noite: 14, 3 vazias, 9747 grupos, 0,410 e 0,405 ms.
   • 3b471c122be79b3e (list.rs). Dia: 19 indiretas, 9 vazias, 1483 grupos, 0,237 e 0,254 ms. Noite: 16, 9 vazias, 1430 grupos, 0,188 e 0,190 ms.

   Não sei a função dos três; o código só os lista como shaders de substituição. Nos dois últimos a maior parte do tempo acompanha os grupos (0,04 e 0,13–0,17 µs por grupo), então agrupar comando não tira os grupos. Risco: o mesmo de compactar errado. Nesta placa, trocar o arquivo em renewed.rs não troca os shaders de shaders/replace: em AMD o pacote fica (renewed.rs 23–24 e 50–54 e 106–111). 4fb416369fc50b6e e 9146291b38ea9ce1 estão em list.rs, não nessa lista do renewed.rs.

4. 915ed81ea580a276. FATO: uma indireta, nenhum vazio. Dia: ordem 251, 15 grupos, corrido 0,564 ms, separado 0,595 ms (40 µs/grupo). Noite: ordem 1218, 11 grupos, 0,412 e 0,662 ms (60 µs/grupo). É o único com poucos grupos e corrido alto nas duas cenas. Não sei a função. SUPOSIÇÃO: não é preenchimento de tela; o tempo pode ser espera de barreira ou trabalho pesado por grupo. Os vizinhos 8bbcbda6008eaa37, bc6ca78d5425c179 e c7feccae4e01e454 têm separado alto e corrido perto de zero, então já estão escondidos. A janela de oito shaders nas ordens 251–258 soma separado 1,935 ms e corrido 0,725 ms, puxada por este. Como medir: o corrido dele com o vizinho anterior isolado. Se o tempo cair ao afrouxar a barreira da frente, o alvo é a barreira, não o HLSL. Risco: baixo até alguém editar o shader.

5. A faixa em que corrido e separado andam juntos. FATO: de dia, ordens 1300–1308, oito shaders, separado 1,470 ms, corrido 1,442 ms. De noite, ordens 855–863, separado 1,399 ms, corrido 1,382 ms. As janelas se sobrepõem; não some uma na outra. Os que seguram as duas cenas, com corrido ≈ separado:
   • 8cb27ccf2d50c606, dispatch direto, 3680 grupos nas duas. Dia 0,434 / 0,437 ms. Noite 0,392 / 0,390 ms.
   • 2dc364df5d3278b8, uma indireta, sem vazio. Dia 22952 grupos, 0,488 / 0,488 ms. Noite 22328 grupos, 0,466 / 0,465 ms. Cerca de 0,021 µs/grupo.
   • 34fb51b8a0312e82 (estimate.rs 44, papel Resolves: a luz das superfícies que vem das outras já está pronta). Dispatch direto, 28800 grupos nas duas, 0,321 / 0,319 ms de dia e 0,319 / 0,318 ms de noite. 0,011 µs/grupo.
   • 71883e40620a567a, uma indireta. Dia 2896 grupos, 0,358 / 0,359 ms. Noite 3776 grupos, 0,482 / 0,481 ms.
   • 940c2635dc1312f4, uma indireta. Dia 5848 grupos, 0,178 / 0,198 ms. Noite 6472 grupos, 0,164 / 0,181 ms.

   0b922bb75dab88ed (papel Transparent, estimate.rs 51) está no meio da faixa e custa 0,011–0,012 ms. Não é ele. Não sei a função dos outros quatro. 14400 grupos é uma tela de 1280×720 em grupos de 8×8. 28800 é o dobro. SUPOSIÇÃO: passe largo, não custo de lançamento. Risco de imagem: alto se o passe for cortado. O comentário de estimate.rs 1–6 liga Resolves à estimativa que substitui raios. Tirar 34fb51b8a0312e82 muda a luz.

6. 17af15c4015cb4b6. FATO: o maior corrido do dia. Dispatch direto, sem indireta. Dia: ordem 1393, 14 chamadas, 1392 grupos, corrido 0,818 ms, separado 0,633 ms (razão 1,29). Noite: ordem 1464, 13 chamadas, 1094 grupos, 0,614 e 0,565 ms (razão 1,09). Não sei a função. O vizinho 55679a0547649d0b tem separado 0,437 / 0,470 ms e corrido só 0,157 / 0,113 ms: já escondido. SUPOSIÇÃO: parte dos 0,818 ms de dia pode ser do vizinho seguinte, porque a razão passa de 1. O teto honesto do próprio shader é o separado. Risco: editar sem saber o passe pode mudar a imagem. Meça de novo com uma barreira só entre ele e o próximo, para ver quanto dos 0,818 ms é dele.

7. 5cf00dc39042edaf. FATO: dispatch direto, 14400 grupos nas duas cenas. Dia: ordem 1327, corrido 0,181 ms, separado 0,184 ms. Noite: ordem 879, 0,551 e 0,595 ms. Não está em citado_em. Não sei a função. A diferença entre as cenas é o dado: o mesmo número de grupos custa cerca de três vezes mais à noite. SUPOSIÇÃO: o grupo de 8×8 cobriria a tela interna; o CSV não diz o tamanho do grupo. Risco: cortar trabalho de tela cheia muda a imagem, e mais à noite. Meça um recorte do shader (menos grupos, ou a mesma cena de noite com a luz do dia) e olhe a imagem, não só o tempo.

8. 6d7fe7745ab9c6d8. FATO: cedo no quadro. Três indiretas, uma vazia. Dia: ordem 38, 182 grupos, 0,331 / 0,278 ms. Noite: ordem 259, 259 grupos, 0,481 / 0,365 ms (razão 1,32). Não sei a função. Há trabalho de verdade e uma chamada vazia. A razão da noite pede o mesmo cuidado do item 6. Risco: o da chamada vazia no item 1.

9. a53a7977fe762268. FATO: duas indiretas, uma vazia, nas duas cenas. Dia: ordem 977, 285 grupos, 0,351 / 0,319 ms. Noite: ordem 458, 331 grupos, 0,424 / 0,331 ms (razão 1,28). Não sei a função. A chamada vazia é metade das chamadas, e o tempo continua exposto, então os grupos da outra chamada pesam. Risco: o do item 1.

10. 2fe078146e7045ff. FATO: o mesmo desenho, duas indiretas e uma vazia. Dia: ordem 994, 632 grupos, 0,212 / 0,165 ms. Noite: ordem 475, 216 grupos, 0,302 / 0,244 ms. Não sei a função. De noite o corrido sobe enquanto os grupos caem. SUPOSIÇÃO: espera, ou tempo herdado do vizinho (razões 1,28 e 1,24). Meça isolado antes de reescrever.

11. Medir a barreira SYNC_ALL nesta placa, e só então estreitar. O esforço de medir é um teste que já existe e está ignorado (barriers_cost.rs, caso “everything for everything”). O esforço de mudar é alto: SUSPECT_NATIVE_NARROW_BARRIERS não é lido (PARITY.md 80). Os pontos estão na seção 5. Os autores escrevem 1 µs por barreira e 2,6 µs no modo “qualquer um por qualquer um”, “nesta placa”, sem nomear a RX 6600M (layouts.rs 13–16). Não use esses números aqui. Risco de imagem: barreira mais estreita do que a dependência real corrompe textura, luz ou estrutura de raios. Meça tempo de quadro e procure artefato em água, vidro, sombra distante e decalque.

12. 5a51983c7d66607b. FATO: uma indireta, sem vazio. Dia: ordem 833, 798 grupos, corrido 0,434 ms, separado 0,319 ms. Noite: ordem 310, 842 grupos, 0,649 e 0,476 ms. A razão é 1,36 nas duas. O 0,649 ms é o maior corrido de todo o CSV, e de noite. Não sei a função. SUPOSIÇÃO: o relógio do motor soma o trabalho sobreposto no shader que termina depois (clock.rs 4–6). O teto do próprio shader é o separado. Não otimize os 0,649 ms como se fossem dele até repetir a medida com barreira entre ele e o seguinte.

13. f22a76fcb967ee59. FATO: uma indireta, sem vazio. Dia: ordem 748, 2421 grupos, 0,302 / 0,270 ms. Noite: ordem 262, 2218 grupos, 0,353 / 0,307 ms. Não sei a função. Corrido e separado próximos nas duas cenas: o tempo aparece no quadro. Cerca de 0,11–0,14 µs/grupo. Risco: o de cortar um passe desconhecido.

14. fd46520032208bed. FATO: dispatch direto, no fim do quadro. 510 grupos nas duas cenas. Dia: ordem 1996, 0,253 / 0,253 ms. Noite: ordem 2235, 0,254 / 0,253 ms. Cerca de 0,50 µs/grupo, estável entre dia e noite. Não sei a função. SUPOSIÇÃO: pouco volume e tempo por grupo bem acima dos passes de 14400 grupos; pode ser grupo grande, ou uma espera fixa no fim da lista. Risco: o mesmo do item 13. Meça com o shader anterior isolado, porque a ordem é quase a última.

15. 6697dff15287e544. FATO: uma indireta, sem vazio. Dia: ordem 274, 443 grupos, 0,128 / 0,126 ms. Noite: ordem 1241, 1020 grupos, 0,366 / 0,361 ms. Não sei a função. O custo sobe com os grupos, e os dois tempos coincidem. Vale a noite. Risco: o do item 13.

Ficam de fora de propósito. 8bbcbda6008eaa37 tem o maior separado do CSV (0,703 ms de dia, 0,615 ms de noite) e corrido 0,143 e 0,039 ms: já sobrepõe. c7feccae4e01e454 e bc6ca78d5425c179 têm corrido 0. A máscara reativa, a de transparência e a exposição do FSR 3.1.6 são qualidade de imagem, não estes 3 a 5 ms. O ampliador leva 1,1 ms. O código repassa o que o descritor tiver e, se não houver exposição, liga autoexposição (dlss.rs 565–575 e 619–621). Gerar as máscaras acrescenta compute e muda a imagem. Não é alvo de tempo.

2. Grupos que parecem uma etapa

Critério, HEURÍSTICA: mesma contagem de chamadas, ordens primeiras coladas (vão de no máximo 3), pelo menos 4 chamadas e pelo menos 3 shaders. Aparência de etapa, não prova de passe.

┌───────┬───────────┬─────────┬──────────┬──────────┬─────────┬────────┬────────┐
│ Cena  │ Ordens    │ Shaders │ Chamadas │ Separado │ Corrido │ Grupos │ Vazias │
├───────┼───────────┼─────────┼──────────┼──────────┼─────────┼────────┼────────┤
│ dia90 │ 114–139   │ 26      │ 4        │ 2,277    │ 0,579   │ 1305   │ 78     │
├───────┼───────────┼─────────┼──────────┼──────────┼─────────┼────────┼────────┤
│ dia90 │ 141–161   │ 21      │ 4        │ 2,147    │ 0,319   │ 669    │ 59     │
├───────┼───────────┼─────────┼──────────┼──────────┼─────────┼────────┼────────┤
│ dia90 │ 163–186   │ 22      │ 4        │ 3,092    │ 0,381   │ 2824   │ 48     │
├───────┼───────────┼─────────┼──────────┼──────────┼─────────┼────────┼────────┤
│ noite │ 591–619   │ 28      │ 4        │ 2,415    │ 0,698   │ 519    │ 87     │
├───────┼───────────┼─────────┼──────────┼──────────┼─────────┼────────┼────────┤
│ noite │ 621–646   │ 26      │ 4        │ 2,234    │ 0,240   │ 1524   │ 75     │
├───────┼───────────┼─────────┼──────────┼──────────┼─────────┼────────┼────────┤
│ noite │ 648–680   │ 31      │ 4        │ 2,660    │ 0,708   │ 2703   │ 93     │
├───────┼───────────┼─────────┼──────────┼──────────┼─────────┼────────┼────────┤
│ noite │ 682–686   │ 5       │ 4        │ 0,138    │ 0,020   │ 176    │ 14     │
├───────┼───────────┼─────────┼──────────┼──────────┼─────────┼────────┼────────┤
│ noite │ 2101–2104 │ 3       │ 6        │ 0,342    │ 0,166   │ 6375   │ 9      │
└───────┴───────────┴─────────┴──────────┴──────────┴─────────┴────────┴────────┘

As três primeiras de cada cena são a mesma família, deslocada. De noite entram shaders que de dia não estavam na faixa. Não some as janelas de oito vizinhos: elas repetem os mesmos hashes.

Dia, 114–139: 0d0e7097e89fd890, 89cc3adb9b3b587e, dbdad6ff83aadb1c, 5002dc855d7c1bdd, 0753e7f1ebeb1681, 137de2f8a7ef881c, 0926a680fc26dcba, 2c3c2602cf51d780, e685f0080b144a9c, 3a59b63b97ad1abd, f3c00fa863debb3b, a5dcdb5ab74beaeb, adc76ddaa3a13d20, 631d7f5bc2692fd2, ccb2ef0f61223a15, ecdc3a46f8db7a5d, 9d4962b03185c07b, 896cd6b48e0b735e, 4c780a471589d843, 9f1e01df5796c330, 479975ca9ff7e370, 9a6eb0b35e956927, 1e1d0a4971e46f74, d84c0ca92452e526, a9c43aa1a29e7b32, 85c42c66489010c0.

Dia, 141–161: 9fb1ebea2c1a32d4, 46539424133f9b74, 3b9d6c2ddaae83d8, 569d5818db7555f3, fc0cd9b89adde3ab, 0bb64e3e583c4899, b2433b5b9845e711, e81277c8be37103b, ebd66fe3453f755d, 7f6c3d8d319e6d29, 18406421ee8b6e8f, 470abab5c440c9c8, b7fc9aa161dbdff0, eaeb10a22b9d6d7d, 2ef28b3f055cf523, a5399b214713f180, 043df98be0270424, a3f168d1790bbff9, 3d547602bdedb4eb, f0641885a8311319, a4169662a3549d17.

Dia, 163–186: a47d0bb7c7e1e8ca, e82463dae16a79ee, fdfd1675ebbd57bc, ad8767d2da8435b8, 4ca60aafca490f58, aac91f96d7555409, 77af7adee63083f5, 230256e20bfd61ab, 3b47ec04e064477f, d46dfa0a902264ca, 7cb338ecaeac0aa9, 9dc1b86497754e73, 8a068d3c7bcccc01, 44dfb4c9f4f58355, 67c3552004aca7aa, 8c9910d177e922b6, bf1a5424e1b24d5b, 6a20509b65f9a5f1, 2c2cefe06f048390, 6c86597c4a6c9c5a, 06bb6e728c7c99bf, 130d3d04172e5456.

Noite, 591–619, a mais: ee636271b480f425, 015832d72477fb26, 3a6594961b9247e7, 61d7c3333b73892d, 231d2daa66789312, b83683e48abab9bd. f3c00fa863debb3b e a5dcdb5ab74beaeb saem desta faixa. a5dcdb5ab74beaeb de noite tem 12 chamadas, 9 vazias, separado 0,291 ms e corrido 0,020 ms, ordem 590.

Noite, 621–646, a mais: d03d2f08eac22af2, 3bc3bfd1cec35a7f, 9453e092e33f7f9c, aa107f09071811ca, de63a341789daddc, 4121071b5398393a, e09b484b7400df95, 1512b6b81c4072ed, 87479c005e2b4043, 57a99301636eec5a.

Noite, 648–680, a mais: 0ae69044bfd15035, 871f1215f671882c, fea276ef543c780c, a73284b60aa303ed, e5d41b7e3006b249, 464f5ba0daa4d1bb, d0130073bb6f7a7d, 4e69dc8770bf27fc, a7aef9e157ccc7fb, 3c5edc2725a39f30, 2def80b5a6667abc, 6741171642c93081, f018c205b5199d39, 04f90cb19f940759. bf1a5424e1b24d5b e 06bb6e728c7c99bf não estão nesta faixa.

Noite, 682–686: b084beb3ae6e27e3, 2c2cefe06f048390, 43a9fcb6c2636c61, 06bb6e728c7c99bf, 130d3d04172e5456. Corrido 0,020 ms.

Noite, 2101–2104, outro desenho (6 chamadas, muitos grupos): 764ca63daec9c616, 87bf9e3f2bf2f052, ec982aaadc623a49. Separado 0,342 ms, corrido 0,166 ms, 6375 grupos, 9 vazias. 87bf9e3f2bf2f052 de dia está só vazio (16 de 16, ordem 1827, separado 0,039 ms).

A outra faixa que se comporta como etapa é a da seção 1, item 5 (ordens ~1300 e ~855): corrido ≈ separado. Sequência de muitas chamadas, uma atrás da outra, quase não apareceu. A única de noite é 660814153af43185 e caf96a3229145fa6, 38 chamadas, ordens 47–85, separado 0,066 ms, corrido 0,072 ms. Não é alvo.

3. Chamadas vazias

FATO do CSV. Indireta com zero grupos: 59% de dia, 64% de noite. Só-vazios: 0,554 ms e 0,761 ms corrido. Parciais (alguma chamada vazia e alguma com grupos): de dia 83 shaders, 237 vazias em 430 chamadas, corrido 3,469 ms, separado 10,977 ms. De noite 80 shaders, 196 vazias em 416 chamadas, corrido 4,204 ms, separado 10,625 ms. Esse separado de ~11 ms é sobretudo grupos de verdade. Não atribua os 11 ms ao buraco.

Os só-vazios mais caros no separado ficam em 0,05 ms ou menos cada um (d6dba265fd10bc2b 0,054 ms de dia; e5d41b7e3006b249 0,054 ms de noite). O corrido deles é ainda menor. O custo está na quantidade.

FATO do código. Cada indireta é um ExecuteIndirect de um comando, count buffer nulo (recorder.rs 1543). Antes do dispatch o gravador aplica as barreiras pendentes (recorder.rs 1382 e 1403). Uma chamada vazia ainda pode emitir barreira. A assinatura é só dispatch.

Três caminhos:

Pular na CPU, quando o zero já é conhecido antes de gravar. Não há ida à GPU. É o mais barato dos três. Não serve se o número de grupos foi escrito por outro shader no mesmo quadro: ler de volta espera a GPU. Como medir: tempo de quadro e corrido dos só-vazios, mais um plano em movimento para ver chamada que deixa de ser vazia.

Count buffer. A API lê um UINT32 e executa o mínimo entre ele e MaxCommandCount. Zero não percorre os comandos seguintes. O guia público da AMD para RDNA pede exatamente isso: compactar o buffer de argumentos e passar o count buffer quando algum draw ou dispatch foi descartado. Combina com agrupar vários dispatch na mesma chamada, e a assinatura deste motor já é o caminho rápido (só DISPATCH). O custo que sobra é o shader que escreve a contagem, que já existe se ele escreve os argumentos. Como medir: o mesmo par de cenas, corrido do bloco de quatro chamadas e tempo de quadro. O teste ignorado em indirect_cost.rs compara indireta vazia, indireta de um grupo e Dispatch direto; rode na 6600M. Não há número desse teste no repositório.

Predicação (SetPredication). A API predicata Dispatch e ExecuteIndirect. A lista direta começa com predicação desligada. Não pode ser chamada dentro de bundle. O valor de 64 bits é lido quando a GPU executa SetPredication, então cada armado pode esperar o buffer. Barreira, troca de pipeline e root signature gravadas em volta continuam. SUPOSIÇÃO: numa indireta que já é (0,0,0), a predicação por chamada acrescenta sincronização e não tira a barreira que o gravador emite antes. Há relato público de regressão grande ao predicatar cada draw; não é esta placa e não serve de número. Como medir: o teste de indirect_cost.rs com uma quarta variante, SetPredication antes de cada indireta vazia, na 6600M. Eu não esperaria este caminho à frente dos outros dois.

Ordem que os fatos sustentam: pular na CPU quando o zero já está na CPU; count buffer quando o zero é da GPU; predicação por último, e só se uma medida nesta placa mostrar o contrário.

4. Muito tempo e poucos grupos

FATO: tempo alto por grupo não diz que o shader é pesado em ALU. No modo separado, a barreira da medida entra na conta. O sinal útil é corrido alto junto com poucos grupos.

O caso que aparece no quadro é 915ed81ea580a276: 15 e 11 grupos, corrido 0,564 e 0,412 ms. Item 4 da seção 1.

Os outros, com separado alto e corrido baixo, já estão escondidos. Indicam lançamento ou a barreira da medida, não preenchimento:

┌──────────────────┬─────────────┬─────────┬───────────────┬───────────────┬───────────┐
│ Shader           │ Cena        │ Grupos  │ Corrido       │ Separado      │ µs/grupo  │
├──────────────────┼─────────────┼─────────┼───────────────┼───────────────┼───────────┤
│ 8bbcbda6008eaa37 │ dia / noite │ 47 / 75 │ 0,143 / 0,039 │ 0,703 / 0,615 │ 15 / 8    │
├──────────────────┼─────────────┼─────────┼───────────────┼───────────────┼───────────┤
│ bc6ca78d5425c179 │ dia / noite │ 36 / 92 │ 0 / 0         │ 0,259 / 0,161 │ 7,2 / 1,8 │
├──────────────────┼─────────────┼─────────┼───────────────┼───────────────┼───────────┤
│ 8a068d3c7bcccc01 │ dia         │ 1       │ 0,004         │ 0,130         │ 130       │
├──────────────────┼─────────────┼─────────┼───────────────┼───────────────┼───────────┤
│ fdfd1675ebbd57bc │ dia         │ 2       │ 0,008         │ 0,169         │ 85        │
├──────────────────┼─────────────┼─────────┼───────────────┼───────────────┼───────────┤
│ 479975ca9ff7e370 │ noite       │ 3       │ 0,005         │ 0,191         │ 64        │
├──────────────────┼─────────────┼─────────┼───────────────┼───────────────┼───────────┤
│ b7fc9aa161dbdff0 │ noite       │ 1       │ 0,004         │ 0,140         │ 140       │
├──────────────────┼─────────────┼─────────┼───────────────┼───────────────┼───────────┤
│ 88f6e5d9344943be │ dia         │ 1       │ 0,085         │ 0,110         │ 110       │
└──────────────────┴─────────────┴─────────┴───────────────┴───────────────┴───────────┘

Várias chamadas para quase nenhum grupo, também já escondidas: 2561af9577c47289 (dia, 32 indiretas, 29 vazias, 7 grupos, corrido 0,045 ms, separado 0,206 ms), cabb87599722e59a (18 indiretas, 12 vazias, 6 grupos, corrido 0,007 ms, separado 0,132 ms), 2bf91065944bcff4 (noite, 9 indiretas, 8 vazias, 4 grupos, corrido 0,106 ms, separado 0,129 ms).

0926a680fc26dcba e 6a20509b65f9a5f1 mudam de cena. De dia estão escondidos dentro da etapa de quatro (4 e 507 grupos). De noite, 0926a680fc26dcba fica exposto com 78 grupos, e 6a20509b65f9a5f1 cai para 9 grupos com separado 0,296 ms e corrido 0,105 ms. Não sei a função. SUPOSIÇÃO: o tamanho do trabalho depende da cena; o tempo por grupo de noite pode ser lançamento de novo.

fd46520032208bed não entra nesta lista: 510 grupos e 0,25 ms nas duas cenas, corrido igual ao separado. É trabalho estável, não um grupo órfão.

b957ea3d24638c72 (estimate.rs 53, papel Measures) tem 1 grupo e separado 0,018 ms, corrido 0, nas duas cenas. Não é alvo.

5. Barreiras que impedem trabalho em paralelo

FATO. Cada uma abaixo espera tudo o que está na frente, não só o recurso nomeado, quando o escopo é SYNC_ALL e o acesso é ACCESS_COMMON.

• layouts.rs 13–16: o comentário do módulo diz que a barreira espera tudo à frente, que isso custa 1 µs “nesta placa”, e que “qualquer um por qualquer um” mediu 2,6 µs em barriers_cost.rs, com cerca de cem barreiras no quadro. A placa não é nomeada. Não transporte o 1 µs para a 6600M.
• layouts.rs 57: os layouts Home e Open usam D3D12_BARRIER_SYNC_ALL e D3D12_BARRIER_ACCESS_COMMON. Home é COMMON em geral e DIRECT_QUEUE_COMMON quando a textura fica na fila de gráficos (layouts.rs 44–46).
• layouts.rs 296–318: put, com memória ligada, grava uma barreira global SYNC_ALL / ACCESS_COMMON dos dois lados e, se houver, as barreiras de textura.
• layouts.rs 496–497: Tracker::memory liga esse caminho.
• layouts.rs 585–586: toda lista começa com memória ligada.
• layouts.rs 601–605: toda lista termina com memória ligada e todas as texturas voltando para Home.
• hooks.rs 267: caches_flushed chama tracker.memory. O gancho é do contexto de gráficos (o flag de compute ali é falso).
• hooks.rs 299–301 e 375–378: entre segmentos o motor não recoloca barreira de textura, porque cada lista começa e acaba em casa. O comentário diz que um fim de lista custa uma barreira de tudo, duas vezes, e que os casos 2 e 4 não fazem o corte completo.
• recorder.rs 1045: aside chama tracker.memory ao fechar uma lista própria.
• recorder.rs 1128 e 1140–1141: barreira do motor marcada como memória, e transição de textura escrita ou copiada, também ligam memory.
• recorder.rs 1382 e 1403: todo dispatch aplica essas barreiras e emite o que estiver pendente antes do Dispatch ou do ExecuteIndirect.
• recorder.rs 1421–1429: programa com alone põe rays::barrier antes e depois da indireta.
• rays.rs 355–375: duas barreiras globais. Uma é SYNC_ALL / ACCESS_COMMON. A outra espera construção e cópia de estrutura de raios e segue com SYNC_ALL.
• structures.rs 126, 143–144, 263, 270, 486, 512, 518, 522, 539, 562 e 565: tracker.memory e rays::barrier em volta de construir, compactar e copiar estrutura de raios.
• estimate.rs 585: tracker.memory antes de um desenho de espelho. É desenho, não os compute do CSV.
• transfer.rs 351, 374, 378, 430, 561, 806, 930 e 1000: tracker.memory no caminho de cópia.

older.rs 1–16 e 175–178: se EnhancedBarriersSupported é 0, ou se SUSPECT_NATIVE_OLDER_BARRIERS=1, a barreira de memória vira UAV sem recurso mais uma barreira de alias com os dois recursos nulos. O comentário diz que isso esvazia os caches e custa mais que o caminho novo, e nomeia RX 400, RX 500 e Vega. SUPOSIÇÃO: a RX 6600M (RDNA 2) não está nessa lista e usa o caminho novo, a menos que a variável esteja em 1. O bit do dispositivo não foi lido nesta análise.

Não achei no código um modo que ponha barreira a cada troca de shader. O ms_separado do CSV é o método de medida que você descreveu. O relógio do motor (clock.rs 1–6 e 15–17) se parece com o ms_corrido: timestamp sem espera, trabalho sobreposto conta para o kind que termina depois, e o tempo de uma fila inclui o que a outra lhe tomou. Acima de 512 marcas por lista, o excesso cai na marca anterior. SUPOSIÇÃO: o CSV veio desse relógio. Três shaders de dia e 61 de noite têm chamadas e não têm separado.

6. Fila de computação assíncrona

FATO: o motor já cria cinco filas, uma de gráficos e quatro de compute (submit.rs 5–7 e 38–39). Há async_dispatch, async_dispatch_from e async_dispatch_at (hooks.rs 259–261). O dispatch na fila de compute usa Pipe::Async (recorder.rs 1375). SUSPECT_NATIVE_ONE_QUEUE=1 manda as submissões de compute para a fila de gráficos, em ordem (docs/environment-variables.md 388). O comentário de submit.rs 6–7 diz que pôr as quatro filas de dispatch numa fila só deixou o quadro tão longo, e que uma fila que espera uma palavra não faz mais nada, então a espera é segurada. SUSPECT_NATIVE_ASYNC_SUBMIT é outra coisa: thread de submissão, e não está nesta build (PARITY.md 85).

O CSV não tem coluna de fila. Não dá para nomear o shader que já está na fila assíncrona nem o que ainda está na de gráficos.

O que a documentação pública da AMD indica, como SUPOSIÇÃO aplicada a este quadro: a fila assíncrona ajuda quando a fila de gráficos está presa no front (pré-passe de profundidade, sombra) e sobram CUs. Ajuda pouco ao lado de shader limitado por exportação ou por largura de banda. Dispatch pequeno encaixa melhor na mesma fila do que atravessando uma fence. Grupo de 64 threads é o tamanho que eles citam para compute assíncrono.

Leitura para este CSV, SUPOSIÇÃO:

• A etapa de quatro chamadas já se esconde (corrido muito abaixo do separado). Levá-la a outra fila acrescenta fence e tira o encadeamento que já existe. Pior aposta do que não emitir a chamada vazia.
• A faixa das ordens ~1300 e ~855 é larga (milhares a dezenas de milhares de grupos) e o tempo dela já está no quadro. Se ela disputar largura de banda com o desenho, a outra fila não abre um buraco: as duas brigam pelos mesmos CUs. Candidatos a um teste, não a uma mudança direta: 2dc364df5d3278b8, 5cf00dc39042edaf, 34fb51b8a0312e82, 8cb27ccf2d50c606, 71883e40620a567a, f0c91b4d2578f5bf (14400 grupos, 0,23 ms nas duas cenas, em renewed.rs 41; nesta AMD o pacote é que roda).
• 17af15c4015cb4b6 é dispatch direto com muitas chamadas médias. Sem saber a dependência de desenho, mover é chute.

Riscos. Fence cedo demais zera a sobreposição. Fence tarde demais lê dado velho e muda a imagem. Uma fila que espera não faz outro trabalho (submit.rs 6–7). O relógio de uma fila inclui o tempo que a outra lhe tomou (clock.rs 5–6), então o corrido de um shader pode piorar na tabela mesmo com o quadro igual. Estrutura de raios no meio (rays.rs 355–375) continua sendo um dreno nas duas filas se a barreira for SYNC_ALL.

Como medir: as duas cenas e um plano em movimento, com SUSPECT_NATIVE_ONE_QUEUE=1 e sem ela. Se o quadro não mudar, as filas extras não estão escondendo trabalho hoje. Se o quadro piorar com uma fila só, algo já sobrepõe: não junte as filas, e não mova a etapa de quatro chamadas. Para um shader largo, o teste é uma captura que mostre CUs da fila de gráficos ociosas durante aquele dispatch. Sem esse buraco, deixe o shader onde está.
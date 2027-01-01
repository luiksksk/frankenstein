# Frankenstein (beta de teste)

*English summary at the end.*

Programa para rodar no Windows a **sua própria cópia** do jogo. É uma versão modificada do Suspect Native 3.0.1, que vem do Darner. Não tem relação com a Rockstar Games nem com a Take-Two, e não é oficial do Suspect nem do Darner.

> **Qual versão baixar?** A versão normal é a [0.2.2](https://github.com/luiksksk/frankenstein/releases/tag/v0.2.2). **Se você usa uma placa AMD (Radeon), baixe a [0.2.9, de teste](https://github.com/luiksksk/frankenstein/releases/tag/v0.2.9)**: ela tem correções que a 0.2.2 não tem, e abre o jogo em RX 400, RX 500 e Vega, que a 0.2.2 recusa. **Numa RX 7600 ainda havia superfícies pretas na 0.2.5** (tijolo, madeira e azulejo). As versões a partir da 0.2.6 têm um conserto novo para elas, que ainda falta confirmar nessa placa. Desde a 0.2.8, todos recebem também o conserto do **cabelo que some de perto na RX 5700 XT**, ainda por confirmar. A 0.2.9 conserta a **noite escura demais no FSR Equilibrado** (visto e conferido em uma RX 6600M). O código desta página é o da 0.2.9.

**O jogo não vem junto: você precisa ter a sua cópia.** Quase todos os shaders são gerados no seu PC, a partir dela. Uma parte menor já vem no programa: são versões corrigidas herdadas do Suspect Native e do Darner, escritas a partir dos shaders do jogo.

## Novidades da 0.2.2

- **Superfícies pretas em placas AMD (paredes, pisos, placas e madeira na sombra): achamos de onde vem.** O jogo divide números inteiros com uma conta aproximada, feita para o console. Em um dos shaders da luz indireta essa conta sai errada no PC, e a luz não chega às superfícies na sombra. Em placa NVIDIA o Frankenstein já deixava a própria placa fazer a divisão; nas outras, não. Agora deixa em todas. **Como testamos:** rodamos os shaders de AMD numa RTX 3060, o mesmo defeito apareceu, e com o conserto ele sumiu. **Numa RX 7600 de verdade isso não bastou:** um testador ainda vê superfícies pretas, então existe outra causa. Em placas AMD e Intel os shaders são refeitos uma vez, então a primeira abertura demora.
- **Predefinição nova, Média-alta:** no menu (**F1**), é a *Alta* (o jogo como no Xbox Series X) em 1920x1080 em vez de 2560x1440. Nas nossas fotos ela é quase igual à *Média*, que é mais rápida. **Para jogar em placas de 8 GB, use a *Média*.**
- **Menos memória da placa:** o jogo deixou de guardar cópias que ninguém usava (uns 150 a 190 MB nos nossos testes), o que não aparece mais na tela sai primeiro quando a placa enche, e o que o Windows tira da placa volta quando há espaço.
- **Menos travadas na primeira vez:** a lista de shaders que ficam prontos antes de jogar era feita quase só com o preset Médio. Agora ela inclui os presets altos, mais lugares do mapa, noite e chuva.
- **Ray tracing desligado gasta menos processador:** o jogo não prepara mais, a cada quadro, uma cena que ninguém ia usar.
- **Placas RX 7000:** dois cuidados tirados do projeto Mandy, contra travamentos do driver da AMD. **Não testados aqui**, porque não temos uma dessas placas.

### Predefinições medidas

RTX 3060 12 GB com o jogo limitado a 7 GB de memória de vídeo, que é mais ou menos o que sobra numa placa de 8 GB. DLSS na qualidade, ray tracing desligado, pedestres e trânsito normais, 1 minuto andando pela mesma rua ao meio-dia, uma sessão de cada. **Uma placa de 8 GB de verdade pode dar outro resultado.**

| Predefinição | FPS médio | Quadros acima de 40 ms |
|---|---|---|
| Média | 37,9 | 40 |
| Média-alta (nova) | 34,3 | 105 |
| Alta | 29,9 | 256 |

### Da 0.2.1

- **O programa baixa sozinho os arquivos de DLSS, FSR e XeSS.** Ele não pergunta mais: na primeira abertura, busca do GitHub da NVIDIA (só em placas RTX, cerca de 120 MB), da AMD (85 MB) e da Intel (75 MB) o que a sua placa pode usar, uma vez só. Assim, tudo que o menu oferece já está pronto. Para voltar a perguntar, defina a variável de ambiente `SUSPECT_NATIVE_NO_FETCH` como `1`.
- **XeSS que não aplicava:** na 0.2.0, quem escolhia `xess` no menu ficava sem os arquivos da Intel, e o jogo seguia com outro upscaler. Agora eles já estão lá. Se faltarem, o jogo os baixa ao escolher, o menu mostra o andamento e o XeSS entra sem reiniciar.
- **Texturas pretas em placas AMD:** corrigimos três causas. Duas eram do motor, quando a memória de vídeo fica cheia: a textura mudava de lugar no meio do carregamento e perdia o conteúdo, ou não cabia e nunca mais era pedida. A terceira era dos shaders, que nas placas AMD trabalham em grupos maiores do que o jogo espera e deixavam blocos pretos. **Não temos uma placa de vídeo AMD separada aqui:** as correções passaram nos nossos testes, mas falta alguém confirmar no jogo.
- **Luz em placas AMD:** a grade de luzes era calculada errado em algumas resoluções internas. Também falta confirmar em uma placa AMD.
- **Gerador de quadros:** se ele falhar por falta de memória, tenta de novo em vez de desligar até o fim da sessão. Se o tipo escolhido não funciona na placa, usa outro que funcione.

### Como ligar o XeSS

1. No jogo, aperte **F1** e escolha `xess` no upscaler. Ele entra em uns 2 segundos.
2. Para **gerar quadros** com o XeSS, escolha `xess` também no gerador de quadros, ligue em 2x e **reinicie o jogo**. Só essa parte precisa reiniciar.
3. Se o download não funcionar, este comando tenta de novo:

```powershell
.\frankenstein.exe get-xess
```

## O que muda em relação ao Suspect Native 3.0.1

- **Placas sem mesh shader:** o programa não recusa mais essas placas e refaz esse trabalho de outro jeito. **Experimental:** só foi testado simulando a falta de mesh shader numa RTX 3060.
- **Chuva e clima:** as correções já vêm ligadas.
- **Travadas em placas NVIDIA:** o motor original apagava o cache do driver depois de preparar os shaders. Em PCs onde o Windows não guarda uma cópia, as travadas voltavam. Agora o cache fica. No nosso teste, uma cena que tinha 29 quadros acima de 100 ms passou a ter 1. **Ainda não resolve tudo:** veja os problemas conhecidos.
- **Queda de FPS por falta de memória especial:** em alguns inícios, o motor só conseguia uma parte pequena da memória de que precisa para as constantes, e o jogo ficava preso no processador. Agora ela é reservada antes de tudo. No nosso teste, a mesma cena foi de 25 a 28 FPS para 35 FPS.
- **Primeira abertura mais curta:** antes de jogar, ele prepara só os shaders que o jogo costuma usar. O resto é feito em segundo plano depois que você fecha o jogo.
- **Atualização pelo GitHub:** ele avisa quando sai versão nova e só troca se você aceitar.

## O que precisa

- Windows 10 ou 11 de 64 bits, com o driver de vídeo atualizado.
- A versão **1.0.2.1** do jogo. Outras versões são recusadas.
- [Visual C++ 2015-2022 x64](https://aka.ms/vs/17/release/vc_redist.x64.exe).
- Placa com Direct3D 12 e Shader Model 6.6. A 0.2.2 também exige *enhanced barriers*, que RX 400, RX 500 e Vega não têm; a 0.2.9 de teste não exige. Se faltar algo, o programa diz o que é.
- Espaço livre: uns 5 GB para começar e até 8 GB quando todos os shaders estiverem prontos. Em placas NVIDIA, até 3 GB disso ficam no `C:`, no cache do driver.
- Resizable BAR ligado na BIOS ajuda bastante.

## Como usar

1. Faça uma cópia do seu save.
2. Coloque o `frankenstein.exe` na pasta do jogo, ao lado de `game_scarlett_master.exe`.
3. Abra com dois cliques.
4. Ele baixa os arquivos de DLSS (só em placas RTX), FSR e XeSS direto do GitHub da NVIDIA, da AMD e da Intel. Eles são dessas empresas e seguem a licença de cada uma, que fica salva na mesma pasta.
5. A primeira abertura demora: no nosso PC (Ryzen 5 5600GT e SSD SATA) levou 9 minutos. Deixe os shaders terminarem; é isso que evita a maior parte das travadas. Depois que você fechar o jogo, o programa continua preparando o resto por um tempo, com prioridade baixa. Se abrir o jogo de novo, ele para sozinho.

O menu de opções abre com **F1**. Configurações e saves ficam em `%LOCALAPPDATA%\frankenstein`.

## Atualizações

Ao abrir com dois cliques, o programa olha nesta página do GitHub se existe uma versão nova e **pergunta antes de baixar**. Ele confere o SHA-256, troca o próprio `.exe` e abre o jogo. Saves, configurações e shaders já prontos ficam onde estão. Uma versão nova pode precisar refazer uma parte dos shaders: **pode ser o caso da 0.2.2, e então a primeira abertura dela demora mais.**

- **Voltar para a versão anterior:** ela fica na mesma pasta como `frankenstein.exe.old`. Apague o `frankenstein.exe` e tire o `.old` do nome.
- **Desligar:** defina a variável de ambiente `SUSPECT_NATIVE_NO_UPDATE` como `1`.
- **Sem internet:** o jogo abre normalmente.

## Vírus: como conferir

Existem ports falsos e comentários com comandos maliciosos circulando. Para não cair nisso:

- **Baixe só daqui:** [github.com/luiksksk/frankenstein/releases](https://github.com/luiksksk/frankenstein/releases). Cópias em outros lugares não são nossas.
- **Nunca pedimos** para desligar o antivírus, abrir como administrador ou colar comandos vindos de comentários.
- **Cada lançamento passa por dois antivírus**, Microsoft Defender e ClamAV, em máquinas limpas do GitHub. O [resultado é público](https://github.com/luiksksk/frankenstein/actions/workflows/antivirus.yml), e o teste confere antes se o antivírus está mesmo funcionando.
- **Confira o seu arquivo.** Este comando tem de mostrar o mesmo código que está em `SHA256SUMS.txt`:

```powershell
Get-FileHash .\frankenstein.exe -Algorithm SHA256
```

Código da versão 0.2.2: `b4efacb5164fbed62903daaabd026f14cb56bb38f3745a5eefe99e04211a7710`

Código da versão 0.2.9 (teste): `d3c6f271a56ccbba731911d296f92e85c0d1c4fb20ac961028014e5154ed8c44`

- **Segunda opinião:** você pode enviar o arquivo ao [VirusTotal](https://www.virustotal.com/). Um ou outro antivírus pode dar alarme falso, porque o programa não tem assinatura digital e troca o próprio arquivo ao atualizar.

Nenhum antivírus garante 100%. Por isso o código está todo aqui, e você pode [compilar o seu](COMPILAR.md).

## Privacidade

O programa não tem telemetria e não envia dados seus. Ele acessa a internet para ver se há versão nova no GitHub, para baixar os arquivos de DLSS, FSR e XeSS, e no modo multijogador, se você usar.

## Onde foi testado

| Placa | Situação |
|---|---|
| RTX 3060 12 GB | Testada em versões anteriores. A 0.2.9 ainda não |
| RX 6600M 8 GB | Testada na 0.2.9 (Windows 10) |
| Outras RTX, outras RX 6000 ou mais novas, Intel Arc | **Não testadas nesta versão** |
| GTX 10, GTX 16, outras RX 5000 | **Não testadas.** Podem não abrir, travar ou ter falhas de imagem |
| RX 7600 8 GB | Um testador joga nela. Na 0.2.5 apareciam superfícies pretas em alguns lugares; o conserto da 0.2.6 ainda não foi confirmado |
| RX 5700 XT 8 GB | Um testador joga nela, a uns 23 a 27 FPS sem gerar quadros. O cabelo sumia de perto; o conserto só chega a todos na 0.2.8 e ainda não foi confirmado |
| RX 400, RX 500, Vega | Não abrem na 0.2.2. A 0.2.5 rodou numa RX 570 de 8 GB, sem os triângulos esticados de antes, a uns 13 FPS com a imagem em 960x540. **Experimental** |

### Números medidos

**São da versão 0.1.0.** As versões 0.2.x ainda não foram medidas da mesma forma; as predefinições medidas na 0.2.2 estão lá em cima.

RTX 3060 12 GB, Ryzen 5 5600GT, 16 GB de RAM, 1920x1080 com DLSS *Ultra Quality* (77% da resolução), ray tracing no baixo. **As opções eram de um perfil ajustado à mão, não as de fábrica:** pedestres e trânsito em 10%, grama a 25% da distância, sombras no alto, árvores e partículas no baixo. Com a rua cheia, o FPS cai. Voltas de 1 minuto pela mesma rua: as de dia e de noite logo depois de uma instalação do zero, e as com chuva em outra sessão, com a chuva travada do começo ao fim. São quadros feitos pelo jogo, **sem contar quadros gerados**.

| Volta | FPS médio | Quadros acima de 100 ms |
|---|---|---|
| Dia | 36,0 | 0 |
| Noite | 32,1 | 1 |
| Dia, de novo | 34,6 | 3 |
| Tempestade no fim da tarde | 30,6 | 2 |
| Chuva de manhã | 34,2 | 0 |
| Chuva à noite | 31,0 | 0 |

Com as **opções de fábrica** (DLSS a 67% da resolução), uma sessão de duas voltas: **32,0 de dia** (2 quadros acima de 100 ms) e **31,0 à noite** (1 quadro, de 0,6 segundo).

Com o **gerador de quadros do FSR** e o perfil ajustado: 65 FPS na tela de dia (32 feitos pelo jogo) e 57 à noite (29 feitos pelo jogo). O gerador deixa a imagem mais fluida, mas não diminui o atraso dos controles, e precisa dos arquivos da AMD, que o programa oferece baixar.

A pior pausa foi de 0,6 segundo, para compilar um shader. São poucas sessões, num PC só, e a rota já era conhecida pela lista de shaders usuais: outros lugares podem ter mais pausas.

## Problemas conhecidos

- **Ainda há travadas**, principalmente nas primeiras sessões. Num dos nossos testes, uma volta de 1 minuto teve 12 quadros acima de 100 ms, mesmo com tudo preparado. A causa ainda não está provada.
- **Lugares novos podem dar pausas de até alguns segundos** enquanto o preparo em segundo plano não termina, porque um shader pesado pode ser compilado na hora. Para preparar tudo antes de jogar, defina a variável de ambiente `SUSPECT_NATIVE_FULL_PREPARE` como `1`. No nosso PC isso levou uns 21 minutos.
- **Chuva:** com o clima chuvoso ativo, chove e a rua molha. Mas em dois dias de jogo com o relógio adiantado não choveu sozinho, então ainda não sabemos se a chuva aparece no ciclo normal.
- **XeSS:** testamos o upscaler, o gerador de quadros (2x) e o download dentro do jogo, em sessões curtas numa RTX 3060. Não testamos em placas AMD nem Intel.
- O modo multijogador do projeto original está aqui, mas não foi testado.
- O Windows pode avisar que o programa é desconhecido, porque ele não tem assinatura digital. Confira o SHA-256 em `SHA256SUMS.txt`.

## Se der errado

Conte a placa, a memória, a versão do driver e o que estava fazendo. O comando abaixo junta os registros num `.zip`; olhe o conteúdo antes de enviar.

```powershell
.\frankenstein.exe zip-logs
```

## Licença e créditos

GPL-3.0 ou posterior. O código-fonte desta versão acompanha o lançamento.

Este trabalho existe por causa de: **Suspect Native**, **Darner** (TrustNo1 e colaboradores), **Hustler** (CoinTosser), **larp** (CNF) e **LarpCity**, **vodka** (skuza), **vodka-legacy** (a ideia de refazer o mesh shader), **worldsmith** (worldsmithh), **TrueKeys** (FiveNine), **Mandy** (otimizações e a ligação com o XeSS), **Tequila** (shaders mais curtos) e **jaxe** (MrEikka, geração de quadros do XeSS). XeSS é da Intel, FSR é da AMD e DLSS é da NVIDIA. A lista completa está em `NOTICE.md` e `CREDITS.md`.

Quer ajudar? Veja [CONTRIBUTING.md](CONTRIBUTING.md) e [COMPILAR.md](COMPILAR.md).

## English summary

Frankenstein is a beta fan project that runs **your own copy** of the game (version 1.0.2.1) on Windows. It is a modified version of Suspect Native 3.0.1, which comes from Darner. It is not affiliated with Rockstar Games, Take-Two, Suspect or Darner. **The game is not included.**

- Put `frankenstein.exe` next to `game_scarlett_master.exe` and double-click it. The first start compiles shaders and takes a while.
- Only tested on an RTX 3060 12 GB. Support for cards without mesh shaders is experimental and has never run on a real one. **We are looking for testers.**
- Stutters can still happen, mostly in the first sessions. Places you have not visited yet can pause for a few seconds until background preparation is done; set `SUSPECT_NATIVE_FULL_PREPARE=1` to prepare everything before playing (about 21 minutes here).
- **0.2.9 is a test version, and the one to use on AMD cards.** It fixes nights that were far too dark with FSR Balanced (seen and checked on an RX 6600M). It has fixes 0.2.2 lacks, and it opens the game on RX 400, RX 500 and Vega cards, which 0.2.2 refuses. On a real RX 7600 brick, wood and tiles were still black with 0.2.5; 0.2.6 and later have a new fix for them that nobody has confirmed on that card yet. Since 0.2.8 everyone gets the fix for hair that is missing up close on an RX 5700 XT, not confirmed yet either. **F11** saves a picture with every step it was made of, and **Shift+F11** shows a cross hair to put over the fault: press it again and a text file names the shaders and textures of that pixel. Both help us find it. On a real RX 570 (8 GB) the game ran at about 13 fps at 960x540. The source on this page is that of 0.2.9.
- **New in 0.2.2:** on AMD cards, the source of the black walls and floors in the shade is found: the game divides whole numbers by an approximation made for the console, which comes out wrong on a PC in one of the programs for the light around. The card now divides itself, as it already did on NVIDIA cards. We saw the same black surfaces on an RTX 3060 with the shaders for AMD cards, and they are gone there with the fix; on a real RX 7600 that was not enough, so there is another cause. The shaders are made once more on AMD and Intel cards; a new preset, *Medium-high* (*High*, the Xbox Series X settings, at 1920x1080; it looks almost the same as *Medium*, which is faster and the one to use on 8 GB cards); less video memory used; more shaders made before play, so fewer first-time stutters with the higher presets; less processor work with ray tracing off; two precautions for RX 7000 cards by way of the Mandy project, not tested here because we have no AMD card. Measured on an RTX 3060 limited to 7 GB, DLSS quality, ray tracing off, one session each: Medium 37.9 fps, Medium-high 34.3, High 29.9.
- **In 0.2.1:** the DLSS (RTX cards only), FSR and XeSS files are downloaded without asking, from NVIDIA's, AMD's and Intel's own GitHub (`SUSPECT_NATIVE_NO_FETCH=1` brings the question back); picking XeSS in the F1 menu works at once, without a restart; XeSS frame generation still needs one. Fixes for black textures and for the lighting on AMD cards: they pass our tests, but we have no AMD card to confirm them in the game. Frame generation tries again after running out of memory instead of staying off. XeSS upscaling, frame generation (2x) and the download ran in the game here, in short sessions on an RTX 3060. The first start takes longer than usual.
- Back up your save first. Report problems in Issues with your GPU, RAM and driver version.
- **Fake ports with malware exist: download only from this page.** Every release is scanned by Microsoft Defender and ClamAV on GitHub's machines ([public results](https://github.com/luiksksk/frankenstein/actions/workflows/antivirus.yml)). Compare the SHA-256 with `SHA256SUMS.txt`.
- No telemetry. It checks this GitHub page for new versions and asks before updating (`SUSPECT_NATIVE_NO_UPDATE=1` turns that off).
- GPL-3.0-or-later.

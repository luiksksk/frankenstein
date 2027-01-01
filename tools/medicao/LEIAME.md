# Medição

Roteiros usados para medir o Frankenstein com a mesma cena, a mesma câmera e o mundo parado. Foram escritos para um PC e publicados para não se perderem; confira os caminhos antes de usar.

## Pastas esperadas
- `$HOME\frankenstein`: este repositório.
- `$HOME\frankenstein-pecas`: peças da compilação (`usuais.bin`, `render.pipelines`, `d3d12`).
- `$HOME\frankenstein-teste`: os roteiros, `cena.txt` e uma pasta por versão testada, com `frankenstein.exe`, `medir.cmd` e `dados` (cópia dos saves, nunca os originais).

## Arquivos
- `compilar-medir.ps1`: compila o motor e o iniciador, sem alterar a versão instalada.
- `testar.ps1` e `testar-desenho.ps1`: rodam os testes na placa, sem abrir o jogo. Usam o Direct3D da pasta de peças, para Windows 10 antigo, e o `dxc` do Windows SDK 10.0.22621.
- `medir.cmd`: abre o jogo com a cena e as variáveis de medição. Lê `extra.cmd`, se existir. Precisa de `SUSPECT_NATIVE_GAME_DIR`.
- `rodar.ps1 -v <pasta> -n <nome>`: uma rodada; espera o jogo fechar e guarda as fotos.
- `rodada*.ps1`: várias rodadas seguidas. `rodada-fsr.ps1` compara os ampliadores.
- `comparar.ps1`: junta FPS e tempos dos logs.
- `gerar-lista-shaders.ps1`: cria a tabela de shaders a partir do log e da lista de comandos de um quadro.
- `cena-*.txt`: as cenas. Copie a escolhida para `cena.txt`.
- `shaders\`: a tabela de shaders e o pedido de análise.

## Comparar duas versões ou opções: `medir-ab.ps1`
Responde se uma mudança deixou o jogo mais rápido. Roda na ordem A, B, B, A, com o mesmo save, e diz **ganhou**, **perdeu**, **parece** ou **não dá para saber**.

```powershell
.\medir-ab.ps1 -Testar
.\medir-ab.ps1 -Plano plano.json -SoConferir
.\medir-ab.ps1 -Plano plano.json
```

```json
{
  "nome": "luz-dividida",
  "cena": "cena-028-029.txt",
  "voltas": 2,
  "a": { "rotulo": "luz inteira", "pasta": "medir", "proibido": ["lighting is recorded in 4 parts"] },
  "b": { "rotulo": "luz em 4 partes", "pasta": "medir",
         "opcoes": { "SUSPECT_NATIVE_LIGHTING_SPLIT": "1" }, "prova": ["lighting is recorded in 4 parts"] }
}
```

- `pasta`: a versão a abrir, dentro de `$HOME\frankenstein-teste`. `voltas`: cada uma são quatro aberturas; duas bastam para um veredito firme. `comum`: opções dos dois lados.
- `prova` e `proibido`: textos do registro que mostram que a opção ligou, ou que não ligou. São obrigatórios quando só as opções mudam.
- `"logs": {"a": [...], "b": [...]}` no lugar de `cena`: só analisa registros que já existem.
- Uma abertura **não conta** se o jogo recusou uma opção, a opção não ligou, a cena não terminou, houve erro, shaders foram feitos no meio ou o FPS chegou perto do limite de quadros.
- Ela só fecha processos da pasta de testes e só escreve na cópia dos saves. Não começa se houver um jogo ou uma compilação rodando.
- Ainda não mede o 1% mais lento nem compara fotos.

## Cuidados
- Não use o PC durante as rodadas.
- Cada configuração precisa de pelo menos duas rodadas alternadas: a variação entre rodadas pode ser maior que o ganho.
- `SUSPECT_NATIVE_PC_RENDER_TIMES=3` dá a cada shader o seu próprio tempo, mas deixa o quadro mais lento. Não compare o FPS dessa medição com o das outras.
- As listas de comandos e as fotos do jogo não entram no repositório.
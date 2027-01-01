---
name: registrar-descoberta
description: Registra no AGENTS.md o que foi confirmado durante o trabalho no Frankenstein e corrige o que ficou errado. Use ao terminar uma investigação, um conserto, uma medição ou um lançamento, quando algo do guia se mostrou errado, ou quando a pessoa pedir para guardar o que foi aprendido.
---

# Registrar uma descoberta

O próximo agente só sabe o que estiver escrito. Uma anotação errada ensina errado a todos, então é melhor não registrar do que registrar um palpite.

## 1. Escolha o que merece ficar

Registre só o que passa nas três perguntas:

- **Foi confirmado?** Com medida, teste ou commit. Hipótese, relato de outra pessoa e resposta de outra IA não contam: vão para uma issue, marcados como não confirmados.
- **Vai servir de novo?** Algo que faria outro agente perder tempo ou errar.
- **Não dá para ver no código?** O que uma busca rápida mostra não precisa de nota.

Se nada passar, diga isso e não mude o arquivo.

## 2. Confira o que já está escrito

Leia a seção "O que já aprendemos" do `AGENTS.md`.

- Já existe uma nota parecida: melhore aquela, sem criar outra.
- A descoberta contradiz uma nota: corrija ou apague a antiga.
- Arquivos, chaves ou funções citados não existem mais: atualize.

## 3. Escreva curto

- Uma ou duas linhas: o fato, e o que fazer por causa dele.
- Diga onde foi medido (placa, versão) quando o resultado depender disso.
- Aponte a issue ou o commit com os detalhes.
- Se a seção passar de umas 30 notas, junte ou apague as menos úteis.

## 4. Nunca escreva

Conteúdo do jogo, trechos de shaders extraídos, saves, registros, nomes de usuário, caminhos pessoais, e-mails, chaves ou senhas.

## 5. Entregue para revisão

- Faça a mudança em um ramo, nunca na `main`. Se já houver um pull request do mesmo trabalho, ponha nele.
- Mostre à pessoa o que entrou, mudou ou saiu.
- Se o trabalho ficou no meio, atualize também a [issue 8](https://github.com/luiksksk/frankenstein/issues/8), que diz onde paramos.
# Unwipe

[English](README.md) · **Português** · [Español](README.es.md)

Formate o Windows sem perder o que importa. O Unwipe analisa o PC, mostra o que vale guardar, salva criptografado e devolve no Windows novo, passo a passo.

Um `.exe` só, sem instalador, sem conta e sem telemetria. O backup vai apenas para onde você escolher.

![Lista do que o Unwipe achou, com IAs e navegadores marcados](docs/pt-BR/2-list.png)

## O que ele salva

| | |
|---|---|
| **IAs** | Conversas, memória, skills e ajustes do Claude, Codex, Cursor, Gemini, OpenCode, Windsurf, LM Studio e outros |
| **Navegadores** | Perfis inteiros do Chrome, Edge, Brave, Firefox, Vivaldi e Opera |
| **Aparência** | Papel de parede, posição dos ícones, barra, cores, monitores, Windhawk, Rainmeter, PowerToys |
| **Programas** | A lista com versões, reinstalada pelo winget, mais extensões do VS Code e pacotes npm globais |
| **Ajustes** | PATH, variáveis, tarefas agendadas, `hosts`, terminal, Git, OBS, Blender e mais |
| **Arquivos** | Documentos, Área de Trabalho, outras pastas pessoais, saves de jogos e qualquer pasta que você adicionar |

IAs, navegadores e aparência já vêm marcados. O resto é escolha sua.

## Como usar

**Antes de formatar**

1. Abra o Unwipe e marque o que quer em **Salvar**.
2. Escolha o destino: outro HD, um pendrive, a pasta do Google Drive ou uma nuvem configurada no [rclone](https://rclone.org).
3. Clique em **Revisar e salvar**, leia os avisos e crie uma senha. Guarde fora deste PC: sem ela, ninguém abre o backup.
4. Em **Restaurar**, traga tudo para uma pasta separada e confira se está lá.

![Avisos e senha antes de salvar](docs/pt-BR/5-before-saving.png)

**No Windows novo**

1. Abra o `Unwipe.exe` que foi salvo dentro da pasta do backup.
2. Escolha **Restaurar**, aponte para o backup e digite a senha.
3. Siga os cinco passos. Se reiniciar no meio, ele continua de onde parou.

![Os cinco passos da volta, com os programas que ainda faltam](docs/pt-BR/14-guide.png)

Restaurar nunca apaga: o que já existir é renomeado.

## Também ajuda a

**Liberar espaço.** Acha caches, builds, projetos parados e arquivos grandes, e explica por que cada um pode sair. Nada sai sem você confirmar.

![Espaço em disco dividido em pode apagar, revisar e não mexer](docs/pt-BR/12-space.png)

**Windows mais quieto.** Desliga propaganda, sugestões e coleta de dados opcional. Todo ajuste tem volta, e Defender, Windows Update e Loja ficam intactos.

![Ajustes do Windows que dá para desligar](docs/pt-BR/10-clean.png)

**Tirar o máximo do PC.** Para quem joga competitivo: plano de energia, Modo de Jogo, baixa latência em jogos em janela, USB e PCI Express sempre acordados, programas que iniciam com o Windows. Também aponta o que nenhum ajuste resolve, como um monitor de 240 Hz rodando a 60 ou memória sem XMP. Desligar a Integridade da memória também está lá, nunca marcado por conta própria, com o que você perde ao fazer isso.

![Ajustes de desempenho para jogos](docs/pt-BR/18-performance.png)

**Drivers.** Procura versões mais novas no Windows Update e nos sites dos fabricantes (NVIDIA, AMD e Intel), e confere a assinatura digital do que baixa. Nada é instalado sem o seu clique. Os sites recebem só os modelos das suas peças.

![Drivers encontrados, com a versão instalada e a nova](docs/pt-BR/19-drivers.png)

**Pedir opinião a uma IA.** Opcional. Usa o Claude Code, Codex, Gemini ou OpenCode que você já tem. Por padrão ela vê só nomes, pastas e tamanhos, e você vê o texto antes do envio.

## Saiba antes de formatar

- **Chrome, Edge, Brave e outros baseados em Chromium:** favoritos, histórico e dados das extensões são salvos, mas o Windows prende senhas e logins à instalação atual. Ligue a sincronização ou exporte as senhas antes. As senhas do Firefox voltam com o perfil.
- **Programas:** o que o winget não tem aparece com link ou busca, para você instalar.
- **Conversas das IAs:** ficam ligadas ao caminho das pastas. Crie o usuário do Windows com o mesmo nome.
- **Testado no Windows 11**, incluindo uma restauração completa no Windows Sandbox com dados de exemplo.

## Compilar

Você precisa do [Rust](https://rustup.rs) com as ferramentas MSVC, no Windows.

```powershell
cargo build --release
```

O programa sai em `target\release\unwipe.exe`.

Exemplos na linha de comando, que só leem e nunca apagam:

```powershell
unwipe.exe --scan relatorio.txt
unwipe.exe --disk discos.json
unwipe.exe --lang es
```

O primeiro grava o que entraria no backup, o segundo o que ocupa espaço, e o terceiro abre o app em espanhol. O app fala inglês, português, espanhol, francês, alemão, russo, chinês e japonês.

Notas sobre o código, em inglês: [docs/development.md](docs/development.md).

## Sem o Unwipe

O backup usa formatos abertos: [age](https://age-encryption.org), zstd e tar. O `README.txt` dentro dele mostra como abrir tudo sem este app.

## Licença

[MIT](LICENSE). A fonte Sora, em `assets/fonts/`, está sob a [OFL](assets/fonts/OFL.txt).

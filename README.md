# Steam Achievement Manager RS

> **Beta.** Pode ter falhas. O que você salva altera sua conta Steam de verdade.

Gerencie conquistas e estatísticas dos seus jogos da Steam em uma interface simples, em português. Feito em Rust, com telas em [Slint](https://slint.dev), para Windows de 64 bits.

Este projeto é uma **versão modificada e não oficial do [Steam Achievement Manager](https://github.com/gibbed/SteamAchievementManager), criado por [Rick (gibbed)](https://github.com/gibbed)**. Veja os [créditos](#créditos).

![Tela de jogos, com dados de demonstração](docs/jogos.png)
![Tela de conquistas, com dados de demonstração](docs/conquistas.png)

## O que muda em relação ao original

- Suas marcações continuam na tela quando você busca ou filtra.
- Um resumo mostra o que vai mudar antes de salvar.
- O programa só diz "salvo" depois da resposta da Steam.
- A busca aceita nome ou ID e ignora acentos.
- Conquistas protegidas pelo jogo aparecem travadas.
- É um único `.exe`, sem .NET.

## Baixar e usar

1. Abra a Steam e entre na sua conta.
2. Baixe o `sam.exe` na [página de versões](https://github.com/vzsxytsxs/steam-achievement-manager-rs/releases).
3. Abra o arquivo e escolha um jogo.

O programa não tem assinatura digital, então o Windows pode mostrar um aviso. Se a lista de jogos não carregar, confira se o firewall liberou o `sam.exe`.

| Comando | O que faz |
|---|---|
| `sam.exe` | Abre a lista de jogos |
| `sam.exe 480` | Abre um jogo pelo ID |
| `sam.exe --demo` | Usa jogos falsos, sem se conectar à Steam |

## Cuidados

- "Zerar progresso" não tem volta.
- Evite usar em jogos online com antitrapaça. Alterar conquistas pode ir contra as regras de alguns jogos.
- Use por sua conta e risco. O programa não tem garantia.

## Limitações da beta

- "Zerar progresso" e a edição de estatísticas só foram testadas com dados falsos.
- O programa ainda não foi testado com a Steam fechada.
- Se a Steam recusar uma alteração, o programa não diz qual foi.
- O mesmo jogo pode abrir duas vezes se você fechar e reabrir a lista.
- Fechar a janela durante um salvamento só funciona depois que ele termina.
- Uma capa que falhou só é baixada de novo em "Atualizar lista".

Achou um problema? [Abra uma issue](https://github.com/vzsxytsxs/steam-achievement-manager-rs/issues).

## Compilar

Você precisa do Rust 1.95 ou mais novo e das ferramentas de C++ da Microsoft.

```powershell
cargo test
cargo build --release
```

O programa fica em `target\release\sam.exe`. Para ler um jogo sem alterar nada, use `cargo run --example probe -- 480`.

## Rede

A lista de jogos vem de `https://gib.me/sam/games.xml`, mantida pelo autor original. Capas e ícones vêm dos servidores da Steam.

## Créditos

- **[Rick (gibbed)](https://github.com/gibbed)** criou o [Steam Achievement Manager](https://github.com/gibbed/SteamAchievementManager). A forma de conversar com a Steam, a leitura das conquistas e a lista de jogos vêm do trabalho dele.
- **[Slint](https://slint.dev)** fornece a biblioteca de telas, usada na licença gratuita para desktop.

O código segue a [licença zlib](LICENSE.txt), com o aviso do autor original. Este projeto não tem ligação com gibbed nem com a Valve. Steam é marca da Valve Corporation.

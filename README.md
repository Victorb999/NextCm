<div align="center">

# ⚽ NextCM

**O Championship Manager 01/02, refeito com tecnologia atual.**

Mesmo visual, mesma velocidade e mesma fluidez, com a base de dados da temporada 2025/26.

![Rust](https://img.shields.io/badge/Rust-core-B7410E?logo=rust&logoColor=white)
![Tauri](https://img.shields.io/badge/Tauri-2-24C8DB?logo=tauri&logoColor=white)
![React](https://img.shields.io/badge/React-19-61DAFB?logo=react&logoColor=black)
![TypeScript](https://img.shields.io/badge/TypeScript-5A2A99?logo=typescript&logoColor=white)
![SQLite](https://img.shields.io/badge/SQLite-003B57?logo=sqlite&logoColor=white)
![Status](https://img.shields.io/badge/status-Fase%203%20·%20jogável-ffff40)

**[Site do jogo](https://victorb999.github.io/NextCm/)** · **[Baixar o beta](https://github.com/Victorb999/NextCm/releases)** · base de dados do **[Update Coalizão](https://www.coalizaocm.com.br/)**

</div>

---

## Sobre

O NextCM recria o Championship Manager 01/02, com o tema Coalizão do patch CLZ. O visual segue o CM: coluna lateral, cabeçalhos com as cores do clube, abas escuras, botões roxos, menus e diálogos verdes. Os cantos são levemente arredondados e as fontes são Inter e JetBrains Mono. A informação vem antes do estilo: não é um dashboard.

O mundo do jogo vem dos arquivos `.dat` do CM 01/02 com o CLZ Leagues Patch (DB 25-26): mais de 144 mil pessoas, 11 mil clubes e 400 competições, convertidos para um SQLite. As regras ficam num núcleo em Rust e são determinísticas: a mesma seed sempre gera a mesma temporada.

## O que já funciona

- **Novo jogo:** escolha os campeonatos jogáveis, os de fundo (só resultados) ou os fora do jogo, e a data de início (Europa 26/27 ou Brasil 2026).
- **Mundo:** Brasil (Séries A a D, Copa do Brasil, estaduais), Inglaterra, Espanha, Itália, Alemanha, França, Portugal, Holanda, Argentina, Arábia Saudita, Libertadores, Sul-Americana, Liga dos Campeões e Liga Europa.
- **Seu clube:** dia de jogo com partida ao vivo, relato e notas; táticas arrastando jogadores no campo; mercado do treinador; olheiros; elenco com reservas, lesões e moral; diretoria, federação e imprensa.
- **Mercado e fim de temporada:** a IA compra, vende e empresta nas janelas reais; há subidas e descidas, contratos e categorias de base.
- **Enciclopédia:** busca de jogadores e staff, perfil com atributos de 1 a 20 (conversão lida do próprio `cm0102.exe`), clubes, competições e nações.
- **Personalização:** moeda, salários, resolução, fontes, tela cheia e imagem de fundo.

## Como rodar

### Pré-requisitos
- [Rust](https://rustup.rs), com o linker do MSVC (Visual Studio Build Tools) no Windows
- [Node.js](https://nodejs.org) 20+
- Python 3
- Os arquivos `.dat` do CLZ Leagues Patch (DB 25-26). Eles não vêm no repositório.

### 1. Gerar o mundo
Copie os `.dat` para `data/raw/clz-25-26/` e rode:

```bash
python scripts/extract.py
python scripts/validate.py
```

O primeiro gera `data/world.sqlite`; o segundo confere o resultado.

### 2. Abrir o jogo

```bash
cd game
npm install
npm run tauri dev
```

> **Windows:** rode o `cargo` e o `tauri` pelo PowerShell. O `link` do Git Bash atrapalha o linker do MSVC.

### Jogar no navegador (desenvolvimento)
Sem abrir o app desktop, use `powershell -File scripts/web.ps1`, que sobe a ponte de dev (porta 1421) e o Vite (porta 5173). Para fazer na mão:

```bash
cargo run -p nextcm-core --example dev_bridge
npm --prefix game run dev
```

### Testes e simulação

```powershell
powershell -File scripts/check.ps1
cargo run -p nextcm-core --release --bin sim -- 7568 epoca 1 20
```

O `check.ps1` roda formatação, clippy, testes, tsc e oxlint. O `sim` simula 20 temporadas da Série A e mostra classificação, gols por jogo, vitórias em casa, cartões, substituições e lesões. É assim que o motor é calibrado.

## Arquitetura

```
MeuCM/
├─ core/            # nextcm-core (Rust): dados, calendário, motor de partida, táticas, save
│  ├─ src/live.rs           # motor de partida por lances (relato, cartões, substituições)
│  ├─ src/bin/sim.rs        # CLI: simula temporadas inteiras sem interface
│  └─ examples/dev_bridge.rs  # ponte HTTP para abrir a interface no navegador
├─ game/            # interface React + Vite + Tailwind
│  └─ src-tauri/    # app desktop Tauri 2 (comandos que chamam o core)
├─ scripts/         # extrator Python dos .dat → data/world.sqlite
└─ ROADMAP.md       # plano, diretrizes e marcos (detalhes em docs/roadmap/)
```

| Camada | Tecnologia | Papel |
|---|---|---|
| Regras do jogo | **Rust** (`nextcm-core`) | Simulação, motor de partida com seed, escolha do time, save. Testável com `cargo test` e pela CLI, sem a interface. |
| Desktop | **Tauri 2** | Expõe o core para a interface. Os tipos TypeScript são gerados das structs Rust (`ts-rs`). |
| Interface | **React + TypeScript + Tailwind** | Só mostra dados e envia comandos. Nenhuma regra de jogo fica no front. |
| Dados | **SQLite** | `world.sqlite` (o mundo) e um SQLite por save. |
| Extração | **Python** | Lê os `.dat` do CM 01/02 uma vez por patch. |

## Roadmap

As fases 1 e 2 estão prontas. O marco 3 (o jogo jogável) está concluído até o 3.17. Faltam o 3.18 (seleções), o 3.19 (testes e ajustes) e o 3.20 (editor de jogos salvos).

O plano completo está no [ROADMAP.md](ROADMAP.md). O detalhe de cada marco (decisões, regras e números) fica em [docs/roadmap/](docs/roadmap/), um arquivo por marco.

## Aviso

O NextCM é um **projeto de fã, sem fins lucrativos**, sem ligação com a Sports Interactive, a Eidos/Square Enix ou os autores do patch CLZ. *Championship Manager* é marca dos seus respectivos donos.

**Nenhum dado do jogo original ou do patch é distribuído aqui.** Os `.dat`, o `world.sqlite` e os saves ficam fora do Git (ver `.gitignore`). Para jogar, é preciso ter os arquivos originais.

---

<div align="center">

Feito com ⚽ e saudade das noites em claro no CM 01/02.

</div>

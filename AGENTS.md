# NextCM — guia para agentes

Remake do Championship Manager 01/02 (tema Coalizão do patch CLZ) com a base de dados 2025/26.
Core em Rust, desktop em Tauri 2, interface em React + TypeScript + Tailwind, dados em SQLite.

- **Língua:** responder e escrever docs em português do Brasil. A UI e os textos do jogo (notícias,
  mensagens, erros, nomes de competições e nações) também são em português do Brasil ("Táticas",
  "gol", "time", "elenco", "temporada", "rodada", "Diretoria", "Salvar"). As siglas das posições
  (GR, D, M, A...) continuam as do CM, porque são chaves no core e nos saves. O tom e os termos
  (time, elenco, torcedores, "tem que", "você", aspas "...") estão em `docs/glossario.md`: siga-o
  em todo texto novo.
- **Visual:** tem de parecer o CM 01/02 (coluna lateral, faixas com as cores do clube, abas escuras,
  botões roxos, diálogos e menus verdes). Sem animações, cards ou espaçamento de dashboard.
  Cantos levemente arredondados são permitidos (toque moderno); a densidade continua a do CM.
  Os prints que o utilizador mandar são a referência.
- **Plano e marcos:** `ROADMAP.md` (diretrizes, arquitetura, a tabela dos marcos e um índice). O detalhe
  de cada marco (regras, números, decisões) está em `docs/roadmap/3.xx-*.md`, um ficheiro por marco: abra só
  o que interessa. Detalhe novo vai para o ficheiro do marco (ou um novo, ligado no índice do ROADMAP).

## Mapa

| Onde | O quê |
|---|---|
| `core/src/game.rs` (~2000 linhas) | `Game`: save SQLite, dia a dia, dia de jogo (`advance_day` → `live_*` → `live_finish`), notícias, testes de integração no fim |
| `core/src/live.rs` (~1450) | Match Engine v2 por lances, relato, notas, substituições, `LiveView` da tela da partida |
| `core/src/engine.rs` | Força das equipas, golos esperados (base do v2) e penáltis |
| `core/src/regulation.rs`, `core/regulations/*.json` | Regulamentos das competições vivas: fases, participantes, datas por semana ISO (`w14` = fim de semana, `m15` = quarta), subidas e descidas |
| `core/src/game/competitions.rs` | Sorteios, calendários por fase, eliminatórias, passagem de fase, campeões, vistas da Classificação |
| `core/src/game/new_game.rs`, `game/src/pages/NewGamePage.tsx`, `pages/newgame/` | Novo Jogo em 2 passos (FM08): ficha do clube (`club_preview`), previsão dos media, experiência passada, clube do coração, primeiras mensagens e o assistente ao começar |
| `core/src/game/season.rs` | Fim de época (20/12) e nova época (1/1), contratos, reformas, evolução do CA, juniores |
| `core/src/game/regen.rs` | Jogadores criados pelo jogo (juniores e plantéis dos clubes pequenos) |
| `core/src/game/awards.rs` | Prémios individuais: do mês, da época de cada liga (também as de fundo), Bola de Ouro, reputação, Historial e Currículo |
| `core/src/game/retirement.rs` | Reformas (motivos, anúncio a meio da época, staff ou fora do futebol), o regen de cada reformado, safras e a formação das nações |
| `core/src/finance.rs`, `core/src/game/finances.rs`, `core/economy.json` | Valor de mercado, salário pedido, receitas de referência (reais ou pela curva), receitas e despesas de cada clube (livro de contas) |
| `core/src/game/fair_play.rs` | Fair-play financeiro (avisos e proibição de contratar) e o relatório da economia para a CLI |
| `core/src/game/market.rs` | Mercado da IA nas janelas: compras, livres, empréstimos, dispensas, histórico `transfers` |
| `core/src/game/deals.rs` | Mercado do treinador: propostas (`offers`), respostas, contratos, renovações, lista de transferências |
| `core/src/game/unhappy.rs`, `squad_moods.rs` | Insatisfação (motivos, moral) e pedidos para sair, no elenco do treinador e nos clubes da IA das ligas vivas; `squad_moods` tem os motivos do treinador, auxiliar, cidade, papel, salário, posição, disciplina, harmonia |
| `core/src/game/rumours.rs`, `press_moods.rs` | Especulações da imprensa (aba Contratos e Imprensa) e os motivos de insatisfação ligados a elas: substituto (mensagem Desmentir/Confirmar), contratou outro, confiança, apoio, vendas, "a imprensa interpretou mal" |
| `core/src/game/blocked_move.rs` | O jogador que o clube não deixou sair: recusada uma proposta a sério, pode ficar insatisfeito e pedir para sair (treinador e IA) |
| `core/src/game/scouting.rs` | Conhecimento dos jogadores (atributos tapados), Observar Jogador, relatórios dos olheiros, orçamento limitado |
| `core/src/game/scout_tasks.rs` | Tarefas dos olheiros (Designar Olheiro) e as listas das abas Olheiro #1–#7 |
| `core/src/game/discipline.rs` | Disciplinar Jogador, elogiar e criticar na imprensa (`player_log`) |
| `core/src/game/bonds.rs`, `core/src/coach_style.rs` | O técnico: jogadores-modelo, favoritos que nascem no jogo e o estilo (formação, passe, marcação) |
| `core/src/game/jobs.rs` | Empregos: treinadores da IA e despedimentos, lugares vagos, candidaturas, mudar de clube, desemprego |
| `core/src/game/manager_contract.rs` | Contrato do treinador: proposta de renovação 4 meses antes do fim (`offers.kind = 'renewal'`), negociação (`ask_renewal`, até duas contrapropostas), saída no fim; técnicos da IA renovam ou saem no fim do contrato |
| `core/src/game/reserves.rs` | Equipa de reservas: despromover e promover |
| `core/src/game/reserve_matches.rs`, `reserve_report.rs` | Jogos das reservas e o onze do adjunto (ritmo, banco); o relatório mensal de quem sobe e quem desce |
| `core/src/game/competition_stats.rs` | Golos esperados: a aba Estatísticas da competição e os últimos jogos na Análise |
| `core/src/game/match_reports.rs`, `game/src/components/match/MatchHistory.tsx` | A partida jogada como no CM (Visão Geral, Estatísticas, Zonas, Relatório, Dados, Classificações): o `LiveView` final comprimido em `match_reports` (save 74); as reservas só com escalações e gols |
| `core/src/game/friendlies.rs` | Amigáveis de clubes (competição 72): marcar (casa, fora, excursão), cancelar, convites; jogos em `friendly_apps` |
| `core/src/game/internationals.rs` | Selecções: época internacional (1/8, ciclo de 4 anos), sorteios das fases finais, convocatórias (`call_ups`), "Int", internacionalizações |
| `core/src/game/staff_hire.rs` | Contratar e despedir staff: proposta (`offers.kind = 'staff'`), resposta, multa ao clube, máximo por função, o substituto da IA |
| `core/src/game/staff_reports.rs` | Relatórios do médico e do preparador físico sobre um jogador do plantel |
| `core/src/game/contracts.rs` | Propostas de contrato com resposta do jogador, contraproposta, confirmação e pré-contratos |
| `core/src/game/board.rs` | Direção: expectativa, confiança, avisos e despedimento, orçamentos, Confiança da Direcção e adeptos |
| `core/src/game/fans.rs` | Confiança da torcida por assunto: porta-vozes, ídolos, chegadas e saídas (`fan_moves`), o peso mensal na Diretoria e na moral |
| `core/src/game/board_meeting.rs` | Reunião com a Direcção: estádio, camadas jovens, fundos, mais tempo |
| `core/src/game/league_meeting.rs` | Reunião com a Federação: queixas sobre a arbitragem, adiamento de jogos |
| `core/src/tactics.rs` | Formações, escolha automática, `Selection` do treinador, `tactics_from_selection` |
| `core/src/tactic_file.rs` | Gravar/Carregar Táctica (JSON na pasta `tactics`, ao lado dos saves) |
| `core/src/squad.rs` | Condição, moral, lesões e castigos entre jogos |
| `core/src/personality.rs` | Personalidade: as contas dos atributos ocultos (Versatilidade, Adaptabilidade, Desportivismo, Temperamento, Ambição, Lealdade) |
| `core/src/game/city.rs` | A atracção da cidade do clube (por país e língua) e a mudança vista pelo jogador (`player_move`: descer, jogar, cidade) |
| `core/src/session.rs` | O que o app tem aberto; usado igual pelo Tauri e pela ponte de dev |
| `core/src/bin/sim.rs` | CLI que joga épocas sem UI (calibração) |
| `core/examples/dev_bridge.rs` | Ponte HTTP `POST /invoke/<cmd>` para abrir a UI no navegador |
| `game/src-tauri/src/lib.rs` | Comandos Tauri (cada um delega para `Session`) |
| `game/src/components/MatchDay.tsx`, `components/match/` | Dia de jogo (`MatchDay`) e a partida ao vivo: `LiveScreen` (relógio, relato, sons), `Panorama`, `MatchPanes` (as outras abas), `ScoreBand`, `DayList` e os utilitários em `lines.ts` |
| `game/src/pages/ClubPage.tsx`, `pages/club/` | Página do clube; a grelha do plantel (`SquadGrid`), a Informação Geral (`ClubInfo`) e as listas do plantel (`squadView.ts`) |
| `game/src/components/TacticsBoard.tsx`, `game/src/tactics.ts` | Lista e campo das Tácticas (tela normal e a meio do jogo) |
| `game/src/bindings/` | Tipos TS **gerados** pelo ts-rs a partir das structs Rust: não editar à mão |
| `scripts/` | Extrator Python dos `.dat` → `data/world.sqlite` |

## Comandos

```powershell
powershell -File scripts/check.ps1          # tudo: fmt, clippy, testes do core, tsc, oxlint
powershell -File scripts/check.ps1 -Quick   # sem os testes do core
cargo test -p nextcm-core --release          # testes (também regenera game/src/bindings)
cargo run -p nextcm-core --release --bin sim -- 7568 epoca 1 20   # 20 épocas: médias de golos, cartões...
npm --prefix game run check                  # só o front: tsc + oxlint + prettier --check
npm --prefix game run format                 # formata o front (Prettier)
powershell -File scripts/web.ps1             # jogar no navegador: ponte (1421) + Vite (5173), Ctrl+C fecha
```

Antes de dar uma tarefa por acabada, corra `scripts/check.ps1`.

## Regras

- **Nenhuma regra de jogo no front.** O React só mostra e envia comandos; validações e números ficam no core.
- **Determinismo:** todo o acaso usa `ChaCha8Rng` com a seed do jogo (`engine::match_rng`). Mesma seed =
  mesmo resultado. Coisas só visuais (relato, estatísticas de enchimento) usam um RNG à parte e nunca
  mudam o resultado. No app (`Session`), cada dia de jogo mistura um sorteio novo na seed das partidas
  (`Game::match_seed`, `set_fresh_draws`): recarregar o save dá outra partida. A CLI e os testes não ligam
  isso e continuam reproduzíveis. Depois de mexer no motor, confira na CLI `sim` que as médias continuam
  (~2,6 golos por jogo, ~48% vitórias em casa).
- **Comando novo** = método em `Game` → `Session` → `game/src-tauri/src/lib.rs` (macro `session_command!`,
  e registar em `generate_handler!`) → `core/examples/dev_bridge.rs` → `game/src/api.ts`.
- **Save:** mudar tabelas exige subir `SAVE_VERSION` em `game.rs` e migrar os saves antigos em `Game::load`.
- Comentários e mensagens de erro em português, curtos, no estilo do código à volta.

## Armadilhas

- **Windows:** corra `cargo` pelo PowerShell. No Git Bash, o `link` do Git atrapalha o linker do MSVC.
- Os tipos em `game/src/bindings/` só se atualizam com `cargo test`: corra-o antes do `tsc` depois de
  mudar structs com `#[ts(export)]`.
- Com a ponte de dev a correr, `dev_bridge.exe` fica bloqueado: pare a ponte antes de a recompilar.
- O jogo aberto vive na memória da ponte: reiniciá-la perde-o (crie outro).
- `oxlint` com `--deny-warnings`: o `react/only-export-components` obriga a separar componentes (`.tsx`)
  de funções e hooks partilhados (`.ts`).

## Ver no navegador

`.claude/launch.json` tem `dev-bridge` (porta 1421) e `game-web` (Vite, 5173). Com o `web.ps1` do utilizador
aberto (as portas ocupadas e o `dev_bridge.exe` bloqueado), use `dev-bridge-alt` (porta 1431, compilado em
`target-alt`) e `game-web-alt` (5183, `NEXTCM_BRIDGE=1431`): não tocam no jogo dele. Para chegar depressa a
um dia de jogo, crie o jogo pela ponte a partir da página:

```js
const post = (c, a) => fetch('/invoke/' + c, { method: 'POST', body: JSON.stringify(a ?? {}) }).then(r => r.json())
let info = await post('new_game', { game: { saveName: 'teste ' + Date.now(), firstName: 'A', lastName: 'B', birthDate: null, nationId: null, clubId: 7568 } })
while (!info.live) info = await post('continue_game')   // pára no dia do jogo do Palmeiras
location.reload()                                        // e o Continuar Jogo abre a partida
```

## Commits

Só quando o utilizador pedir. Na `main`, mensagens em português no formato dos anteriores
(`Fase 3, marco 3.x: <título>` e um resumo do que mudou).

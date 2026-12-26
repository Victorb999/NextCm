//! Um jogo em curso (Fase 3): o save é uma cópia do `world.sqlite` com as tabelas
//! `game`, `news`, `fixtures`, `player_state`, `selection` e `selection_players`. O estado
//! que muda dia a dia fica em memória e só vai para o arquivo em [`Game::save`].
//!
//! Num dia com jogo do treinador (e com `watch` ligado, como no app), [`Game::advance_day`]
//! pára antes de o jogar: os outros jogos do dia já estão decididos, e o do treinador corre
//! aos bocados pela tela da partida (`live_*`) até [`Game::live_finish`] fechar o dia.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use rand_chacha::ChaCha8Rng;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::engine;

mod awards;
mod blocked_move;
mod board;
mod board_meeting;
mod bonds;
mod career_marks;
mod celebrations;
mod city;
mod clashes;
mod clinch;
mod club_moves;
mod club_records;
mod club_reputation;
mod coach_history;
mod competition_records;
mod competition_stats;
mod competitions;
mod contract_extras;
mod contracts;
mod cup_tied;
pub(crate) mod deals;
mod discipline;
mod fair_play;
mod fans;
mod finances;
mod friendlies;
mod game_details;
mod holiday;
mod honours;
mod hosts;
mod internationals;
mod jobs;
mod league_draw;
mod league_meeting;
mod leagues;
mod lineup_check;
mod manager_career;
mod manager_contract;
mod manager_profile;
mod manager_table;
mod market;
mod market_view;
mod match_analysis;
mod match_reports;
mod negotiation;
mod new_game;
mod news_archive;
mod news_links;
mod news_subs;
mod numbers;
mod offer_comments;
mod open_contracts;
mod personal_info;
mod player_record;
mod player_setup;
mod press;
mod press_moods;
mod press_topics;
mod regen;
mod reserve_matches;
mod reserve_report;
mod reserves;
mod result_press;
mod retirement;
mod rules;
mod rumours;
mod scout_card;
mod scout_reports;
mod scout_tasks;
mod scouting;
mod season;
mod season_reputation;
mod season_review;
mod shortlist;
mod squad_moods;
mod squad_view;
mod staff_fill;
mod staff_hire;
mod staff_reports;
mod start_loans;
mod status_bar;
mod team_talk;
mod training;
pub(crate) mod unhappy;
mod world_news;
use crate::league::{self, Fixture, Match, StandingRow};
use crate::live::{Decider, LiveMatch, LiveView, Occasion, TeamStats};
use crate::person::ClubRef;
use crate::regulation::{self, SeasonKind};
use crate::search::fold;
use crate::squad::{Event, PlayerState, PlayerStatus, Squads};
use crate::tactics::{ClubTactics, Instructions, Mentality, Passing, PlayerOrder, PlayerOrders, Selection, SquadState, Tackling, Takers};
use crate::{Error, Result, World, date};
pub use awards::AwardLine;
pub use board::{BoardConfidence, BoardView};
pub(crate) use board::{SEASON_FUNDS, SHIFT_WEEKS, max_wage_for};
pub use board_meeting::BoardRequest;
pub use club_moves::{ClubMoves, MoveRow};
pub use club_records::ClubRecords;
pub use coach_history::CoachSpell;
pub use competition_records::{RecordCategory, RecordEntry};
pub use competition_stats::{CompetitionStats, PlayerStatRow, RecentXg, TeamStatRow};
pub use competitions::{GroupTable, KoRoundView, StageView, TieView};
pub use contract_extras::ContractExtras;
pub(crate) use contract_extras::extras_of;
pub use deals::{ContractReply, ContractTerms, ExchangeCandidate, OfferAction, OfferView, RoleOption, SquadRoleView, TransferView};
pub use discipline::DisciplineOptions;
pub use fans::FanTopic;
pub use friendlies::{FriendlyClub, FriendlyDay, FriendlyGame, FriendlyInvite, TourNation};
pub use game_details::GameDetails;
pub use holiday::{HolidayGame, HolidayPlan, HolidaySales, HolidayView};
pub use honours::{HonourAward, HonourRow, HonoursBoard};
pub use jobs::{JobNation, JobRow, JobsView};
pub use leagues::{LeagueChoice, LeagueMode, LeagueNation, league_nations};
pub use lineup_check::LineupCheck;
pub use manager_career::{CareerClub, ManagerStats};
pub use manager_profile::{ManagerProfile, NationKnowledge};
pub use manager_table::{ManagerRow, ManagersTable};
pub use market::TransferItem;
pub use market_view::WorldTransfers;
pub use match_analysis::{KeyMan, MatchAnalysis, MatchReview, Milestone};
pub(crate) use negotiation::MAX_SELL_ON;
pub use negotiation::{DealTerms, LoanTerms};
pub use new_game::{ClubPreview, club_preview};
pub use news_links::{NewsCard, NewsLink};
pub use news_subs::{NewsSubRow, NewsSubs};
pub use numbers::{NumberAssign, NumberEntry, SquadNumbers};
pub use personal_info::PersonalInfo;
pub use player_record::MatchSheet;
pub use press::{PressQuestion, PressView};
pub use reserve_matches::{ReserveLineup, ReserveSpot};
pub use rules::RuleSection;
pub use scout_card::ScoutCard;
pub use scout_tasks::{ScoutFind, ScoutList};
pub use season::DivisionStats;
pub(crate) use season::age_on;
pub use squad_view::{SquadAttributes, SquadMore};
pub use staff_hire::{StaffHireView, StaffJobOption};
pub use staff_reports::ReportStaff;
pub use status_bar::StatusBar;
pub use team_talk::{TalkLine, TalkOption, TalkReaction, TalkView};
pub use training::{AreaStrength, CoachAreas, TrainingPlan, TrainingView};

/// Versão do formato do save; saves de outra versão são recusados até haver migração.
/// 2: tabela `fixtures` (marco 3.2). 3: estado dos jogadores e a escolha da equipa (3.3).
/// 4: posições livres no campo (`selection_players.x/y`) e titulares na ordem do CM.
/// 5: setas de movimento (`selection_players.run_x/run_y`).
/// 6: jogos na época (`player_state.apps`) e reformados (`retired`), marco 3.5.
/// 7: fases, grupos, eliminatórias e penáltis em `fixtures`; cartões por competição (3.6).
/// 8: livro de contas dos clubes (`finances`), marco 3.8.
/// 9: transferências (`transfers`) e empréstimos (`loans`), marco 3.8.
/// 10: propostas (`offers`), lista de transferências, negociações, funções no clube e
/// `news.offer_id` (3.8).
/// 11: direção do clube do treinador (`board`), marco 3.8.
/// 12: número preferido de cada jogador (`players.preferred_number`) e `news.link`.
/// 13: insatisfação (`unhappy`), jogos seguidos sem jogar (`player_state.missed`) e
/// listados a pedido (`transfer_list.requested`).
/// 14: conhecimento dos jogadores observados (`knowledge`) e olheiros em missão (`scouting`).
/// 15: tarefas dos olheiros (`scout_tasks`) e os jogadores que encontraram (`scout_finds`).
/// 16: satisfação dos adeptos (`board.fans`), marco 3.11.
/// 17: pedidos à direção (`board_requests`, `board.grace_until`, `board.youth_level`) e obras
/// no estádio (`stadium_works`).
/// 18: motivos de queixa à Liga (`league_issues`).
/// 19: o que aconteceu a cada jogador e o que o treinador lhe fez (`player_log`), marco 3.12.
/// 20: propostas de contrato com resposta e pré-contratos (`contract_talks`).
/// 21: equipa de reservas (`player_state.reserve`), marco 3.12.
/// 22: empregos: confiança dos clubes da IA (`ai_boards`), lugares vagos (`vacancies`) e a
/// reputação do treinador (`manager_info`).
/// 23: Lista Preferencial (`shortlist`).
/// 24: condições das propostas (`offers.months`... `option_fee`), empréstimos com parte do
/// salário e opção de compra (`loans`), pagamentos a prazo (`payments`), cláusulas (`sell_on`,
/// `apps_bonus`), batedores e organizador (`selection`) e instruções individuais (`player_orders`).
/// 25: mais condições nas propostas (`offers.apps_needed`, `public`, `exchange`).
/// 26: conferências de imprensa (`press`), marco 3.12.
/// 27: os jogos de cada jogador (`player_matches`), alcunhas (`nicknames`) e notas do
/// treinador (`notes`), marco 3.13.
/// 28: o capitão (`selection.captain`), marco 3.13.
/// 29: os clubes do treinador (`manager_history`), para o Currículo.
/// 30: as ligas escolhidas ao começar (`league_modes`: jogável, de fundo ou fora).
/// 33: o treino (`training_programs`, `training_players`), marco 3.17.
/// 34: os prémios e cláusulas dos contratos (`contract_talks.extras`, `contract_extras`) e os
/// minutos e cartões de cada jogo (`player_matches`), para a ficha da partida.
/// 45: os convocados das selecções (`call_ups`), marco 3.18.
/// 46: os amigáveis internacionais (competição 458) e os jogos pelas selecções (`intl_apps`).
/// 47: os anfitriões das fases finais (`hosts`) e a ficha da partida dos jogos de selecções.
/// 48: as instalações de treino (`clubs.training`) e o aquecimento do relvado
/// (`stadiums.undersoil_heating`), do banco.
/// 49: as instruções individuais são da posição na táctica (`player_orders.slot`).
/// 50: o telhado, o estádio próprio, o dia do jogo e a assistência dos clubes, do banco.
/// 59: o valor depois de N internacionalizações (`offers.caps_bonus`, `caps_bonus`), marco 4.0.
/// 60: os amigáveis de clubes (competição 72, `friendly_apps`, `friendly_invites`), marco 4.0.
/// 61: o CA no relatório mensal das reservas (`reserve_report_ca`), marco 4.1.
/// 62: os golos esperados de cada jogo (`player_matches.xg`, `friendly_apps.xg`, `intl_apps.xg`), marco 4.3.
/// 70: contratar staff (`staff_talks`, `staff_refills`), 4.0 item 24.
/// 71: os favoritos e detestados de cada clube (`club_preferences`, do `club.dat`), editor.
/// 72: a opção do ritmo nas reservas (`game.reserve_rhythm`), marco 4.1.
/// 74: as partidas jogadas guardadas para a ficha como a do CM (`match_reports`).
/// 75: a reputação do treinador no começo da temporada (`manager_info.season_rep`), para o resumo.
/// 76: o relatório completo do olheiro (`scout_cards`), na aba Relatórios do perfil.
/// 77: a prorrogação nos mata-matas (`fixtures.extra_time`).
/// 78: a reputação de partida dos clubes (`clubs.base_reputation`); a de hoje muda no fim da temporada.
/// 81: o PA dos juniores já criados sorteado de novo com a conta do 4.0 (`Game::rebalance_youth`).
/// 84: os cartões dos preparadores sobre o elenco (`staff_reports`), na aba Relatórios.
/// 85: a folha a mais dada no editor (`board.wage_extra`), sem sair dos fundos.
/// 86: os jogos seguidos fora da melhor posição (`player_state.offbest`), insatisfação.
/// 87: as competições das sub-21 (459–461), 4.0 item 29.
/// 88: os jogos seguidos fora de posição (`player_state.outpos`), insatisfação.
/// 89: o índice dos jogos de cada clube (`player_matches_club`).
/// 90: o tempo de jogo (`game.play_seconds`), nas Informações do Jogo (5.0, item 4).
/// 91: o que a torcida achou das chegadas e saídas (`fan_moves`), 5.0 item 9.
/// 92: os jogadores-modelo dos técnicos (`player_models`), do banco.
/// 96: os códigos das pessoas que cada notícia cita (`news.people`).
/// 97: o clube conhece por um ano quem saiu do elenco (`knowledge`); saídas por fim de contrato em
/// `transfers`; o orçamento conta a TV da liga.
pub const SAVE_VERSION: i32 = 97;

/// Save 49: cada instrução individual passa do jogador para a posição dele no onze (quem não
/// estava no onze perde-as) e a coluna `person_id` passa a `slot`.
const ORDERS_BY_SLOT: &str = "
UPDATE player_orders SET person_id = COALESCE((SELECT sp.slot FROM selection_players sp WHERE sp.club_id = player_orders.club_id
                                               AND sp.person_id = player_orders.person_id AND sp.slot BETWEEN 0 AND 10), -person_id - 1000);
DELETE FROM player_orders WHERE person_id < 0;
ALTER TABLE player_orders RENAME COLUMN person_id TO slot;
";

/// As três partes do dia, como no CM (MNH, TAR, NTE): de manhã o mercado e o calendário, à
/// tarde os jogos do fim de semana, à noite os jogos da semana, as respostas e o treino.
pub const MORNING: i32 = 0;
pub const AFTERNOON: i32 = 1;
pub const NIGHT: i32 = 2;
/// As horas dos jogos do CM: os da tarde e os da noite.
pub(crate) const AFTERNOON_KICKOFF: &str = "15:00";
pub(crate) const NIGHT_KICKOFF: &str = "20:45";
/// A parte do dia do jogo e a de cada notícia (save 44; os saves antigos ficam à noite).
const DAY_PARTS_SCHEMA: &str = "ALTER TABLE game ADD COLUMN part INTEGER NOT NULL DEFAULT 2;
ALTER TABLE news ADD COLUMN part INTEGER NOT NULL DEFAULT 0;";

/// Os jogadores de enchimento (save 32): criados para completar os plantéis dos clubes
/// pequenos, só jogam pelo clube deles (sem mercado, contratos nem olheiros), como os do CM.
const GHOSTS_SCHEMA: &str = "CREATE TABLE ghosts (person_id INTEGER PRIMARY KEY);";

/// O Historial do jogador: mais números por jogo, lesões, suspensões e títulos (save 31).
const HISTORY_SCHEMA: &str = "
ALTER TABLE player_matches ADD COLUMN sub INTEGER NOT NULL DEFAULT 0;
ALTER TABLE player_matches ADD COLUMN mom INTEGER NOT NULL DEFAULT 0;
ALTER TABLE player_matches ADD COLUMN passes INTEGER NOT NULL DEFAULT 0;
ALTER TABLE player_matches ADD COLUMN passes_ok INTEGER NOT NULL DEFAULT 0;
ALTER TABLE player_matches ADD COLUMN tackles INTEGER NOT NULL DEFAULT 0;
ALTER TABLE player_matches ADD COLUMN dribbles INTEGER NOT NULL DEFAULT 0;
ALTER TABLE player_matches ADD COLUMN shots INTEGER NOT NULL DEFAULT 0;
ALTER TABLE player_matches ADD COLUMN on_target INTEGER NOT NULL DEFAULT 0;
CREATE TABLE injury_log (person_id INTEGER NOT NULL, date TEXT NOT NULL, injury TEXT NOT NULL, kind TEXT NOT NULL, days INTEGER NOT NULL);
CREATE INDEX injury_log_person ON injury_log (person_id);
CREATE TABLE suspension_log (person_id INTEGER NOT NULL, date TEXT NOT NULL, competition INTEGER NOT NULL, games INTEGER NOT NULL,
                             red INTEGER NOT NULL);
CREATE INDEX suspension_log_person ON suspension_log (person_id);
CREATE TABLE player_honours (person_id INTEGER NOT NULL, date TEXT NOT NULL, club INTEGER NOT NULL, competition INTEGER NOT NULL,
                             kind TEXT NOT NULL);
CREATE INDEX player_honours_person ON player_honours (person_id);
";

/// As ligas escolhidas (save 30).
const LEAGUES_SCHEMA: &str = "CREATE TABLE league_modes (nation_id INTEGER PRIMARY KEY, mode TEXT NOT NULL);";

/// O currículo do treinador (save 29).
const CAREER_SCHEMA: &str =
    "CREATE TABLE manager_history (id INTEGER PRIMARY KEY, club_id INTEGER NOT NULL, joined TEXT NOT NULL, left TEXT);";

/// O capitão (save 28).
const CAPTAIN_SCHEMA: &str = "ALTER TABLE selection ADD COLUMN captain INTEGER;";

/// Perfil e plantel (save 27).
const RECORD_SCHEMA: &str = "
CREATE TABLE player_matches (person_id INTEGER NOT NULL, fixture INTEGER NOT NULL, date TEXT NOT NULL, competition INTEGER NOT NULL,
                             club INTEGER NOT NULL, rating REAL NOT NULL, goals INTEGER NOT NULL, assists INTEGER NOT NULL);
CREATE INDEX player_matches_person ON player_matches (person_id, date);
CREATE TABLE nicknames (person_id INTEGER PRIMARY KEY, nickname TEXT NOT NULL);
CREATE TABLE notes (person_id INTEGER PRIMARY KEY, text TEXT NOT NULL);
";

/// Os jogos de um clube (save 89): o onze das reservas e os recordes procuravam em todos.
const PLAYER_MATCHES_CLUB_SCHEMA: &str = "CREATE INDEX IF NOT EXISTS player_matches_club ON player_matches (club, date);";

/// O tempo de jogo, em segundos com o jogo aberto (save 90).
const PLAY_TIME_SCHEMA: &str = "ALTER TABLE game ADD COLUMN play_seconds INTEGER NOT NULL DEFAULT 0;";

/// Conferências de imprensa (save 26).
const PRESS_SCHEMA: &str = "CREATE TABLE press (id INTEGER PRIMARY KEY, kind TEXT NOT NULL, fixture INTEGER NOT NULL, date TEXT NOT NULL,
                                                deadline TEXT NOT NULL, questions TEXT NOT NULL, status TEXT NOT NULL);";

/// Jogos do valor extra, proposta pública e troca (save 25).
const TERMS2_SCHEMA: &str = "
ALTER TABLE offers ADD COLUMN apps_needed INTEGER NOT NULL DEFAULT 10;
ALTER TABLE offers ADD COLUMN public INTEGER NOT NULL DEFAULT 0;
ALTER TABLE offers ADD COLUMN exchange INTEGER;
";

/// Condições dos negócios e instruções individuais (save 24).
const TERMS_SCHEMA: &str = "
ALTER TABLE offers ADD COLUMN months INTEGER NOT NULL DEFAULT 0;
ALTER TABLE offers ADD COLUMN sell_on INTEGER NOT NULL DEFAULT 0;
ALTER TABLE offers ADD COLUMN apps_bonus INTEGER NOT NULL DEFAULT 0;
ALTER TABLE offers ADD COLUMN rounds INTEGER NOT NULL DEFAULT 0;
ALTER TABLE offers ADD COLUMN loan_months INTEGER NOT NULL DEFAULT 0;
ALTER TABLE offers ADD COLUMN wage_share INTEGER NOT NULL DEFAULT 100;
ALTER TABLE offers ADD COLUMN monthly_fee INTEGER NOT NULL DEFAULT 0;
ALTER TABLE offers ADD COLUMN option_fee INTEGER NOT NULL DEFAULT 0;
ALTER TABLE loans ADD COLUMN wage_share INTEGER NOT NULL DEFAULT 100;
ALTER TABLE loans ADD COLUMN option_fee INTEGER NOT NULL DEFAULT 0;
CREATE TABLE payments (id INTEGER PRIMARY KEY, person_id INTEGER NOT NULL, payer INTEGER NOT NULL, payee INTEGER NOT NULL,
                       amount INTEGER NOT NULL, due TEXT NOT NULL);
CREATE TABLE sell_on (person_id INTEGER PRIMARY KEY, payer INTEGER NOT NULL, payee INTEGER NOT NULL, pct INTEGER NOT NULL);
CREATE TABLE apps_bonus (person_id INTEGER PRIMARY KEY, payer INTEGER NOT NULL, payee INTEGER NOT NULL, amount INTEGER NOT NULL,
                         apps_at INTEGER NOT NULL, needed INTEGER NOT NULL);
ALTER TABLE selection ADD COLUMN penalty_taker INTEGER;
ALTER TABLE selection ADD COLUMN free_kick_taker INTEGER;
ALTER TABLE selection ADD COLUMN corner_taker INTEGER;
ALTER TABLE selection ADD COLUMN playmaker INTEGER;
CREATE TABLE player_orders (club_id INTEGER NOT NULL, person_id INTEGER NOT NULL, orders TEXT NOT NULL, PRIMARY KEY (club_id, person_id));
";

/// Lista Preferencial (save 23).
const SHORTLIST_SCHEMA: &str = "CREATE TABLE shortlist (person_id INTEGER PRIMARY KEY, added TEXT NOT NULL);";

/// Empregos (save 22).
const JOBS_SCHEMA: &str = "
CREATE TABLE ai_boards (club_id INTEGER PRIMARY KEY, confidence INTEGER NOT NULL);
CREATE TABLE vacancies (club_id INTEGER PRIMARY KEY, since TEXT NOT NULL);
CREATE TABLE manager_info (id INTEGER PRIMARY KEY CHECK (id = 1), reputation INTEGER NOT NULL);
";

/// A escalação do último jogo de cada clube (save 38): o Último Jogo das Tácticas.
const LAST_LINEUP_SCHEMA: &str = "CREATE TABLE last_lineups (club_id INTEGER PRIMARY KEY, fixture INTEGER NOT NULL,
                                  opponent INTEGER NOT NULL, date TEXT NOT NULL, selection TEXT NOT NULL);";

/// "Definição Atributos" do Novo Jogo (save 37): 1 = os atributos de quem o clube não conhece ficam tapados.
const MASKING_SCHEMA: &str = "ALTER TABLE game ADD COLUMN masking INTEGER NOT NULL DEFAULT 1;";

/// Provocações na conferência antes do jogo (save 36): o adversário vem mais motivado.
const PROVOKE_SCHEMA: &str = "ALTER TABLE press ADD COLUMN provoked INTEGER NOT NULL DEFAULT 0;";

/// Qualificações do treinador (save 35): 0 Nenhuma a 4 Licença Pro.
const LICENSE_SCHEMA: &str = "ALTER TABLE manager_info ADD COLUMN license INTEGER NOT NULL DEFAULT 0;";

/// A experiência passada do treinador (save 58): 0 Nenhuma a 4 Jogador internacional.
const EXPERIENCE_SCHEMA: &str = "ALTER TABLE manager_info ADD COLUMN experience INTEGER NOT NULL DEFAULT 0;";

/// O valor por internacionalizações nas propostas (save 59).
const CAPS_BONUS_SCHEMA: &str = "
ALTER TABLE offers ADD COLUMN caps_bonus INTEGER NOT NULL DEFAULT 0;
ALTER TABLE offers ADD COLUMN caps_needed INTEGER NOT NULL DEFAULT 5;
CREATE TABLE caps_bonus (person_id INTEGER PRIMARY KEY, payer INTEGER NOT NULL, payee INTEGER NOT NULL, amount INTEGER NOT NULL,
                         caps_at INTEGER NOT NULL, needed INTEGER NOT NULL);
";

/// Proposta não negociável e o prazo da decisão (save 83).
const OFFER_FLEX_SCHEMA: &str = "
ALTER TABLE offers ADD COLUMN firm INTEGER NOT NULL DEFAULT 0;
ALTER TABLE offers ADD COLUMN deadline INTEGER NOT NULL DEFAULT 0;
";

/// Reservas (save 21).
const RESERVES_SCHEMA: &str = "ALTER TABLE player_state ADD COLUMN reserve INTEGER NOT NULL DEFAULT 0;";

/// Contratos como no CM (save 20).
const CONTRACT_TALKS_SCHEMA: &str = "
CREATE TABLE contract_talks (person_id INTEGER PRIMARY KEY, offer_id INTEGER NOT NULL, deal_id INTEGER, role TEXT NOT NULL,
                             wage INTEGER NOT NULL, bonus INTEGER NOT NULL, years INTEGER NOT NULL,
                             precontract INTEGER NOT NULL DEFAULT 0, ends TEXT, rival INTEGER, rival_wage INTEGER);
";

/// Gestão do plantel (save 19).
const PLAYER_LOG_SCHEMA: &str = "
CREATE TABLE player_log (person_id INTEGER NOT NULL, kind TEXT NOT NULL, date TEXT NOT NULL);
CREATE INDEX player_log_person ON player_log (person_id);
";

/// Reunião com a Federação (save 18).
const LEAGUE_SCHEMA: &str = "
CREATE TABLE league_issues (fixture_id INTEGER PRIMARY KEY, date TEXT NOT NULL, competition_id INTEGER NOT NULL,
                            sent_off INTEGER, yellows INTEGER NOT NULL, used INTEGER NOT NULL DEFAULT 0);
";

/// Reunião com a direção (save 17).
const MEETING_SCHEMA: &str = "
ALTER TABLE board ADD COLUMN grace_until TEXT;
ALTER TABLE board ADD COLUMN youth_level INTEGER NOT NULL DEFAULT 0;
CREATE TABLE board_requests (kind TEXT PRIMARY KEY, last TEXT NOT NULL);
CREATE TABLE stadium_works (stadium_id INTEGER NOT NULL, seats INTEGER NOT NULL, done_on TEXT NOT NULL);
";

/// Adeptos (save 16).
const FANS_SCHEMA: &str = "ALTER TABLE board ADD COLUMN fans INTEGER NOT NULL DEFAULT 60;";

/// Economia do CM (save 43): a reserva dos fundos (o saldo menos ela) e o livro de contas por
/// mês (só o mês corrente e o anterior, para as colunas Este Mês e Último Mês).
const ECONOMY_SCHEMA: &str = "
ALTER TABLE board ADD COLUMN budget_reserve INTEGER NOT NULL DEFAULT 0;
CREATE TABLE finances_month (
    club_id INTEGER NOT NULL,
    month TEXT NOT NULL,
    category TEXT NOT NULL,
    amount INTEGER NOT NULL,
    PRIMARY KEY (club_id, month, category)
);
";

/// Tarefas dos olheiros (save 15).
const SCOUT_TASKS_SCHEMA: &str = "
CREATE TABLE scout_tasks (slot INTEGER PRIMARY KEY, scout_id INTEGER NOT NULL, kind TEXT NOT NULL, target INTEGER, started TEXT NOT NULL);
CREATE TABLE scout_finds (slot INTEGER NOT NULL, person_id INTEGER NOT NULL, found TEXT NOT NULL, stars INTEGER NOT NULL,
                          PRIMARY KEY (slot, person_id));
";

/// Olheiros (save 14).
const SCOUTING_SCHEMA: &str = "
CREATE TABLE knowledge (person_id INTEGER PRIMARY KEY, until TEXT NOT NULL);
CREATE TABLE scouting (person_id INTEGER PRIMARY KEY, ready_on TEXT NOT NULL, scout_id INTEGER);
";

/// Insatisfação dos jogadores e pedidos para sair (save 13).
const UNHAPPY_SCHEMA: &str = "
ALTER TABLE player_state ADD COLUMN missed INTEGER NOT NULL DEFAULT 0;
ALTER TABLE transfer_list ADD COLUMN requested INTEGER NOT NULL DEFAULT 0;
CREATE TABLE unhappy (person_id INTEGER NOT NULL, reason TEXT NOT NULL, since TEXT NOT NULL, PRIMARY KEY (person_id, reason));
";

/// O que aconteceu em cada motivo de insatisfação: o colega, o jogo (save 55).
const UNHAPPY_DETAIL_SCHEMA: &str = "ALTER TABLE unhappy ADD COLUMN detail TEXT;";

/// Números escolhidos pelo treinador (save 12).
const NUMBERS_SCHEMA: &str = "
ALTER TABLE players ADD COLUMN preferred_number INTEGER;
ALTER TABLE news ADD COLUMN link TEXT;
";

/// A direção do clube do treinador (save 11): uma linha só.
const BOARD_SCHEMA: &str = "
CREATE TABLE board (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    goal TEXT NOT NULL,
    target INTEGER NOT NULL,
    confidence INTEGER NOT NULL,
    transfer_budget INTEGER NOT NULL,
    wage_budget INTEGER NOT NULL,
    max_wage INTEGER NOT NULL,
    warning INTEGER NOT NULL,
    sacked INTEGER NOT NULL
);
";

/// Tabelas do mercado do treinador (save 10).
const DEALS_SCHEMA: &str = "
-- kind: transfer, loan. status: pending, countered, agreed, raised, done, rejected, withdrawn, collapsed
CREATE TABLE offers (
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL,
    person_id INTEGER NOT NULL,
    buyer INTEGER NOT NULL,
    seller INTEGER,
    fee INTEGER NOT NULL,
    asked INTEGER,
    status TEXT NOT NULL,
    answer_on TEXT,
    created TEXT NOT NULL
);
CREATE TABLE transfer_list (person_id INTEGER PRIMARY KEY, transfer INTEGER NOT NULL, loan INTEGER NOT NULL, asking INTEGER);
CREATE TABLE talks (person_id INTEGER PRIMARY KEY, tries INTEGER NOT NULL, blocked_until TEXT);
-- Função no clube combinada no contrato (`deals::SQUAD_ROLES`)
CREATE TABLE squad_roles (person_id INTEGER PRIMARY KEY, role TEXT NOT NULL);
";

/// Quantos dias "Continuar Jogo" avança no máximo quando não acontece nada (uma semana:
/// com 42, a pré-época passava de uma vez).
const MAX_IDLE_DAYS: i32 = 7;

/// Dia em que o jogo começa (o CM 01/02 começa a 1 de julho; patch 25-26).
const START_MONTH_DAY: &str = "07-01";

/// Cargo "Treinador" na tabela `jobs`.
const HEAD_COACH: i32 = 5;

const SCHEMA: &str = "
CREATE TABLE game (
    version INTEGER NOT NULL,
    name TEXT NOT NULL,
    date TEXT NOT NULL,
    seed INTEGER NOT NULL,
    manager_id INTEGER NOT NULL,
    club_id INTEGER NOT NULL,
    created TEXT NOT NULL,
    reserve_rhythm INTEGER NOT NULL DEFAULT 1
);
CREATE TABLE news (
    id INTEGER PRIMARY KEY,
    date TEXT NOT NULL,
    kind TEXT NOT NULL,
    title TEXT NOT NULL,
    body TEXT NOT NULL,
    read INTEGER NOT NULL DEFAULT 0,
    offer_id INTEGER
);
CREATE TABLE fixtures (
    id INTEGER PRIMARY KEY,
    competition_id INTEGER NOT NULL,
    round INTEGER NOT NULL,
    date TEXT NOT NULL,
    home_id INTEGER NOT NULL,
    away_id INTEGER NOT NULL,
    home_goals INTEGER,
    away_goals INTEGER,
    stage INTEGER NOT NULL DEFAULT 0,
    grp INTEGER,
    tie INTEGER,
    leg INTEGER NOT NULL DEFAULT 0,
    neutral INTEGER NOT NULL DEFAULT 0,
    home_pens INTEGER,
    away_pens INTEGER,
    extra_time INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX fixtures_date ON fixtures (date);
CREATE TABLE player_state (
    person_id INTEGER PRIMARY KEY,
    condition INTEGER NOT NULL,
    morale INTEGER NOT NULL,
    yellows INTEGER NOT NULL,
    suspended INTEGER NOT NULL,
    injury TEXT,
    injury_until TEXT,
    apps INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE cards (
    person_id INTEGER NOT NULL,
    competition_id INTEGER NOT NULL,
    yellows INTEGER NOT NULL,
    suspended INTEGER NOT NULL,
    PRIMARY KEY (person_id, competition_id)
);
CREATE TABLE finances (
    club_id INTEGER NOT NULL,
    season INTEGER NOT NULL,
    category TEXT NOT NULL,
    amount INTEGER NOT NULL,
    PRIMARY KEY (club_id, season, category)
);
CREATE TABLE club_economy (
    club_id INTEGER PRIMARY KEY,
    base REAL NOT NULL
);
-- kind: transfer, free, loan, return, release
CREATE TABLE transfers (
    id INTEGER PRIMARY KEY,
    date TEXT NOT NULL,
    person_id INTEGER NOT NULL,
    from_club INTEGER,
    to_club INTEGER,
    fee INTEGER NOT NULL,
    kind TEXT NOT NULL
);
CREATE INDEX transfers_date ON transfers (date);
CREATE TABLE loans (
    person_id INTEGER PRIMARY KEY,
    parent_id INTEGER NOT NULL,
    until TEXT NOT NULL
);
CREATE TABLE retired (
    person_id INTEGER PRIMARY KEY,
    date TEXT NOT NULL
);
CREATE TABLE selection (
    club_id INTEGER PRIMARY KEY,
    formation INTEGER NOT NULL,
    auto INTEGER NOT NULL,
    mentality TEXT NOT NULL,
    passing TEXT NOT NULL,
    tackling TEXT NOT NULL,
    pressing INTEGER NOT NULL,
    offside_trap INTEGER NOT NULL,
    counter_attack INTEGER NOT NULL,
    tight_marking INTEGER NOT NULL
);
-- slot 0–10: titulares (na ordem das funções, como na lista do CM); 100–108: suplentes.
-- x/y: posição livre no campo, quando o treinador a mexeu.
CREATE TABLE selection_players (
    club_id INTEGER NOT NULL,
    slot INTEGER NOT NULL,
    person_id INTEGER,
    x INTEGER,
    y INTEGER,
    run_x INTEGER,
    run_y INTEGER,
    PRIMARY KEY (club_id, slot)
);
";

/// Dados do ecrã "Novo Jogo".
/// O Último Jogo das Tácticas: o adversário, a data e a escalação desse jogo.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct LastLineup {
    pub opponent: ClubRef,
    pub date: String,
    pub tactics: ClubTactics,
}

#[derive(Debug, Clone, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct NewGame {
    /// Nome do save (vira o nome do arquivo).
    pub save_name: String,
    pub first_name: String,
    pub last_name: String,
    /// "AAAA-MM-DD"
    pub birth_date: Option<String>,
    pub nation_id: Option<i32>,
    pub club_id: i32,
    /// As ligas escolhidas (vazio = todas jogáveis).
    #[serde(default)]
    pub leagues: Vec<leagues::LeagueChoice>,
    /// "Escolher Iniciar Época".
    #[serde(default)]
    pub start: StartSeason,
    /// Qualificações do treinador: 0 Nenhuma, 1 Licença C, 2 B, 3 A, 4 Pro.
    #[serde(default)]
    pub license: i32,
    /// "Jogadores Reais": com `false`, os jogadores ganham nomes inventados do país deles.
    #[serde(default = "yes")]
    pub real_players: bool,
    /// "Definição Atributos": com `false`, vêem-se os atributos de todos os jogadores.
    #[serde(default = "yes")]
    pub masking: bool,
    /// A experiência passada (0 Nenhuma a 4 Jogador internacional), como no FM08.
    #[serde(default)]
    pub experience: i32,
    /// O clube do coração do treinador.
    #[serde(default)]
    pub favourite_club: Option<i32>,
}

fn yes() -> bool {
    true
}

/// Época em que o jogo começa ("Escolher Iniciar Época", como no CM).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub enum StartSeason {
    /// 1/7/2025, com o Brasil a meio de 2025: os dados do patch tal como estão (testes e CLI).
    #[default]
    Patch,
    /// Europa 2026/27: 1/7/2026, com o Brasil a meio de 2026.
    Europe,
    /// Brasil 2026: a partir do patch, o 2º semestre de 2025 joga-se ao criar o jogo e começa a 1/1/2026.
    Brazil,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct NewsItem {
    pub id: i32,
    pub date: String,
    /// "message" (mensagens), "competition", "injury", "transfer" (transferências do dia) e as
    /// mensagens por assunto: "deal" (negócios), "contract", "press" e "rumour" (especulações
    /// dos jornais) em Contratos e Imprensa, "jobs" (Empregos).
    pub kind: String,
    pub title: String,
    pub body: String,
    pub read: bool,
    /// Proposta ligada à mensagem (botões para responder), marco 3.8.
    pub offer_id: Option<i32>,
    /// Tela que a mensagem abre ("squadNumbers").
    pub link: Option<String>,
    /// A proposta ligada espera uma resposta do treinador (calculado ao listar).
    pub awaiting: bool,
    /// A parte do dia em que chegou ([`MORNING`], [`AFTERNOON`], [`NIGHT`]).
    pub part: i32,
    /// Não pára o Continuar Jogo (assinaturas, `news_subs.rs`); só vale no dia em que chega.
    #[serde(skip)]
    #[ts(skip)]
    pub quiet: bool,
    /// As pessoas citadas (nome escrito, id): num nome repetido, o clique abre a certa.
    #[serde(skip)]
    #[ts(skip)]
    pub people: Vec<(String, i32)>,
}

/// Um resultado do dia no "Processando" (5.0, item 3).
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct DayResult {
    pub competition: String,
    pub home: String,
    pub away: String,
    /// "2-1", "1-1 (4-3 pên.)".
    pub score: String,
    /// "Kane (12), Musiala (40)"; vazio nas ligas de fundo (motor rápido) e sem golos.
    pub scorers: String,
}

/// O que a coluna esquerda e o menu do treinador precisam.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct GameInfo {
    pub name: String,
    pub date: String,
    /// A parte do dia: 0 manhã, 1 tarde, 2 noite (MNH, TAR, NTE na coluna).
    pub part: i32,
    pub manager_id: i32,
    pub manager_name: String,
    pub club: ClubRef,
    pub unread_news: i32,
    /// Há mudanças desde a última gravação.
    pub unsaved: bool,
    /// O jogo do treinador de hoje está por acabar (tela da partida).
    pub live: bool,
    /// A direção despediu o treinador: o jogo acabou.
    pub sacked: bool,
    /// Há convocados sem número para o jogo de amanhã: o Continuar Jogo abre os números.
    pub needs_numbers: bool,
    /// A tela "Números Plantel" está aberta: pré-época ou jogadores sem número.
    pub numbers_open: bool,
    /// O ecrã das reservas no menu do treinador ("Reservas Manchester United", ou o nome da
    /// II); `None` com uma equipa B à parte, sem reservas.
    pub reserves_name: Option<String>,
    /// De férias: o app mostra o diálogo "De Férias".
    pub holiday: bool,
}

/// Uma linha da lista "Carregar Jogo".
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct SaveSummary {
    pub file: String,
    pub name: String,
    pub manager_name: String,
    pub club_name: String,
    pub date: String,
    /// Segundos desde 1970 da última gravação (data do arquivo).
    #[ts(type = "number")]
    pub saved_at: i64,
}

/// "Próximo Jogo" do CM: onde, quando, o último confronto, o tempo e as notícias de cada lado.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct MatchPreview {
    pub fixture: Fixture,
    /// Estádio e cidade do clube da casa.
    pub venue: Option<String>,
    pub city: Option<String>,
    /// Todos os jogos entre os dois neste save, do mais antigo para o mais recente.
    pub meetings: Vec<Fixture>,
    /// J V E D M S P de cada um nesses jogos (vazio sem confrontos).
    pub meetings_table: Vec<StandingRow>,
    /// O percurso dos dois na liga ou no grupo desta partida (nenhum nas eliminatórias).
    pub progress: Option<LeagueProgress>,
    /// Ex.: "Seco, 24°C" (sorteado com a seed e a partida, igual sempre que se abre).
    pub weather: String,
    /// "Normais", "Molhado"...
    pub pitch: String,
    /// Lesionados e suspensos de cada lado.
    pub home_news: Vec<PlayerNews>,
    pub away_news: Vec<PlayerNews>,
    /// Odds decimais (casa, empate, fora) antes do jogo; nenhuma nos jogos já jogados.
    pub odds: Option<[f64; 3]>,
}

/// "Progresso No Campeonato" do CM: a posição de cada um dos dois clubes ao fim de cada rodada.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct LeagueProgress {
    /// Rodadas da fase.
    pub rounds: i32,
    /// A posição do mandante e do visitante, a partir da 1ª rodada; a última é a de hoje.
    pub home: Vec<i32>,
    pub away: Vec<i32>,
    pub table: Vec<StandingRow>,
}

/// Uma ausência no Próximo Jogo: o jogador (com link) e o motivo.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct PlayerNews {
    pub id: i32,
    pub name: String,
    /// "lesionado (contusão na coxa, regresso a 6.11.2026)", "suspenso".
    pub text: String,
}

pub struct Game {
    world: World,
    path: PathBuf,
    name: String,
    date: String,
    /// A parte do dia já jogada ([`MORNING`], [`AFTERNOON`], [`NIGHT`]).
    part: i32,
    seed: i64,
    manager_id: i32,
    club_id: i32,
    news: Vec<NewsItem>,
    /// Calendário de todas as competições vivas (no 3.2, só a Série A).
    matches: Vec<Match>,
    /// Clubes das competições vivas, por id.
    clubs: HashMap<i32, ClubRef>,
    /// Nome curto das competições vivas ("Série A").
    competitions: HashMap<i32, String>,
    /// As ligas escolhidas (por nação) e a nação de cada competição com regulamento.
    league_modes: HashMap<i32, leagues::LeagueMode>,
    comp_nations: HashMap<i32, i32>,
    /// Condição, moral, lesões e cartões dos jogadores dos clubes vivos.
    squads: Squads,
    /// A equipa escolhida pelo treinador; `None` = o adjunto escolhe (instruções normais).
    selection: Option<Selection>,
    unsaved: bool,
    /// O treinador vê os jogos dele ao vivo (o app); sem isso (CLI, testes) jogam-se de seguida.
    watch: bool,
    /// Um sorteio novo a cada dia de jogo (o app): recarregar o save dá outra partida. Sem
    /// isso (CLI, testes), a seed do jogo decide tudo.
    fresh_draws: bool,
    /// O sorteio do dia de jogo, misturado na seed das partidas (0 sem `fresh_draws`).
    draw: i64,
    /// O dia de jogo à espera de o treinador acabar a partida dele.
    live: Option<LiveDay>,
    /// Estatísticas dos jogos desde que o jogo foi aberto (para a CLI).
    records: Vec<MatchRecord>,
    /// As férias em curso ("Ir de Férias").
    holiday: Option<holiday::Holiday>,
    /// Ano em que o jogo começou: a época de transição das ligas do ano civil.
    first_year: i32,
    /// A jogar o semestre antes do "Brasil 2026": a direção ainda não conta.
    prestart: bool,
    /// Os autores dos golos dos jogos acabados agora ("Kane (12), Musiala (40)"), para o
    /// "Processando": só em memória.
    day_scorers: HashMap<i32, String>,
    /// O índice do mercado da IA da véspera (refeito às segundas e quintas): só em memória.
    market_cache: Option<market::Market>,
    /// Os nomes escritos nesta parte do dia e de quem são (`cite`), para as notícias: só em memória.
    cited: RefCell<HashMap<String, i32>>,
    /// O tempo de jogo gravado e desde quando o jogo está aberto (o resto soma-se ao gravar).
    play_seconds: i64,
    opened: std::time::Instant,
}

/// Os jogos de um dia: os outros já jogados até ao fim, o do treinador a decorrer.
struct LiveDay {
    /// (índice em `matches`, partida)
    games: Vec<(usize, LiveMatch)>,
    /// Os jogos das ligas de fundo, pelo motor rápido: (índice em `matches`, resultado).
    quick: Vec<(usize, (u8, u8, bool))>,
    /// Posição do jogo do treinador em `games`.
    user: usize,
    /// Notícias do início do dia (recuperações, alterações do adjunto).
    news: Vec<NewsItem>,
    /// Estádio, tempo, árbitro e assistência do jogo do treinador.
    extras: Option<MatchExtras>,
    /// Os momentos em que o treinador já falou à equipa ("pre", "half", "full").
    talks: Vec<String>,
}

#[derive(Debug, Clone)]
struct MatchExtras {
    venue: Option<String>,
    city: Option<String>,
    weather: String,
    referee: String,
    attendance: i32,
}

/// Números de um jogo acabado.
#[derive(Debug, Clone)]
pub struct MatchRecord {
    pub fixture_id: i32,
    pub stats: [TeamStats; 2],
    pub subs: [i32; 2],
    pub injuries: usize,
}

/// Um número que muda a cada chamada (relógio e o hash aleatório do processo): o sorteio do
/// dia de jogo no app. Nunca entra na CLI nem nos testes.
/// O que se junta ao placar de um mata-mata: " (4-3 pên.)" ou " (prorr.)".
fn score_suffix(m: &Match) -> String {
    match m.pens {
        Some((h, a)) => format!(" ({h}-{a} pên.)"),
        None if m.extra_time => " (prorr.)".into(),
        None => String::new(),
    }
}

fn fresh_draw() -> i64 {
    use std::hash::{BuildHasher, Hasher};
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(nanos);
    (h.finish() & i64::MAX as u64) as i64 | 1
}

/// "Nome do save" → nome de arquivo seguro (letras, números, espaço, - e _).
pub(crate) fn file_stem(name: &str) -> Result<String> {
    let stem: String = name.trim().chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { '_' }).collect();
    if stem.trim().is_empty() {
        return Err(Error::Invalid("Escolha um nome para o jogo.".into()));
    }
    Ok(stem)
}

impl Game {
    /// Cria o save a partir de `world_path`, põe o treinador no clube e grava.
    pub fn create(world_path: &Path, saves_dir: &Path, new: &NewGame, seed: i64) -> Result<Game> {
        let first = new.first_name.trim();
        let last = new.last_name.trim();
        if first.is_empty() || last.is_empty() {
            return Err(Error::Invalid("Indique o nome e o sobrenome do treinador.".into()));
        }
        if let Some(b) = &new.birth_date
            && date::parse(b).is_none()
        {
            return Err(Error::Invalid("Data de nascimento inválida.".into()));
        }
        std::fs::create_dir_all(saves_dir)?;
        let path = saves_dir.join(format!("{}.sqlite", file_stem(&new.save_name)?));
        if path.exists() {
            return Err(Error::Invalid(format!("Já existe um jogo chamado \"{}\".", new.save_name.trim())));
        }
        crate::progress::set("Copiando a base de dados…", 0.02);
        remove_stale_journal(&path)?;
        std::fs::copy(world_path, &path)?;
        // Um world.sqlite de antes do esquema 8 não tem as instalações nem o aquecimento
        add_world_columns(&rusqlite::Connection::open(&path)?, world_path)?;
        // Um world.sqlite de antes do esquema 11 não tem as preferências dos clubes
        add_club_preferences(&rusqlite::Connection::open(&path)?, world_path)?;
        // Nem, antes do esquema 12, os jogadores-modelo
        add_player_models(&rusqlite::Connection::open(&path)?, world_path)?;
        // Os nomes das nações em português
        crate::nation_names::translate_nations(&rusqlite::Connection::open(&path)?)?;
        crate::nation_names::name_national_teams(&rusqlite::Connection::open(&path)?)?;

        let result = (|| {
            crate::progress::set("Preparando o jogo…", 0.08);
            let mut world = World::open_save(&path)?;
            // O patch é de 2025/26; a Europa 26/27 começa um ano depois com os mesmos dados
            if new.start == StartSeason::Europe {
                world.start_year += 1;
            }
            let start = format!("{}-{START_MONTH_DAY}", world.start_year());
            let club = world.club_ref(Some(new.club_id))?.ok_or_else(|| Error::NotFound(format!("clube {}", new.club_id)))?;

            let tx = world.conn.unchecked_transaction()?;
            tx.execute_batch(SCHEMA)?;
            tx.execute_batch(DEALS_SCHEMA)?;
            tx.execute_batch(BOARD_SCHEMA)?;
            tx.execute_batch(NUMBERS_SCHEMA)?;
            tx.execute_batch(UNHAPPY_SCHEMA)?;
            tx.execute_batch(UNHAPPY_DETAIL_SCHEMA)?;
            tx.execute_batch(market::AGREEMENTS_SCHEMA)?;
            tx.execute_batch(SCOUTING_SCHEMA)?;
            tx.execute_batch(SCOUT_TASKS_SCHEMA)?;
            tx.execute_batch(FANS_SCHEMA)?;
            tx.execute_batch(MEETING_SCHEMA)?;
            tx.execute_batch(LEAGUE_SCHEMA)?;
            tx.execute_batch(PLAYER_LOG_SCHEMA)?;
            tx.execute_batch(CONTRACT_TALKS_SCHEMA)?;
            tx.execute_batch(RESERVES_SCHEMA)?;
            tx.execute_batch(JOBS_SCHEMA)?;
            tx.execute_batch(SHORTLIST_SCHEMA)?;
            tx.execute_batch(TERMS_SCHEMA)?;
            tx.execute_batch(TERMS2_SCHEMA)?;
            tx.execute_batch(PRESS_SCHEMA)?;
            tx.execute_batch(RECORD_SCHEMA)?;
            tx.execute_batch(CAPTAIN_SCHEMA)?;
            tx.execute_batch(CAREER_SCHEMA)?;
            tx.execute_batch(LEAGUES_SCHEMA)?;
            tx.execute_batch(HISTORY_SCHEMA)?;
            tx.execute_batch(GHOSTS_SCHEMA)?;
            tx.execute_batch(training::TRAINING_SCHEMA)?;
            tx.execute_batch(contract_extras::EXTRAS_SCHEMA)?;
            tx.execute_batch(LICENSE_SCHEMA)?;
            tx.execute_batch(EXPERIENCE_SCHEMA)?;
            tx.execute_batch(CAPS_BONUS_SCHEMA)?;
            tx.execute_batch(OFFER_FLEX_SCHEMA)?;
            tx.execute_batch(staff_reports::STAFF_REPORTS_SCHEMA)?;
            tx.execute_batch(DAY_PARTS_SCHEMA)?;
            tx.execute_batch(PROVOKE_SCHEMA)?;
            tx.execute_batch(MASKING_SCHEMA)?;
            tx.execute_batch(LAST_LINEUP_SCHEMA)?;
            tx.execute_batch(training::COACH_AREAS_SCHEMA)?;
            tx.execute_batch(reserve_matches::RESERVES_SCHEMA)?;
            tx.execute_batch(unhappy::ABSENCES_SCHEMA)?;
            tx.execute_batch(reserve_matches::PICKS_SCHEMA)?;
            tx.execute_batch(club_moves::STAFF_MOVES_SCHEMA)?;
            tx.execute_batch(player_setup::SETUP_SCHEMA)?;
            tx.execute_batch(ECONOMY_SCHEMA)?;
            tx.execute_batch(fair_play::FAIR_PLAY_SCHEMA)?;
            tx.execute_batch(internationals::CALL_UPS_SCHEMA)?;
            tx.execute_batch(internationals::FRIENDLY_SCHEMA)?;
            tx.execute_batch(hosts::HOSTS_SCHEMA)?;
            tx.execute_batch(internationals::SHEET_SCHEMA)?;
            tx.execute_batch(ORDERS_BY_SLOT)?;
            tx.execute_batch(friendlies::FRIENDLIES_SCHEMA)?;
            tx.execute_batch(reserve_report::REPORT_SCHEMA)?;
            tx.execute_batch(player_record::XG_SCHEMA)?;
            tx.execute_batch(retirement::RETIREMENT_SCHEMA)?;
            tx.execute_batch(awards::AWARDS_SCHEMA)?;
            tx.execute_batch(staff_hire::STAFF_HIRE_SCHEMA)?;
            tx.execute_batch(match_reports::REPORTS_SCHEMA)?;
            tx.execute_batch(season_review::SEASON_REP_SCHEMA)?;
            tx.execute_batch(scout_card::SCOUT_CARDS_SCHEMA)?;
            tx.execute_batch(club_reputation::BASE_REP_SCHEMA)?;
            tx.execute_batch(board::SHIFT_SCHEMA)?;
            tx.execute_batch(board::WAGE_EXTRA_SCHEMA)?;
            tx.execute_batch(news_subs::NEWS_SUBS_SCHEMA)?;
            tx.execute_batch(news_archive::NEWS_ARCHIVE_SCHEMA)?;
            tx.execute_batch(news_links::NEWS_PEOPLE_SCHEMA)?;
            tx.execute_batch(blocked_move::BLOCKED_SCHEMA)?;
            tx.execute_batch(squad_moods::OFFBEST_SCHEMA)?;
            tx.execute_batch(squad_moods::OUTPOS_SCHEMA)?;
            tx.execute_batch(PLAYER_MATCHES_CLUB_SCHEMA)?;
            tx.execute_batch(PLAY_TIME_SCHEMA)?;
            tx.execute_batch(fans::FANS_SCHEMA)?;
            tx.execute_batch(internationals::U21_SCHEMA)?;
            // O saldo do 1.º dia: o do banco escalado, até uma parte das receitas
            let banks: Vec<(i32, i64, i32, Option<i32>)> = tx
                .prepare("SELECT id, cash, COALESCE(reputation, 0), division_id FROM clubs WHERE cash > 0")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<rusqlite::Result<_>>()?;
            for (id, bank, rep, division) in banks {
                let cash = crate::finance::start_cash(bank, crate::finance::club_revenue(id, rep, division));
                tx.execute("UPDATE clubs SET cash = ? WHERE id = ?", params![cash, id])?;
            }
            // Os salários do CM: os do banco × WAGE_SCALE
            tx.execute("UPDATE people SET wage = CAST(wage * ? AS INTEGER) WHERE wage > 0", [crate::finance::WAGE_SCALE])?;
            let manager_id: i32 = tx.query_row("SELECT COALESCE(MAX(id), 0) + 1 FROM people", [], |r| r.get(0))?;
            // O treinador anterior fica sem clube, como no CM
            tx.execute(
                "UPDATE people SET club_id = NULL, club_job = NULL WHERE club_id = ? AND club_job = ?",
                params![new.club_id, HEAD_COACH],
            )?;
            let display = format!("{first} {last}");
            let birth_year = new.birth_date.as_deref().and_then(|b| b.get(0..4)?.parse::<i32>().ok());
            let contract = format!("{}-06-30", world.start_year() + 2);
            tx.execute(
                "INSERT INTO people (id, display_name, first_name, second_name, common_name, search_name, list_name,
                                     birth_date, birth_year, nation_id, international_apps, international_goals,
                                     club_id, club_job, club_joined, contract_expires,
                                     is_player, is_non_player, birth_sort, positions)
                 VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, ?7, ?8, ?9, 0, 0, ?10, ?11, ?12, ?13, 0, 0, ?7, 0)",
                params![
                    manager_id,
                    display,
                    first,
                    last,
                    fold(&display),
                    format!("{last}, {first}"),
                    new.birth_date,
                    birth_year,
                    new.nation_id,
                    new.club_id,
                    HEAD_COACH,
                    start,
                    contract
                ],
            )?;
            tx.execute(
                "INSERT INTO game (version, name, date, seed, manager_id, club_id, created) VALUES (?, ?, ?, ?, ?, ?, ?)",
                params![SAVE_VERSION, new.save_name.trim(), start, seed, manager_id, new.club_id, start],
            )?;
            tx.commit()?;
            // Daqui em diante tudo fica numa transação aberta: Gravar Jogo faz o commit
            world.conn.execute_batch("BEGIN")?;

            let welcome = welcome_news(&world, &club, &display, &start)?;
            let year = world.start_year();
            let mut game = Game {
                world,
                path: path.clone(),
                name: new.save_name.trim().into(),
                date: start,
                // O jogo começa de manhã, como no CM
                part: MORNING,
                seed,
                manager_id,
                club_id: new.club_id,
                news: vec![welcome],
                competitions: HashMap::new(),
                league_modes: HashMap::new(),
                comp_nations: HashMap::new(),
                matches: Vec::new(),
                clubs: HashMap::new(),
                squads: Squads { states: HashMap::new(), traits: HashMap::new() },
                selection: None,
                unsaved: true,
                watch: false,
                fresh_draws: false,
                draw: 0,
                live: None,
                holiday: None,
                records: Vec::new(),
                first_year: year,
                prestart: false,
                day_scorers: HashMap::new(),
                market_cache: None,
                cited: RefCell::default(),
                play_seconds: 0,
                opened: std::time::Instant::now(),
            };
            // Calendários da época de transição e da época europeia, sorteados com a seed do jogo
            let (mut fresh, mut next_id) = (Vec::new(), 2);
            leagues::merge_serie_c(&game.world)?;
            game.competitions = competition_names(&game.world, &[])?;
            // As ligas escolhidas no "Escolher Campeonato(s)" (sem escolha: todas jogáveis)
            game.comp_nations = leagues::comp_nations(&game.world)?;
            let (club_nation, division): (Option<i32>, Option<i32>) = game
                .world
                .conn
                .query_row("SELECT nation_id, division_id FROM clubs WHERE id = ?", [new.club_id], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap_or((None, None));
            // Só clubes de uma liga com calendário (as divisões sem regulamento não jogam)
            if !division.is_some_and(regulation::playable_division) {
                return Err(Error::Invalid("Escolha um clube de uma liga com calendário.".into()));
            }
            crate::progress::set("Escolhendo as ligas…", 0.15);
            game.set_league_modes(&new.leagues, club_nation)?;
            // Como o CM ao começar: os atributos que o patch não define são gerados
            crate::progress::set("Completando os atributos dos jogadores…", 0.2);
            game.fill_missing_attributes()?;
            game.resolve_random_potential()?;
            crate::progress::set("Sorteando os calendários…", 0.35);
            game.schedule_season(SeasonKind::Calendar, year, &mut fresh, &mut next_id)?;
            game.schedule_season(SeasonKind::European, year, &mut fresh, &mut next_id)?;
            crate::progress::set("Cuidando dos empréstimos e dos contratos…", 0.5);
            // Os empréstimos em curso de 2025/26 (o banco do CM não os tem)
            game.start_loans(if new.start == StartSeason::Europe { 1 } else { 0 })?;
            // O resto do player_setup.cfg: lesões, transferências acertadas, reformas e castigos
            game.start_setup(if new.start == StartSeason::Europe { 1 } else { 0 })?;
            // Um ano depois do patch: os contratos que acabaram a 30/6 renovam-se ou saem
            if new.start == StartSeason::Europe {
                game.start_contracts(&mut fresh, &mut next_id)?;
            }
            crate::progress::set("Completando os elencos…", 0.6);
            game.complete_squads()?;
            numbers::fix_squad_numbers(&game.world, &[game.club_id], game.seed, None)?;
            game.refresh_live()?;
            // Antes da época começar, como no CM: rever os números do plantel
            game.numbers_news(&mut fresh, &mut next_id)?;
            for kind in [SeasonKind::Calendar, SeasonKind::European] {
                if let Some(n) = game.season_news(next_id, kind) {
                    fresh.push(n);
                    next_id += 1;
                }
            }
            for n in fresh {
                game.news.insert(0, n);
            }
            game.date_open_contracts()?;
            game.fit_start_wages()?;
            game.fill_staff_attributes()?;
            crate::progress::set("Apresentando o treinador à Diretoria…", 0.7);
            game.board_setup()?;
            game.career_join(new.club_id)?;
            game.set_license(new.license)?;
            game.set_experience(new.experience)?;
            game.mark_season_rep()?;
            game.set_favourite_club(new.favourite_club)?;
            game.world.conn.execute("UPDATE game SET masking = ?", [new.masking])?;
            if !new.real_players {
                crate::progress::set("Inventando os nomes dos jogadores…", 0.71);
                game.invent_names()?;
            }
            game.start_reserves()?;
            if new.start == StartSeason::Brazil {
                game.play_to_brazil_start()?;
            }
            // O salário do treinador pelo tamanho do clube
            let wage = game.coach_wage(game.club_id)?;
            game.world.conn.execute("UPDATE people SET wage = ? WHERE id = ?", params![wage, game.manager_id])?;
            game.extend_expired_coaches()?;
            // As primeiras mensagens, como no FM08: a direcção, os media e o adjunto
            for n in game.first_messages(new.favourite_club)? {
                game.news.insert(0, n);
            }
            crate::progress::set("Salvando o jogo…", 0.98);
            game.save()?;
            Ok(game)
        })();
        crate::progress::clear();
        if result.is_err() {
            let _ = std::fs::remove_file(&path);
        }
        result
    }

    pub fn load(path: &Path) -> Result<Game> {
        let world = World::open_save(path)?;
        let row = world
            .conn
            .query_row("SELECT version, name, date, seed, manager_id, club_id, created FROM game", [], |r| {
                Ok((r.get::<_, i32>(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
            })
            .optional()
            .map_err(|_| Error::Invalid("Este arquivo não é um jogo do NextCM.".into()))?
            .ok_or_else(|| Error::Invalid("Este arquivo não é um jogo do NextCM.".into()))?;
        let (version, name, date, seed, manager_id, club_id, created): (i32, String, String, i64, i32, i32, String) = row;
        // A economia moderna (3.22) muda salários, saldos e receitas de todos: os jogos de antes não abrem
        if version < 56 {
            return Err(Error::Invalid(
                "Jogo salvo antes da economia nova do NextCM (salários e receitas de hoje): comece um jogo novo.".into(),
            ));
        }
        let mut version = version;
        if version == 3 {
            migrate_v3(&world, club_id)?;
            version = 4;
        }
        if version == 4 {
            world.conn.execute_batch(
                "ALTER TABLE selection_players ADD COLUMN run_x INTEGER;
                 ALTER TABLE selection_players ADD COLUMN run_y INTEGER;
                 UPDATE game SET version = 5;",
            )?;
            version = 5;
        }
        if version == 5 {
            world.conn.execute_batch(
                "ALTER TABLE player_state ADD COLUMN apps INTEGER NOT NULL DEFAULT 0;
                 CREATE TABLE retired (person_id INTEGER PRIMARY KEY, date TEXT NOT NULL);
                 UPDATE game SET version = 6;",
            )?;
            version = 6;
        }
        // 6 → 7: a época passou para o ano civil (3.6). Sem jogos disputados, os calendários
        // voltam a ser sorteados; com jogos, não há como os encaixar e o save é recusado.
        let mut redraw = false;
        if version == 6 {
            let played: i64 = world.conn.query_row("SELECT COUNT(*) FROM fixtures WHERE home_goals IS NOT NULL", [], |r| r.get(0))?;
            if played > 0 {
                return Err(Error::Invalid(
                    "Este jogo foi salvo com a temporada de julho a junho (antes das novas competições) e já tem jogos                      disputados. Comece um jogo novo."
                        .into(),
                ));
            }
            world.conn.execute_batch(
                "ALTER TABLE fixtures ADD COLUMN stage INTEGER NOT NULL DEFAULT 0;
                 ALTER TABLE fixtures ADD COLUMN grp INTEGER;
                 ALTER TABLE fixtures ADD COLUMN tie INTEGER;
                 ALTER TABLE fixtures ADD COLUMN leg INTEGER NOT NULL DEFAULT 0;
                 ALTER TABLE fixtures ADD COLUMN neutral INTEGER NOT NULL DEFAULT 0;
                 ALTER TABLE fixtures ADD COLUMN home_pens INTEGER;
                 ALTER TABLE fixtures ADD COLUMN away_pens INTEGER;
                 DELETE FROM fixtures;
                 CREATE TABLE cards (person_id INTEGER NOT NULL, competition_id INTEGER NOT NULL, yellows INTEGER NOT NULL,
                                     suspended INTEGER NOT NULL, PRIMARY KEY (person_id, competition_id));
                 INSERT INTO cards SELECT person_id, 65, yellows, suspended FROM player_state WHERE yellows > 0 OR suspended > 0;
                 UPDATE game SET version = 7;",
            )?;
            version = 7;
            redraw = true;
        }
        if version == 7 {
            world.conn.execute_batch(
                "CREATE TABLE finances (club_id INTEGER NOT NULL, season INTEGER NOT NULL, category TEXT NOT NULL,
                                        amount INTEGER NOT NULL, PRIMARY KEY (club_id, season, category));
                 CREATE TABLE club_economy (club_id INTEGER PRIMARY KEY, base REAL NOT NULL);
                 UPDATE game SET version = 8;",
            )?;
            version = 8;
        }
        if version == 8 {
            world.conn.execute_batch(
                "CREATE TABLE transfers (id INTEGER PRIMARY KEY, date TEXT NOT NULL, person_id INTEGER NOT NULL, from_club INTEGER,
                                         to_club INTEGER, fee INTEGER NOT NULL, kind TEXT NOT NULL);
                 CREATE INDEX transfers_date ON transfers (date);
                 CREATE TABLE loans (person_id INTEGER PRIMARY KEY, parent_id INTEGER NOT NULL, until TEXT NOT NULL);
                 UPDATE game SET version = 9;",
            )?;
            version = 9;
        }
        if version == 9 {
            world.conn.execute_batch(DEALS_SCHEMA)?;
            world.conn.execute_batch("ALTER TABLE news ADD COLUMN offer_id INTEGER; UPDATE game SET version = 10;")?;
            version = 10;
        }
        let new_board = version == 10;
        if version == 10 {
            world.conn.execute_batch(BOARD_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 11", [])?;
            version = 11;
        }
        if version == 11 {
            world.conn.execute_batch(NUMBERS_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 12", [])?;
            version = 12;
        }
        if version == 12 {
            world.conn.execute_batch(UNHAPPY_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 13", [])?;
            version = 13;
        }
        if version == 13 {
            world.conn.execute_batch(SCOUTING_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 14", [])?;
            version = 14;
        }
        if version == 14 {
            world.conn.execute_batch(SCOUT_TASKS_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 15", [])?;
            version = 15;
        }
        if version == 15 {
            world.conn.execute_batch(FANS_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 16", [])?;
            version = 16;
        }
        if version == 16 {
            world.conn.execute_batch(MEETING_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 17", [])?;
            version = 17;
        }
        if version == 17 {
            world.conn.execute_batch(LEAGUE_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 18", [])?;
            version = 18;
        }
        if version == 18 {
            world.conn.execute_batch(PLAYER_LOG_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 19", [])?;
            version = 19;
        }
        if version == 19 {
            world.conn.execute_batch(CONTRACT_TALKS_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 20", [])?;
            version = 20;
        }
        if version == 20 {
            world.conn.execute_batch(RESERVES_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 21", [])?;
            version = 21;
        }
        if version == 21 {
            world.conn.execute_batch(JOBS_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 22", [])?;
            version = 22;
        }
        if version == 22 {
            world.conn.execute_batch(SHORTLIST_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 23", [])?;
            version = 23;
        }
        if version == 23 {
            world.conn.execute_batch(TERMS_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 24", [])?;
            version = 24;
        }
        if version == 24 {
            world.conn.execute_batch(TERMS2_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 25", [])?;
            version = 25;
        }
        if version == 25 {
            world.conn.execute_batch(PRESS_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 26", [])?;
            version = 26;
        }
        if version == 26 {
            world.conn.execute_batch(RECORD_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 27", [])?;
            version = 27;
        }
        if version == 27 {
            world.conn.execute_batch(CAPTAIN_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 28", [])?;
            version = 28;
        }
        if version == 28 {
            world.conn.execute_batch(CAREER_SCHEMA)?;
            // O clube atual entra no currículo a partir de hoje (antes não havia registo)
            world.conn.execute(
                "INSERT INTO manager_history (club_id, joined) SELECT g.club_id, g.date FROM game g, board b WHERE b.id = 1 AND b.sacked = 0",
                [],
            )?;
            world.conn.execute("UPDATE game SET version = 29", [])?;
            version = 29;
        }
        if version == 29 {
            world.conn.execute_batch(LEAGUES_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 30", [])?;
            version = 30;
        }
        if version == 30 {
            world.conn.execute_batch(HISTORY_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 31", [])?;
            version = 31;
        }
        if version == 31 {
            world.conn.execute_batch(GHOSTS_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 32", [])?;
            version = 32;
        }
        if version == 32 {
            world.conn.execute_batch(training::TRAINING_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 33", [])?;
            version = 33;
        }
        if version == 33 {
            world.conn.execute_batch(contract_extras::EXTRAS_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 34", [])?;
            version = 34;
        }
        if version == 34 {
            world.conn.execute_batch(LICENSE_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 35", [])?;
            version = 35;
        }
        if version == 35 {
            world.conn.execute_batch(PROVOKE_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 36", [])?;
            version = 36;
        }
        if version == 36 {
            world.conn.execute_batch(MASKING_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 37", [])?;
            version = 37;
        }
        if version == 37 {
            world.conn.execute_batch(LAST_LINEUP_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 38", [])?;
            version = 38;
        }
        if version == 38 {
            world.conn.execute_batch(training::COACH_AREAS_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 39", [])?;
            version = 39;
        }
        if version == 39 {
            world.conn.execute_batch(reserve_matches::RESERVES_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 40", [])?;
            version = 40;
        }
        if version == 40 {
            world.conn.execute_batch(unhappy::ABSENCES_SCHEMA)?;
            world.conn.execute_batch(reserve_matches::PICKS_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 41", [])?;
            version = 41;
        }
        if version == 41 {
            world.conn.execute_batch(player_setup::SETUP_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 42", [])?;
            version = 42;
        }
        if version == 42 {
            world.conn.execute_batch(ECONOMY_SCHEMA)?;
            // O dinheiro do CM: os salários × WAGE_SCALE (o saldo já estava ×3 desde o save 42)
            let k = crate::finance::WAGE_SCALE;
            world.conn.execute("UPDATE people SET wage = CAST(wage * ?1 AS INTEGER) WHERE wage > 0", [k])?;
            world.conn.execute(
                "UPDATE contract_talks SET wage = CAST(wage * ?1 AS INTEGER), rival_wage = CAST(rival_wage * ?1 AS INTEGER)",
                [k],
            )?;
            world.conn.execute("UPDATE setup_transfers SET wage = CAST(wage * ?1 AS INTEGER)", [k])?;
            world.conn.execute(
                "UPDATE board SET wage_budget = CAST(wage_budget * ?1 AS INTEGER), max_wage = CAST(max_wage * ?1 AS INTEGER)",
                [k],
            )?;
            world.conn.execute("UPDATE club_economy SET base = base * ?1", [k])?;
            // Fundos: o saldo de hoje menos o que falta para o orçamento atual (fica igual)
            world.conn.execute(
                "UPDATE board SET budget_reserve = MAX(0, COALESCE((SELECT c.cash FROM clubs c JOIN game g ON c.id = g.club_id), 0) - transfer_budget)",
                [],
            )?;
            world.conn.execute("UPDATE game SET version = 43", [])?;
            version = 43;
        }
        if version == 43 {
            world.conn.execute_batch(DAY_PARTS_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 44", [])?;
            version = 44;
        }
        if version == 44 {
            world.conn.execute_batch(internationals::CALL_UPS_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 45", [])?;
            version = 45;
        }
        if version == 45 {
            world.conn.execute_batch(internationals::FRIENDLY_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 46", [])?;
            version = 46;
        }
        if version == 46 {
            world.conn.execute_batch(hosts::HOSTS_SCHEMA)?;
            world.conn.execute_batch(internationals::SHEET_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 47", [])?;
            version = 47;
        }
        if version == 47 {
            add_world_columns(&world.conn, path)?;
            world.conn.execute("UPDATE game SET version = 48", [])?;
            version = 48;
        }
        if version == 48 {
            world.conn.execute_batch(ORDERS_BY_SLOT)?;
            world.conn.execute("UPDATE game SET version = 49", [])?;
            version = 49;
        }
        if version == 49 {
            add_world_columns(&world.conn, path)?;
            world.conn.execute("UPDATE game SET version = 50", [])?;
            version = 50;
        }
        // Reservas e equipas B como no CM (passo 3.19.2): arrumadas depois de abrir o jogo
        let reserves_v51 = version == 50;
        if version == 50 {
            world.conn.execute("UPDATE game SET version = 51", [])?;
            version = 51;
        }
        if version == 51 {
            add_preferences(&world.conn, path)?;
            world.conn.execute("UPDATE game SET version = 52", [])?;
            version = 52;
        }
        // Orçamento de salários com margem (8/11): revisto já, sem esperar pela janela
        let budgets_v53 = version == 52;
        let budgets_v97 = version < 97;
        if version == 52 {
            world.conn.execute("UPDATE game SET version = 53", [])?;
            version = 53;
        }
        if version == 53 {
            world.conn.execute_batch(club_moves::STAFF_MOVES_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 54", [])?;
            version = 54;
        }
        if version == 54 {
            world.conn.execute_batch(UNHAPPY_DETAIL_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 55", [])?;
            version = 55;
        }
        // Save 57: os acordos da IA à espera da assinatura (marco 3.24)
        if version == 56 {
            world.conn.execute_batch(market::AGREEMENTS_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 57", [])?;
            version = 57;
        }
        // Save 58: a experiência passada do treinador (Novo Jogo, marco 4.0)
        if version == 57 {
            world.conn.execute_batch(EXPERIENCE_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 58", [])?;
            version = 58;
        }
        // Save 59: o valor por internacionalizações nas propostas (marco 4.0)
        if version == 58 {
            world.conn.execute_batch(CAPS_BONUS_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 59", [])?;
            version = 59;
        }
        // Save 60: os amigáveis de clubes (marco 4.0)
        if version == 59 {
            world.conn.execute_batch(friendlies::FRIENDLIES_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 60", [])?;
            version = 60;
        }
        // Save 61: o relatório mensal das reservas (marco 4.1)
        if version == 60 {
            world.conn.execute_batch(reserve_report::REPORT_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 61", [])?;
            version = 61;
        }
        // Save 62: os golos esperados de cada jogo (marco 4.3)
        if version == 61 {
            world.conn.execute_batch(player_record::XG_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 62", [])?;
            version = 62;
        }
        // Save 63: as reformas com motivo e os anúncios (marco 4.5)
        if version == 62 {
            world.conn.execute_batch(retirement::RETIREMENT_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 63", [])?;
            version = 63;
        }
        // Save 64: a atracção das cidades (4.0, item 23)
        if version == 63 {
            add_world_columns(&world.conn, path)?;
            world.conn.execute("UPDATE game SET version = 64", [])?;
            version = 64;
        }
        // Save 65: os salários dos jovens do patch como num jogo novo (3.22), depois de abrir
        let wages_v65 = version == 64;
        if version == 64 {
            world.conn.execute("UPDATE game SET version = 65", [])?;
            version = 65;
        }
        // Save 66: os prémios individuais (marco 4.4)
        if version == 65 {
            world.conn.execute_batch(awards::AWARDS_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 66", [])?;
            version = 66;
        }
        // Save 67: os salários de todas as idades como num jogo novo e os atributos do staff que o
        // banco traz vazios, depois de abrir
        let fill_v67 = version == 66;
        if version == 66 {
            world.conn.execute("UPDATE game SET version = 67", [])?;
            version = 67;
        }
        // Save 68: equilibrar orçamentos (fundos ⇄ folha), como no FM
        if version == 67 {
            let has: i64 =
                world.conn.query_row("SELECT COUNT(*) FROM pragma_table_info('board') WHERE name = 'wage_shift'", [], |r| r.get(0))?;
            if has == 0 {
                world.conn.execute_batch(board::SHIFT_SCHEMA)?;
            }
            world.conn.execute("UPDATE game SET version = 68", [])?;
            version = 68;
        }
        // Save 69: os nomes das nações em português
        if version == 68 {
            crate::nation_names::translate_nations(&world.conn)?;
            world.conn.execute("UPDATE game SET version = 69", [])?;
            version = 69;
        }
        // Save 70: contratar staff (4.0, item 24)
        if version == 69 {
            world.conn.execute_batch(staff_hire::STAFF_HIRE_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 70", [])?;
            version = 70;
        }
        if version == 70 {
            add_club_preferences(&world.conn, path)?;
            world.conn.execute("UPDATE game SET version = 71", [])?;
            version = 71;
        }
        // Save 72: a opção do ritmo nas reservas
        if version == 71 {
            world.conn.execute_batch(reserve_matches::RHYTHM_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 72", [])?;
            version = 72;
        }
        // Save 73: os textos do jogo em português do Brasil (nações, amistosos, lesões de antes da temporada)
        if version == 72 {
            crate::nation_names::brazilian_nations(&world.conn)?;
            world.conn.execute_batch(
                "UPDATE competitions SET name = 'Amistosos', short_name = 'Amistosos' WHERE id = 72;
                 UPDATE competitions SET name = 'Amistosos Internacionais', short_name = 'Amistosos' WHERE id = 458;
                 UPDATE injury_log SET kind = 'Antes da temporada' WHERE kind = 'Antes da época';",
            )?;
            world.conn.execute("UPDATE game SET version = 73", [])?;
            version = 73;
        }
        // Save 74: as partidas jogadas guardadas (as de antes ficam só com as notas)
        if version == 73 {
            world.conn.execute_batch(match_reports::REPORTS_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 74", [])?;
            version = 74;
        }
        // Save 75: a reputação do começo da temporada, para o resumo do treinador (4.0 item 27)
        if version == 74 {
            world.conn.execute_batch(season_review::SEASON_REP_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 75", [])?;
            version = 75;
        }
        // Save 76: o relatório completo do olheiro
        if version == 75 {
            world.conn.execute_batch(scout_card::SCOUT_CARDS_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 76", [])?;
            version = 76;
        }
        // Save 77: a prorrogação dos mata-matas
        if version == 76 {
            world.conn.execute("ALTER TABLE fixtures ADD COLUMN extra_time INTEGER NOT NULL DEFAULT 0", [])?;
            world.conn.execute("UPDATE game SET version = 77", [])?;
            version = 77;
        }
        // Save 78: a reputação de partida dos clubes (a de hoje passa a mudar com os resultados)
        if version == 77 {
            world.conn.execute_batch(club_reputation::BASE_REP_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 78", [])?;
            version = 78;
        }
        // Save 79: as assinaturas das notícias
        if version == 78 {
            world.conn.execute_batch(news_subs::NEWS_SUBS_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 79", [])?;
            version = 79;
        }
        // Save 80: o arquivo das notícias das temporadas anteriores
        if version == 79 {
            world.conn.execute_batch(news_archive::NEWS_ARCHIVE_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 80", [])?;
            version = 80;
        }
        // Save 81: o PA dos juniores com a conta nova (refeito depois de abrir o jogo)
        let rebalance_youth = version == 80;
        if version == 80 {
            world.conn.execute("UPDATE game SET version = 81", [])?;
            version = 81;
        }
        // Save 82: quem ficou insatisfeito porque o clube não o deixou sair
        if version == 81 {
            world.conn.execute_batch(blocked_move::BLOCKED_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 82", [])?;
            version = 82;
        }
        // Save 83: a proposta não negociável e o prazo da decisão
        if version == 82 {
            world.conn.execute_batch(OFFER_FLEX_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 83", [])?;
            version = 83;
        }
        // Save 84: os cartões dos preparadores para a aba Relatórios
        if version == 83 {
            world.conn.execute_batch(staff_reports::STAFF_REPORTS_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 84", [])?;
            version = 84;
        }
        // Saves 84 da primeira versão do relatório (só texto, sem `card`): refazer a tabela
        let has_card: i64 =
            world.conn.query_row("SELECT COUNT(*) FROM pragma_table_info('staff_reports') WHERE name = 'card'", [], |r| r.get(0))?;
        if version == 84 && has_card == 0 {
            world.conn.execute_batch("DROP TABLE IF EXISTS staff_reports;")?;
            world.conn.execute_batch(staff_reports::STAFF_REPORTS_SCHEMA)?;
        }
        // Save 85: a folha a mais do editor
        if version == 84 {
            world.conn.execute_batch(board::WAGE_EXTRA_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 85", [])?;
            version = 85;
        }
        // Save 86: os jogos seguidos fora da melhor posição
        if version == 85 {
            world.conn.execute_batch(squad_moods::OFFBEST_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 86", [])?;
            version = 86;
        }
        // Save 87: as competições das sub-21
        if version == 86 {
            world.conn.execute_batch(internationals::U21_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 87", [])?;
            version = 87;
        }
        // Save 88: os jogos seguidos fora de posição
        if version == 87 {
            world.conn.execute_batch(squad_moods::OUTPOS_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 88", [])?;
            version = 88;
        }
        // Save 89: o índice dos jogos por clube
        if version == 88 {
            world.conn.execute_batch(PLAYER_MATCHES_CLUB_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 89", [])?;
            version = 89;
        }
        if version == 89 {
            world.conn.execute_batch(PLAY_TIME_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 90", [])?;
            version = 90;
        }
        // Save 91: o que a torcida achou das chegadas e saídas
        if version == 90 {
            world.conn.execute_batch(fans::FANS_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 91", [])?;
            version = 91;
        }
        if version == 91 {
            add_player_models(&world.conn, path)?;
            world.conn.execute("UPDATE game SET version = 92", [])?;
            version = 92;
        }
        if version == 92 {
            // O papel passou a avaliar-se por época: as queixas da regra antiga saem
            world.conn.execute("DELETE FROM unhappy WHERE reason = 'role'", [])?;
            world.conn.execute("UPDATE game SET version = 93", [])?;
            version = 93;
        }
        if version == 93 || version == 94 {
            // A contraproposta da renovação não avisava e caducava: as caídas voltam por 14 dias
            world.conn.execute(
                "UPDATE offers SET status = 'countered', answer_on = date((SELECT date FROM game), '+14 days')
                 WHERE kind = 'renewal' AND status = 'rejected' AND rounds > 0 AND buyer = (SELECT club_id FROM game)
                   AND answer_on IS NULL",
                [],
            )?;
            world.conn.execute("UPDATE game SET version = 95", [])?;
            version = 95;
        }
        // Save 96: os códigos das pessoas que cada notícia cita
        if version == 95 {
            world.conn.execute_batch(news_links::NEWS_PEOPLE_SCHEMA)?;
            world.conn.execute("UPDATE game SET version = 96", [])?;
            version = 96;
        }
        // Save 97: quem jogou pelo clube no último ano e já saiu continua conhecido
        if version == 96 {
            world.conn.execute_batch(scouting::KNOW_LEAVERS)?;
            world.conn.execute_batch(scouting::LOG_EXPIRED)?;
            world.conn.execute("UPDATE game SET version = 97", [])?;
            version = 97;
        }
        if version != SAVE_VERSION {
            return Err(Error::Invalid(format!(
                "Jogo salvo numa versão diferente do NextCM (formato {version}, esperado {SAVE_VERSION})."
            )));
        }
        // Renovações que somavam os anos ao contrato atual (saves de antes de 7/12): nenhum
        // contrato passa de 5 temporadas a partir de hoje
        world.conn.execute(
            "UPDATE people SET contract_expires = ((SELECT CAST(substr(date, 1, 4) AS INTEGER) + 5 FROM game) || substr(contract_expires, 5))
             WHERE is_player = 1 AND contract_expires > (SELECT (CAST(substr(date, 1, 4) AS INTEGER) + 5) || '-12-31' FROM game)",
            [],
        )?;
        // As selecções com o nome em português e a sub-21 à parte (saves de antes de 18/11)
        crate::nation_names::name_national_teams(&world.conn)?;
        // Empréstimos esquecidos: o jogador foi depois comprado ou contratado a custo zero (a
        // contratação não os apagava e ele voltava ao clube dono no fim do empréstimo)
        world.conn.execute(
            "DELETE FROM loans WHERE (SELECT t.kind FROM transfers t WHERE t.person_id = loans.person_id
                                      ORDER BY t.date DESC, t.rowid DESC LIMIT 1) IN ('transfer', 'free')",
            [],
        )?;
        let news = world
            .conn
            .prepare("SELECT id, date, kind, title, body, read, offer_id, link, part, people FROM news ORDER BY date DESC, id DESC")?
            .query_map([], |r| {
                Ok(NewsItem {
                    id: r.get(0)?,
                    date: r.get(1)?,
                    kind: r.get(2)?,
                    title: r.get(3)?,
                    body: r.get(4)?,
                    read: r.get::<_, i32>(5)? != 0,
                    offer_id: r.get(6)?,
                    link: r.get(7)?,
                    awaiting: false,
                    part: r.get(8)?,
                    quiet: false,
                    people: serde_json::from_str(&r.get::<_, String>(9)?).unwrap_or_default(),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let matches: Vec<Match> = world
            .conn
            .prepare(
                "SELECT id, competition_id, round, date, home_id, away_id, home_goals, away_goals,
                        stage, grp, tie, leg, neutral, home_pens, away_pens, extra_time
                 FROM fixtures ORDER BY id",
            )?
            .query_map([], |r| {
                let goals: (Option<u8>, Option<u8>) = (r.get(6)?, r.get(7)?);
                let pens: (Option<u8>, Option<u8>) = (r.get(13)?, r.get(14)?);
                Ok(Match {
                    id: r.get(0)?,
                    competition_id: r.get(1)?,
                    round: r.get(2)?,
                    date: r.get(3)?,
                    home_id: r.get(4)?,
                    away_id: r.get(5)?,
                    result: goals.0.zip(goals.1),
                    stage: r.get(8)?,
                    group: r.get(9)?,
                    tie: r.get(10)?,
                    leg: r.get(11)?,
                    neutral: r.get::<_, i32>(12)? != 0,
                    pens: pens.0.zip(pens.1),
                    extra_time: r.get::<_, i32>(15)? != 0,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let states = world
            .conn
            .prepare(
                "SELECT person_id, condition, morale, yellows, suspended, injury, injury_until, apps, missed, reserve, offbest, outpos FROM player_state",
            )?
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    PlayerState {
                        condition: r.get(1)?,
                        morale: r.get(2)?,
                        cards: Default::default(),
                        injury: r.get(5)?,
                        injury_until: r.get(6)?,
                        apps: r.get(7)?,
                        missed: r.get(8)?,
                        offbest: r.get(10)?,
                        outpos: r.get(11)?,
                        reserve: r.get::<_, i32>(9)? != 0,
                    },
                ))
            })?
            .collect::<rusqlite::Result<HashMap<i32, PlayerState>>>()?;
        let mut states = states;
        let cards: Vec<(i32, i32, i32, i32)> = world
            .conn
            .prepare("SELECT person_id, competition_id, yellows, suspended FROM cards")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (id, comp, yellows, suspended) in cards {
            states.entry(id).or_default().cards.insert(comp, crate::squad::Cards { yellows, suspended });
        }
        world.conn.execute_batch("BEGIN")?;
        let selection = load_selection(&world, club_id)?;
        let (part, play_seconds): (i32, i64) =
            world.conn.query_row("SELECT part, play_seconds FROM game", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let mut world = world;
        world.start_year = season_of(&date);
        let mut game = Game {
            world,
            path: path.to_path_buf(),
            name,
            date,
            part,
            seed,
            manager_id,
            club_id,
            news,
            matches,
            clubs: HashMap::new(),
            competitions: HashMap::new(),
            league_modes: HashMap::new(),
            comp_nations: HashMap::new(),
            squads: Squads { states, traits: HashMap::new() },
            selection,
            unsaved: false,
            watch: false,
            fresh_draws: false,
            draw: 0,
            live: None,
            holiday: None,
            records: Vec::new(),
            first_year: season_of(&created),
            prestart: false,
            day_scorers: HashMap::new(),
            market_cache: None,
            cited: RefCell::default(),
            play_seconds,
            opened: std::time::Instant::now(),
        };
        game.comp_nations = leagues::comp_nations(&game.world)?;
        game.league_modes = Game::load_league_modes(&game.world)?;
        // Saves de antes dos atributos gerados: completa-os uma vez
        if game.fill_missing_attributes()? > 0 {
            game.unsaved = true;
        }
        // Saves de antes do PA "aleatório" sorteado ao criar o jogo
        if game.resolve_random_potential()? > 0 {
            game.unsaved = true;
        }
        if rebalance_youth && game.rebalance_youth()? > 0 {
            game.unsaved = true;
        }
        // Saves de antes da direção (ou que ficaram sem ela): cria-a
        let has_board: i64 = game.world.conn.query_row("SELECT COUNT(*) FROM board", [], |r| r.get(0))?;
        if new_board || has_board == 0 {
            game.board_setup()?;
            game.unsaved = true;
        }
        // Saves em que o fim do contrato do staff tirou o treinador do clube: ele volta
        if !game.sacked()
            && game.world.conn.execute(
                "UPDATE people SET club_id = ?, club_job = 5, club_joined = COALESCE(club_joined, ?) WHERE id = ? AND club_id IS NULL
                   AND id NOT IN (SELECT person_id FROM retired)",
                params![club_id, game.date, manager_id],
            )? > 0
        {
            game.unsaved = true;
        }
        // Saves de antes da renovação do treinador: um contrato já vencido vai até o próximo 30/6
        let year: i32 = game.date[..4].parse().unwrap_or(0);
        if !game.sacked()
            && game.world.conn.execute(
                "UPDATE people SET contract_expires = ? WHERE id = ? AND contract_expires < ?",
                params![format!("{}-06-30", year + 1), manager_id, game.date],
            )? > 0
        {
            game.unsaved = true;
        }
        // Saves em que um jogador saiu das reservas do treinador (emprestado ou vendido) e ficou
        // marcado nelas no clube novo, sem jogar: as reservas só existem no clube do treinador
        let mine: HashSet<i32> = game
            .world
            .conn
            .prepare("SELECT id FROM people WHERE club_id = ?")?
            .query_map([club_id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for (id, s) in game.squads.states.iter_mut() {
            if s.reserve && !mine.contains(id) {
                s.reserve = false;
                game.unsaved = true;
            }
        }
        // Saves de antes dos contratos dos técnicos da IA: os vencidos ganham mais um ano
        if game.extend_expired_coaches()? > 0 {
            game.unsaved = true;
        }
        // Saves de antes da League One, da League Two e da Série C italiana
        leagues::merge_serie_c(&game.world)?;
        game.competitions = competition_names(&game.world, &game.matches)?;
        if game.draw_new_leagues()? {
            game.unsaved = true;
        }
        // Saves de antes do playoff de acesso inglês
        if game.make_room_for_playoffs()? {
            game.unsaved = true;
        }
        if game.fix_calendar_deals()? > 0 {
            game.unsaved = true;
        }
        if redraw {
            let (mut fresh, mut next_id) = (Vec::new(), game.news.iter().map(|n| n.id).max().unwrap_or(0) + 1);
            let year = game.season();
            game.competitions = competition_names(&game.world, &[])?;
            game.schedule_season(SeasonKind::Calendar, year, &mut fresh, &mut next_id)?;
            game.schedule_season(
                SeasonKind::European,
                regulation::season_of(crate::league::PREMIER_LEAGUE, &game.date),
                &mut fresh,
                &mut next_id,
            )?;
            game.news.splice(0..0, fresh.into_iter().rev());
            game.unsaved = true;
        }
        game.refresh_live()?;
        if reserves_v51 {
            game.migrate_reserves()?;
        }
        if (budgets_v53 || budgets_v97) && !game.sacked() {
            game.refresh_budgets()?;
            game.unsaved = true;
        }
        if fill_v67 {
            game.fill_staff_attributes()?;
        }
        if wages_v65 || fill_v67 {
            game.fit_start_wages()?;
            if !game.sacked() {
                game.refresh_budgets()?;
            }
            game.unsaved = true;
        }
        // Os contratos com salário e sem data de fim ganham uma (os saves de antes de 17/11)
        game.date_open_contracts()?;
        // As notícias das temporadas anteriores vão para o arquivo
        game.archive_news()?;
        Ok(game)
    }

    /// Grava o estado em memória no arquivo do save.
    pub fn save(&mut self) -> Result<()> {
        self.write_state()?;
        self.world.conn.execute_batch("COMMIT; BEGIN")?;
        self.unsaved = false;
        Ok(())
    }

    /// Salvar Como: o jogo de agora num ficheiro novo, sem tocar no save aberto (o que se
    /// grava fica na transacção por fechar; quem o chama troca logo para a cópia).
    pub fn save_copy(&mut self, target: &Path) -> Result<()> {
        self.write_state()?;
        let image = self.world.conn.serialize(rusqlite::MAIN_DB)?;
        std::fs::write(target, &*image)?;
        Ok(())
    }

    /// Escreve a memória do jogo (notícias, jogos, escolhas...) no banco, sem fechar a transacção.
    fn write_state(&mut self) -> Result<()> {
        // No dia de jogo grava-se antes do apito (ao carregar, os jogos do dia voltam a ser
        // preparados com a mesma seed); a meio da partida não
        let mut pending: Vec<NewsItem> = match &self.live {
            Some(day) if day.games.get(day.user).is_some_and(|(_, l)| !l.started()) => day.news.clone(),
            Some(_) => return Err(Error::Invalid("Não é possível salvar durante um jogo.".into())),
            None => Vec::new(),
        };
        // O save vive numa transação aberta (ver `create`): aqui grava a memória e faz o commit
        let tx = &self.world.conn;
        tx.execute(
            "UPDATE game SET date = ?, part = ?, seed = ?, club_id = ?, play_seconds = ?",
            params![self.date, self.part, self.seed, self.club_id, self.play_time()],
        )?;
        // Ids repetidos (de uma versão antiga a meio de um dia) ganham ids novos antes de gravar
        let mut seen = HashSet::new();
        let mut next = self.news.iter().chain(&pending).map(|n| n.id).max().unwrap_or(0) + 1;
        for n in self.news.iter_mut().chain(pending.iter_mut()) {
            if !seen.insert(n.id) {
                n.id = next;
                seen.insert(next);
                next += 1;
            }
        }
        let tx = &self.world.conn;
        tx.execute("DELETE FROM news", [])?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO news (id, date, kind, title, body, read, offer_id, link, part, people) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )?;
            for n in pending.iter().rev().chain(&self.news) {
                let people = serde_json::to_string(&n.people).unwrap_or_else(|_| "[]".into());
                stmt.execute(params![n.id, n.date, n.kind, n.title, n.body, n.read as i32, n.offer_id, n.link, n.part, people])?;
            }
        }
        tx.execute("DELETE FROM fixtures", [])?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO fixtures (id, competition_id, round, date, home_id, away_id, home_goals, away_goals,
                                       stage, grp, tie, leg, neutral, home_pens, away_pens, extra_time)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )?;
            for m in &self.matches {
                let (hg, ag) = (m.result.map(|r| r.0), m.result.map(|r| r.1));
                let (hp, ap) = (m.pens.map(|r| r.0), m.pens.map(|r| r.1));
                stmt.execute(params![
                    m.id,
                    m.competition_id,
                    m.round,
                    m.date,
                    m.home_id,
                    m.away_id,
                    hg,
                    ag,
                    m.stage,
                    m.group,
                    m.tie,
                    m.leg,
                    m.neutral as i32,
                    hp,
                    ap,
                    m.extra_time as i32
                ])?;
            }
        }
        tx.execute("DELETE FROM player_state", [])?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO player_state (person_id, condition, morale, yellows, suspended, injury, injury_until, apps, missed, reserve, offbest, outpos)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )?;
            for (id, st) in &self.squads.states {
                if *st != PlayerState::default() {
                    stmt.execute(params![
                        id,
                        st.condition,
                        st.morale,
                        0,
                        0,
                        st.injury,
                        st.injury_until,
                        st.apps,
                        st.missed,
                        st.reserve as i32,
                        st.offbest,
                        st.outpos
                    ])?;
                }
            }
        }
        tx.execute("DELETE FROM cards", [])?;
        {
            let mut stmt = tx.prepare("INSERT INTO cards (person_id, competition_id, yellows, suspended) VALUES (?, ?, ?, ?)")?;
            for (id, st) in &self.squads.states {
                for (comp, k) in &st.cards {
                    if k.yellows > 0 || k.suspended > 0 {
                        stmt.execute(params![id, comp, k.yellows, k.suspended])?;
                    }
                }
            }
        }
        tx.execute("DELETE FROM selection", [])?;
        tx.execute("DELETE FROM selection_players", [])?;
        if let Some(sel) = &self.selection {
            let i = &sel.instructions;
            let (mentality, passing, tackling) = instruction_keys(i);
            tx.execute(
                "INSERT INTO selection (club_id, formation, auto, mentality, passing, tackling, pressing, offside_trap,
                                        counter_attack, tight_marking) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                params![
                    self.club_id,
                    sel.formation,
                    sel.auto,
                    mentality,
                    passing,
                    tackling,
                    i.pressing,
                    i.offside_trap,
                    i.counter_attack,
                    i.tight_marking
                ],
            )?;
            let k = &sel.takers;
            tx.execute(
                "UPDATE selection SET penalty_taker = ?, free_kick_taker = ?, corner_taker = ?, playmaker = ?, captain = ? WHERE club_id = ?",
                params![k.penalty, k.free_kick, k.corner, k.playmaker, k.captain, self.club_id],
            )?;
            tx.execute("DELETE FROM player_orders", [])?;
            for o in &sel.orders {
                let json = serde_json::to_string(&o.orders).unwrap_or_default();
                tx.execute(
                    "INSERT OR REPLACE INTO player_orders (club_id, slot, orders) VALUES (?, ?, ?)",
                    params![self.club_id, o.slot as i32, json],
                )?;
            }
            let mut stmt =
                tx.prepare("INSERT INTO selection_players (club_id, slot, person_id, x, y, run_x, run_y) VALUES (?, ?, ?, ?, ?, ?, ?)")?;
            for (slot, pid) in sel.starters.iter().enumerate() {
                let xy = sel.positions.get(slot);
                let run = sel.runs.get(slot).copied().flatten();
                stmt.execute(params![
                    self.club_id,
                    slot as i32,
                    pid,
                    xy.map(|p| p[0]),
                    xy.map(|p| p[1]),
                    run.map(|r| r[0]),
                    run.map(|r| r[1])
                ])?;
            }
            for (i, pid) in sel.bench.iter().enumerate() {
                stmt.execute(params![self.club_id, 100 + i as i32, pid, None::<i32>, None::<i32>, None::<i32>, None::<i32>])?;
            }
        }
        Ok(())
    }

    /// Avança um dia e joga as partidas desse dia; devolve as notícias novas. Com `watch`
    /// e um jogo do treinador hoje, pára antes dele (ver [`Game::live_view`]); chamar de
    /// novo nesse estado acaba o jogo e fecha o dia, sem mudar a data.
    /// Avança o resto do dia, parte a parte, até à noite (a CLI e os testes); com o jogo do
    /// treinador visto ao vivo, pára nele (`live`). As notícias vêm da mais nova para a mais
    /// antiga.
    pub fn advance_day(&mut self) -> Result<Vec<NewsItem>> {
        let mut all = Vec::new();
        loop {
            let mut news = self.advance_part()?;
            news.append(&mut all);
            all = news;
            if self.live.is_some() || self.part == NIGHT {
                return Ok(all);
            }
        }
    }

    /// A parte do dia de um jogo: à semana, à noite; ao fim de semana, à tarde, menos um em
    /// cada quatro (o "Jogo da Noite" do CM).
    pub(super) fn match_part(m: &Match) -> i32 {
        match date::weekday(&m.date) {
            Some(0 | 6) if m.id % 4 != 0 => AFTERNOON,
            _ => NIGHT,
        }
    }

    /// A hora do jogo pela parte do dia, como no CM: às 15h à tarde e às 20h45 à noite.
    pub(super) fn kickoff(m: &Match) -> &'static str {
        if Self::match_part(m) == AFTERNOON { AFTERNOON_KICKOFF } else { NIGHT_KICKOFF }
    }

    /// O jogo do treinador que vem já a seguir: mais logo, hoje, ou amanhã.
    pub(super) fn own_match_soon(&self) -> Option<&Match> {
        let tomorrow = date::add_days(&self.date, 1).unwrap_or_default();
        self.matches.iter().find(|m| {
            m.result.is_none()
                && (m.home_id == self.club_id || m.away_id == self.club_id)
                && (m.date == tomorrow || (m.date == self.date && Self::match_part(m) > self.part))
        })
    }

    /// Passa à parte seguinte do dia (da noite, à manhã do dia seguinte), como o Continuar
    /// Jogo do CM: de manhã o calendário, o dinheiro e o mercado; à noite o treino, as
    /// respostas às propostas, a direcção e a imprensa; à tarde e à noite, os jogos dessa parte.
    pub fn advance_part(&mut self) -> Result<Vec<NewsItem>> {
        if self.live.is_some() {
            return self.live_finish();
        }
        self.cited.borrow_mut().clear();
        // Despedido, o treinador fica sem clube (o jogo continua): nada do clube é com ele
        let unemployed = self.sacked();
        // Convocados sem número: no app o treinador escolhe; sem ele (CLI, testes) vai o Auto
        let unnumbered = if unemployed { Vec::new() } else { self.unnumbered_for_next_match()? };
        if !unnumbered.is_empty() {
            if self.watch {
                return Err(Error::Invalid("Há convocados sem número de camisa: defina os números do elenco.".into()));
            }
            let current: Vec<NumberAssign> =
                self.squad_numbers()?.players.iter().map(|p| NumberAssign { id: p.id, number: p.number }).collect();
            let auto = self.auto_squad_numbers(&current)?;
            self.set_squad_numbers(&auto)?;
        }
        self.part = (self.part + 1) % 3;
        if self.part == MORNING {
            self.date = date::add_days(&self.date, 1).ok_or_else(|| Error::Invalid("data do jogo inválida".into()))?;
        }
        self.unsaved = true;

        let mut fresh = Vec::new();
        let mut next_id = self.news.iter().map(|n| n.id).max().unwrap_or(0) + 1;
        match self.part {
            MORNING => self.morning(unemployed, &mut fresh, &mut next_id)?,
            NIGHT => self.night(unemployed, &mut fresh, &mut next_id)?,
            _ => {}
        }
        self.start_day_matches(fresh, next_id, false)
    }

    /// A manhã: recuperações, calendário, dinheiro, mercado, olheiros, empregos e reservas.
    fn morning(&mut self, unemployed: bool, fresh: &mut Vec<NewsItem>, next_id: &mut i32) -> Result<()> {
        // Recuperação do dia; quem do clube do treinador voltou de lesão vira notícia
        for id in self.squads.new_day(&self.date.clone()) {
            if self.squads.traits.get(&id).is_some_and(|t| t.club_id == self.club_id) && !self.is_ghost(id) {
                let name = self.person_name(id)?;
                fresh.push(self.news_item(
                    *next_id,
                    "injury",
                    format!("{name} recuperado"),
                    format!("{name} já está recuperado da lesão e pode voltar a jogar."),
                ));
                *next_id += 1;
            }
        }
        // As lesões fora dos jogos nos plantéis da IA
        self.ai_injuries_day(fresh, next_id)?;
        // Evolução do CA, juniores, fim de época e nova época
        self.calendar_events(fresh, next_id)?;
        // Selecções: sorteios, convocatórias e regressos
        self.internationals_day(unemployed, fresh, next_id)?;
        // Salários à segunda-feira, receitas mensais no dia 1; o mercado nas janelas
        self.daily_finances()?;
        for (title, body) in self.payments_day()? {
            fresh.push(self.news_item(*next_id, "message", title, body));
            *next_id += 1;
        }
        self.bonds_day()?;
        self.market_day(fresh, next_id)?;
        // Quem ficou sem clube (fim de contrato, dispensa) sai das listas de transferências
        self.world.conn.execute("DELETE FROM transfer_list WHERE person_id IN (SELECT id FROM people WHERE club_id IS NULL)", [])?;
        self.stadium_works_day(fresh, next_id)?;
        if !unemployed {
            self.scouting_day(fresh, next_id)?;
            // O resumo da semana antes das descobertas de hoje (que vão para o da próxima)
            self.scout_digest(fresh, next_id)?;
            self.scout_tasks_day()?;
            self.opponent_report(fresh, next_id)?;
        }
        self.jobs_day(fresh, next_id)?;
        self.manager_contract_day(fresh, next_id)?;
        // As transferências acertadas e as reformas do player_setup.cfg
        self.setup_day(fresh, next_id)?;
        // Amigáveis: os que chocam com jogos oficiais saem; os convites dos outros clubes
        self.friendlies_day(fresh, next_id)?;
        // Dia 1: o relatório do adjunto sobre as reservas (depois da evolução do mês)
        self.reserve_report(fresh, next_id)?;
        // As reservas jogam na véspera do jogo do campeonato
        self.reserve_day(fresh, next_id)
    }

    /// A noite: o treino do dia, as respostas às propostas (uma proposta da tarde tem
    /// resposta à noite), a direcção, a insatisfação e a imprensa.
    fn night(&mut self, unemployed: bool, fresh: &mut Vec<NewsItem>, next_id: &mut i32) -> Result<()> {
        // O treino do dia (condição e lesões) no plantel do treinador
        if !unemployed {
            self.training_day(fresh, next_id)?;
            self.offers_day(fresh, next_id)?;
        }
        self.board_day(fresh, next_id)?;
        if !unemployed {
            self.unhappy_day(fresh, next_id)?;
            self.press_day(fresh, next_id)?;
        }
        // As especulações dos jornais (também com o treinador sem clube: as do mundo)
        self.rumours_day(unemployed, fresh, next_id)
    }

    /// Os jogos de hoje: decide os dos outros e prepara o do treinador (com `watch`, fica à
    /// espera em `live`). `quiet` não repete as notícias das trocas do adjunto (ao retomar
    /// um dia de jogo gravado, elas já estão nas notícias).
    fn start_day_matches(&mut self, mut fresh: Vec<NewsItem>, mut next_id: i32, quiet: bool) -> Result<Vec<NewsItem>> {
        // No app, cada dia de jogo tem o seu sorteio: o mesmo jogo recarregado não se repete
        self.draw = if self.fresh_draws { fresh_draw() } else { 0 };
        // Os jogos desta parte do dia (e os de antes que ficaram por jogar)
        let today: Vec<usize> = (0..self.matches.len())
            .filter(|&i| {
                let m = &self.matches[i];
                m.date == self.date && m.result.is_none() && Self::match_part(m) <= self.part
            })
            .collect();
        let mut games = Vec::new();
        let mut quick = Vec::new();
        let mut user = None;
        for &i in &today {
            // As ligas de fundo jogam pelo motor rápido (sem o treinador)
            let m = &self.matches[i];
            if self.comp_mode(m.competition_id) == leagues::LeagueMode::Background && m.home_id != self.club_id && m.away_id != self.club_id
            {
                quick.push((i, self.quick_result(i)?));
                continue;
            }
            let (mut live, side, changes) = self.prepare_match(i)?;
            if let Some(changes) = changes
                && !changes.is_empty()
                && !quiet
            {
                fresh.push(self.changes_news(next_id, &changes)?);
                next_id += 1;
            }
            if side.is_some() && self.watch {
                user = Some(games.len());
                live = live.detailed(engine::match_rng(self.match_seed() ^ 0x0F1A_7E55, self.matches[i].id));
            } else {
                live.play_out();
            }
            games.push((i, live));
        }
        let user_match = user.is_some();
        let extras = match user {
            Some(u) => Some(self.match_extras(games[u].0)?),
            None => None,
        };
        self.live = Some(LiveDay { games, quick, user: user.unwrap_or(usize::MAX), news: fresh, extras, talks: Vec::new() });
        if user_match {
            return Ok(Vec::new());
        }
        self.live_finish()
    }

    /// O motor rápido (o v1) das ligas de fundo: a força dos dois onzes que o adjunto
    /// escolheria hoje dá os golos esperados (com a torcida e o peso da camisa, como no motor
    /// por lances) e o resultado sai de um Poisson. Sem lances, notas nem lesões: só o
    /// resultado, para os dias passarem depressa.
    /// Empatado no total de um jogo que decide uma eliminatória, há prorrogação: mais um
    /// terço dos golos esperados (`true` no fim se a houve).
    fn quick_result(&self, i: usize) -> Result<(u8, u8, bool)> {
        let m = &self.matches[i];
        let (xh, xa) = self.pre_match_expected(m)?;
        let mut rng = engine::match_rng(self.match_seed() ^ 0x0FA5_7000, m.id);
        let (h, a) = (engine::poisson(xh, &mut rng), engine::poisson(xa, &mut rng));
        match self.decider(i) {
            Some(d) if d.extra_time && d.before[0] + h == d.before[1] + a => {
                Ok((h + engine::poisson(xh / 3.0, &mut rng), a + engine::poisson(xa / 3.0, &mut rng), true))
            }
            _ => Ok((h, a, false)),
        }
    }

    /// Se a partida `i` decide uma eliminatória (o jogo único ou a volta): os golos da ida, do
    /// lado de quem joga em casa, e se o regulamento tem prorrogação nessa ronda.
    pub(crate) fn decider(&self, i: usize) -> Option<Decider> {
        let m = &self.matches[i];
        let tie = m.tie?;
        if m.leg == 1 {
            return None;
        }
        let year = regulation::season_of(m.competition_id, &m.date);
        let mut before = [0u8; 2];
        for g in self.tie_games(m.competition_id, year, m.stage as usize, m.round, tie) {
            let Some((h, a)) = g.result.filter(|_| g.id != m.id) else { continue };
            let (x, y) = if g.home_id == m.home_id { (h, a) } else { (a, h) };
            before[0] += x;
            before[1] += y;
        }
        Some(Decider { before, extra_time: regulation::extra_time(m.competition_id, m.stage as usize, m.round) })
    }

    /// Golos esperados de uma partida com os onzes que o adjunto escolheria hoje, a torcida e
    /// o peso da camisa (o motor rápido e as odds do Próximo Jogo).
    fn pre_match_expected(&self, m: &Match) -> Result<(f64, f64)> {
        let strength = |club: i32| -> Result<engine::TeamStrength> {
            let state = self.club_state(club, Some(m.competition_id));
            Ok(engine::TeamStrength::from_tactics(&self.world.auto_tactics(club, Some(&state), None)?))
        };
        let (home, away) = (strength(m.home_id)?, strength(m.away_id)?);
        let (xh, xa) = if m.neutral { engine::expected_goals_neutral(&home, &away) } else { engine::expected_goals(&home, &away) };
        let o = self.occasion(m)?;
        Ok((xh * o.crowd * (1.0 + 0.03 * o.shirt), xa * (1.0 - 0.03 * o.shirt)))
    }

    /// A partida `i` de hoje com as equipas de agora: a partida, o lado do treinador e as
    /// trocas do adjunto no clube do treinador.
    #[allow(clippy::type_complexity)]
    fn prepare_match(&self, i: usize) -> Result<(LiveMatch, Option<usize>, Option<Vec<(Option<i32>, i32)>>)> {
        let (home, away) = (self.matches[i].home_id, self.matches[i].away_id);
        let comp = self.matches[i].competition_id;
        let (home_t, home_changes) = self.lineup(home, comp)?;
        let (away_t, away_changes) = self.lineup(away, comp)?;
        let fixture = self.matches[i].id;
        self.record_lineup(&home_t, away, fixture)?;
        self.record_lineup(&away_t, home, fixture)?;
        let side = if self.sacked() {
            None
        } else if home == self.club_id {
            Some(0)
        } else if away == self.club_id {
            Some(1)
        } else {
            None
        };
        // O adjunto só faz trocas táticas no time do treinador nas férias; com ele no jogo, quem troca é ele
        let user_ai = self.holiday.is_some();
        let rng = engine::match_rng(self.match_seed(), self.matches[i].id);
        let occasion = self.occasion(&self.matches[i])?;
        let mut live =
            LiveMatch::new(&self.world, self.fixture(&self.matches[i]), home_t, away_t, side, user_ai, rng)?.with_occasion(occasion);
        if let Some(d) = self.decider(i) {
            live = live.deciding(d);
        }
        // Amistoso (de clubes ou de seleções): substituições à vontade
        let comp = self.matches[i].competition_id;
        if comp == crate::regulation::CLUB_FRIENDLY || comp == internationals::FRIENDLY {
            live = live.friendly();
        }
        // O treinador provocou-os na conferência antes do jogo: o adversário vem mais motivado
        if let Some(s) = side
            && self.provoked(self.matches[i].id)?
        {
            live.motivate_side(1 - s, 1.0 + press::PROVOKED_BOOST);
        }
        Ok((live, side, home_changes.or(away_changes)))
    }

    /// No dia do jogo, antes do apito e da palestra, a escolha nova do treinador (feita no
    /// Plantel ou nas Tácticas) entra na partida dele: refaz-se com a mesma seed.
    fn refresh_user_match(&mut self) -> Result<()> {
        let Some(day) = &self.live else { return Ok(()) };
        let Some((i, m)) = day.games.get(day.user) else { return Ok(()) };
        if m.started() || !day.talks.is_empty() {
            return Ok(());
        }
        let i = *i;
        let (live, ..) = self.prepare_match(i)?;
        let live = live.detailed(engine::match_rng(self.match_seed() ^ 0x0F1A_7E55, self.matches[i].id));
        let day = self.live.as_mut().expect("dia de jogo");
        day.games[day.user].1 = live;
        Ok(())
    }

    /// Acaba os jogos do dia (o do treinador até ao fim, se ainda corre), guarda os
    /// resultados e o que deixaram nos jogadores, e entrega as notícias do dia.
    pub fn live_finish(&mut self) -> Result<Vec<NewsItem>> {
        let Some(mut day) = self.live.take() else { return Ok(Vec::new()) };
        let mut fresh = std::mem::take(&mut day.news);
        let mut next_id = self.news.iter().chain(&fresh).map(|n| n.id).max().unwrap_or(0) + 1;
        let date = self.date.clone();
        // Para as notícias do mundo: os líderes antes dos jogos e a Lista Preferencial
        let leaders = self.leaders()?;
        let shortlist = self.shortlist_ids()?;
        let mut internationals_played: Vec<String> = Vec::new();
        let living: std::collections::HashSet<i32> = self.living_clubs()?.into_iter().collect();
        self.day_scorers.clear();
        for (i, live) in &mut day.games {
            if !live.finished() {
                live.hand_over();
            }
            live.play_out();
            self.matches[*i].result = Some(live.score());
            self.matches[*i].extra_time = live.extra_time();
            self.matches[*i].pens = live.pens();
            self.settle_tie(*i);
            let played = self.matches[*i].clone();
            let national = internationals::is_national_comp(played.competition_id);
            if !national {
                self.gate(&played)?;
            }
            let sides = live.sides();
            let injuries = sides[0].injured.len() + sides[1].injured.len();
            self.records.push(MatchRecord { fixture_id: live.fixture.id, stats: live.stats(), subs: live.subs_made(), injuries });
            let goals: Vec<String> = (0..2).flat_map(|s| live.scorers(s)).map(|(_, name, minute)| format!("{name} ({minute})")).collect();
            if !goals.is_empty() {
                self.day_scorers.insert(live.fixture.id, goals.join(", "));
            }
            // As durações das lesões continuam o sorteio da partida
            let mut rng = engine::match_rng(self.match_seed() ^ 0x1E5A_0C0D, live.fixture.id);
            let comp = live.fixture.competition_id;
            let events = if comp == friendlies::CLUB_FRIENDLY {
                self.squads.after_friendly(sides, &date, comp, &mut rng)
            } else {
                self.squads.after_match(sides, &date, comp, &mut rng)
            };
            if self.comp_mode(comp) == leagues::LeagueMode::Play {
                self.log_events(&events, comp)?;
                live.quiet_stats(&mut engine::match_rng(self.match_seed() ^ 0x57A7_5000, live.fixture.id));
            }
            if national {
                let unemployed = self.sacked();
                self.international_match_done(live, &events, unemployed, &mut internationals_played, &mut fresh, &mut next_id)?;
            } else {
                self.excuse_internationals([played.home_id, played.away_id]);
            }
            for event in events {
                let news = match self.event_news(next_id, &event)? {
                    Some(n) => Some(n),
                    None => self.world_event_news(next_id, &event, &shortlist)?,
                };
                if let Some(n) = news {
                    fresh.push(n);
                    next_id += 1;
                }
            }
        }
        // O que ficou decidido hoje na liga do treinador (campeão, vagas, rebaixamento)
        self.clinch_news(&mut fresh, &mut next_id);
        // Os internacionais do treinador que jogaram hoje pelas selecções
        if !internationals_played.is_empty() {
            let title = match internationals_played.as_slice() {
                [one] => format!("{} jogou pela seleção", one.split(':').next().unwrap_or_default()),
                _ => "Os jogadores do clube nas seleções".to_string(),
            };
            let body = format!("Jogaram hoje pelas seleções:\n\n{}", internationals_played.join("\n"));
            fresh.push(self.news_item(next_id, "message", title, body));
            next_id += 1;
        }
        for (k, (i, live)) in day.games.iter().enumerate() {
            // A partida inteira para a ficha (o do treinador com o estádio do dia)
            let mut view = live.view(&[]);
            let extras = if k == day.user { day.extras.clone() } else { None };
            let extras = match extras {
                Some(x) => x,
                None => self.match_extras(*i)?,
            };
            view.venue = extras.venue;
            view.city = extras.city;
            view.weather = extras.weather;
            view.referee = extras.referee;
            view.attendance = extras.attendance;
            view.user_side = None;
            self.store_report(live.fixture.id, view)?;
            let m = &self.matches[*i];
            if self.comp_mode(m.competition_id) == leagues::LeagueMode::Play && !internationals::is_national_comp(m.competition_id) {
                self.record_match(m.id, m.competition_id, [m.home_id, m.away_id], [live.player_lines(0), live.player_lines(1)])?;
                // Substituídos, fora da posição: nos clubes onde corre a insatisfação (o amigável não conta)
                if m.competition_id != friendlies::CLUB_FRIENDLY {
                    let (home, away) = (m.home_id, m.away_id);
                    for (side, club, other) in [(0, home, away), (1, away, home)] {
                        if living.contains(&club) {
                            let against = self.club(other).short_name;
                            self.match_moods(club, &live.player_lines(side), &against)?;
                        }
                    }
                }
            }
            let m = &self.matches[*i];
            if (m.home_id == self.club_id || m.away_id == self.club_id) && !self.sacked() {
                fresh.push(self.result_news(next_id, m, live));
                next_id += 1;
                // Um resultado expressivo sai na imprensa
                if let Some(n) = self.result_press(next_id, m)? {
                    fresh.push(n);
                    next_id += 1;
                }
                // Um amigável não mexe na moral do resultado individual, na direcção nem na imprensa
                if m.competition_id == friendlies::CLUB_FRIENDLY {
                    continue;
                }
                let (h, a) = live.score();
                let (ours, theirs) = if m.home_id == self.club_id { (h, a) } else { (a, h) };
                // Expulsões e cartões: motivo para uma queixa à Liga
                let ours_side = if m.home_id == self.club_id { 0 } else { 1 };
                let side = &live.sides()[ours_side];
                self.log_match(&side.sent_off, &live.ratings(ours_side))?;
                let grievance = league_meeting::Grievance {
                    fixture: m.id,
                    sent_off: side.sent_off.first().copied(),
                    yellows: side.yellows.len(),
                    competition: m.competition_id,
                };
                let (fixture, opp) = (m.id, if m.home_id == self.club_id { m.away_id } else { m.home_id });
                let ratings = live.ratings(ours_side);
                let sent_off = grievance.sent_off.is_some();
                self.board_result(ours as i32, theirs as i32, &mut fresh, &mut next_id)?;
                self.note_grievance(&grievance)?;
                self.post_match_press(fixture, opp, (ours as i32, theirs as i32), sent_off, &ratings, &mut fresh, &mut next_id)?;
            }
        }
        // As ligas de fundo: só o resultado
        for &(i, (h, a, extra)) in &day.quick {
            self.matches[i].result = Some((h, a));
            self.matches[i].extra_time = extra;
            self.settle_tie(i);
            let played = self.matches[i].clone();
            self.gate(&played)?;
        }
        // Os resultados de hoje que chamam a atenção nas competições do treinador
        let today: Vec<usize> = day.games.iter().map(|(i, _)| *i).chain(day.quick.iter().map(|(i, _)| *i)).collect();
        self.result_headlines(&today, &leaders, &mut fresh, &mut next_id)?;
        // Rondas e fases que acabaram hoje passam à seguinte; as competições que acabaram têm campeão
        let mut played: Vec<i32> = today.iter().map(|&i| self.matches[i].competition_id).collect();
        played.sort_unstable();
        played.dedup();
        for comp in self.progress(&played, &mut fresh, &mut next_id)? {
            if internationals::is_national_comp(comp) {
                // As eliminatórias não têm campeão
                if regulation::get(comp).is_some_and(|r| r.qualifying) {
                    continue;
                }
                self.international_finished(comp)?;
            } else {
                self.prizes(comp, self.current_season(comp))?;
                self.record_honours(comp)?;
                self.title_reputation(comp)?;
                self.season_awards(comp, &mut fresh, &mut next_id)?;
                self.form_reputation(comp)?;
            }
            if let Some(n) = self.champion_news(next_id, comp)? {
                fresh.push(n);
                next_id += 1;
            }
            // O título do treinador: a festa da torcida e os parabéns da Diretoria
            self.title_party(comp, &mut fresh, &mut next_id)?;
            // O fim da liga do treinador: o resumo da temporada
            self.season_review(comp, &mut fresh, &mut next_id)?;
        }
        self.fresh_ids(&mut fresh);
        for n in &fresh {
            self.news.insert(0, n.clone());
        }
        fresh.reverse();
        self.unsaved = true;
        Ok(fresh)
    }

    /// "Continuar Jogo": avança dia a dia até haver notícias (o jogo do treinador, o fim
    /// de uma competição...), até à véspera de um jogo do treinador (para ver o Próximo
    /// Jogo antes de o jogar) ou até [`MAX_IDLE_DAYS`] dias sem nada.
    pub fn advance_to_next_event(&mut self) -> Result<Vec<NewsItem>> {
        for idle in 0..MAX_IDLE_DAYS * 3 {
            let (news, stop) = self.advance_step(idle)?;
            if stop {
                return Ok(news);
            }
        }
        Ok(Vec::new())
    }

    /// Um dia do Continuar Jogo (a tela avança dia a dia para mostrar os resultados na barra
    /// de baixo): `idle` é quantos dias já passaram sem nada. Devolve as notícias do dia e se
    /// o Continuar Jogo pára aqui: notícias (menos as das reservas), o jogo do treinador
    /// (hoje ou amanhã) ou [`MAX_IDLE_DAYS`] dias sem nada.
    pub fn advance_step(&mut self, idle: i32) -> Result<(Vec<NewsItem>, bool)> {
        let news = self.advance_part()?;
        // Qualquer notícia pára o Continuar Jogo, como no CM (as Transferências do dia também);
        // só os resultados das reservas e os temas que o treinador tirou (assinaturas) não
        let quiet = |n: &NewsItem| n.quiet || n.link.as_deref().is_some_and(|l| l.starts_with("sheet:"));
        if news.iter().any(|n| !quiet(n)) || self.live.is_some() {
            return Ok((news, true));
        }
        // À noite, na véspera de um jogo do treinador
        let tomorrow = date::add_days(&self.date, 1).unwrap_or_default();
        let ours_tomorrow = self.part == NIGHT
            && self.matches.iter().any(|m| m.date == tomorrow && (m.home_id == self.club_id || m.away_id == self.club_id));
        Ok((Vec::new(), ours_tomorrow || idle + 1 >= MAX_IDLE_DAYS * 3))
    }

    /// Os resultados de hoje para o "Processando", primeiro os do país do treinador (até 60),
    /// com os autores dos golos quando o jogo passou pelo motor completo.
    pub fn day_results(&self) -> Vec<DayResult> {
        let own: Option<i32> =
            self.world.conn.query_row("SELECT nation_id FROM clubs WHERE id = ?", [self.club_id], |r| r.get(0)).unwrap_or(None);
        let mut out: Vec<(bool, DayResult)> = self
            .matches
            .iter()
            .filter(|m| m.date == self.date && Self::match_part(m) == self.part)
            .filter_map(|m| {
                let (h, a) = m.result?;
                let nation = self.comp_nations.get(&m.competition_id).copied();
                let line = DayResult {
                    competition: self.competitions.get(&m.competition_id).cloned().unwrap_or_default(),
                    home: self.club(m.home_id).short_name,
                    away: self.club(m.away_id).short_name,
                    score: format!("{h}-{a}{}", score_suffix(m)),
                    scorers: self.day_scorers.get(&m.id).cloned().unwrap_or_default(),
                };
                Some((nation.is_none() || nation != own, line))
            })
            .collect();
        out.sort_by_key(|a| a.0);
        out.into_iter().map(|(_, r)| r).take(60).collect()
    }

    /// Os resultados dos jogos que passam no filtro, primeiro os do país do treinador (até 60).
    fn results_where(&self, keep: impl Fn(&Match) -> bool) -> Vec<String> {
        let own: Option<i32> =
            self.world.conn.query_row("SELECT nation_id FROM clubs WHERE id = ?", [self.club_id], |r| r.get(0)).unwrap_or(None);
        let mut out: Vec<(bool, String)> = self
            .matches
            .iter()
            .filter(|m| keep(m))
            .filter_map(|m| {
                let (h, a) = m.result?;
                let nation = self.comp_nations.get(&m.competition_id).copied();
                let home = self.club(m.home_id).short_name;
                let away = self.club(m.away_id).short_name;
                let comp = self.competitions.get(&m.competition_id).cloned().unwrap_or_default();
                Some((nation.is_none() || nation != own, format!("{comp}: {home} {h}-{a} {away}")))
            })
            .collect();
        out.sort_by_key(|a| a.0);
        out.into_iter().map(|(_, s)| s).take(60).collect()
    }

    /// A disponibilidade de um plantel: os castigados (player_setup.cfg) não jogam; no do
    /// treinador, também quem está fora (de folga ou ausente sem permissão).
    pub(super) fn club_state(&self, club: i32, comp: Option<i32>) -> SquadState {
        // Uma selecção: os convocados
        if self.is_national_team(club) {
            return self.national_state(club, comp);
        }
        let mut state = self.squads.squad_state(club, comp);
        let mut out = self.banned_players();
        // Fora na selecção
        out.extend(self.away_internationals());
        if club == self.club_id {
            out.extend(self.absent_players());
        }
        // Já jogou esta continental por outro clube nesta época
        if let Some(comp) = comp {
            out.extend(self.cup_tied(club, comp).unwrap_or_default());
        }
        for id in out {
            if let Some(a) = state.get_mut(&id) {
                a.injured = true;
            }
        }
        state
    }

    /// A equipa de um clube para o jogo de hoje. No clube do treinador, a escolha dele
    /// (com os indisponíveis trocados pelo adjunto, devolvidos em `Some(trocas)`).
    fn lineup(&self, club: i32, comp: i32) -> Result<(ClubTactics, Option<Vec<(Option<i32>, i32)>>)> {
        let state = self.club_state(club, Some(comp));
        if club != self.club_id || self.sacked() {
            return Ok((self.world.auto_tactics(club, Some(&state), None)?, None));
        }
        // Sem número só joga quem o treinador escolheu (e aí o jogo espera o número): o adjunto,
        // ao escalar ou cobrir um indisponível, não os põe (um reforço chegado no dia, por exemplo)
        let chosen: HashSet<i32> = match &self.selection {
            Some(sel) if !sel.auto => sel.starters.iter().flatten().chain(&sel.bench).copied().collect(),
            _ => HashSet::new(),
        };
        let mut pick = state.clone();
        for id in self.unnumbered()? {
            if let Some(a) = pick.get_mut(&id).filter(|_| !chosen.contains(&id)) {
                a.injured = true;
            }
        }
        match &self.selection {
            Some(sel) if !sel.auto => {
                let mut sel = sel.clone();
                let changes = self.world.cover_unavailable(club, &mut sel, &pick)?;
                Ok((self.world.tactics_from_selection(club, &sel, Some(&state))?, Some(changes)))
            }
            Some(sel) => Ok((self.world.assistant_tactics(club, Some(&pick), sel)?, None)),
            None => Ok((self.world.auto_tactics(club, Some(&pick), None)?, None)),
        }
    }

    /// Guarda a escalação de um clube neste jogo (para o Último Jogo das Tácticas).
    fn record_lineup(&self, t: &ClubTactics, opponent: i32, fixture: i32) -> Result<()> {
        let mut sel = t.selection();
        sel.positions = t.starters.iter().map(|s| [s.x, s.y]).collect();
        sel.auto = false;
        self.world.conn.execute(
            "INSERT OR REPLACE INTO last_lineups (club_id, fixture, opponent, date, selection) VALUES (?, ?, ?, ?, ?)",
            params![t.club_id, fixture, opponent, self.date, serde_json::to_string(&sel).unwrap_or_default()],
        )?;
        Ok(())
    }

    /// O Último Jogo das Tácticas: a escalação do último jogo do clube (sem os que já não são
    /// do plantel), só para ver.
    pub fn last_lineup(&self, club: i32) -> Result<Option<LastLineup>> {
        let row: Option<(i32, String, String)> = self
            .world
            .conn
            .query_row("SELECT opponent, date, selection FROM last_lineups WHERE club_id = ?", [club], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .optional()?;
        let Some((opponent, date, json)) = row else { return Ok(None) };
        let Ok(mut sel) = serde_json::from_str::<Selection>(&json) else { return Ok(None) };
        let squad: Vec<i32> = self
            .world
            .conn
            .prepare_cached("SELECT id FROM people WHERE club_id = ? AND is_player = 1")?
            .query_map([club], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for s in &mut sel.starters {
            if s.is_some_and(|p| !squad.contains(&p)) {
                *s = None;
            }
        }
        sel.bench.retain(|p| squad.contains(p));
        let mut tactics = self.world.tactics_from_selection(club, &sel, None)?;
        self.mark_key_players(&mut tactics)?;
        Ok(Some(LastLineup { opponent: self.club(opponent), date, tactics }))
    }

    /// Tácticas de um clube agora: o do treinador é editável; os outros, o que o adjunto escolheria.
    pub fn club_tactics(&self, club: i32) -> Result<ClubTactics> {
        let state = self.club_state(club, self.next_competition(club));
        let mut t = match (&self.selection, club == self.club_id) {
            (Some(sel), true) if !sel.auto => self.world.tactics_from_selection(club, sel, Some(&state))?,
            (Some(sel), true) => self.world.assistant_tactics(club, Some(&state), sel)?,
            _ => self.world.auto_tactics(club, Some(&state), None)?,
        };
        t.editable = club == self.club_id;
        self.mark_key_players(&mut t)?;
        Ok(t)
    }

    /// Como ficaria a equipa com esta escolha (sem gravar): para a tela de Tácticas.
    pub fn preview_selection(&self, sel: &Selection) -> Result<ClubTactics> {
        let state = self.club_state(self.club_id, self.next_competition(self.club_id));
        let mut t = if sel.auto {
            self.world.assistant_tactics(self.club_id, Some(&state), sel)?
        } else {
            self.world.tactics_from_selection(self.club_id, sel, Some(&state))?
        };
        t.editable = true;
        self.mark_key_players(&mut t)?;
        Ok(t)
    }

    /// Põe ou tira um jogador da escolha e mostra como fica (sem gravar).
    pub fn toggle_player(&self, sel: &Selection, player: i32) -> Result<ClubTactics> {
        let mut sel = sel.clone();
        let before: Vec<i32> = sel.starters.iter().flatten().chain(&sel.bench).copied().collect();
        self.world.toggle_player(self.club_id, &mut sel, player)?;
        self.check_numbered(&before, &sel)?;
        self.preview_selection(&sel)
    }

    /// Carregar Táctica: a escolha com as posições, setas e instruções da táctica; os mesmos
    /// titulares, arrumados pelas funções novas, com as instruções individuais de cada função.
    pub fn load_tactic(&self, sel: &Selection, t: &crate::tactic_file::SavedTactic) -> Result<Selection> {
        let mut out = crate::tactic_file::apply(t, sel);
        self.world.place_starters(self.club_id, &mut out)?;
        if !t.orders.is_empty() {
            out.orders = t.orders.iter().filter(|o| o.0 < 11).map(|&(slot, orders)| crate::tactics::PlayerOrder { slot, orders }).collect();
        }
        Ok(out)
    }

    /// Grava a escolha do treinador (Ok na tela de Tácticas).
    pub fn set_selection(&mut self, sel: Selection) -> Result<ClubTactics> {
        let before: Vec<i32> =
            self.selection.as_ref().map_or(Vec::new(), |s| s.starters.iter().flatten().chain(&s.bench).copied().collect());
        self.check_numbered(&before, &sel)?;
        let t = self.preview_selection(&sel)?;
        self.selection = Some(sel);
        self.unsaved = true;
        self.refresh_user_match()?;
        Ok(t)
    }

    /// Condição, moral, lesão e castigos de um jogador de um clube vivo.
    pub fn player_status(&self, id: i32) -> Option<PlayerStatus> {
        let mut s = self.squads.status(id)?;
        s.unhappy = self.unhappy_reasons(id).unwrap_or_default();
        s.club_unhappy = self.club_unhappy_reasons(id).unwrap_or_default();
        s.cup_tied = self.cup_tied_competitions(id).unwrap_or_default();
        if let Ok(Some((kind, until))) = self.absence(id) {
            s.absence = Some(kind);
            s.absence_until = Some(until);
        }
        s.can_leave = self.can_give_leave(id).unwrap_or(false);
        s.retiring = self.retiring(id).ok().flatten().is_some();
        Some(s)
    }

    fn person_name(&self, id: i32) -> Result<String> {
        // A alcunha dada pelo treinador, se houver
        let name: String = self.world.conn.query_row(
            "SELECT COALESCE((SELECT nickname FROM nicknames WHERE person_id = p.id), p.display_name) FROM people p WHERE p.id = ?",
            [id],
            |r| r.get(0),
        )?;
        self.cite(id, &name);
        Ok(name)
    }

    /// Ids novos para as notícias de `fresh` que coincidem com as já guardadas: há funções que
    /// gravam direto em `self.news` a meio do dia (o "firma acordo com" de uma transferência
    /// que se consuma na abertura da janela), com ids que as de `fresh` também usaram. Dois
    /// itens com o mesmo id abriam a notícia errada e não deixavam salvar.
    pub(super) fn fresh_ids(&self, fresh: &mut [NewsItem]) {
        let mut used: HashSet<i32> = self.news.iter().map(|n| n.id).collect();
        let mut next = used.iter().chain(fresh.iter().map(|n| &n.id)).copied().max().unwrap_or(0) + 1;
        for n in fresh {
            if !used.insert(n.id) {
                n.id = next;
                used.insert(next);
                next += 1;
            }
        }
    }

    fn news_item(&self, id: i32, kind: &str, title: String, body: String) -> NewsItem {
        let people = self.cited_in(&title, &body);
        NewsItem {
            id,
            date: self.date.clone(),
            kind: kind.into(),
            title,
            body,
            read: false,
            offer_id: None,
            link: None,
            awaiting: false,
            part: self.part,
            quiet: false,
            people,
        }
    }

    /// Lesões e suspensões dos jogadores do treinador.
    fn event_news(&self, id: i32, event: &Event) -> Result<Option<NewsItem>> {
        Ok(match event {
            // Os de enchimento não dão notícia
            Event::Injured { player, .. } | Event::Suspended { player, .. } if self.is_ghost(*player) => None,
            Event::Injured { player, club, injury, days } if *club == self.club_id => {
                let name = self.person_name(*player)?;
                let back = self.squads.state(*player).injury_until.map(|d| cm_date(&d)).unwrap_or_default();
                Some(self.news_item(
                    id,
                    "injury",
                    format!("{name} lesionado"),
                    format!(
                        "{name} sofreu uma lesão no jogo de hoje: {}.\n\nO departamento médico prevê cerca de {days} dias de recuperação (volta em {back}).",
                        injury.to_lowercase()
                    ),
                ))
            }
            Event::Suspended { player, club, red } if *club == self.club_id => {
                let name = self.person_name(*player)?;
                let why = if *red { "foi expulso" } else { "viu o terceiro cartão amarelo" };
                Some(self.news_item(id, "injury", format!("{name} suspenso"), format!("{name} {why} e cumpre um jogo de suspensão.")))
            }
            _ => None,
        })
    }

    /// Porque é que um jogador do treinador fica fora do jogo de hoje.
    fn why_out(&self, id: i32) -> Result<&'static str> {
        let st = self.squads.state(id);
        Ok(if st.injury.is_some() {
            "lesionado"
        } else if self.away_internationals().contains(&id) {
            "na seleção"
        } else if let Some((kind, _)) = self.absence(id)? {
            if kind == "leave" { "de folga" } else { "ausente" }
        } else if self.unnumbered()?.contains(&id) {
            "sem número"
        } else if st.suspended_in(None) > 0 || self.banned_players().contains(&id) {
            "suspenso"
        } else {
            "não inscrito nesta competição"
        })
    }

    /// O adjunto mexeu na equipa porque havia indisponíveis.
    fn changes_news(&self, id: i32, changes: &[(Option<i32>, i32)]) -> Result<NewsItem> {
        let mut lines = Vec::new();
        for &(out, inn) in changes {
            let inn = self.person_name(inn)?;
            lines.push(match out {
                Some(out) => {
                    let why = self.why_out(out)?;
                    format!("Sai {} ({why}), entra {inn}.", self.person_name(out)?)
                }
                None => format!("Entra {inn} para completar o time."),
            });
        }
        Ok(self.news_item(
            id,
            "message",
            "Alterações no time".into(),
            format!("O seu auxiliar fez alterações no time para o jogo de hoje:\n\n{}", lines.join("\n")),
        ))
    }

    /// O que rodeia uma partida: decisiva (eliminatória ou clássico entre rivais), a lotação
    /// do estádio da casa e as reputações dos dois clubes (o peso da camisa).
    fn occasion(&self, m: &Match) -> Result<Occasion> {
        let facts = |id: i32| -> Result<(i32, Option<i32>, [Option<i32>; 3])> {
            Ok(self
                .world
                .conn
                .prepare_cached(
                    "SELECT COALESCE(c.reputation, 0), s.capacity, c.rival1_id, c.rival2_id, c.rival3_id
                     FROM clubs c LEFT JOIN stadiums s ON s.id = c.stadium_id WHERE c.id = ?",
                )?
                .query_row([id], |r| Ok((r.get(0)?, r.get(1)?, [r.get(2)?, r.get(3)?, r.get(4)?])))?)
        };
        let (home_rep, capacity, home_rivals) = facts(m.home_id)?;
        let (away_rep, _, away_rivals) = facts(m.away_id)?;
        let derby = home_rivals.contains(&Some(m.away_id)) || away_rivals.contains(&Some(m.home_id));
        Ok(Occasion::new(m.tie.is_some() || derby, m.neutral, capacity, home_rep, away_rep))
    }

    /// Competição do próximo jogo de um clube (para saber quem está castigado).
    fn next_competition(&self, club: i32) -> Option<i32> {
        self.matches
            .iter()
            .filter(|m| m.result.is_none() && m.date.as_str() >= self.date.as_str() && (m.home_id == club || m.away_id == club))
            .min_by(|a, b| a.date.cmp(&b.date).then(a.id.cmp(&b.id)))
            .map(|m| m.competition_id)
    }

    fn competition_name(&self, id: i32) -> &str {
        self.competitions.get(&id).map_or("Liga", String::as_str)
    }

    /// "da Série A", "do Campeonato Paulista".
    fn of_competition(&self, id: i32) -> String {
        of_name(self.competition_name(id))
    }

    /// "a Série A", "o Campeonato Paulista".
    fn the_competition(&self, id: i32) -> String {
        let name = self.competition_name(id);
        let article = match article(name) {
            "do" => "o",
            "das" => "as",
            _ => "a",
        };
        format!("{article} {name}")
    }

    /// Um clube por id: dos clubes vivos em memória ou, para um que acabou de entrar numa
    /// competição (sorteios da nova época), do banco.
    fn club(&self, id: i32) -> ClubRef {
        self.clubs.get(&id).cloned().or_else(|| self.world.club_ref(Some(id)).ok().flatten()).unwrap_or_else(|| ClubRef {
            id,
            name: format!("clube {id}"),
            short_name: format!("clube {id}"),
            fg: None,
            bg: None,
        })
    }

    fn fixture(&self, m: &Match) -> Fixture {
        Fixture {
            id: m.id,
            competition_id: m.competition_id,
            competition: if m.competition_id == friendlies::CLUB_FRIENDLY {
                self.friendly_name(m)
            } else {
                self.competition_name(m.competition_id).into()
            },
            round: m.round,
            date: m.date.clone(),
            time: Self::kickoff(m).into(),
            home: self.club(m.home_id),
            away: self.club(m.away_id),
            home_goals: m.result.map(|r| r.0 as i32),
            away_goals: m.result.map(|r| r.1 as i32),
            label: self.match_label(m),
            season: regulation::season_label(m.competition_id, regulation::season_of(m.competition_id, &m.date)),
            neutral: m.neutral,
            home_pens: m.pens.map(|r| r.0 as i32),
            away_pens: m.pens.map(|r| r.1 as i32),
            extra_time: m.extra_time,
            knockout: m.tie.is_some(),
            home_tag: m.tie.and_then(|_| self.knockout_tag(m.competition_id, m.home_id)),
            away_tag: m.tie.and_then(|_| self.knockout_tag(m.competition_id, m.away_id)),
            first_leg: self.first_leg(m),
        }
    }

    /// Ficha do "Próximo Jogo" para uma partida.
    /// O estádio, a cidade, o tempo e o gramado de uma partida (o tempo é um sorteio fixo por
    /// partida, pela estação do ano no Brasil).
    fn venue_and_weather(&self, m: &Match) -> Result<(Option<String>, Option<String>, String, &'static str)> {
        // Campo neutro (finais): um dos maiores estádios do país da competição (o maior) ou do
        // continente (um dos 8, fixo por partida), sem ser o de nenhum dos dois clubes
        let neutral: Vec<(Option<String>, Option<String>, bool, bool)> = if m.neutral {
            let mut st = self.world.conn.prepare_cached(
                "SELECT s.name, ci.name, COALESCE(s.retractable_roof, 0) <> 0, k.nation_id IS NOT NULL
                 FROM competitions k JOIN stadiums s JOIN cities ci ON ci.id = s.city_id JOIN nations n ON n.id = ci.nation_id
                 WHERE k.id = ?1 AND (ci.nation_id = k.nation_id OR (k.nation_id IS NULL AND n.continent_id = k.continent_id))
                   AND s.id NOT IN (SELECT stadium_id FROM clubs WHERE id IN (?2, ?3) AND stadium_id IS NOT NULL)
                 ORDER BY s.capacity DESC LIMIT 8",
            )?;
            st.query_map([m.competition_id, m.home_id, m.away_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<rusqlite::Result<_>>()?
        } else {
            Vec::new()
        };
        let pick = match neutral.first() {
            Some(&(_, _, _, true)) => Some(0),
            Some(_) => {
                Some((rand_core::RngCore::next_u64(&mut engine::match_rng(self.seed ^ 0x4E37_7241, m.id)) % neutral.len() as u64) as usize)
            }
            None => None,
        };
        let (venue, city, roof): (Option<String>, Option<String>, bool) = if let Some(i) = pick {
            let (v, c, r, _) = neutral[i].clone();
            (v, c, r)
        } else {
            self.world.conn.query_row(
                "SELECT s.name, ci.name, COALESCE(s.retractable_roof, 0) <> 0 FROM clubs c LEFT JOIN stadiums s ON s.id = c.stadium_id
             LEFT JOIN cities ci ON ci.id = s.city_id WHERE c.id = ?",
                [m.home_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?
        };
        // Tempo: estação do ano no Brasil e um sorteio fixo por partida
        let mut rng = engine::match_rng(self.seed ^ 0x7E47_4E52, m.id);
        let roll = |rng: &mut ChaCha8Rng| engine::uniform(rng);
        let month: u32 = m.date.get(5..7).and_then(|v| v.parse().ok()).unwrap_or(7);
        let (min, max) = match month {
            12 | 1 | 2 => (24, 34),
            3..=5 => (20, 30),
            6..=8 => (14, 26),
            _ => (18, 29),
        };
        let temp = min + (roll(&mut rng) * (max - min + 1) as f64) as i32;
        let sky = roll(&mut rng);
        let (weather, pitch) = if sky < 0.55 {
            ("Seco", "Normais")
        } else if sky < 0.78 {
            ("Nublado", "Normais")
        } else if roof {
            // O telhado retráctil fecha-se: a chuva não molha o relvado
            ("Chuva (telhado fechado)", "Normais")
        } else if sky < 0.95 {
            ("Chuva", "Molhado")
        } else {
            ("Chuva forte", "Encharcado")
        };
        Ok((venue, city, format!("{weather}, {temp}°C"), pitch))
    }

    pub fn match_preview(&self, fixture_id: i32) -> Result<MatchPreview> {
        let m = self.matches.iter().find(|m| m.id == fixture_id).ok_or_else(|| Error::NotFound(format!("partida {fixture_id}")))?;
        let (venue, city, weather, pitch) = self.venue_and_weather(m)?;
        let mut met: Vec<Match> = self
            .matches
            .iter()
            .filter(|o| {
                o.result.is_some()
                    && o.date < m.date
                    && ((o.home_id == m.home_id && o.away_id == m.away_id) || (o.home_id == m.away_id && o.away_id == m.home_id))
            })
            .cloned()
            .collect();
        met.sort_by(|a, b| a.date.cmp(&b.date).then(a.id.cmp(&b.id)));
        let meetings_table =
            if met.is_empty() { Vec::new() } else { league::standings(&met, &[self.club(m.home_id), self.club(m.away_id)]) };

        let news = |club: i32| -> Result<Vec<PlayerNews>> {
            let mut out = Vec::new();
            let mut ids: Vec<i32> = self.squads.traits.iter().filter(|(_, t)| t.club_id == club).map(|(&id, _)| id).collect();
            ids.sort_unstable();
            for id in ids {
                let st = self.squads.state(id);
                if let Some(injury) = &st.injury {
                    let back = st.injury_until.as_deref().map(cm_date).unwrap_or_default();
                    let text = format!("lesionado ({}, volta em {back})", injury.to_lowercase());
                    out.push(PlayerNews { id, name: self.person_name(id)?, text });
                } else if st.suspended_in(Some(m.competition_id)) > 0 {
                    out.push(PlayerNews { id, name: self.person_name(id)?, text: "suspenso".into() });
                }
            }
            Ok(out)
        };
        Ok(MatchPreview {
            fixture: self.fixture(m),
            venue,
            city,
            meetings: met.iter().map(|o| self.fixture(o)).collect(),
            meetings_table,
            progress: self.league_progress(m),
            weather,
            pitch: pitch.into(),
            home_news: news(m.home_id)?,
            away_news: news(m.away_id)?,
            // Só para mostrar: se a força não se calcular, a ficha sai sem odds
            odds: if m.result.is_none() { self.pre_match_expected(m).ok().map(|(h, a)| match_analysis::decimal_odds(h, a)) } else { None },
        })
    }

    /// Calendário de uma competição viva, por jornada (vazio nas outras).
    pub fn fixtures(&self, competition_id: i32) -> Vec<Fixture> {
        self.season_matches().filter(|m| m.competition_id == competition_id).map(|m| self.fixture(m)).collect()
    }

    /// Partidas de um clube, por data.
    pub fn club_fixtures(&self, club_id: i32) -> Vec<Fixture> {
        let mine = |m: &&Match| m.home_id == club_id || m.away_id == club_id;
        // Os amigáveis (do ano civil) contam desde o início da época do clube (a de julho também)
        let start = self.season_start(Some(club_id)).unwrap_or_default();
        let friendly = |m: &&Match| m.competition_id == friendlies::CLUB_FRIENDLY;
        let mut out: Vec<&Match> = self
            .season_matches()
            .filter(|m| mine(m) && !friendly(m))
            .chain(self.matches.iter().filter(|m| mine(m) && friendly(m) && m.date >= start))
            .collect();
        out.sort_by(|a, b| a.date.cmp(&b.date).then(a.id.cmp(&b.id)));
        out.into_iter().map(|m| self.fixture(m)).collect()
    }

    /// Classificação da 1ª fase de uma competição viva, se for de pontos corridos (vazia nas outras).
    /// A etiqueta de um clube num jogo de mata-mata: o código do país nas competições
    /// internacionais (continentais e de seleções) e a divisão nas copas nacionais.
    fn knockout_tag(&self, comp: i32, club: i32) -> Option<String> {
        use crate::league::{CHAMPIONS_LEAGUE, EUROPA_LEAGUE, LIBERTADORES, SUL_AMERICANA};
        let international =
            [CHAMPIONS_LEAGUE, EUROPA_LEAGUE, LIBERTADORES, SUL_AMERICANA].contains(&comp) || internationals::is_national_comp(comp);
        let sql = if international {
            "SELECT n.code FROM clubs c JOIN nations n ON n.id = c.nation_id WHERE c.id = ?"
        } else {
            "SELECT COALESCE(NULLIF(k.short_name, ''), k.name) FROM clubs c JOIN competitions k ON k.id = c.division_id WHERE c.id = ?"
        };
        self.world.conn.query_row(sql, [club], |r| r.get::<_, Option<String>>(0)).ok().flatten()
    }

    pub fn table(&self, competition_id: i32) -> Vec<StandingRow> {
        let mut rows = self.stage_table(competition_id, self.current_season(competition_id), 0, None);
        self.mark_clinched(competition_id, &mut rows);
        rows
    }

    /// Notícia do resultado do jogo do treinador, com a posição na tabela e os marcadores.
    fn result_news(&self, id: i32, m: &Match, live: &LiveMatch) -> NewsItem {
        let (hg, ag) = m.result.unwrap_or((0, 0));
        let (home, away) = (self.club(m.home_id), self.club(m.away_id));
        let at_home = m.home_id == self.club_id;
        let (ours, theirs, gf, ga) = if at_home { (&home, &away, hg, ag) } else { (&away, &home, ag, hg) };
        let place = if at_home { "em casa" } else { "fora" };
        let what = if gf > ga {
            format!("O {} venceu o {} {place} por {gf}-{ga}.", ours.short_name, theirs.short_name)
        } else if gf == ga {
            format!("O {} empatou {place} com o {}: {gf}-{ga}.", ours.short_name, theirs.short_name)
        } else {
            format!("O {} perdeu {place} com o {} por {gf}-{ga}.", ours.short_name, theirs.short_name)
        };
        let table = if m.competition_id == friendlies::CLUB_FRIENDLY { Vec::new() } else { self.table_for(m) };
        let standing = table
            .iter()
            .find(|r| r.club.id == self.club_id)
            .map(|r| format!("\n\nCom este resultado, o {} está em {}º lugar com {} pontos.", ours.short_name, r.position, r.points))
            .unwrap_or_default();
        let extra = if m.extra_time { " O jogo foi para a prorrogação." } else { "" };
        let pens = m
            .pens
            .map(|(h, a)| {
                let (pf, pa) = if at_home { (h, a) } else { (a, h) };
                let how = if pf > pa { "passou" } else { "foi eliminado" };
                format!(" Nos pênaltis, o {} {how} ({pf}-{pa}).", ours.short_name)
            })
            .unwrap_or_default();
        let mut scorers = String::new();
        for (side, club) in [(0, &home), (1, &away)] {
            let goals = live.scorers(side);
            if !goals.is_empty() {
                let list: Vec<String> = goals
                    .iter()
                    .map(|(id, n, min)| {
                        self.cite(*id, n);
                        format!("{n} {min}'")
                    })
                    .collect();
                scorers += &format!("\n{}: {}", club.short_name, list.join(", "));
            }
        }
        if !scorers.is_empty() {
            scorers = format!("\n\nGols:{scorers}");
        }
        let (comp, label) = (self.fixture(m).competition, self.match_label(m));
        let head = if comp == label { comp } else { format!("{comp}, {label}") };
        self.news_item(
            id,
            "competition",
            format!("{} {hg}-{ag} {}{}", home.short_name, away.short_name, score_suffix(m)),
            format!("{head}.\n\n{what}{extra}{pens}{scorers}{standing}"),
        )
    }

    /// Como se decidiu a final entre `winner` e `second`: " nos pênaltis (4-3)", " na
    /// prorrogação" ou nada.
    fn final_decided(&self, comp: i32, year: i32, winner: i32, second: i32) -> String {
        let last = self
            .year_matches(comp, year)
            .filter(|m| m.tie.is_some() && [m.home_id, m.away_id].contains(&winner) && [m.home_id, m.away_id].contains(&second))
            .max_by(|a, b| a.date.cmp(&b.date).then(a.leg.cmp(&b.leg)));
        match last {
            Some(m) => match m.pens {
                Some((h, a)) => {
                    let (w, l) = if m.home_id == winner { (h, a) } else { (a, h) };
                    format!(" nos pênaltis ({w}-{l})")
                }
                None if m.extra_time => " na prorrogação".into(),
                None => String::new(),
            },
            None => String::new(),
        }
    }

    /// Notícia do campeão, com o que aconteceu à equipa do treinador.
    fn champion_news(&self, id: i32, competition_id: i32) -> Result<Option<NewsItem>> {
        let year = self.current_season(competition_id);
        let Some((winner, second, _)) = self.podium(competition_id, year) else { return Ok(None) };
        let label = regulation::season_label(competition_id, year);
        let champion = self.club(winner).short_name;
        let table = self.table(competition_id);
        let single_stage = crate::regulation::get(competition_id).is_some_and(|r| r.stages.len() == 1 || r.playoff_stage().is_some());
        let mut body = match (table.first(), single_stage) {
            (Some(first), true) => {
                let mut b =
                    format!("O {champion} se sagrou campeão {} {label} com {} pontos", self.of_competition(competition_id), first.points);
                if let Some(s) = table.get(1) {
                    b += &match first.points - s.points {
                        0 => format!(", empatado em pontos com o {} e à frente nos critérios de desempate", s.club.short_name),
                        1 => format!(", um ponto à frente do {}", s.club.short_name),
                        d => format!(", {d} pontos à frente do {}", s.club.short_name),
                    };
                }
                b + "."
            }
            // Seleções sem artigo ("Portugal", não "o Portugal")
            _ if internationals::is_national_comp(competition_id) => match second {
                Some(s) => format!(
                    "{champion} venceu {} {label}, na final contra {}{}.",
                    self.the_competition(competition_id),
                    self.club(s).short_name,
                    self.final_decided(competition_id, year, winner, s)
                ),
                None => format!("{champion} venceu {} {label}.", self.the_competition(competition_id)),
            },
            _ => match second {
                Some(s) => format!(
                    "O {champion} venceu {} {label}: na final bateu o {}{}.",
                    self.the_competition(competition_id),
                    self.club(s).short_name,
                    self.final_decided(competition_id, year, winner, s)
                ),
                None => format!("O {champion} venceu {} {label}.", self.the_competition(competition_id)),
            },
        };
        if winner != self.club_id {
            body += &self.party_line(competition_id, year, winner)?;
        }
        if winner != self.club_id
            && let Some(fate) = self.club_fate(competition_id, year, self.club_id)
        {
            body += &format!("\n\n{fate}");
        }
        Ok(Some(self.news_item(id, "competition", format!("{champion} campeão {}", self.of_competition(competition_id)), body)))
    }

    /// Notícia do início de uma época (do ano civil ou europeia): as competições dessa época
    /// em que joga o clube do treinador e o primeiro jogo; `None` se não joga nenhuma.
    fn season_news(&self, id: i32, kind: SeasonKind) -> Option<NewsItem> {
        let mine = |m: &&Match| {
            (m.home_id == self.club_id || m.away_id == self.club_id)
                && m.competition_id != friendlies::CLUB_FRIENDLY
                && regulation::season_kind(m.competition_id) == kind
        };
        let mut ours: Vec<&Match> = self.season_matches().filter(mine).collect();
        ours.sort_by(|a, b| a.date.cmp(&b.date).then(a.id.cmp(&b.id)));
        let first = ours.first()?;
        let mut comps: Vec<i32> = Vec::new();
        for m in &ours {
            if !comps.contains(&m.competition_id) {
                comps.push(m.competition_id);
            }
        }
        let us = self.club(self.club_id).short_name;
        let label = regulation::season_label(first.competition_id, regulation::season_of(first.competition_id, &first.date));
        let mut body = format!("Temporada {label}: o {us} joga ");
        let names: Vec<String> = comps
            .iter()
            .map(|&c| {
                let dates: Vec<&str> = self.season_matches().filter(|m| m.competition_id == c).map(|m| m.date.as_str()).collect();
                let from = dates.iter().min().copied().unwrap_or_default();
                format!("{} (a partir de {})", self.competition_name(c), cm_date(from))
            })
            .collect();
        body += &season::join_names(&names);
        body += ".";
        let (verb, other) = if first.home_id == self.club_id { ("recebe", first.away_id) } else { ("visita", first.home_id) };
        body += &format!(
            "\n\nO primeiro jogo é em {}: o {us} {verb} o {} ({}, {}).",
            cm_date(&first.date),
            self.club(other).short_name,
            self.competition_name(first.competition_id),
            self.match_label(first)
        );
        Some(self.news_item(id, "competition", format!("Calendário {label}"), body))
    }

    /// A época em curso (o ano).
    pub fn season(&self) -> i32 {
        season_of(&self.date)
    }

    /// Jogos da época em curso de cada competição (o ano civil ou a época europeia).
    fn season_matches(&self) -> impl Iterator<Item = &Match> {
        self.matches.iter().filter(move |m| regulation::season_of(m.competition_id, &m.date) == self.current_season(m.competition_id))
    }

    pub fn info(&self) -> Result<GameInfo> {
        let manager_name: String =
            self.world.conn.query_row("SELECT display_name FROM people WHERE id = ?", [self.manager_id], |r| r.get(0))?;
        let club = self.world.club_ref(Some(self.club_id))?.ok_or_else(|| Error::NotFound(format!("clube {}", self.club_id)))?;
        Ok(GameInfo {
            name: self.name.clone(),
            date: self.date.clone(),
            part: self.part,
            manager_id: self.manager_id,
            manager_name,
            club,
            unread_news: self.news.iter().filter(|n| !n.read).count() as i32,
            unsaved: self.unsaved,
            live: self.live.is_some(),
            sacked: self.sacked(),
            needs_numbers: self.live.is_none() && !self.unnumbered_for_next_match()?.is_empty(),
            numbers_open: self.numbers_open()?,
            reserves_name: self.reserves_name()?,
            holiday: self.holiday.is_some(),
        })
    }

    /// As competições com jogos acabados hoje, das de mais reputação para as de menos (para
    /// os resultados do dia depois do jogo do treinador, como os "Resultados da Noite" do CM):
    /// só as em que o clube do treinador joga e as do país onde ele treina.
    pub fn day_competitions(&self) -> Result<Vec<i32>> {
        let mut comps: Vec<i32> =
            self.matches.iter().filter(|m| m.date == self.date && m.result.is_some()).map(|m| m.competition_id).collect();
        comps.sort_unstable();
        comps.dedup();
        let involved: HashSet<i32> =
            self.matches.iter().filter(|m| m.home_id == self.club_id || m.away_id == self.club_id).map(|m| m.competition_id).collect();
        let nation: Option<i32> = self.world.conn.query_row("SELECT nation_id FROM clubs WHERE id = ?", [self.club_id], |r| r.get(0))?;
        let mut ranked: Vec<(i32, i32)> = Vec::new();
        for c in comps {
            let (rep, comp_nation): (i32, Option<i32>) = self
                .world
                .conn
                .query_row("SELECT COALESCE(reputation, 0), nation_id FROM competitions WHERE id = ?", [c], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap_or((0, None));
            if !involved.contains(&c) && (comp_nation.is_none() || comp_nation != nation) {
                continue;
            }
            ranked.push((-rep, c));
        }
        ranked.sort_unstable();
        Ok(ranked.into_iter().map(|r| r.1).collect())
    }

    /// "Brasil 2026": joga o 2º semestre de 2025 (o adjunto escolhe a equipa, a direção não
    /// conta) e o treinador chega a 1/1/2026, com a direção e as mensagens de novo.
    fn play_to_brazil_start(&mut self) -> Result<()> {
        let day = format!("{}-01-01", self.first_year + 1);
        self.prestart = true;
        let first = date::parse(&self.date).unwrap_or(0);
        let total = (date::parse(&day).unwrap_or(first) - first).max(1) as f64;
        while self.date < day {
            // O 2º semestre de 2025 é o mais demorado: a barra anda com os dias
            let done = (date::parse(&self.date).unwrap_or(first) - first) as f64 / total;
            crate::progress::set(&format!("Jogando o 2º semestre de 2025: {}…", cm_date(&self.date)), 0.72 + 0.25 * done);
            self.advance_day()?;
        }
        self.prestart = false;
        // O que ficou a meio no mercado do clube não é com o treinador
        self.world.conn.execute(
            "UPDATE offers SET status = 'withdrawn' WHERE status IN ('pending', 'countered', 'agreed', 'raised') AND (buyer = ?1 OR seller = ?1)",
            [self.club_id],
        )?;
        self.world.conn.execute("UPDATE people SET club_joined = ?1 WHERE id = ?2", params![self.date, self.manager_id])?;
        self.world.conn.execute("UPDATE manager_history SET joined = ?", [&self.date])?;
        self.board_setup()?;
        // Fica o que saiu de hoje (a nova época), com as boas-vindas à frente
        let club = self.world.club_ref(Some(self.club_id))?.ok_or_else(|| Error::NotFound(format!("clube {}", self.club_id)))?;
        let manager: String = self.world.conn.query_row("SELECT display_name FROM people WHERE id = ?", [self.manager_id], |r| r.get(0))?;
        let mut welcome = welcome_news(&self.world, &club, &manager, &self.date)?;
        welcome.id = self.news.iter().map(|n| n.id).max().unwrap_or(0) + 1;
        let today = self.date.clone();
        self.news.retain(|n| n.date >= today);
        self.news.insert(0, welcome);
        Ok(())
    }

    /// Liga/desliga ver os jogos do treinador ao vivo (o app liga; a CLI não).
    pub fn set_watch(&mut self, watch: bool) {
        self.watch = watch;
    }

    /// Liga o sorteio novo a cada dia de jogo (o app liga; a CLI e os testes não).
    pub fn set_fresh_draws(&mut self, on: bool) {
        self.fresh_draws = on;
    }

    /// A seed das partidas de hoje: a do jogo com o sorteio do dia.
    fn match_seed(&self) -> i64 {
        self.seed ^ self.draw
    }

    /// Um save gravado no dia de jogo (antes do apito) tem jogos de hoje por jogar: prepara-os
    /// outra vez (no app, com um sorteio novo) e volta ao dia de jogo.
    pub fn resume_match_day(&mut self) -> Result<()> {
        if self.live.is_some()
            || !self.matches.iter().any(|m| m.date == self.date && m.result.is_none() && Self::match_part(m) <= self.part)
        {
            return Ok(());
        }
        let next_id = self.news.iter().map(|n| n.id).max().unwrap_or(0) + 1;
        let mut news = self.start_day_matches(Vec::new(), next_id, true)?;
        self.fresh_ids(&mut news);
        for n in news.into_iter().rev() {
            self.news.insert(0, n);
        }
        Ok(())
    }

    /// Números dos jogos acabados desde que o jogo foi aberto.
    pub fn records(&self) -> &[MatchRecord] {
        &self.records
    }

    fn live_day(&self) -> Result<&LiveDay> {
        self.live.as_ref().filter(|d| d.user < d.games.len()).ok_or_else(|| Error::Invalid("Nenhum jogo em andamento.".into()))
    }

    fn live_match_mut(&mut self) -> Result<&mut LiveMatch> {
        self.live_day()?;
        let day = self.live.as_mut().expect("dia de jogo");
        Ok(&mut day.games[day.user].1)
    }

    /// O jogo do treinador como está agora, com os outros jogos do dia no mesmo minuto.
    pub fn live_view(&self) -> Result<LiveView> {
        let day = self.live_day()?;
        let (index, live) = &day.games[day.user];
        // Os outros jogos do dia da mesma competição
        let comp = live.fixture.competition_id;
        let others: Vec<&LiveMatch> =
            day.games.iter().enumerate().filter(|(k, g)| *k != day.user && g.1.fixture.competition_id == comp).map(|(_, g)| &g.1).collect();
        let mut v = live.view(&others);
        if let Some(x) = &day.extras {
            v.venue = x.venue.clone();
            v.city = x.city.clone();
            v.weather = x.weather.clone();
            v.referee = x.referee.clone();
            v.attendance = x.attendance;
        }
        // Classificação com os jogos do dia no minuto em que vai o do treinador
        // (só a temporada, a fase e o grupo deste jogo: sem isso a tabela somava as temporadas)
        let fx = &self.matches[*index];
        let comp = fx.competition_id;
        let year = crate::regulation::season_of(comp, &fx.date);
        let mut matches: Vec<Match> =
            self.year_matches(comp, year).filter(|m| m.stage == fx.stage && m.group == fx.group && m.tie.is_none()).cloned().collect();
        if v.minute > 0 {
            for (i, g) in &day.games {
                let (h, a) = g.score_at(v.minute as u8);
                if let Some(m) = matches.iter_mut().find(|m| m.id == self.matches[*i].id) {
                    m.result = Some((h as u8, a as u8));
                }
            }
        }
        let mut ids: Vec<i32> = matches.iter().flat_map(|m| [m.home_id, m.away_id]).collect();
        ids.sort_unstable();
        ids.dedup();
        let clubs: Vec<ClubRef> = ids.into_iter().map(|id| self.club(id)).collect();
        v.table = league::standings(&matches, &clubs);
        Ok(v)
    }

    /// Estádio e tempo (os do Próximo Jogo), árbitro e assistência de uma partida.
    fn match_extras(&self, index: usize) -> Result<MatchExtras> {
        let m = &self.matches[index];
        let (venue, city, weather, _) = self.venue_and_weather(m)?;
        let mut rng = engine::match_rng(self.seed ^ 0x00A7_7E4D, m.id);
        // Árbitro: um nome e um apelido de pessoas da nação do clube da casa (um nome inventado)
        let nation: Option<i32> = self.world.conn.query_row("SELECT nation_id FROM clubs WHERE id = ?", [m.home_id], |r| r.get(0))?;
        // Um id ao acaso na faixa dos da nação e o primeiro com nome a partir dele (pelo índice da
        // nação; um OFFSET varria a tabela a cada jogo)
        // Os dois extremos pelo índice (o MIN/MAX juntos liam a nação inteira: ~1 ms por jogo, 11x mais)
        let (low, high): (Option<i32>, Option<i32>) = self.world.conn.query_row(
            "SELECT (SELECT id FROM people WHERE nation_id IS ?1 ORDER BY id LIMIT 1),
                    (SELECT id FROM people WHERE nation_id IS ?1 ORDER BY id DESC LIMIT 1)",
            [nation],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let mut name_at = |col: &str| -> Result<Option<String>> {
            let (Some(low), Some(high)) = (low, high) else { return Ok(None) };
            let from = low + (rand_core::RngCore::next_u64(&mut rng) % (high - low + 1).max(1) as u64) as i32;
            let sql = format!(
                "SELECT {col} FROM people WHERE nation_id IS ?1 AND first_name <> '' AND second_name <> '' AND id >= ?2 ORDER BY id LIMIT 1"
            );
            let found: Option<String> = self.world.conn.query_row(&sql, params![nation, from], |r| r.get(0)).optional()?;
            Ok(match found {
                Some(n) => Some(n),
                None => self.world.conn.query_row(&sql, params![nation, low], |r| r.get(0)).optional()?,
            })
        };
        let referee = match (name_at("first_name")?, name_at("second_name")?) {
            (Some(first), Some(last)) => {
                let first = first.split_whitespace().next().unwrap_or_default().to_string();
                format!("{first} {}", last.split_whitespace().last().unwrap_or_default())
            }
            _ => "-".into(),
        };
        let attendance = self.attendance(m)?;
        Ok(MatchExtras { venue, city, weather, referee, attendance })
    }

    /// Joga até ao minuto `minute` (no máximo o fim do jogo: 90 ou 120 com prorrogação).
    pub fn live_step(&mut self, minute: i32) -> Result<LiveView> {
        self.live_match_mut()?.play_until(minute.clamp(0, 121) as u8);
        self.live_view()
    }

    /// Substituição na equipa do treinador.
    /// A ordem dos batedores do treinador na disputa de penáltis (ids de quem está em campo).
    pub fn live_shootout_order(&mut self, order: &[i32]) -> Result<LiveView> {
        self.live_match_mut()?.set_shootout_order(order.to_vec())?;
        self.live_view()
    }

    pub fn live_substitute(&mut self, out: i32, inn: i32) -> Result<LiveView> {
        self.live_match_mut()?.substitute(out, inn)?;
        self.live_view()
    }

    /// Troca as funções de dois jogadores do treinador em campo.
    pub fn live_swap(&mut self, a: i32, b: i32) -> Result<LiveView> {
        self.live_match_mut()?.swap(a, b)?;
        self.live_view()
    }

    /// As Tácticas de um lado do jogo do treinador (0 casa, 1 fora), como a tela as mostra.
    pub fn live_tactics(&self, side: i32) -> Result<ClubTactics> {
        let day = self.live_day()?;
        let mut t = day.games[day.user].1.tactics(&self.world, side.clamp(0, 1) as usize, None)?;
        self.mark_key_players(&mut t)?;
        Ok(t)
    }

    /// Como ficaria a equipa do treinador com esta escolha (sem mexer no jogo).
    pub fn live_preview_tactics(&self, sel: &Selection) -> Result<ClubTactics> {
        let day = self.live_day()?;
        let live = &day.games[day.user].1;
        let side = live.user_side().ok_or_else(|| Error::Invalid("Este jogo não é do seu time.".into()))?;
        let mut t = live.tactics(&self.world, side, Some(sel))?;
        self.mark_key_players(&mut t)?;
        Ok(t)
    }

    /// O Ok das Tácticas a meio do jogo: aplica a escolha toda de uma vez.
    pub fn live_set_tactics(&mut self, sel: &Selection) -> Result<LiveView> {
        // Quem já está no jogo (em campo, no banco ou que já saiu) passou; quem entra precisa de número
        let side = self.live_day()?.games[self.live_day()?.user].1.user_side();
        if let Some(side) = side {
            let t = self.live_tactics(side as i32)?;
            let before: Vec<i32> =
                t.starters.iter().filter_map(|s| s.player.as_ref().map(|p| p.id)).chain(t.bench.iter().map(|p| p.id)).collect();
            self.check_numbered(&before, sel)?;
        }
        let day = self.live.as_mut().expect("dia de jogo");
        day.games[day.user].1.apply_selection(&self.world, sel)?;
        // As instruções individuais mudadas no jogo ficam também na escolha do treinador (são
        // das posições da táctica)
        if let Some(own) = &mut self.selection {
            own.orders = sel.orders.iter().filter(|o| o.orders != PlayerOrders::default()).copied().collect();
            self.unsaved = true;
        }
        self.live_view()
    }

    /// Instruções à equipa a meio do jogo.
    pub fn live_instructions(&mut self, instructions: Instructions) -> Result<LiveView> {
        self.live_match_mut()?.set_instructions(instructions)?;
        self.live_view()
    }

    /// Notícias, da mais recente para a mais antiga.
    pub fn news(&self) -> &[NewsItem] {
        &self.news
    }

    pub fn mark_news_read(&mut self, id: i32) {
        if let Some(n) = self.news.iter_mut().find(|n| n.id == id && !n.read) {
            n.read = true;
            self.unsaved = true;
        }
    }

    /// O mundo deste jogo (consultas da enciclopédia já veem o treinador no clube).
    pub fn world(&self) -> &World {
        &self.world
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Segundos de jogo: os gravados e os desde que o jogo foi aberto.
    pub(crate) fn play_time(&self) -> i64 {
        self.play_seconds + self.opened.elapsed().as_secs() as i64
    }

    pub fn date(&self) -> &str {
        &self.date
    }

    /// Onde está o dia (data, parte e se há um dia de jogo por acabar): mostra se um erro o deixou a meio.
    pub(crate) fn day_mark(&self) -> (String, i32, bool) {
        (self.date.clone(), self.part, self.live.is_some())
    }
}

/// Clubes de uma divisão, por id.
/// Instruções no save, pelas mesmas palavras do JSON da interface.
fn instruction_keys(i: &Instructions) -> (&'static str, &'static str, &'static str) {
    let m = match i.mentality {
        Mentality::Defensive => "defensive",
        Mentality::Normal => "normal",
        Mentality::Attacking => "attacking",
    };
    let p = match i.passing {
        Passing::Mixed => "mixed",
        Passing::Short => "short",
        Passing::Direct => "direct",
        Passing::Long => "long",
    };
    let t = match i.tackling {
        Tackling::Normal => "normal",
        Tackling::Soft => "soft",
        Tackling::Hard => "hard",
    };
    (m, p, t)
}

/// Lê a escolha do treinador gravada no save.
fn load_selection(world: &World, club_id: i32) -> Result<Option<Selection>> {
    let row = world
        .conn
        .query_row(
            "SELECT formation, auto, mentality, passing, tackling, pressing, offside_trap, counter_attack, tight_marking
             FROM selection WHERE club_id = ?",
            [club_id],
            |r| {
                Ok((
                    r.get::<_, i32>(0)?,
                    r.get::<_, bool>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    [r.get::<_, bool>(5)?, r.get(6)?, r.get(7)?, r.get(8)?],
                ))
            },
        )
        .optional()?;
    let Some((formation, auto, mentality, passing, tackling, flags)) = row else { return Ok(None) };
    let instructions = Instructions {
        mentality: match mentality.as_str() {
            "defensive" => Mentality::Defensive,
            "attacking" => Mentality::Attacking,
            _ => Mentality::Normal,
        },
        passing: match passing.as_str() {
            "short" => Passing::Short,
            "direct" => Passing::Direct,
            "long" => Passing::Long,
            _ => Passing::Mixed,
        },
        tackling: match tackling.as_str() {
            "soft" => Tackling::Soft,
            "hard" => Tackling::Hard,
            _ => Tackling::Normal,
        },
        pressing: flags[0],
        offside_trap: flags[1],
        counter_attack: flags[2],
        tight_marking: flags[3],
    };
    let mut starters = vec![None; 11];
    let mut positions = vec![[0, 0]; 11];
    let mut custom = 0;
    let mut bench = Vec::new();
    let mut runs = vec![None; 11];
    let mut stmt =
        world.conn.prepare("SELECT slot, person_id, x, y, run_x, run_y FROM selection_players WHERE club_id = ? ORDER BY slot")?;
    let rows = stmt.query_map([club_id], |r| {
        Ok((
            r.get::<_, i32>(0)?,
            r.get::<_, Option<i32>>(1)?,
            r.get::<_, Option<i32>>(2)?,
            r.get::<_, Option<i32>>(3)?,
            r.get::<_, Option<i32>>(4)?,
            r.get::<_, Option<i32>>(5)?,
        ))
    })?;
    for row in rows {
        let (slot, pid, x, y, rx, ry) = row?;
        match slot {
            0..=10 => {
                starters[slot as usize] = pid;
                runs[slot as usize] = rx.zip(ry).map(|(x, y)| [x, y]);
                if let (Some(x), Some(y)) = (x, y) {
                    positions[slot as usize] = [x, y];
                    custom += 1;
                }
            }
            100.. => bench.extend(pid),
            _ => {}
        }
    }
    let positions = if custom == 11 { positions } else { Vec::new() };
    let takers = world.conn.query_row(
        "SELECT penalty_taker, free_kick_taker, corner_taker, playmaker, captain FROM selection WHERE club_id = ?",
        [club_id],
        |r| Ok(Takers { penalty: r.get(0)?, free_kick: r.get(1)?, corner: r.get(2)?, playmaker: r.get(3)?, captain: r.get(4)? }),
    )?;
    let orders = world
        .conn
        .prepare("SELECT slot, orders FROM player_orders WHERE club_id = ? AND slot BETWEEN 0 AND 10 ORDER BY slot")?
        .query_map([club_id], |r| Ok((r.get::<_, i32>(0)?, r.get::<_, String>(1)?)))?
        .filter_map(|r| r.ok())
        .filter_map(|(slot, json)| serde_json::from_str(&json).ok().map(|orders| PlayerOrder { slot: slot as usize, orders }))
        .collect();
    Ok(Some(Selection { formation, starters, bench, instructions, auto, positions, runs, takers, orders }))
}

/// Save do formato 3 → 4: colunas x/y e os titulares reordenados para a ordem do CM
/// (antes ficavam pela ordem da formação).
fn migrate_v3(world: &World, club_id: i32) -> Result<()> {
    let tx = world.conn.unchecked_transaction()?;
    tx.execute_batch("ALTER TABLE selection_players ADD COLUMN x INTEGER; ALTER TABLE selection_players ADD COLUMN y INTEGER;")?;
    let formation: Option<i32> = tx.query_row("SELECT formation FROM selection WHERE club_id = ?", [club_id], |r| r.get(0)).optional()?;
    if let Some(formation) = formation {
        let old: HashMap<i32, Option<i32>> = tx
            .prepare("SELECT slot, person_id FROM selection_players WHERE club_id = ? AND slot <= 10")?
            .query_map([club_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        tx.execute("DELETE FROM selection_players WHERE club_id = ? AND slot <= 10", [club_id])?;
        for (k, from) in crate::tactics::cm_order_permutation(formation).into_iter().enumerate() {
            let pid = old.get(&(from as i32)).copied().flatten();
            tx.execute("INSERT INTO selection_players (club_id, slot, person_id) VALUES (?, ?, ?)", params![club_id, k as i32, pid])?;
        }
    }
    tx.execute("UPDATE game SET version = 4", [])?;
    tx.commit()?;
    Ok(())
}

/// Época de uma data: o ano civil, como no futebol brasileiro (desde o 3.6).
pub(crate) fn season_of(date: &str) -> i32 {
    date.get(0..4).and_then(|y| y.parse().ok()).unwrap_or(0)
}

fn league_club_ids(world: &World, division_id: i32) -> Result<Vec<i32>> {
    let ids = world
        .conn
        .prepare("SELECT id FROM clubs WHERE division_id = ? ORDER BY id")?
        .query_map([division_id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(ids)
}

fn club_refs(world: &World, ids: &[i32]) -> Result<HashMap<i32, ClubRef>> {
    let mut out = HashMap::with_capacity(ids.len());
    for &id in ids {
        if let Some(c) = world.club_ref(Some(id))? {
            out.insert(id, c);
        }
    }
    Ok(out)
}

/// Nomes das competições dos jogos e de todas as que têm regulamento (as notícias dos
/// sorteios da nova época saem antes de haver jogos).
fn competition_names(world: &World, matches: &[Match]) -> Result<HashMap<i32, String>> {
    let mut out = HashMap::new();
    let ids = matches.iter().map(|m| m.competition_id).chain(regulation::all().iter().map(|r| r.competition));
    for comp in ids {
        if let std::collections::hash_map::Entry::Vacant(e) = out.entry(comp) {
            // O nome do regulamento quando o do banco não serve ("Copa Sudamericana")
            if let Some(name) = crate::regulation::get(comp).and_then(|r| r.name.clone()) {
                e.insert(name);
                continue;
            }
            let (name, short): (String, String) =
                world.conn.query_row("SELECT name, short_name FROM competitions WHERE id = ?", [comp], |r| Ok((r.get(0)?, r.get(1)?)))?;
            e.insert(if short.is_empty() { name } else { short });
        }
    }
    Ok(out)
}

/// A preposição com o artigo antes do nome de uma competição: "do", "da" ou "das".
fn article(name: &str) -> &'static str {
    if ["Campeonato", "Mundial", "Troféu"].iter().any(|p| name.starts_with(p)) {
        "do"
    } else if name.starts_with("Eliminatórias") {
        "das"
    } else {
        "da"
    }
}

/// As colunas do banco que vieram depois: (tabela, coluna, tipo). As instalações de treino e o
/// aquecimento (esquema 8) e, do `club.dat` e do `stadium.dat`, o telhado, o estádio próprio, o dia
/// do jogo e a assistência (esquema 9); do `city.dat`, a nação, as coordenadas e a atracção das
/// cidades (esquema 10).
const WORLD_COLUMNS: [(&str, &str, &str); 12] = [
    ("clubs", "training", "INTEGER"),
    ("stadiums", "undersoil_heating", "INTEGER NOT NULL DEFAULT 0"),
    ("stadiums", "retractable_roof", "INTEGER NOT NULL DEFAULT 0"),
    ("clubs", "owns_stadium", "INTEGER NOT NULL DEFAULT 0"),
    ("clubs", "match_day", "INTEGER"),
    ("clubs", "avg_attendance", "INTEGER"),
    ("clubs", "min_attendance", "INTEGER"),
    ("clubs", "max_attendance", "INTEGER"),
    ("cities", "nation_id", "INTEGER"),
    ("cities", "latitude", "REAL"),
    ("cities", "longitude", "REAL"),
    ("cities", "attraction", "INTEGER"),
];

/// Num save (ou banco) sem essas colunas, acrescenta-as e copia-as do `world.sqlite` que
/// encontrar a partir de `near` (sem ele, ficam vazias).
fn add_world_columns(conn: &rusqlite::Connection, near: &Path) -> Result<()> {
    let has = |db: &str, table: &str, column: &str| -> Result<bool> {
        Ok(conn
            .prepare(&format!("SELECT COUNT(*) FROM pragma_table_info('{table}', '{db}') WHERE name = ?"))?
            .query_row([column], |r| r.get::<_, i64>(0))?
            > 0)
    };
    let mut added = Vec::new();
    for (table, column, kind) in WORLD_COLUMNS {
        if !has("main", table, column)? {
            conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {kind}"))?;
            added.push((table, column));
        }
    }
    if added.is_empty() {
        return Ok(());
    }
    let Some(source) = World::locate(near).filter(|p| p.as_path() != near) else { return Ok(()) };
    conn.execute("ATTACH DATABASE ? AS src", [source.to_string_lossy()])?;
    let filled = (|| -> Result<()> {
        for (table, column) in added {
            if has("src", table, column)? {
                conn.execute_batch(&format!(
                    "UPDATE {table} SET {column} = COALESCE((SELECT s.{column} FROM src.{table} s WHERE s.id = {table}.id), {table}.{column})"
                ))?;
            }
        }
        Ok(())
    })();
    conn.execute_batch("DETACH DATABASE src")?;
    filled
}

/// As Preferências do CM (save 52): a tabela do `world.sqlite` mais próximo, vazia se não houver.
fn add_preferences(conn: &rusqlite::Connection, near: &Path) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS preferences (person_id INTEGER NOT NULL, kind TEXT NOT NULL, target_id INTEGER NOT NULL, liked INTEGER NOT NULL);
         CREATE INDEX IF NOT EXISTS idx_preferences_person ON preferences(person_id);
         CREATE INDEX IF NOT EXISTS idx_preferences_target ON preferences(kind, target_id);",
    )?;
    let Some(source) = World::locate(near).filter(|p| p.as_path() != near) else { return Ok(()) };
    conn.execute("ATTACH DATABASE ? AS src", [source.to_string_lossy()])?;
    let has: i64 =
        conn.query_row("SELECT COUNT(*) FROM src.sqlite_master WHERE type = 'table' AND name = 'preferences'", [], |r| r.get(0))?;
    let filled = if has > 0 {
        conn.execute_batch(
            "DELETE FROM preferences; INSERT INTO preferences SELECT person_id, kind, target_id, liked FROM src.preferences;",
        )
    } else {
        Ok(())
    };
    conn.execute_batch("DETACH DATABASE src")?;
    Ok(filled?)
}

/// As preferências dos clubes (save 71): os jogadores/staff favoritos e detestados do
/// `club.dat`, copiados do `world.sqlite` mais próximo (vazia se ele não as tiver).
fn add_club_preferences(conn: &rusqlite::Connection, near: &Path) -> Result<()> {
    let has = |db: &str| -> Result<bool> {
        let n: i64 = conn.query_row(
            &format!("SELECT COUNT(*) FROM {db}.sqlite_master WHERE type = 'table' AND name = 'club_preferences'"),
            [],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    };
    if has("main")? {
        return Ok(());
    }
    conn.execute_batch(
        "CREATE TABLE club_preferences (club_id INTEGER NOT NULL, person_id INTEGER NOT NULL, liked INTEGER NOT NULL);
         CREATE INDEX IF NOT EXISTS idx_club_preferences ON club_preferences(club_id);",
    )?;
    let Some(source) = World::locate(near).filter(|p| p.as_path() != near) else { return Ok(()) };
    conn.execute("ATTACH DATABASE ? AS src", [source.to_string_lossy()])?;
    let filled = (|| -> Result<()> {
        if has("src")? {
            conn.execute_batch("INSERT INTO club_preferences SELECT club_id, person_id, liked FROM src.club_preferences;")?;
        }
        Ok(())
    })();
    conn.execute_batch("DETACH DATABASE src")?;
    filled
}

/// Os jogadores-modelo dos técnicos (save 92), copiados do `world.sqlite` mais próximo (vazia se
/// ele não os tiver).
fn add_player_models(conn: &rusqlite::Connection, near: &Path) -> Result<()> {
    conn.execute_batch(bonds::MODELS_SCHEMA)?;
    let Some(source) = World::locate(near).filter(|p| p.as_path() != near) else { return Ok(()) };
    conn.execute("ATTACH DATABASE ? AS src", [source.to_string_lossy()])?;
    let filled = (|| -> Result<()> {
        let has: i64 =
            conn.query_row("SELECT COUNT(*) FROM src.sqlite_master WHERE type = 'table' AND name = 'player_models'", [], |r| r.get(0))?;
        if has > 0 {
            conn.execute_batch("INSERT OR IGNORE INTO player_models SELECT person_id, position, target_id FROM src.player_models;")?;
        }
        Ok(())
    })();
    conn.execute_batch("DETACH DATABASE src")?;
    filled
}

/// "da Série A", "do Mundial", "das Eliminatórias do Mundial (UEFA)".
pub(super) fn of_name(name: &str) -> String {
    format!("{} {name}", article(name))
}

/// "2025-08-02" → "2/8/2025".
fn cm_date(iso: &str) -> String {
    let mut it = iso.split('-').map(|p| p.trim_start_matches('0'));
    let (y, m, d) = (it.next().unwrap_or(""), it.next().unwrap_or(""), it.next().unwrap_or(""));
    format!("{d}/{m}/{y}")
}

/// Mensagem de boas-vindas da direção, com a expectativa pela reputação do clube na divisão.
fn welcome_news(world: &World, club: &ClubRef, manager: &str, date: &str) -> Result<NewsItem> {
    let (_, goal, division) = board::expectation(world, club.id)?;
    let league = division.map(|d| format!(" no {d}")).unwrap_or_default();
    Ok(NewsItem {
        id: 1,
        date: date.into(),
        kind: "message".into(),
        title: format!("Bem-vindo ao {}", club.short_name),
        body: format!(
            "A Diretoria do {} dá as boas-vindas a {manager} como novo treinador.\n\n\
             Para esta temporada, a Diretoria espera que o time consiga {goal}{league}.",
            club.name
        ),
        read: false,
        offer_id: None,
        link: None,
        awaiting: false,
        part: MORNING,
        quiet: false,
        people: Vec::new(),
    })
}

/// Apaga um jogo gravado de `dir` (só pelo nome do arquivo, nunca um caminho qualquer).
pub fn delete_save(dir: &Path, file: &str) -> Result<()> {
    let name = Path::new(file).file_name().ok_or_else(|| Error::Invalid("Arquivo inválido.".into()))?;
    let path = dir.join(name);
    if path.extension().and_then(|e| e.to_str()) != Some("sqlite") || !path.exists() {
        return Err(Error::Invalid("Esse jogo salvo não existe.".into()));
    }
    std::fs::remove_file(&path)?;
    remove_stale_journal(&path)
}

/// Apaga o `-journal` que um app morto a meio deixou ao lado de `path`. Só para um save que vai ser
/// escrito do zero ou apagado: num save novo com o mesmo nome o SQLite aplicava-o e estragava-o.
pub(crate) fn remove_stale_journal(path: &Path) -> Result<()> {
    let mut journal = path.as_os_str().to_owned();
    journal.push("-journal");
    match std::fs::remove_file(journal) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// Jogos gravados em `dir`, do mais recente para o mais antigo. Arquivos que não são
/// saves do NextCM são ignorados.
pub fn list_saves(dir: &Path) -> Result<Vec<SaveSummary>> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else { return Ok(out) };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("sqlite") {
            continue;
        }
        let Ok(world) = World::open(&path) else { continue };
        let row = world.conn.query_row(
            "SELECT g.name, p.display_name, c.name, g.date FROM game g
             LEFT JOIN people p ON p.id = g.manager_id LEFT JOIN clubs c ON c.id = g.club_id",
            [],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, String>(3)?)),
        );
        let Ok((name, manager, club, date)) = row else { continue };
        let saved_at = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs() as i64);
        out.push(SaveSummary {
            file: path.file_name().unwrap().to_string_lossy().into(),
            name,
            manager_name: manager.unwrap_or_default(),
            club_name: club.unwrap_or_default(),
            date,
            saved_at,
        });
    }
    out.sort_by_key(|s| std::cmp::Reverse(s.saved_at));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_called_up_player_is_not_called_suspended() {
        let Some(path) = World::locate(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = crate::TempDir::new(format!("nextcm-motivo-{}", std::process::id()));
        let new = crate::NewGame {
            save_name: "Motivo".into(),
            first_name: "Victor".into(),
            last_name: "Araujo".into(),
            birth_date: None,
            nation_id: None,
            club_id: 7568,
            leagues: Vec::new(),
            start: Default::default(),
            license: 0,
            real_players: true,
            masking: true,
            experience: 0,
            favourite_club: None,
        };
        let g = Game::create(&path, &dir, &new, 3).unwrap();
        let id: i32 =
            g.world.conn.query_row("SELECT id FROM people WHERE club_id = 7568 AND is_player = 1 LIMIT 1", [], |r| r.get(0)).unwrap();
        g.world.conn.execute("INSERT INTO call_ups (person_id, team_id, leaves) VALUES (?, 1, ?)", params![id, g.date]).unwrap();
        assert_eq!(g.why_out(id).unwrap(), "na seleção");
    }

    #[test]
    fn kickoff_by_part_of_the_day() {
        let m = |id: i32, date: &str| Match {
            id,
            competition_id: 16,
            round: 1,
            date: date.into(),
            home_id: 1,
            away_id: 2,
            result: None,
            stage: 0,
            group: None,
            tie: None,
            leg: 0,
            neutral: false,
            pens: None,
            extra_time: false,
        };
        // Sábado à tarde, às 15h; o "Jogo da Noite" do fim de semana e os da semana às 20h45
        assert_eq!(Game::kickoff(&m(1, "2025-08-02")), "15:00");
        assert_eq!(Game::kickoff(&m(4, "2025-08-02")), "20:45");
        assert_eq!(Game::kickoff(&m(1, "2025-08-06")), "20:45");
    }
    use crate::engine::TeamStrength;
    use crate::league::SERIE_A;
    use training::{CoachAreas, ProgramAssign, TrainingPlan, TrainingProgram};

    fn temp_dir(name: &str) -> crate::TempDir {
        crate::TempDir::new(format!("nextcm-test-{name}-{}", std::process::id()))
    }

    fn new_game(club_id: i32) -> NewGame {
        NewGame {
            save_name: "Teste".into(),
            first_name: "Victor".into(),
            last_name: "Araujo".into(),
            birth_date: Some("1990-05-10".into()),
            nation_id: None,
            club_id,
            leagues: Vec::new(),
            start: Default::default(),
            license: 0,
            real_players: true,
            masking: true,
            experience: 0,
            favourite_club: None,
        }
    }

    #[test]
    fn stale_journal_does_not_touch_a_new_save() {
        let dir = crate::TempDir::new(format!("nextcm-journal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("x.sqlite");
        let journal = dir.join("x.sqlite-journal");
        let fill = |p: &Path, table: &str| {
            let c = rusqlite::Connection::open(p).unwrap();
            c.execute_batch(&format!("CREATE TABLE {table}(v); WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 2000) INSERT INTO {table} SELECT randomblob(400) FROM n;")).unwrap();
        };
        // Um journal quente, como o de um app morto a meio de um jogo
        fill(&path, "velho");
        {
            let c = rusqlite::Connection::open(&path).unwrap();
            c.execute_batch("PRAGMA cache_size = 2; BEGIN; UPDATE velho SET v = randomblob(400);").unwrap();
            std::fs::copy(&journal, dir.join("quente")).unwrap();
        }
        std::fs::rename(dir.join("quente"), &journal).unwrap();
        delete_save(&dir, "x.sqlite").unwrap();
        assert!(!journal.exists());
        // O save novo com o mesmo nome abre inteiro
        fill(&dir.join("novo.sqlite"), "novo");
        std::fs::copy(dir.join("novo.sqlite"), &path).unwrap();
        let c = rusqlite::Connection::open(&path).unwrap();
        assert_eq!(c.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0)).unwrap(), "ok");
        drop(c);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_stem_is_safe() {
        assert_eq!(file_stem(" Minha temporada/1 ").unwrap(), "Minha temporada_1");
        assert!(file_stem("   ").is_err());
    }

    #[test]
    fn create_advance_save_and_load() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = temp_dir("game");
        let palmeiras = 7568;
        let mut g = Game::create(&world, &dir, &new_game(palmeiras), 42).unwrap();

        let info = g.info().unwrap();
        assert_eq!(info.date, "2025-07-01");
        assert_eq!(info.manager_name, "Victor Araujo");
        assert_eq!(info.club.short_name, "Palmeiras");
        // Boas-vindas, calendário da época de transição, os números do plantel e as primeiras
        // mensagens (direcção, media e o relatório do adjunto)
        assert_eq!(info.unread_news, 6);
        assert_eq!(g.news()[0].title, "Relatório do elenco");
        assert!(g.news()[1].title.starts_with("Previsão da mídia"));
        assert_eq!(g.news()[2].title, "Contrato e orçamentos");
        assert_eq!(g.news()[3].title, "Calendário 2025");
        assert_eq!(g.news()[4].title, "Números do elenco");
        assert!(g.news()[5].body.contains("Victor Araujo"));

        // O treinador está no plantel técnico e o Abel Ferreira saiu
        let club = g.world().get_club(palmeiras).unwrap();
        let coaches: Vec<_> = club.staff.iter().filter(|s| s.job_id == Some(HEAD_COACH)).map(|s| s.list_name.clone()).collect();
        assert_eq!(coaches, ["Araujo, Victor"]);

        // Nome repetido é recusado
        assert!(matches!(Game::create(&world, &dir, &new_game(palmeiras), 1), Err(Error::Invalid(_))));

        // O jogo começa de manhã: o primeiro avança só a tarde e a noite de 1/7
        for _ in 0..63 {
            g.advance_day().unwrap();
        }
        assert_eq!(g.date(), "2025-09-01");
        // Transição: em agosto há 9 jornadas (5 fins de semana e 4 quartas); uma notícia por jogo do Palmeiras
        let mine = g.club_fixtures(palmeiras);
        assert_eq!(mine.len(), 38);
        assert_eq!(mine.iter().filter(|f| f.home_goals.is_some()).count(), 9);
        // 2 iniciais + 9 resultados (+ lesões/suspensões do Palmeiras, que variam com a seed)
        // Um placar no título ("Palmeiras 2-1 Corinthians"; não o hífen de "Al-Ittihad campeão")
        let score =
            |t: &str| t.split(' ').any(|w| w.split_once('-').is_some_and(|(a, b)| a.parse::<u8>().is_ok() && b.parse::<u8>().is_ok()));
        let results = g.news().iter().filter(|n| n.kind == "competition" && score(&n.title) && !n.title.starts_with("Reservas:")).count();
        assert_eq!(results, 9);
        assert!(g.info().unwrap().unread_news >= 11);
        let ids: Vec<i32> = g.news().iter().map(|n| n.id).collect();
        for id in ids {
            g.mark_news_read(id);
        }
        assert!(g.info().unwrap().unsaved);
        let table = g.table(SERIE_A);
        g.save().unwrap();
        let path = g.path().to_path_buf();
        drop(g);

        let g = Game::load(&path).unwrap();
        let info = g.info().unwrap();
        assert_eq!(info.date, "2025-09-01");
        assert_eq!(info.unread_news, 0);
        assert!(!info.unsaved);
        // Resultados e classificação voltam iguais do save
        let reloaded = g.table(SERIE_A);
        assert_eq!(reloaded.len(), 20);
        let key = |t: &[StandingRow]| t.iter().map(|r| (r.club.id, r.points, r.goals_for)).collect::<Vec<_>>();
        assert_eq!(key(&table), key(&reloaded));

        let saves = list_saves(&dir).unwrap();
        assert_eq!(saves.len(), 1);
        assert_eq!(saves[0].club_name, "Sociedade Esportiva Palmeiras");
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Joga a Série A inteira; devolve (resultados por id da partida, classificação).
    fn full_season(world: &Path, name: &str, seed: i64) -> (Vec<(i32, Option<i32>, Option<i32>)>, Vec<StandingRow>) {
        let dir = temp_dir(name);
        let mut g = Game::create(world, &dir, &new_game(7568), seed).unwrap();
        // Continuar Jogo pára na véspera do 1º jogo do Palmeiras e, a seguir, depois dele
        let first = g.club_fixtures(7568)[0].clone();
        // (as propostas dos outros clubes pelos jogadores também param)
        while date::add_days(g.date(), 1).unwrap() < first.date {
            let news = g.advance_to_next_event().unwrap();
            // (e os orçamentos, convites, reformas...: tudo menos resultados de jogos)
            assert!(
                news.iter().all(|n| n.kind != "competition" || n.title.starts_with("Reservas:")),
                "{:?}",
                news.iter().map(|n| (&n.kind, &n.title)).collect::<Vec<_>>()
            );
        }
        assert_eq!(date::add_days(g.date(), 1).unwrap(), first.date);
        // O relatório do adversário chegou 3 dias antes
        let opp = if first.home.id == 7568 { &first.away.short_name } else { &first.home.short_name };
        assert!(g.news.iter().any(|n| n.title == format!("Relatório: {opp}") && n.body.contains("Costuma jogar no")));
        // No dia do jogo: a manhã (pode parar nas notícias dela) e o jogo, à tarde ou à noite
        let mut news = Vec::new();
        while g.matches.iter().any(|m| m.id == first.id && m.result.is_none()) {
            news.splice(0..0, g.advance_to_next_event().unwrap());
        }
        assert_eq!(g.date(), first.date);
        // O resultado e a conferência de imprensa depois do jogo (mais as lesões e recuperações,
        // que dependem das lesões iniciais do player_setup.cfg)
        let titles: Vec<&str> = news.iter().map(|n| n.title.as_str()).collect();
        // (e as propostas pelos jogadores, que chegam de manhã)
        // (e as manchetes dos outros jogos da rodada: goleadas e zebras)
        let headline = |n: &NewsItem| n.kind == "competition" && n.body.starts_with("Série A: ");
        assert_eq!(
            news.iter().filter(|n| n.kind != "injury" && n.kind != "transfer" && n.offer_id.is_none() && !headline(n)).count(),
            2,
            "{titles:?}"
        );
        assert!(news.iter().any(|n| n.body.starts_with("Série A, 1ª rodada.")), "{}", news[0].body);
        assert!(news.iter().any(|n| n.link.as_deref().is_some_and(|l| l.starts_with("press:"))));
        let mut days = 0;
        while g.fixtures(SERIE_A).iter().any(|f| f.home_goals.is_none()) {
            g.advance_to_next_event().unwrap();
            days += 1;
            assert!(days < 2000, "a temporada não acaba");
        }
        let results = g.fixtures(SERIE_A).iter().map(|f| (f.id, f.home_goals, f.away_goals)).collect();
        let table = g.table(SERIE_A);
        // O campeão da A e o da B saem no mesmo dia
        // (mais a festa da torcida e os parabéns da Diretoria se o campeão for o Palmeiras)
        let recent: Vec<&NewsItem> = g.news().iter().take(5).collect();
        let champion = recent.iter().find(|n| n.title.ends_with("campeão da Série A"));
        assert!(champion.is_some(), "{}", g.news()[0].title);
        if table[0].club.id == 7568 {
            assert!(
                recent.iter().any(|n| n.title.starts_with("Diretoria ") && n.body.contains("temporada")),
                "{:?}",
                recent.iter().map(|n| &n.title).collect::<Vec<_>>()
            );
        } else {
            assert!(champion.unwrap().body.contains("torcida"), "{}", champion.unwrap().body);
        }
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
        (results, table)
    }

    #[test]
    fn full_season_is_deterministic_and_coherent() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let (results, table) = full_season(&world, "season-a", 99);
        let (again, _) = full_season(&world, "season-b", 99);
        assert_eq!(results, again, "mesma seed, mesmos resultados");

        assert_eq!(results.len(), 380);
        assert_eq!(table.len(), 20);
        assert!(table.iter().all(|r| r.played == 38 && r.won + r.drawn + r.lost == 38));
        // Pontos: 3 por jogo com vencedor, 2 por empate
        let draws = results.iter().filter(|r| r.1 == r.2).count() as i32;
        let points: i32 = table.iter().map(|r| r.points).sum();
        assert_eq!(points, 3 * (380 - draws) + 2 * draws);
        let goals: i32 = results.iter().map(|r| r.1.unwrap() + r.2.unwrap()).sum();
        assert_eq!(goals, table.iter().map(|r| r.goals_for).sum::<i32>());
        assert_eq!(goals, table.iter().map(|r| r.goals_against).sum::<i32>());
        // Números plausíveis: 2,0–3,2 golos por jogo e a tabela ordenada por pontos
        let per_game = goals as f64 / 380.0;
        assert!((2.0..3.2).contains(&per_game), "{per_game:.2} gols por jogo");
        assert!(table.windows(2).all(|w| w[0].points >= w[1].points));
    }

    #[test]
    fn selection_is_saved_and_changes_strength() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = temp_dir("selection");
        let palmeiras = 7568;
        let mut g = Game::create(&world, &dir, &new_game(palmeiras), 7).unwrap();

        // O adjunto escolhe; a tela recebe a táctica editável
        let auto = g.club_tactics(palmeiras).unwrap();
        assert!(auto.editable && auto.auto);
        assert!(!g.club_tactics(3675).unwrap().editable, "Flamengo não é do treinador");

        // Onze de reservas: troca os 11 titulares pelos 11 piores do plantel
        let mut sel = auto.selection();
        sel.auto = false;
        let reserves: Vec<i32> = auto.reserves.iter().rev().map(|p| p.id).collect();
        let mut pool: Vec<i32> = reserves.into_iter().chain(auto.bench.iter().rev().map(|p| p.id)).collect();
        pool.truncate(11);
        sel.starters = pool.iter().map(|&id| Some(id)).collect();
        sel.bench.retain(|id| !pool.contains(id));
        sel.instructions.mentality = Mentality::Attacking;
        // Batedores e instruções individuais também ficam gravados
        sel.takers =
            Takers { penalty: Some(pool[10]), free_kick: None, corner: Some(pool[9]), playmaker: Some(pool[8]), captain: Some(pool[0]) };
        let orders = crate::tactics::PlayerOrders { long_shots: true, tackling: Some(Tackling::Hard), ..Default::default() };
        sel.orders = vec![PlayerOrder { slot: 10, orders }];
        let weak = g.set_selection(sel.clone()).unwrap();
        assert_eq!(weak.orders, sel.orders);
        assert!(!weak.auto);
        let (a, w) = (TeamStrength::from_tactics(&auto), TeamStrength::from_tactics(&weak));
        assert!(w.attack + w.midfield + w.defence < 0.9 * (a.attack + a.midfield + a.defence), "{w:?} vs {a:?}");

        // Escolha inválida é recusada
        let mut bad = sel.clone();
        bad.starters[1] = bad.starters[0];
        assert!(matches!(g.set_selection(bad), Err(Error::Invalid(_))));

        // Gravar e carregar mantém a escolha e as instruções
        g.save().unwrap();
        let path = g.path().to_path_buf();
        drop(g);
        let g = Game::load(&path).unwrap();
        assert_eq!(g.selection.as_ref(), Some(&sel));
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn assistant_covers_injured_starter() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = temp_dir("cover");
        let palmeiras = 7568;
        let mut g = Game::create(&world, &dir, &new_game(palmeiras), 9).unwrap();
        let mut sel = g.club_tactics(palmeiras).unwrap().selection();
        sel.auto = false;
        g.set_selection(sel.clone()).unwrap();

        // O guarda-redes titular lesiona-se antes do jogo
        let gk = sel.starters[0].unwrap();
        let st = g.squads.states.entry(gk).or_default();
        st.injury = Some("Entorse no tornozelo".into());
        st.injury_until = Some("2025-12-31".into());
        let (t, changes) = g.lineup(palmeiras, SERIE_A).unwrap();
        let changes = changes.unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].0, Some(gk));
        let new_gk = t.starters[0].player.as_ref().unwrap();
        assert_ne!(new_gk.id, gk);
        assert!(new_gk.fit.unwrap() >= 15, "entra outro GR");
        // A escolha gravada não muda: o titular volta quando estiver bom
        assert_eq!(g.selection.as_ref().unwrap().starters[0], Some(gk));
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn starters_get_tired_and_keep_their_place() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = temp_dir("tired");
        let botafogo = g_club(&world, "Botafogo");
        let mut g = Game::create(&world, &dir, &new_game(botafogo), 11).unwrap();
        let ids = |t: &ClubTactics| t.starters.iter().filter_map(|s| s.player.as_ref().map(|p| p.id)).collect::<Vec<_>>();
        let before = ids(&g.club_tactics(botafogo).unwrap());
        // Até ao dia do 1º jogo do Botafogo
        while g.club_fixtures(botafogo).iter().all(|f| f.home_goals.is_none()) {
            g.advance_day().unwrap();
        }
        let after = g.club_tactics(botafogo).unwrap();
        // Quem jogou (sem lesão/suspensão) cansou; os suplentes não
        for s in &after.starters {
            let p = s.player.as_ref().unwrap();
            if before.contains(&p.id) && !p.injured && !p.suspended {
                // Jogou pelo menos uma parte (o adjunto pode tê-lo trocado ao intervalo); o goleiro cansa pouco
                let c = p.condition.unwrap();
                if s.role == "GR" {
                    assert!((90..100).contains(&c), "o goleiro {} está a {c}", p.list_name);
                } else {
                    assert!(c < 92, "{} jogou e está a {c}", p.list_name);
                }
            }
        }
        // Os suplentes não jogaram ou entraram já na segunda parte
        for p in &after.bench {
            assert!(p.condition >= Some(85), "{} está a {:?}", p.list_name, p.condition);
        }
        // O adjunto mantém o onze (só troca lesionados/suspensos)
        let kept = ids(&after).iter().filter(|id| before.contains(id)).count();
        assert!(kept >= 9, "o onze mudou demais: {kept} de 11");
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Avança até o jogo do Palmeiras começar (com `watch`) e devolve o jogo.
    /// `manual`: o treinador escolhe a equipa (o adjunto não faz substituições tácticas).
    fn until_kickoff(world: &Path, name: &str, seed: i64, watch: bool, manual: bool) -> (crate::TempDir, Game) {
        let dir = temp_dir(name);
        let mut g = Game::create(world, &dir, &new_game(7568), seed).unwrap();
        g.set_watch(watch);
        if manual {
            let mut sel = g.club_tactics(7568).unwrap().selection();
            sel.auto = false;
            g.set_selection(sel).unwrap();
        }
        let first = g.club_fixtures(7568)[0].clone();
        // A manhã do dia de jogo pode parar nas notícias (o relatório do adversário seguinte)
        while g.date() < first.date.as_str() || (g.live.is_none() && g.matches.iter().any(|m| m.id == first.id && m.result.is_none())) {
            g.advance_to_next_event().unwrap();
        }
        (dir, g)
    }

    #[test]
    fn match_day_takes_the_latest_selection() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let (dir, mut g) = until_kickoff(&world, "escolha-no-dia", 3, true, true);
        assert!(g.info().unwrap().live);
        let side = g.live_day().unwrap().games[g.live_day().unwrap().user].1.user_side().unwrap() as i32;
        // No dia do jogo, antes do apito, o treinador muda a equipa no Plantel: três reservas
        // entram no onze e um deles leva instruções individuais
        let t = g.club_tactics(7568).unwrap();
        let mut sel = t.selection();
        for (i, r) in [3usize, 6, 9].iter().zip(t.reserves.iter().filter(|r| !r.injured && !r.suspended)) {
            sel.starters[*i] = Some(r.id);
        }
        let orders = PlayerOrders { long_shots: true, ..Default::default() };
        sel.orders = vec![PlayerOrder { slot: 9, orders }];
        g.set_selection(sel.clone()).unwrap();
        let live = g.live_tactics(side).unwrap();
        let on: Vec<_> = live.starters.iter().map(|s| s.player.as_ref().map(|p| p.id)).collect();
        assert_eq!(on, sel.starters, "joga o time escolhido");
        assert_eq!(live.orders, sel.orders);
        // Instruções mudadas a meio do jogo ficam para o jogo seguinte
        g.live_step(10).unwrap();
        let mut mid = g.live_tactics(side).unwrap().selection();
        let runner = PlayerOrders { forward_runs: true, ..Default::default() };
        mid.orders = vec![PlayerOrder { slot: 5, orders: runner }];
        g.live_set_tactics(&mid).unwrap();
        assert_eq!(g.selection.as_ref().unwrap().orders, mid.orders);
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn orders_belong_to_the_position() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let (dir, mut g) = until_kickoff(&world, "ordens-da-posicao", 6, true, false);
        let side = g.live_day().unwrap().games[g.live_day().unwrap().user].1.user_side().unwrap() as i32;
        // Remates de longe na posição 9 (o avançado)
        let mut sel = g.live_tactics(side).unwrap().selection();
        let shots = PlayerOrders { long_shots: true, ..Default::default() };
        sel.orders = vec![PlayerOrder { slot: 9, orders: shots }];
        g.live_set_tactics(&sel).unwrap();
        g.live_step(10).unwrap();
        // Sai o da posição 9 e entra um do banco: fica com as instruções da posição
        let t = g.live_tactics(side).unwrap();
        let out = t.starters[9].player.as_ref().unwrap().id;
        let inn = t.bench[0].id;
        g.live_substitute(out, inn).unwrap();
        let after = g.live_tactics(side).unwrap();
        assert_eq!(after.starters[9].player.as_ref().map(|p| p.id), Some(inn));
        assert_eq!(crate::tactics::orders_of(&after.orders, 9), shots, "quem entra herda as instruções");
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn injured_in_the_managers_team_wait_for_him() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let (dir, mut g) = until_kickoff(&world, "lesoes-ao-vivo", 4, true, false);
        let side = g.live_day().unwrap().games[g.live_day().unwrap().user].1.user_side().unwrap();
        // Os dois lados a partirem-se: o adjunto da IA troca, o treinador decide
        g.live_match_mut().unwrap().make_fragile(0);
        g.live_match_mut().unwrap().make_fragile(1);
        let v = g.live_step(20).unwrap();
        let (mine, theirs) = if side == 0 { (&v.home, &v.away) } else { (&v.away, &v.home) };
        let subs = |s: usize| v.events.iter().filter(|e| e.kind == "sub" && e.side == Some(s as i32)).count();
        let hurt = |s: usize| v.events.iter().filter(|e| e.kind == "injury" && e.side == Some(s as i32)).count();
        assert!(hurt(side) > 0 && hurt(1 - side) > 0, "lesões dos dois lados");
        assert_eq!(subs(side), 0, "no time do treinador ninguém entra sozinho");
        assert!(mine.players.iter().any(|p| p.injured), "o lesionado fica em campo");
        assert!(subs(1 - side) > 0 && !theirs.out.is_empty(), "a IA troca os seus");
        // Acabar o dia sem ver o resto: o adjunto volta a trocar os lesionados
        g.live_finish().unwrap();
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn match_day_save_resumes_the_same_day() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let (d1, mut a) = until_kickoff(&world, "dia-gravado", 8, true, false);
        let today = a.date().to_string();
        a.save().unwrap();
        let path = a.path().to_path_buf();
        let day = |g: &Game| -> Vec<_> {
            g.fixtures(SERIE_A).into_iter().filter(|f| f.date == today).map(|f| (f.home_goals, f.away_goals)).collect()
        };
        // Sem recarregar: joga o dia até ao fim (o save fica como estava ao apito)
        a.live_step(200).unwrap();
        a.live_finish().unwrap();
        let expected = day(&a);
        drop(a);
        let mut b = Game::load(&path).unwrap();
        b.set_watch(true);
        b.resume_match_day().unwrap();
        assert!(b.info().unwrap().live, "volta ao dia de jogo");
        b.live_step(200).unwrap();
        b.live_finish().unwrap();
        assert_eq!(day(&b), expected, "os jogos do dia saem iguais");
        assert!(expected.iter().all(|r| r.0.is_some()));
        drop(b);
        let _ = std::fs::remove_dir_all(&d1);
    }

    #[test]
    fn pre_match_and_review_do_not_change_the_result() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let (d1, mut plain) = until_kickoff(&world, "pre-sem", 7, true, false);
        let (d2, mut seen) = until_kickoff(&world, "pre-com", 7, true, false);
        // O Pré-Jogo: odds coerentes, um homem-chave de cada lado e a frase do jornal
        let a = seen.match_analysis().unwrap();
        assert!(a.odds.iter().all(|o| *o > 1.0));
        assert!(a.key_men.iter().all(|k| k.is_some()));
        assert_eq!(a.paper, "Lance!");
        assert!(!a.prediction.is_empty());
        let half = seen.live_step(45).unwrap();
        assert!(seen.match_review().is_ok(), "o Pós-Jogo também se lê no meio");
        assert!(half.half_time);
        let end_seen = seen.live_step(200).unwrap();
        let review = seen.match_review().unwrap();
        assert!(!review.analysis.is_empty() && review.key_men.iter().all(|k| k.is_some()));
        let end_plain = plain.live_step(200).unwrap();
        assert_eq!(
            (end_seen.home_goals, end_seen.away_goals),
            (end_plain.home_goals, end_plain.away_goals),
            "a Análise e o Pós-Jogo não mexem no jogo"
        );
        drop(plain);
        drop(seen);
        let _ = std::fs::remove_dir_all(&d1);
        let _ = std::fs::remove_dir_all(&d2);
    }

    #[test]
    fn news_ids_stay_unique() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = temp_dir("news-ids");
        let mut g = Game::create(&world, &dir, &new_game(7568), 3).unwrap();
        // Uma notícia do dia (com o id calculado no início) e outra gravada direto a meio do dia
        let next = g.news.iter().map(|n| n.id).max().unwrap_or(0) + 1;
        let mut fresh = vec![g.news_item(next, "deal", "X chega ao clube".into(), String::new())];
        g.post_news_as("deal", "Palmeiras firma acordo com Y".into(), String::new());
        g.fresh_ids(&mut fresh);
        assert!(g.news.iter().all(|n| n.id != fresh[0].id), "a notícia do dia ganhou um id novo");
        // E um save com ids repetidos (de antes da correção) grava na mesma
        let dup = g.news[0].clone();
        g.news.push(dup);
        g.save().unwrap();
        let ids: HashSet<i32> = g.news.iter().map(|n| n.id).collect();
        assert_eq!(ids.len(), g.news.len());
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn league_phases_use_the_pot_draw() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = temp_dir("league-phase");
        let g = Game::create(&world, &dir, &new_game(7568), 5).unwrap();
        for reg in crate::regulation::all() {
            let Some(stage) = reg.stages.iter().position(|s| s.kind == crate::regulation::StageKind::LeaguePhase) else { continue };
            let ms: Vec<&Match> = g.matches.iter().filter(|m| m.competition_id == reg.competition && m.stage as usize == stage).collect();
            if ms.is_empty() {
                continue;
            }
            let clubs: HashSet<i32> = ms.iter().flat_map(|m| [m.home_id, m.away_id]).collect();
            let facts = g.club_facts(&clubs.iter().copied().collect::<Vec<_>>()).unwrap();
            // O sorteio por potes fecha (36, ou 24 na Ásia); nas europeias, nunca dois da mesma nação
            // (na Ásia, os 4 sauditas podem cair no mesmo pote)
            assert!(clubs.len() == 36 || clubs.len() == 24, "{}: {} clubes", reg.competition, clubs.len());
            if clubs.len() == 36 {
                assert!(ms.iter().all(|m| facts[&m.home_id].1 != facts[&m.away_id].1), "{}: jogo entre a mesma nação", reg.competition);
            }
            for c in &clubs {
                assert_eq!(ms.iter().filter(|m| m.home_id == *c).count(), reg.stages[stage].matchdays / 2, "{}", reg.competition);
            }
        }
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fresh_draws_change_every_match_day() {
        // O sorteio do app nunca se repete (e nunca é 0, o da CLI)
        let (a, b) = (fresh_draw(), fresh_draw());
        assert!(a != b && a != 0 && b != 0);
    }

    #[test]
    fn deciding_match_goes_to_extra_time_and_penalties() {
        let Some(path) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = temp_dir("prorrogacao");
        let g = Game::create(&path, &dir, &new_game(7568), 1).unwrap();
        let w = &g.world;
        // Dortmund x Roma, como na Supercopa
        let (home, away) = (w.get_club(3025).unwrap().club, w.get_club(8609).unwrap().club);
        let fixture = Fixture {
            id: 1,
            competition_id: 0,
            competition: String::new(),
            round: 1,
            date: "2026-08-12".into(),
            time: "20:00".into(),
            home: home.clone(),
            away: away.clone(),
            home_goals: None,
            away_goals: None,
            label: String::new(),
            season: String::new(),
            neutral: true,
            home_pens: None,
            away_pens: None,
            extra_time: false,
            knockout: true,
            home_tag: None,
            away_tag: None,
            first_leg: None,
        };
        let tactics = |id: i32| w.auto_tactics(id, None, None).unwrap();
        let play = |seed: u64, decider: Decider| {
            let rng = engine::match_rng(seed as i64, 1);
            let mut m = LiveMatch::new(w, fixture.clone(), tactics(home.id), tactics(away.id), None, true, rng).unwrap().deciding(decider);
            m.play_out();
            m
        };
        let (mut extra, mut shootouts) = (0, 0);
        for seed in 0..60 {
            let m = play(seed, Decider { before: [0, 0], extra_time: true });
            assert!(m.finished());
            let (h, a) = m.score();
            // Ninguém sai empatado: ou alguém ganhou, ou houve penáltis com vencedor
            match m.pens() {
                Some((ph, pa)) => {
                    shootouts += 1;
                    assert_eq!(h, a);
                    assert_ne!(ph, pa);
                    assert!(m.extra_time() && m.minute() == 121);
                    assert!(m.view(&[]).events.iter().any(|e| e.kind == "pen" || e.kind == "penmiss"));
                    assert!(
                        m.view(&[])
                            .events
                            .iter()
                            .rev()
                            .find(|e| e.kind == "end" && e.player_id.is_none())
                            .unwrap()
                            .text
                            .contains("pênaltis")
                    );
                }
                None => assert_ne!(h, a),
            }
            if m.extra_time() {
                extra += 1;
                assert_eq!(m.minute(), if m.pens().is_some() { 121 } else { 120 });
                assert!(m.view(&[]).events.iter().any(|e| e.text == "Começa a prorrogação."));
            } else {
                assert_eq!(m.minute(), 90);
            }
            // Sem prorrogação no regulamento, empatado vai direto aos penáltis
            let m = play(seed, Decider { before: [0, 0], extra_time: false });
            assert_eq!(m.minute(), if m.pens().is_some() { 91 } else { 90 });
            assert!(!m.extra_time());
            assert_eq!(m.pens().is_some(), m.score().0 == m.score().1);
            // Na volta conta o total: 2-0 na ida, a casa perde por 2-0 e empata a eliminatória
            let m = play(seed, Decider { before: [1, 1], extra_time: false });
            assert_eq!(m.pens().is_some(), m.score().0 == m.score().1);
        }
        assert!(extra > 5 && shootouts > 0, "prorrogações {extra}, penáltis {shootouts}");
        // Um jogo sem decisão acaba empatado aos 90
        let rng = engine::match_rng(3, 1);
        let mut m = LiveMatch::new(w, fixture.clone(), tactics(home.id), tactics(away.id), None, true, rng).unwrap();
        m.play_out();
        assert!(m.minute() == 90 && m.pens().is_none());
        // Num amistoso as substituições são à vontade (o banco todo)
        let m = LiveMatch::new(w, fixture.clone(), tactics(home.id), tactics(away.id), None, true, engine::match_rng(3, 2)).unwrap();
        let normal = m.view(&[]).home.subs_left;
        let friendly = m.friendly().view(&[]).home;
        assert_eq!(normal, crate::live::MAX_SUBS);
        assert_eq!(friendly.subs_left, friendly.bench.len() as i32);
        assert!(friendly.subs_left > normal);
        // Com o treinador no jogo o adjunto não troca ninguém do time dele (só o rival troca)
        let (mut mine, mut theirs) = (0, 0);
        for seed in 0..10 {
            let rng = engine::match_rng(5, seed);
            let mut m = LiveMatch::new(w, fixture.clone(), tactics(home.id), tactics(away.id), Some(0), false, rng).unwrap();
            m.play_out();
            let v = m.view(&[]);
            mine += crate::live::MAX_SUBS - v.home.subs_left;
            theirs += crate::live::MAX_SUBS - v.away.subs_left;
        }
        assert!(mine == 0 && theirs > 0, "trocas do treinador {mine}, do rival {theirs}");
    }

    #[test]
    fn watched_match_is_the_same_match() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let (d1, mut quick) = until_kickoff(&world, "live-quick", 5, false, false);
        let (d2, mut g) = until_kickoff(&world, "live-watch", 5, true, false);
        assert!(quick.live.is_none());
        assert!(g.info().unwrap().live, "o jogo do treinador fica por jogar");
        g.save().unwrap(); // antes do apito grava

        // Os resultados do dia só aparecem no fim
        let today = g.date().to_string();
        assert!(g.fixtures(SERIE_A).iter().filter(|f| f.date == today).all(|f| f.home_goals.is_none()));

        let v = g.live_view().unwrap();
        assert_eq!((v.minute, v.home.players.len(), v.away.players.len()), (0, 11, 11));
        // A classificação é só a da temporada: 20 clubes, ninguém com mais jogos que a rodada
        assert_eq!(v.table.len(), 20);
        assert!(v.table.iter().all(|r| r.played < 38), "a tabela somou temporadas");
        assert_eq!(v.others.len(), g.fixtures(SERIE_A).iter().filter(|f| f.date == today).count() - 1);
        let half = g.live_step(45).unwrap();
        assert!(half.half_time && !half.finished);
        assert!(matches!(g.save(), Err(Error::Invalid(_))), "não salva no meio do jogo");
        assert!(half.events.iter().any(|e| e.kind == "half"));
        let end = g.live_step(200).unwrap();
        assert!(end.finished && end.minute == 90);
        let shots = end.home.stats.shots + end.away.stats.shots;
        assert!(shots > 5, "{shots} chutes");
        assert_eq!(end.home.stats.possession + end.away.stats.possession, 100);
        let goals = end.events.iter().filter(|e| e.kind == "goal").count() as i32;
        assert_eq!(goals, end.home_goals + end.away_goals);
        let news = g.live_finish().unwrap();
        assert!(!g.info().unwrap().live);

        // Sem mexer na equipa, é o mesmo jogo que sem ver
        let key = |g: &Game| g.fixtures(SERIE_A).iter().map(|f| (f.id, f.home_goals, f.away_goals)).collect::<Vec<_>>();
        assert_eq!(key(&g), key(&quick));
        assert_eq!(g.date(), quick.date());
        let titles = |n: &[NewsItem]| {
            let mut t = n.iter().map(|n| n.title.clone()).collect::<Vec<_>>();
            t.sort();
            t
        };
        assert_eq!(titles(&news), titles(&quick.news()[..news.len()].iter().rev().cloned().collect::<Vec<_>>()));
        // O resumo do jogo (com os gols) entre as notícias de competição do dia
        if goals > 0 {
            assert!(news.iter().any(|n| n.kind == "competition" && n.body.contains("Gols:")));
        }
        g.save().unwrap();
        quick.save().unwrap();
        drop((g, quick));
        let _ = std::fs::remove_dir_all(&d1);
        let _ = std::fs::remove_dir_all(&d2);
    }

    #[test]
    fn manager_changes_the_team_at_half_time() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let (dir, mut g) = until_kickoff(&world, "live-subs", 8, true, true);
        let v = g.live_step(45).unwrap();
        let side = v.user_side.unwrap();
        let ours = if side == 0 { &v.home } else { &v.away };
        let (out, inn) = (ours.players[10].id, ours.bench.iter().find(|p| p.position != "GR").unwrap().id);
        assert!(g.live_substitute(out, out).is_err(), "quem entra tem de estar no banco");
        let v = g.live_substitute(out, inn).unwrap();
        let ours = if side == 0 { &v.home } else { &v.away };
        assert!(ours.players.iter().any(|p| p.id == inn && p.on_minute == Some(45)));
        assert!(ours.out.iter().any(|p| p.id == out && p.off_minute == Some(45)));
        assert_eq!(ours.subs_left, MAX_SUBS_TEST - 1);
        assert!(g.live_substitute(out, inn).is_err(), "já saiu");
        let mut i = ours.instructions;
        i.mentality = Mentality::Attacking;
        let v = g.live_instructions(i).unwrap();
        assert!(v.events.last().unwrap().kind == "tactics");
        let (a, b) = (ours.players[1].id, ours.players[2].id);
        g.live_swap(a, b).unwrap();
        let v = g.live_step(90).unwrap();
        let ours = if side == 0 { &v.home } else { &v.away };
        let sub = ours.players.iter().chain(&ours.out).find(|p| p.id == inn).unwrap();
        assert!(sub.condition < 100, "{:?}", sub);
        assert!(g.live_substitute(a, b).is_err(), "o jogo acabou");
        g.live_finish().unwrap();
        // Quem entrou jogou (cansou-se um pouco); quem saiu também conta como tendo jogado
        assert!(g.squads.state(inn).condition < 100);
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn training_programs_and_their_effects() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = temp_dir("training");
        let palmeiras = 7568;
        let mut g = Game::create(&world, &dir, &new_game(palmeiras), 4).unwrap();
        // Os programas do patch e todos com um programa (os guarda-redes no GK)
        let v = g.training_view().unwrap();
        assert_eq!(v.programs.len(), 9);
        assert_eq!(v.assign.len(), v.players.len());
        let gk = v.programs.iter().find(|p| p.name == "GK").unwrap().id;
        let keeper = v.players.iter().find(|p| p.lines.iter().any(|l| l == "GR")).unwrap().id;
        assert!(v.assign.iter().any(|a| a.person == keeper && a.program == gk));

        // Intensidade fora de 0–3 é recusada
        let mut bad = TrainingPlan { programs: v.programs.clone(), players: Vec::new(), coaches: None };
        bad.programs[0].fitness = 4;
        assert!(g.set_training(&bad).is_err());

        // Um programa novo: intensivo e a aprender a jogar a avançado; um defesa vai para ele
        let defender = v.players.iter().find(|p| p.lines == ["D"] && p.age.is_some_and(|a| a <= 28)).unwrap().id;
        let mut programs = v.programs.clone();
        programs.push(TrainingProgram {
            id: 0,
            name: "Atacantes novos".into(),
            fitness: 3,
            tactics: 3,
            shooting: 3,
            technique: 3,
            goalkeeping: 0,
            new_position: Some("A".into()),
            new_side: None,
        });
        let idle = programs.iter().find(|p| p.name == "Nenhum").unwrap().id;
        let other = v.players.iter().find(|p| p.id != defender && p.id != keeper).unwrap().id;
        let plan = TrainingPlan {
            programs,
            players: vec![ProgramAssign { person: defender, program: 0 }, ProgramAssign { person: other, program: idle }],
            coaches: None,
        };
        let v = g.set_training(&plan).unwrap();
        let new_id = v.programs.iter().find(|p| p.name == "Atacantes novos").unwrap().id;
        assert!(v.assign.iter().any(|a| a.person == defender && a.program == new_id));

        // Mais evolução com treino intensivo do que sem treino
        let effects = g.training_effects().unwrap();
        assert!(
            effects[&defender].growth > 1.0 && effects[&other].growth < 0.7,
            "{} {}",
            effects[&defender].growth,
            effects[&other].growth
        );
        assert!(effects[&defender].decline < effects[&other].decline);

        // Preparadores: as áreas de cada treinador ficam gravadas e contam no treino (no Palmeiras
        // só o Rogério Godoy tem Treino Guarda-Redes na base de dados: 17)
        assert!(!v.coaches.is_empty() && v.coaches.iter().all(|c| c.areas.len() == 5));
        let only = |areas: [bool; 5]| -> Vec<CoachAreas> {
            v.coaches
                .iter()
                .map(|c| CoachAreas { person: c.id, areas: if c.name == "Rogério Godoy" { areas.to_vec() } else { vec![false; 5] } })
                .collect()
        };
        let plan = |coaches| TrainingPlan { programs: v.programs.clone(), players: Vec::new(), coaches: Some(coaches) };
        g.set_training(&plan(only([false, false, false, false, true]))).unwrap();
        let trained = g.training_effects().unwrap()[&keeper].growth;
        let v2 = g.set_training(&plan(only([false; 5]))).unwrap();
        assert!(v2.coaches.iter().all(|c| c.areas.iter().all(|a| !a)));
        assert!(g.training_effects().unwrap()[&keeper].growth < trained);
        let bad = vec![CoachAreas { person: defender, areas: vec![true; 5] }];
        assert!(g.set_training(&TrainingPlan { programs: v.programs.clone(), players: Vec::new(), coaches: Some(bad) }).is_err());
        let back: Vec<CoachAreas> = v.coaches.iter().map(|c| CoachAreas { person: c.id, areas: c.areas.clone() }).collect();
        g.set_training(&TrainingPlan { programs: v.programs.clone(), players: Vec::new(), coaches: Some(back) }).unwrap();

        // Cada área usa o atributo dela: o preparador bom de Tática e fraco no resto faz a Tática
        // forte; as áreas que ninguém treina dizem-no (a prévia, antes de gravar)
        let coach = v.coaches[0].id;
        g.world.conn.execute("UPDATE non_players SET tactics = 20, coaching = 1, motivating = 10 WHERE person_id = ?", [coach]).unwrap();
        let tactics_only: Vec<CoachAreas> = v
            .coaches
            .iter()
            .map(|c| CoachAreas {
                person: c.id,
                areas: if c.id == coach { vec![false, true, false, false, false] } else { vec![false; 5] },
            })
            .collect();
        let s = g.training_strength(&tactics_only).unwrap();
        assert_eq!((s[1].value, s[1].coaches), (20, 1), "{s:?}");
        assert!(s[0].label == "Ninguém treina" && s[0].coaches == 0, "{s:?}");
        let fitness_only: Vec<CoachAreas> = tactics_only
            .iter()
            .map(|c| CoachAreas {
                person: c.person,
                areas: if c.person == coach { vec![true, false, false, false, false] } else { c.areas.clone() },
            })
            .collect();
        assert!(g.training_strength(&fitness_only).unwrap()[0].value < 10, "o Treinar dele é 1");
        assert_eq!(g.training_view().unwrap().coaches[0].ratings.len(), 5);

        // Em meses aprende a posição nova
        let rating = |g: &Game| -> i32 {
            g.world.conn.query_row("SELECT COALESCE(pos_attacker, 1) FROM players WHERE person_id = ?", [defender], |r| r.get(0)).unwrap()
        };
        let before = rating(&g);
        assert!(before < 15);
        for _ in 0..10 {
            g.learn_positions().unwrap();
        }
        assert!(rating(&g) >= 15, "{before} -> {}", rating(&g));

        // Treino físico intensivo cansa; sem treino, recupera
        g.squads.states.entry(defender).or_default().condition = 90;
        g.squads.states.entry(other).or_default().condition = 90;
        let (mut fresh, mut id) = (Vec::new(), 1);
        g.training_day(&mut fresh, &mut id).unwrap();
        assert!(g.squads.state(defender).condition <= 89 || g.squads.state(defender).injury.is_some());
        assert_eq!(g.squads.state(other).condition, 91);
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn squad_views_after_a_match() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let (dir, mut g) = until_kickoff(&world, "squad-views", 5, true, false);
        g.live_step(90).unwrap();
        g.live_finish().unwrap();
        // A ficha da partida: os titulares com minuto 0, quem entrou depois, e quem saiu
        let id = g.matches.iter().find(|m| m.result.is_some() && (m.home_id == 7568 || m.away_id == 7568)).unwrap().id;
        let sheet = g.match_sheet(id).unwrap();
        for side in [&sheet.home, &sheet.away] {
            assert!(side.iter().filter(|l| l.on == Some(0)).count() == 11, "{side:?}");
            assert!(
                side.iter().filter(|l| l.on.is_some_and(|m| m > 0)).all(|l| side.iter().any(|x| x.off == l.on)),
                "quem entra, entra no lugar de alguém"
            );
        }
        // A partida guardada para a ficha: os gols com o minuto, sem o relato lance a lance
        let report = sheet.report.as_ref().expect("partida guardada");
        let (h, a) = g.matches.iter().find(|m| m.id == id).unwrap().result.unwrap();
        let goals = |side: i32| report.events.iter().filter(|e| e.kind == "goal" && e.side == Some(side)).count();
        assert_eq!((goals(0), goals(1)), (h as usize, a as usize));
        assert!(report.events.iter().all(|e| e.lines.is_empty()) && report.home.players.len() >= 10);
        assert!(report.useful_time > 0 && !report.referee.is_empty());
        assert!(g.match_sheet(g.matches.iter().find(|m| m.result.is_none()).unwrap().id).is_err());
        // Os resultados do dia: só as competições do Palmeiras e as do Brasil
        let comps = g.day_competitions().unwrap();
        assert!(!comps.is_empty());
        for c in comps {
            let nation: Option<i32> = g.world.conn.query_row("SELECT nation_id FROM competitions WHERE id = ?", [c], |r| r.get(0)).unwrap();
            let played = g.matches.iter().any(|m| m.competition_id == c && (m.home_id == 7568 || m.away_id == 7568));
            assert!(played || nation == Some(27), "competição {c} fora do Brasil");
        }
        let mut c = g.world().get_club(7568).unwrap();
        g.fill_squad(&mut c).unwrap();
        // Três jogadores-chave (pelo CA e pelas notas); os dois valiosos da direção são os de
        // maior valor de mercado
        let keys: Vec<i32> = c.players.iter().filter(|p| p.key).map(|p| p.id).collect();
        assert_eq!(keys.len(), 3);
        assert_eq!(g.key_players(7568).unwrap().len(), 3);
        let valuable = g.most_valuable(7568).unwrap();
        assert!(g.valuable_players().unwrap().iter().all(|v| valuable.contains(v)));
        // Quem jogou tem forma, jogos e nota; todos têm situação e moral
        let played: Vec<_> = c.players.iter().filter(|p| p.apps > 0).collect();
        assert!(played.len() >= 11, "{}", played.len());
        assert!(played.iter().all(|p| p.form.len() == 1 && p.rating.is_some()));
        // (os emprestados a outros clubes estão na lista, mas jogam lá)
        assert!(c.players.iter().filter(|p| !p.loaned_out).all(|p| p.role.is_some() && p.morale.is_some()));
        // Penáltis: uma ordem sem guarda-redes, a começar no 1
        assert!(c.players.iter().any(|p| p.penalty_order == Some(1)));
        assert!(c.players.iter().filter(|p| p.lines.iter().any(|l| l == "GR")).all(|p| p.penalty_order.is_none()));
        // Na lista de transferências: "Lst" e Dispensável
        let today = g.date().to_string();
        let ok = |p: &&crate::SquadPlayer| {
            !p.injured && !p.suspended && !p.loaned && p.contract_expires.as_deref().is_some_and(|e| e > today.as_str())
        };
        let p = c.players.iter().find(ok).unwrap().id;
        g.set_listing(p, true, false, None).unwrap();
        // Contrato acabado mas ainda no clube: "Ctr"
        let gone = c.players.iter().filter(ok).nth(1).unwrap().id;
        g.world.conn.execute("UPDATE people SET contract_expires = '2000-01-01' WHERE id = ?", [gone]).unwrap();
        // Outro clube com uma proposta aberta: "Des" (desejado)
        let wanted = c.players.iter().filter(ok).nth(2).unwrap().id;
        g.world
            .conn
            .execute(
                "INSERT INTO offers (kind, person_id, buyer, seller, fee, status, answer_on, created) VALUES ('transfer', ?, 1, 7568, 1000000, 'pending', ?, ?)",
                params![wanted, today, today],
            )
            .unwrap();
        let mut c = g.world().get_club(7568).unwrap();
        g.fill_squad(&mut c).unwrap();
        let p = c.players.iter().find(|x| x.id == p).unwrap();
        assert_eq!((p.info.as_deref(), p.role.as_deref()), (Some("Lst"), Some("Dispensável")));
        assert_eq!(c.players.iter().find(|x| x.id == gone).unwrap().info.as_deref(), Some("Ctr"));
        assert_eq!(c.players.iter().find(|x| x.id == wanted).unwrap().info.as_deref(), Some("Des"));
        // Vêr Mais Dados e Atributos: quem jogou tem jogos e resultado; todos os do plantel têm atributos
        let more = g.squad_more(7568, "").unwrap();
        assert!(more.iter().any(|m| m.apps > 0 && m.wins + m.losses <= m.apps && m.rating.is_some()));
        assert!(g.squad_more(7568, "Continentais").unwrap().iter().all(|m| m.apps == 0) || !more.is_empty());
        // O Último Jogo das Tácticas: a escalação do jogo que já se jogou
        let last = g.last_lineup(7568).unwrap().expect("último jogo");
        assert_eq!(last.tactics.starters.len(), 11);
        assert!(last.tactics.starters.iter().filter(|s| s.player.is_some()).count() >= 9);
        let attrs = g.squad_attributes(7568).unwrap();
        assert!(attrs.len() >= 20 && attrs.iter().all(|a| a.attributes.contains_key("pace")));
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    const MAX_SUBS_TEST: i32 = crate::live::MAX_SUBS;

    #[test]
    fn tactics_screen_during_the_match() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let (dir, mut g) = until_kickoff(&world, "live-tactics", 12, true, true);
        let side = g.live_view().unwrap().user_side.unwrap();
        let t = g.live_tactics(side).unwrap();
        assert!(t.editable && t.reserves.is_empty());
        assert!(!g.live_tactics(1 - side).unwrap().editable, "a do adversário só se vê");

        // Antes do apito: trocar um titular por um suplente não gasta substituições
        let mut sel = t.selection();
        let (starter, sub) = (sel.starters[10].unwrap(), sel.bench[1]);
        sel.starters[10] = Some(sub);
        sel.bench[1] = starter;
        g.live_set_tactics(&sel).unwrap();
        let v = g.live_view().unwrap();
        let ours = if side == 0 { &v.home } else { &v.away };
        assert_eq!(ours.subs_left, MAX_SUBS_TEST);
        assert!(ours.bench.iter().any(|p| p.id == starter), "volta ao banco");

        // Ao intervalo: outra formação (o preview mostra as funções novas) e uma substituição
        g.live_step(45).unwrap();
        let mut sel = g.live_tactics(side).unwrap().selection();
        sel.formation = 4; // 4-3-3
        sel.positions.clear();
        let preview = g.live_preview_tactics(&sel).unwrap();
        assert_eq!(preview.formation, "4-3-3");
        let (out, inn) = (sel.starters[5].unwrap(), sel.bench[0]);
        sel.starters[5] = Some(inn);
        sel.bench.remove(0);
        let v = g.live_set_tactics(&sel).unwrap();
        let ours = if side == 0 { &v.home } else { &v.away };
        assert_eq!(ours.formation, "4-3-3");
        assert_eq!(ours.subs_left, MAX_SUBS_TEST - 1);
        assert!(ours.out.iter().any(|p| p.id == out));
        assert!(v.events.iter().any(|e| e.kind == "tactics"));

        // Quem saiu não volta
        let mut back = g.live_tactics(side).unwrap().selection();
        back.starters[0] = Some(out);
        assert!(g.live_preview_tactics(&back).is_err());
        assert!(g.live_substitute(back.starters[1].unwrap(), out).is_err());

        // Só 5 substituições: com 4 feitas, trocar 2 de uma vez é recusado e 1 passa
        g.live_step(60).unwrap();
        for k in 0..3 {
            let t = g.live_tactics(side).unwrap();
            let sel = t.selection();
            let inn = *sel.bench.iter().find(|&&b| t.bench.iter().any(|p| p.id == b && p.position != "GR")).unwrap();
            g.live_substitute(sel.starters[9 - k].unwrap(), inn).unwrap();
        }
        let t = g.live_tactics(side).unwrap();
        let mut two = t.selection();
        assert!(two.bench.len() >= 2);
        two.starters[2] = Some(two.bench.remove(0));
        two.starters[3] = Some(two.bench.remove(0));
        let err = g.live_preview_tactics(&two).unwrap_err().to_string();
        assert!(err.contains("5 substituições"), "{err}");
        let mut one = t.selection();
        one.starters[2] = Some(one.bench.remove(0));
        g.live_set_tactics(&one).unwrap();
        let v = g.live_view().unwrap();
        assert_eq!(if side == 0 { &v.home } else { &v.away }.subs_left, 0);
        let last = g.live_tactics(side).unwrap().selection();
        assert!(g.live_substitute(last.starters[4].unwrap(), last.bench[0]).is_err(), "a 6ª é recusada");
        let end = g.live_step(90).unwrap();
        assert_eq!(end.events.iter().filter(|e| e.kind == "goal").count() as i32, end.home_goals + end.away_goals);
        g.live_finish().unwrap();
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn g_club(world: &Path, short: &str) -> i32 {
        let w = World::open(world).unwrap();
        w.conn.query_row("SELECT id FROM clubs WHERE short_name = ? AND division_id = 65", [short], |r| r.get(0)).unwrap()
    }

    #[test]
    fn toggle_and_unique_numbers() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = temp_dir("toggle");
        let palmeiras = 7568;
        let g = Game::create(&world, &dir, &new_game(palmeiras), 3).unwrap();

        // Números de camisola sem repetidos no plantel
        let club = g.world().get_club(palmeiras).unwrap();
        assert!(club.players.iter().all(|p| p.squad_number.is_some()), "todos com número");
        let mut numbers: Vec<i32> = club.players.iter().filter_map(|p| p.squad_number).collect();
        let total = numbers.len();
        numbers.sort_unstable();
        numbers.dedup();
        assert_eq!(numbers.len(), total, "números repetidos");

        // Tirar o GR deixa a função vazia; pôr de volta um GR reserva ocupa essa função
        let t = g.club_tactics(palmeiras).unwrap();
        let sel = t.selection();
        let gk = sel.starters[0].unwrap();
        let out = g.toggle_player(&sel, gk).unwrap();
        assert!(out.starters[0].player.is_none() && !out.auto);
        // (o 3.º GR do Palmeiras começa emprestado: sem GR nas reservas, volta o mesmo)
        let reserve_gk = t.reserves.iter().find(|p| p.position == "GR").map_or(gk, |p| p.id);
        let back = g.toggle_player(&out.selection(), reserve_gk).unwrap();
        assert_eq!(back.starters[0].player.as_ref().unwrap().id, reserve_gk);
        // Com o onze completo, quem entra vai para o banco (se houver lugar)
        let mut full = back.selection();
        full.bench.truncate(6);
        let outsider = back.reserves.iter().find(|p| !full.bench.contains(&p.id)).unwrap().id;
        let benched = g.toggle_player(&full, outsider).unwrap();
        assert!(benched.bench.iter().any(|p| p.id == outsider));
        // Um jogador das reservas pode ser relacionado (como no CM): entra e continua nas reservas
        let mut g = g;
        let reserve = outsider;
        g.squads.states.entry(reserve).or_default().reserve = true;
        let picked = g.toggle_player(&full, reserve).unwrap();
        assert!(picked.bench.iter().any(|p| p.id == reserve), "o reserva entra no banco");
        g.set_selection(picked.selection()).unwrap();
        assert!(g.squads.state(reserve).reserve);
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn free_positions_change_roles_and_order() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = temp_dir("positions");
        let palmeiras = 7568;
        let mut g = Game::create(&world, &dir, &new_game(palmeiras), 5).unwrap();
        let t = g.club_tactics(palmeiras).unwrap();
        // 4-4-2 na ordem do CM: o último é um avançado (A C)
        assert_eq!(t.starters[10].role, "A C");
        let striker = t.starters[10].player.as_ref().unwrap().id;
        // Arrastar o avançado para o meio-campo: vira médio e a lista reordena
        let mut sel = t.selection();
        sel.positions = t.starters.iter().map(|s| [s.x, s.y]).collect();
        sel.positions[10] = [50, 45];
        sel.auto = false;
        let moved = g.set_selection(sel).unwrap();
        assert!(moved.custom);
        let at = moved.starters.iter().position(|s| s.player.as_ref().is_some_and(|p| p.id == striker)).unwrap();
        assert_eq!(moved.starters[at].role, "M C");
        let roles: Vec<&str> = moved.starters.iter().map(|s| s.role.as_str()).collect();
        assert_eq!(roles.iter().filter(|r| **r == "A C").count(), 1);
        assert!(at < 10, "a lista segue a ordem das funções");
        // Gravar e carregar mantém as posições
        g.save().unwrap();
        let path = g.path().to_path_buf();
        drop(g);
        let g = Game::load(&path).unwrap();
        let again = g.club_tactics(palmeiras).unwrap();
        assert!(again.custom);
        assert_eq!(again.starters[at].role, "M C");
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn match_preview_has_venue_and_is_stable() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = temp_dir("preview");
        let palmeiras = 7568;
        let g = Game::create(&world, &dir, &new_game(palmeiras), 6).unwrap();
        let random_pa: i64 = g.world.conn.query_row("SELECT COUNT(*) FROM players WHERE potential_ability < 0", [], |r| r.get(0)).unwrap();
        assert_eq!(random_pa, 0, "o PA aleatório sorteia-se ao criar o jogo");
        let first = g.club_fixtures(palmeiras)[0].clone();
        let p = g.match_preview(first.id).unwrap();
        assert!(p.venue.is_some() && p.city.is_some());
        assert!(p.meetings.is_empty() && p.progress.is_none(), "1ª rodada: ainda não se defrontaram");
        assert_eq!(p.weather, g.match_preview(first.id).unwrap().weather, "o tempo não muda ao reabrir");
        let odds = p.odds.expect("jogo por jogar: com odds");
        assert!(odds.iter().all(|o| *o > 1.0), "{odds:?}");
        // Depois do 1º jogo: o confronto e o progresso aparecem no jogo da volta
        let mut g = g;
        let i = g.matches.iter().position(|m| m.id == first.id).unwrap();
        g.matches[i].result = Some((3, 0));
        let back = g.matches.iter().find(|m| m.home_id == first.away.id && m.away_id == first.home.id).unwrap().id;
        let p2 = g.match_preview(back).unwrap();
        assert_eq!(p2.meetings.iter().map(|f| f.id).collect::<Vec<_>>(), [first.id]);
        let top = &p2.meetings_table[0];
        assert_eq!((top.club.id, top.played, top.goals_for, top.points), (first.home.id, 1, 3, 3));
        let pr = p2.progress.expect("a liga já começou");
        assert_eq!((pr.rounds, pr.table.len()), (38, 20));
        assert_eq!((pr.away, pr.home), (vec![1], vec![20]), "o visitante da volta venceu por 3-0");
        // As posições de várias rodadas: a última é a da tabela de hoje
        for m in g.matches.iter_mut().filter(|m| m.competition_id == first.competition_id && m.round <= 5) {
            m.result = Some(((m.id % 4) as u8, (m.id % 3) as u8));
        }
        let pr = g.match_preview(back).unwrap().progress.unwrap();
        assert_eq!((pr.home.len(), pr.away.len()), (5, 5));
        let now = |id: i32| pr.table.iter().find(|r| r.club.id == id).unwrap().position;
        assert_eq!((pr.home[4], pr.away[4]), (now(first.away.id), now(first.home.id)));
        // Campo neutro: um estádio grande do país (o Maracanã na Copa do Brasil), não o do mandante
        let i = g.matches.iter().position(|m| m.id == first.id).unwrap();
        g.matches[i].neutral = true;
        g.matches[i].competition_id = 68;
        let n = g.match_preview(first.id).unwrap();
        assert_ne!(n.venue, p.venue);
        assert_eq!(
            n.venue.as_deref(),
            Some(if p.venue.as_deref() == Some("Maracanã") { "Estádio Nacional Mané Garrincha" } else { "Maracanã" })
        );
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn runs_are_saved_and_count_in_the_engine() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = temp_dir("runs");
        let palmeiras = 7568;
        let mut g = Game::create(&world, &dir, &new_game(palmeiras), 4).unwrap();
        let t = g.club_tactics(palmeiras).unwrap();
        let mut sel = t.selection();
        sel.auto = false;
        // Os dois laterais (2 e 3 na ordem do CM) sobem pelo corredor
        sel.runs = vec![None; 11];
        for i in [1, 2] {
            sel.runs[i] = Some([t.starters[i].x, t.starters[i].y - 30]);
        }
        let with = g.set_selection(sel.clone()).unwrap();
        assert_eq!(with.starters[1].run, sel.runs[1]);
        let (a, b) = (TeamStrength::from_tactics(&t), TeamStrength::from_tactics(&with));
        assert!(b.attack > a.attack && b.defence < a.defence);
        g.save().unwrap();
        let path = g.path().to_path_buf();
        drop(g);
        let g = Game::load(&path).unwrap();
        assert_eq!(g.club_tactics(palmeiras).unwrap().starters[2].run, sel.runs[2]);
        drop(g);
        assert!(delete_save(&dir, "../world.sqlite").is_err());
        delete_save(&dir, path.file_name().unwrap().to_str().unwrap()).unwrap();
        assert!(list_saves(&dir).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saves_before_the_modern_economy_do_not_open() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = temp_dir("migrate");
        let mut g = Game::create(&world, &dir, &new_game(7568), 8).unwrap();
        g.save().unwrap();
        let path = g.path().to_path_buf();
        drop(g);
        // Um save de antes do 3.22 (formato 55) pede um jogo novo
        World::open_save(&path).unwrap().conn.execute("UPDATE game SET version = 55", []).unwrap();
        let err = Game::load(&path).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(err.contains("comece um jogo novo"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_saves_fit_the_young_wages_once() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = temp_dir("wages65");
        let mut g = Game::create(&world, &dir, &new_game(7568), 8).unwrap();
        // O jovem mais novo do Palmeiras com um salário de craque, como os do patch
        let kid: i32 = g
            .world
            .conn
            .query_row("SELECT id FROM people WHERE club_id = 7568 AND is_player = 1 ORDER BY birth_year DESC, id LIMIT 1", [], |r| {
                r.get(0)
            })
            .unwrap();
        g.world.conn.execute("UPDATE people SET wage = 2000000 WHERE id = ?", [kid]).unwrap();
        g.save().unwrap();
        let path = g.path().to_path_buf();
        drop(g);
        World::open_save(&path).unwrap().conn.execute("UPDATE game SET version = 64", []).unwrap();
        let g = Game::load(&path).unwrap();
        let wage: i64 = g.world.conn.query_row("SELECT wage FROM people WHERE id = ?", [kid], |r| r.get(0)).unwrap();
        assert!(wage < 2_000_000, "{wage}");
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ratings_spread_like_the_rating_sites() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = temp_dir("notas");
        let mut g = Game::create(&world, &dir, &new_game(7568), 12).unwrap();
        while g.date.as_str() < "2025-09-01" {
            g.advance_day().unwrap();
        }
        let q = |sql: &str| -> f64 { g.world.conn.query_row(sql, [], |r| r.get(0)).unwrap() };
        let n = q("SELECT CAST(COUNT(*) AS REAL) FROM player_matches");
        let mean = q("SELECT AVG(rating) FROM player_matches");
        let share = |min: f64| q(&format!("SELECT CAST(COUNT(*) AS REAL) FROM player_matches WHERE rating >= {min}")) / n;
        let scorer = q("SELECT AVG(rating) FROM player_matches WHERE goals = 1 AND assists = 0");
        let brace = q("SELECT COALESCE(AVG(rating), 0) FROM player_matches WHERE goals = 2");
        println!(
            "{n} notas: média {mean:.2}, 8+ {:.1}%, 9+ {:.2}%, 10 {:.2}%; com 1 gol {scorer:.2}, com 2 {brace:.2}",
            100.0 * share(8.0),
            100.0 * share(9.0),
            100.0 * share(10.0)
        );
        // A média perto de 6,8 (os sites andam por 6,7–6,9); o 8 é bom jogo, o 9 raro
        assert!((6.6..7.1).contains(&mean), "{mean}");
        assert!(share(8.0) > 0.03 && share(8.0) < 0.25 && share(9.0) < 0.05);
        assert!(scorer > 7.3, "quem marca um gol fica acima de 7,3: {scorer}");
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn world_file_is_not_a_save() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        // Abrir o mundo original como jogo tem de falhar sem estragar nada
        let dir = temp_dir("notsave");
        std::fs::create_dir_all(&dir).unwrap();
        let copy = dir.join("world.sqlite");
        std::fs::copy(&world, &copy).unwrap();
        assert!(matches!(Game::load(&copy), Err(Error::Invalid(_))));
        assert!(list_saves(&dir).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

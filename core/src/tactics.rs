//! Tácticas de um clube: a escolha automática do adjunto (formação preferida do treinador
//! e o melhor onze disponível pelas notas de posição, o CA e a condição) e a escolha do
//! treinador (marco 3.3), validada e com as notas de cada um na função.

use std::collections::HashMap;

use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::coach_style::CoachStyle;
use crate::search::position_label;
use crate::{Error, Result, World};

/// Formações na ordem do campo `preferred_formation` (lista do cm0102ed: 0 = "Not set").
pub const FORMATIONS: [&str; 10] = ["4-4-2", "5-3-2 Líbero", "5-3-2", "4-4-2", "4-3-3", "4-2-4", "3-5-2", "4-1-2-1-2", "4-5-1", "3-4-3"];

// Índices das notas de posição (pos_goalkeeper..pos_free_role) e de lado
const GR: usize = 0;
const L: usize = 1;
const D: usize = 2;
const MD: usize = 3;
const M: usize = 4;
const MA: usize = 5;
const A: usize = 6;
const AL: usize = 7;
const RIGHT: usize = 8;
const LEFT: usize = 9;
const CENTRE: usize = 10;

/// Lugar no campo: posição, lado e coordenadas (x 0–100 da esquerda para a direita,
/// y 0–100 do ataque para a baliza).
type Slot = (usize, usize, i32, i32);

fn slots(formation: usize) -> Vec<Slot> {
    let gk = (GR, CENTRE, 50, 92);
    let back4 = [(D, RIGHT, 85, 72), (D, CENTRE, 62, 75), (D, CENTRE, 38, 75), (D, LEFT, 15, 72)];
    let back3 = [(D, CENTRE, 72, 75), (D, CENTRE, 50, 77), (D, CENTRE, 28, 75)];
    let two_up = [(A, CENTRE, 62, 14), (A, CENTRE, 38, 14)];
    let mut s = vec![gk];
    match formation {
        1 => s.extend([
            (L, CENTRE, 50, 82),
            (D, CENTRE, 66, 72),
            (D, CENTRE, 34, 72),
            (AL, RIGHT, 88, 60),
            (AL, LEFT, 12, 60),
            (M, CENTRE, 72, 45),
            (M, CENTRE, 50, 48),
            (M, CENTRE, 28, 45),
        ]),
        2 => s.extend([
            (D, CENTRE, 72, 75),
            (D, CENTRE, 50, 77),
            (D, CENTRE, 28, 75),
            (AL, RIGHT, 88, 60),
            (AL, LEFT, 12, 60),
            (M, CENTRE, 72, 45),
            (M, CENTRE, 50, 48),
            (M, CENTRE, 28, 45),
        ]),
        4 => s.extend(back4.into_iter().chain([
            (M, CENTRE, 72, 48),
            (M, CENTRE, 50, 50),
            (M, CENTRE, 28, 48),
            (A, RIGHT, 82, 18),
            (A, CENTRE, 50, 12),
            (A, LEFT, 18, 18),
        ])),
        5 => s.extend(back4.into_iter().chain([
            (M, CENTRE, 62, 48),
            (M, CENTRE, 38, 48),
            (A, RIGHT, 85, 18),
            (A, CENTRE, 62, 12),
            (A, CENTRE, 38, 12),
            (A, LEFT, 15, 18),
        ])),
        6 => s.extend(back3.into_iter().chain([
            (AL, RIGHT, 88, 50),
            (M, CENTRE, 64, 50),
            (M, CENTRE, 36, 50),
            (AL, LEFT, 12, 50),
            (MA, CENTRE, 50, 32),
        ])),
        7 => s.extend(back4.into_iter().chain([(MD, CENTRE, 50, 58), (M, CENTRE, 70, 45), (M, CENTRE, 30, 45), (MA, CENTRE, 50, 32)])),
        8 => s.extend(back4.into_iter().chain([
            (M, RIGHT, 86, 46),
            (M, CENTRE, 64, 50),
            (M, CENTRE, 36, 50),
            (M, LEFT, 14, 46),
            (MA, CENTRE, 50, 32),
            (A, CENTRE, 50, 12),
        ])),
        9 => s.extend(back3.into_iter().chain([
            (M, RIGHT, 86, 46),
            (M, CENTRE, 62, 50),
            (M, CENTRE, 38, 50),
            (M, LEFT, 14, 46),
            (A, RIGHT, 82, 18),
            (A, CENTRE, 50, 12),
            (A, LEFT, 18, 18),
        ])),
        // 4-4-2 (3) e "não definida"
        _ => s.extend(back4.into_iter().chain([(M, RIGHT, 86, 46), (M, CENTRE, 62, 50), (M, CENTRE, 38, 50), (M, LEFT, 14, 46)])),
    }
    // As formações sem avançados na lista acima jogam com dois pontas de lança
    if matches!(formation, 0..=3 | 6 | 7) {
        s.extend(two_up);
    }
    s
}

/// Sigla da função no campo, como o CM: "GR", "D D", "M C", "AL E"...
fn role_label(pos: usize, side: usize) -> String {
    let p = ["GR", "L", "D", "MD", "M", "MA", "A", "AL"][pos];
    if pos == GR {
        return p.into();
    }
    let s = match side {
        RIGHT => "D",
        LEFT => "E",
        _ => "C",
    };
    format!("{p} {s}")
}

/// A partir desta nota a função é natural para o jogador; abaixo, rende metade.
pub(crate) const NATURAL: i32 = 15;

/// Nota (1–20) de quem tem estas notas de posição numa função ("D C", "GR", "MA E"...):
/// a menor entre a posição e o lado, como na escolha da equipa.
pub(crate) fn fit_for_role(pos: &[Option<i32>; 12], role: &str) -> i32 {
    let mut it = role.split(' ');
    let p = match it.next() {
        Some("GR") => GR,
        Some("L") => L,
        Some("D") => D,
        Some("MD") => MD,
        Some("MA") => MA,
        Some("A") => A,
        Some("AL") => AL,
        _ => M,
    };
    let v = pos[p].unwrap_or(1);
    if p == GR {
        return v;
    }
    let side = match it.next() {
        Some("D") => RIGHT,
        Some("E") => LEFT,
        _ => CENTRE,
    };
    v.min(pos[side].unwrap_or(1))
}

/// Mentalidade, como no diálogo "Instruções à Equipa" do CM.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub enum Mentality {
    Defensive,
    #[default]
    Normal,
    Attacking,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub enum Passing {
    #[default]
    Mixed,
    Short,
    Direct,
    Long,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub enum Tackling {
    #[default]
    Normal,
    Soft,
    Hard,
}

/// Batedores de bolas paradas e organizador ("Instruções à Equipa" do CM); `None` = o
/// adjunto escolhe no jogo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct Takers {
    pub penalty: Option<i32>,
    pub free_kick: Option<i32>,
    pub corner: Option<i32>,
    pub playmaker: Option<i32>,
    /// O capitão (`None` = o adjunto escolhe).
    #[serde(default)]
    pub captain: Option<i32>,
}

/// "Passar para" das instruções individuais.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub enum PassTo {
    #[default]
    Mixed,
    Left,
    Centre,
    Right,
}

/// Posição nas bolas paradas (a atacar ou a defender).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub enum SetPiece {
    #[default]
    Normal,
    Back,
    Forward,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub enum Marking {
    #[default]
    Zonal,
    None,
    ManToMan,
}

/// Instruções individuais de um jogador (o diálogo do CM ao clicar num jogador nas
/// Tácticas). `None` em passe, desarme e pressão = o que a equipa faz.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase", default)]
pub struct PlayerOrders {
    pub passing: Option<Passing>,
    pub tackling: Option<Tackling>,
    pub pressing: Option<bool>,
    pub pass_to: PassTo,
    pub set_attack: SetPiece,
    pub set_defence: SetPiece,
    pub free_role: bool,
    pub forward_runs: bool,
    pub run_with_ball: bool,
    pub hold_ball: bool,
    pub long_shots: bool,
    pub through_balls: bool,
    pub crosses: bool,
    pub marking: Marking,
}

impl PlayerOrders {
    /// Quanto o jogador remata mais (ou menos) pelas instruções.
    pub fn shot_weight(&self) -> f64 {
        let mut w = 1.0;
        for (on, f) in
            [(self.forward_runs, 1.2), (self.run_with_ball, 1.1), (self.long_shots, 1.2), (self.free_role, 1.1), (self.hold_ball, 0.85)]
        {
            if on {
                w *= f;
            }
        }
        w * match self.set_attack {
            SetPiece::Forward => 1.1,
            SetPiece::Back => 0.8,
            SetPiece::Normal => 1.0,
        }
    }

    /// Quanto o jogador faz mais (ou menos) passes para golo.
    pub fn assist_weight(&self) -> f64 {
        let mut w = match self.passing {
            Some(Passing::Short) => 0.95,
            Some(Passing::Direct) => 1.1,
            Some(Passing::Long) => 1.1,
            _ => 1.0,
        };
        for (on, f) in [(self.through_balls, 1.15), (self.crosses, 1.1), (self.hold_ball, 1.1), (self.free_role, 1.1)] {
            if on {
                w *= f;
            }
        }
        w
    }

    /// Cartões: o desarme do jogador contra o da equipa, e a marcação homem a homem.
    pub fn booking_weight(&self, team: Tackling) -> f64 {
        let factor = |t: Tackling| match t {
            Tackling::Normal => 1.0,
            Tackling::Soft => 0.6,
            Tackling::Hard => 1.4,
        };
        let marking = if self.marking == Marking::ManToMan { 1.2 } else { 1.0 };
        self.tackling.map_or(1.0, |t| factor(t) / factor(team)) * marking
    }

    /// Cansaço a mais num jogo inteiro (pressão e correr com e sem bola).
    pub fn extra_drain(&self, team_pressing: bool) -> f64 {
        let pressing = match (self.pressing, team_pressing) {
            (Some(true), false) => 3.0,
            (Some(false), true) => -3.0,
            _ => 0.0,
        };
        pressing + if self.forward_runs { 1.0 } else { 0.0 } + if self.run_with_ball { 1.0 } else { 0.0 }
    }
}

/// As instruções individuais de uma posição da escolha.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct PlayerOrder {
    /// A posição na táctica (0 a 10, a ordem dos titulares): as instruções são da função, e
    /// quem entra nela (uma substituição, outra escolha) fica com elas, como no CM.
    pub slot: usize,
    pub orders: PlayerOrders,
}

/// As ordens de uma posição (com as da equipa por omissão).
pub fn orders_of(orders: &[PlayerOrder], slot: usize) -> PlayerOrders {
    orders.iter().find(|o| o.slot == slot).map(|o| o.orders).unwrap_or_default()
}

/// Instruções à Equipa. Os batedores de bolas paradas e o organizador ficam em [`Takers`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct Instructions {
    pub mentality: Mentality,
    pub passing: Passing,
    pub tackling: Tackling,
    pub pressing: bool,
    pub offside_trap: bool,
    pub counter_attack: bool,
    pub tight_marking: bool,
}

/// O que conta de um jogador para a escolha: vem do jogo em curso (vazio na enciclopédia).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Availability {
    /// 0–100
    pub condition: i32,
    /// 1–20
    pub morale: i32,
    pub injured: bool,
    pub suspended: bool,
    /// Na equipa de reservas: fora da escolha da equipa principal.
    pub reserve: bool,
}

impl Availability {
    pub fn can_play(&self) -> bool {
        !self.injured && !self.suspended
    }
}

/// Estado dos jogadores por id; quem não está no mapa está a 100% e disponível.
pub type SquadState = HashMap<i32, Availability>;

/// A equipa que o treinador escolheu: formação, titulares por função, suplentes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct Selection {
    /// Índice em [`FORMATIONS`].
    pub formation: i32,
    /// Um jogador por função da formação (11), na ordem de `ClubTactics::starters`.
    pub starters: Vec<Option<i32>>,
    /// Até [`BENCH`] suplentes.
    pub bench: Vec<i32>,
    pub instructions: Instructions,
    /// O adjunto escolhe a equipa antes de cada jogo.
    pub auto: bool,
    /// Posições livres (x, y) de cada titular, quando o treinador as mexeu no campo;
    /// vazio = as da formação.
    #[serde(default)]
    pub positions: Vec<[i32; 2]>,
    /// Setas de movimento (botão direito no campo): para onde cada titular corre, alinhado
    /// com `starters`; vazio ou `None` = sem seta.
    #[serde(default)]
    pub runs: Vec<Option<[i32; 2]>>,
    #[serde(default)]
    pub takers: Takers,
    /// Instruções individuais (só os jogadores com alguma diferente da equipa).
    #[serde(default)]
    pub orders: Vec<PlayerOrder>,
}

/// Suplentes no banco (o patch CLZ usa 9, como o CM 01/02 com a Coalizão).
pub const BENCH: usize = 9;

/// Função de quem está em (x, y) no campo (x 0–100 da esquerda para a direita, y 0–100
/// do ataque para a baliza): a zona dá a posição e a coluna dá o lado. As formações
/// pré-definidas caem todas nas funções delas (ver o teste `formations_roles_follow_the_pitch`).
pub fn role_at(x: i32, y: i32) -> (usize, usize) {
    let side = if x < 25 {
        LEFT
    } else if x > 75 {
        RIGHT
    } else {
        CENTRE
    };
    let wide = !(22..=78).contains(&x);
    let pos = if y >= 88 {
        GR
    } else if y >= 80 {
        L
    } else if y >= 64 {
        D
    } else if y >= 48 && wide {
        AL
    } else if y >= 55 {
        MD
    } else if y >= 40 {
        M
    } else if y >= 26 {
        MA
    } else {
        A
    };
    if pos == GR || pos == L { (pos, CENTRE) } else { (pos, side) }
}

/// Ordem das funções na lista, como no CM: GR, líbero, defesas, alas, médios defensivos,
/// médios, médios ofensivos, avançados; em cada linha, esquerda, direita e depois o centro.
fn slot_order(&(pos, side, x, _): &Slot) -> (usize, usize, i32) {
    let line = [0, 1, 2, 4, 5, 6, 7, 3][pos];
    let side = match side {
        LEFT => 0,
        RIGHT => 1,
        _ => 2,
    };
    (line, side, x)
}

/// Para migrar escolhas gravadas antes da ordem do CM (save formato 3): `perm[k]` é a
/// função da formação (na ordem antiga) que fica em `k` na ordem nova.
pub(crate) fn cm_order_permutation(formation: i32) -> Vec<usize> {
    let layout = slots(formation.clamp(0, FORMATIONS.len() as i32 - 1) as usize);
    let mut idx: Vec<usize> = (0..layout.len()).collect();
    idx.sort_by_key(|&i| slot_order(&layout[i]));
    idx
}

/// Funções da escolha: as posições livres do treinador (se as mexeu) ou as da formação.
fn layout_for(sel: &Selection) -> Vec<Slot> {
    if sel.positions.len() == 11 {
        sel.positions
            .iter()
            .map(|&[x, y]| {
                let (x, y) = (x.clamp(4, 96), y.clamp(4, 96));
                let (pos, side) = role_at(x, y);
                (pos, side, x, y)
            })
            .collect()
    } else {
        let mut layout = slots(sel.formation.clamp(0, FORMATIONS.len() as i32 - 1) as usize);
        layout.sort_by_key(slot_order);
        layout
    }
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct TacticPlayer {
    pub id: i32,
    pub list_name: String,
    pub squad_number: Option<i32>,
    /// Posições do jogador, ex.: "D/MD C".
    pub position: String,
    /// Interno: não vai para a tela.
    #[serde(skip)]
    #[ts(skip)]
    pub current_ability: Option<i32>,
    /// Ordem da posição na lista (GR, L, D, AL, MD, M, MA, A; 8 sem posição natural).
    pub position_order: i32,
    /// Nota (1–20) do jogador na função onde está; `None` fora do onze.
    pub fit: Option<i32>,
    /// Condição (0–100) e moral (1–20) num jogo em curso.
    pub condition: Option<i32>,
    pub morale: Option<i32>,
    pub injured: bool,
    pub suspended: bool,
    /// Fora do clube, que para a escalação conta como lesionado: "Sel" na seleção, "Fol" de
    /// folga, "Aus" ausente sem permissão.
    pub away: Option<String>,
    /// Na equipa de reservas do treinador: só entra pelo filtro "Equipa de Reservas".
    pub reserve: bool,
    /// De enchimento (criado pelo jogo para completar o plantel): a tela mostra-o apagado.
    pub ghost: bool,
    /// Jogador-chave do plantel (o `*` depois do nome); só num jogo em curso.
    pub key: bool,
    /// Golos, as últimas notas e a nota média nesta época (o Vêr das Tácticas); só num jogo em curso.
    pub goals: i32,
    pub form: Vec<f64>,
    pub rating: Option<f64>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct TacticSlot {
    pub role: String,
    pub x: i32,
    pub y: i32,
    pub player: Option<TacticPlayer>,
    /// Seta de movimento: para onde corre (acima = ataca, abaixo = recua).
    pub run: Option<[i32; 2]>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ClubTactics {
    pub club_id: i32,
    pub club_name: String,
    pub formation: String,
    /// Índice em [`FORMATIONS`].
    pub formation_index: i32,
    pub coach_id: Option<i32>,
    pub coach: Option<String>,
    pub starters: Vec<TacticSlot>,
    /// Suplentes (até [`BENCH`], com um GR quando houver).
    pub bench: Vec<TacticPlayer>,
    /// O resto do plantel.
    pub reserves: Vec<TacticPlayer>,
    pub instructions: Instructions,
    /// É o clube do treinador num jogo em curso (a tela deixa editar).
    pub editable: bool,
    /// O adjunto escolhe a equipa.
    pub auto: bool,
    /// O treinador mexeu nas posições (o CM mostra "*" no nome da táctica).
    pub custom: bool,
    pub takers: Takers,
    pub orders: Vec<PlayerOrder>,
}

impl ClubTactics {
    /// A escolha que esta táctica representa.
    pub fn selection(&self) -> Selection {
        Selection {
            formation: self.formation_index,
            starters: self.starters.iter().map(|s| s.player.as_ref().map(|p| p.id)).collect(),
            bench: self.bench.iter().map(|p| p.id).collect(),
            instructions: self.instructions,
            auto: self.auto,
            positions: if self.custom { self.starters.iter().map(|s| [s.x, s.y]).collect() } else { Vec::new() },
            runs: self.starters.iter().map(|s| s.run).collect(),
            takers: self.takers,
            orders: self.orders.clone(),
        }
    }

    /// Batedores e instruções individuais de uma escolha (as tácticas do adjunto mantêm-nos).
    pub fn with_orders(mut self, sel: Option<&Selection>) -> ClubTactics {
        if let Some(sel) = sel {
            self.takers = sel.takers;
            self.orders = sel.orders.clone();
        }
        self
    }
}

pub(crate) const NO_STATE: Availability = Availability { condition: 100, morale: 12, injured: false, suspended: false, reserve: false };

/// Abaixo disto o adjunto só põe o jogador se não houver outro. Um jogo tira no máximo
/// ~31%, então um só jogo nunca tira ninguém do onze: só a sequência de jogos seguidos.
pub const MIN_CONDITION: i32 = 60;

struct Candidate {
    id: i32,
    list_name: String,
    squad_number: Option<i32>,
    ca: i32,
    pos: [Option<i32>; 12],
    state: Availability,
    in_game: bool,
}

impl Candidate {
    /// Nota na função: a menor entre a posição e o lado.
    fn fit(&self, (pos, side, ..): Slot) -> i32 {
        let p = self.pos[pos].unwrap_or(1);
        if pos == GR {
            return p;
        }
        p.min(self.pos[side].unwrap_or(1))
    }

    /// Quanto vale pôr o jogador na função: o CA pesa a adaptação (nota 20 = CA inteiro).
    /// Num jogo em curso, quem está cansado (abaixo de [`MIN_CONDITION`]) só entra se não
    /// houver outro; acima disso a condição não conta, para o onze não mudar a cada jogo.
    fn score(&self, slot: Slot) -> i64 {
        let fit = self.fit(slot);
        // Fora da posição (nota < `NATURAL`) vale metade; sem divisão inteira, para a nota 1 não zerar
        let factor = if fit >= NATURAL { 2 * fit } else { fit } as i64;
        let tired = if self.state.condition < MIN_CONDITION { 4 } else { 1 };
        self.ca as i64 * factor / tired
    }

    fn player(&self, fit: Option<i32>) -> TacticPlayer {
        TacticPlayer {
            id: self.id,
            list_name: self.list_name.clone(),
            squad_number: self.squad_number,
            position: position_label(&self.pos),
            position_order: position_order(&self.pos),
            current_ability: Some(self.ca),
            fit,
            condition: self.in_game.then_some(self.state.condition),
            morale: self.in_game.then_some(self.state.morale),
            injured: self.state.injured,
            suspended: self.state.suspended,
            away: None,
            reserve: self.state.reserve,
            ghost: false,
            key: false,
            goals: 0,
            form: Vec::new(),
            rating: None,
        }
    }
}

/// A posição natural mais defensiva, na ordem das listas do CM (8 sem nenhuma).
fn position_order(pos: &[Option<i32>; 12]) -> i32 {
    [GR, L, D, AL, MD, M, MA, A].iter().position(|&i| pos[i].unwrap_or(0) >= 15).unwrap_or(8) as i32
}

/// Plantel e treinador de um clube.
struct Squad {
    club_name: String,
    coach: Option<(i32, String, CoachStyle)>,
    pool: Vec<Candidate>,
}

impl World {
    /// As funções da formação preferida do treinador de um clube ("GR", "D D"...).
    pub(crate) fn coach_roles(&self, club: i32) -> Result<Vec<String>> {
        let formation: Option<Option<i32>> = self
            .conn
            .prepare_cached(
                "SELECT np.preferred_formation FROM people p JOIN non_players np ON np.person_id = p.id
                 WHERE p.club_id = ? AND p.club_job = 5 LIMIT 1",
            )?
            .query_row([club], |r| r.get(0))
            .optional()?;
        let style = CoachStyle { formation: formation.flatten(), ..Default::default() };
        Ok(slots(style.formation_index()).iter().map(|&(pos, side, ..)| role_label(pos, side)).collect())
    }

    fn squad(&self, id: i32, state: Option<&SquadState>) -> Result<Squad> {
        let (club_name, is_national): (String, bool) = self
            .conn
            .prepare_cached("SELECT name, is_national_team FROM clubs WHERE id = ?")?
            .query_row([id], |r| Ok((r.get(0)?, r.get::<_, i32>(1)? != 0)))
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("clube {id}")))?;
        let (link, job) = if is_national { ("p.national_team_id", "p.national_team_job") } else { ("p.club_id", "p.club_job") };

        // Treinador principal (cargo 5) e o estilo dele
        let coach: Option<(i32, String, CoachStyle)> = self
            .conn
            .prepare_cached(&format!(
                "SELECT p.id, p.display_name, np.preferred_formation, np.attacking, np.directness, np.pressing, np.offside,
                        np.marking, np.coaching_technique FROM people p
                 LEFT JOIN non_players np ON np.person_id = p.id
                 WHERE {link} = ? AND {job} = 5 LIMIT 1"
            ))?
            .query_row([id], |r| Ok((r.get(0)?, r.get(1)?, CoachStyle::from_row(r)?)))
            .optional()?;

        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT p.id, p.list_name, pl.squad_number, pl.current_ability,
                    pl.pos_goalkeeper, pl.pos_sweeper, pl.pos_defender, pl.pos_defensive_midfielder,
                    pl.pos_midfielder, pl.pos_attacking_midfielder, pl.pos_attacker, pl.pos_wing_back,
                    pl.pos_right_side, pl.pos_left_side, pl.pos_central, pl.pos_free_role
             FROM people p JOIN players pl ON pl.person_id = p.id
             WHERE {link} = ?
             ORDER BY pl.current_ability DESC, p.id"
        ))?;
        let pool = stmt
            .query_map([id], |r| {
                let mut pos = [None; 12];
                for (i, slot) in pos.iter_mut().enumerate() {
                    *slot = r.get(4 + i)?;
                }
                let pid: i32 = r.get(0)?;
                Ok(Candidate {
                    id: pid,
                    list_name: r.get(1)?,
                    squad_number: r.get(2)?,
                    ca: r.get::<_, Option<i32>>(3)?.unwrap_or(1),
                    pos,
                    state: state.and_then(|s| s.get(&pid)).copied().unwrap_or(NO_STATE),
                    in_game: state.is_some(),
                })
            })?
            .collect::<rusqlite::Result<Vec<Candidate>>>()?;
        // Os das reservas ficam no plantel (marcados): o treinador pode relacioná-los e o
        // adjunto só os usa se faltar gente
        Ok(Squad { club_name, coach, pool })
    }

    /// Táctica do clube na enciclopédia (sem jogo em curso): o adjunto escolhe.
    pub fn get_club_tactics(&self, id: i32) -> Result<ClubTactics> {
        self.auto_tactics(id, None, None)
    }

    /// A equipa do treinador do clube: a formação preferida dele, o melhor onze disponível e, sem
    /// `instructions`, as do estilo dele.
    pub fn auto_tactics(&self, id: i32, state: Option<&SquadState>, instructions: Option<Instructions>) -> Result<ClubTactics> {
        self.assistant_pick(id, state, instructions, None)
    }

    /// "Adjunto escolhe a equipa" do treinador: o adjunto escolhe os onze e o banco, mas na
    /// formação, nas posições do campo e com as setas e instruções da táctica actual.
    pub fn assistant_tactics(&self, id: i32, state: Option<&SquadState>, sel: &Selection) -> Result<ClubTactics> {
        Ok(self.assistant_pick(id, state, Some(sel.instructions), Some(sel))?.with_orders(Some(sel)))
    }

    fn assistant_pick(
        &self,
        id: i32,
        state: Option<&SquadState>,
        instructions: Option<Instructions>,
        sel: Option<&Selection>,
    ) -> Result<ClubTactics> {
        let Squad { club_name, coach, pool } = self.squad(id, state)?;
        let style = coach.as_ref().map(|c| c.2).unwrap_or_default();
        let instructions = instructions.unwrap_or_else(|| style.instructions());
        let preferred = || style.formation_index();
        let sel = sel.filter(|s| (0..FORMATIONS.len() as i32).contains(&s.formation));
        let formation = sel.map_or_else(preferred, |s| s.formation as usize);
        let (available, unavailable): (Vec<Candidate>, Vec<Candidate>) = pool.into_iter().partition(|c| c.state.can_play());
        // Os das reservas só entram se faltar gente no plantel principal
        let (mut available, mut spare): (Vec<Candidate>, Vec<Candidate>) = available.into_iter().partition(|c| !c.state.reserve);

        // Escolha gulosa: o melhor par (função, jogador) de todos, até fechar o onze
        let (layout, runs): (Vec<Slot>, Vec<Option<[i32; 2]>>) = match sel {
            Some(sel) => {
                let mut pairs: Vec<(Slot, Option<[i32; 2]>)> = layout_for(sel)
                    .into_iter()
                    .enumerate()
                    .map(|(i, slot)| (slot, sel.runs.get(i).copied().flatten().map(|[x, y]| [x.clamp(2, 98), y.clamp(2, 98)])))
                    .collect();
                pairs.sort_by_key(|(slot, _)| slot_order(slot));
                pairs.into_iter().unzip()
            }
            None => {
                let mut layout = slots(formation);
                layout.sort_by_key(slot_order);
                let runs = vec![None; layout.len()];
                (layout, runs)
            }
        };
        let mut chosen: Vec<Option<TacticPlayer>> = vec![None; layout.len()];
        let mut open: Vec<usize> = (0..layout.len()).collect();
        loop {
            if available.is_empty() && !open.is_empty() && !spare.is_empty() {
                available.append(&mut spare);
            }
            if open.is_empty() || available.is_empty() {
                break;
            }
            let layout = &layout;
            let (si, pi) = open
                .iter()
                .enumerate()
                .flat_map(|(si, &s)| available.iter().enumerate().map(move |(pi, c)| (si, pi, (c.score(layout[s]), c.ca))))
                // Empate: o de maior CA (e, entre iguais, o primeiro da lista)
                .max_by_key(|&(si, pi, key)| (key, std::cmp::Reverse((pi, si))))
                .map(|(si, pi, _)| (si, pi))
                .unwrap();
            let slot = open.remove(si);
            let c = available.remove(pi);
            chosen[slot] = Some(c.player(Some(c.fit(layout[slot]))));
        }

        // Suplentes: os melhores que sobraram (descansados primeiro), garantindo um GR; as
        // reservas só completam o banco
        let mut bench: Vec<TacticPlayer> = Vec::new();
        for group in [&mut available, &mut spare] {
            group.sort_by_key(|c| (c.state.condition < MIN_CONDITION, std::cmp::Reverse(c.ca)));
            let has_keeper = bench.iter().any(|p| p.position.starts_with("GR"));
            if !has_keeper && let Some(i) = group.iter().position(|c| c.pos[GR].unwrap_or(1) >= 15) {
                // Com o banco já cheio (o GR suplente lesionado), entra no lugar do último
                if bench.len() >= BENCH {
                    bench.pop();
                }
                bench.push(group.remove(i).player(None));
            }
            let take = BENCH.saturating_sub(bench.len()).min(group.len());
            bench.extend(group.drain(..take).map(|c| c.player(None)));
        }
        let reserves = available.iter().chain(&spare).chain(&unavailable).map(|c| c.player(None)).collect();

        Ok(ClubTactics {
            club_id: id,
            club_name,
            formation: FORMATIONS[formation].into(),
            formation_index: formation as i32,
            coach_id: coach.as_ref().map(|c| c.0),
            coach: coach.map(|c| c.1),
            starters: layout
                .iter()
                .zip(chosen)
                .zip(runs)
                .map(|((&(pos, side, x, y), player), run)| TacticSlot { role: role_label(pos, side), x, y, player, run })
                .collect(),
            bench,
            reserves,
            instructions,
            editable: false,
            auto: true,
            custom: sel.is_some_and(|s| s.positions.len() == 11),
            takers: Takers::default(),
            orders: Vec::new(),
        })
    }

    /// A táctica de uma escolha do treinador. Recusa jogadores de fora do plantel,
    /// repetidos, onze com tamanho errado ou suplentes a mais. Os titulares saem por ordem
    /// das funções (GR, defesas, médios, avançados), como na lista do CM.
    pub fn tactics_from_selection(&self, id: i32, sel: &Selection, state: Option<&SquadState>) -> Result<ClubTactics> {
        let formation = usize::try_from(sel.formation)
            .ok()
            .filter(|&f| f < FORMATIONS.len())
            .ok_or_else(|| Error::Invalid("Formação desconhecida.".into()))?;
        let layout = layout_for(sel);
        if sel.starters.len() != layout.len() {
            return Err(Error::Invalid(format!("O time precisa ter {} titulares.", layout.len())));
        }
        if sel.bench.len() > BENCH {
            return Err(Error::Invalid(format!("No máximo {BENCH} suplentes.")));
        }
        let Squad { club_name, coach, pool } = self.squad(id, state)?;
        let mut seen = std::collections::HashSet::new();
        for pid in sel.starters.iter().flatten().chain(&sel.bench) {
            if !pool.iter().any(|c| c.id == *pid) {
                return Err(Error::Invalid("Esse jogador não é do elenco.".into()));
            }
            if !seen.insert(*pid) {
                return Err(Error::Invalid("Um jogador não pode estar em dois lugares.".into()));
            }
        }
        let find = |pid: i32| pool.iter().find(|c| c.id == pid).unwrap();
        let run = |i: usize| sel.runs.get(i).copied().flatten().map(|[x, y]| [x.clamp(2, 98), y.clamp(2, 98)]);
        let mut pairs: Vec<(Slot, Option<i32>, Option<[i32; 2]>)> =
            layout.into_iter().zip(sel.starters.iter().copied()).enumerate().map(|(i, (slot, pid))| (slot, pid, run(i))).collect();
        pairs.sort_by_key(|(slot, ..)| slot_order(slot));
        let starters = pairs
            .iter()
            .map(|&(slot, pid, run)| {
                let (pos, side, x, y) = slot;
                TacticSlot {
                    role: role_label(pos, side),
                    x,
                    y,
                    player: pid.map(|pid| {
                        let c = find(pid);
                        c.player(Some(c.fit(slot)))
                    }),
                    run,
                }
            })
            .collect();
        let bench = sel.bench.iter().map(|&pid| find(pid).player(None)).collect();
        let reserves = pool.iter().filter(|c| !seen.contains(&c.id)).map(|c| c.player(None)).collect();
        Ok(ClubTactics {
            club_id: id,
            club_name,
            formation: FORMATIONS[formation].into(),
            formation_index: formation as i32,
            coach_id: coach.as_ref().map(|c| c.0),
            coach: coach.map(|c| c.1),
            starters,
            bench,
            reserves,
            instructions: sel.instructions,
            editable: false,
            auto: sel.auto,
            custom: sel.positions.len() == 11,
            takers: sel.takers,
            orders: sel.orders.iter().filter(|o| o.orders != PlayerOrders::default() && o.slot < 11).copied().collect(),
        })
    }

    /// Põe ou tira um jogador da equipa (clicar na casa ou no número, como no CM): quem
    /// está no onze ou no banco sai; quem está de fora entra na função vazia onde joga
    /// melhor, senão no banco (até [`BENCH`]).
    pub fn toggle_player(&self, id: i32, sel: &mut Selection, player: i32) -> Result<()> {
        sel.auto = false;
        if let Some(i) = sel.starters.iter().position(|s| *s == Some(player)) {
            sel.starters[i] = None;
            return Ok(());
        }
        if let Some(i) = sel.bench.iter().position(|&b| b == player) {
            sel.bench.remove(i);
            return Ok(());
        }
        let Squad { pool, .. } = self.squad(id, None)?;
        let c = pool.iter().find(|c| c.id == player).ok_or_else(|| Error::Invalid("Esse jogador não é do elenco.".into()))?;
        let layout = layout_for(sel);
        sel.starters.resize(layout.len(), None);
        let empty = (0..layout.len()).filter(|&i| sel.starters[i].is_none()).max_by_key(|&i| (c.fit(layout[i]), std::cmp::Reverse(i)));
        if let Some(i) = empty {
            sel.starters[i] = Some(player);
        } else if sel.bench.len() < BENCH {
            sel.bench.push(player);
        } else {
            return Err(Error::Invalid("O onze e o banco estão completos: tire alguém primeiro.".into()));
        }
        Ok(())
    }

    /// Depois de mudar as posições (Carregar Táctica): os mesmos titulares, cada um na
    /// função nova onde joga melhor (os melhores encaixes primeiro).
    pub fn place_starters(&self, id: i32, sel: &mut Selection) -> Result<()> {
        let Squad { pool, .. } = self.squad(id, None)?;
        let layout = layout_for(sel);
        let players: Vec<&Candidate> = sel.starters.iter().flatten().filter_map(|pid| pool.iter().find(|c| c.id == *pid)).collect();
        let mut pairs: Vec<(i32, usize, usize)> =
            players.iter().enumerate().flat_map(|(p, c)| layout.iter().enumerate().map(move |(s, &slot)| (c.fit(slot), p, s))).collect();
        pairs.sort_by_key(|&(fit, p, s)| (std::cmp::Reverse(fit), p, s));
        let mut starters = vec![None; layout.len()];
        let mut placed = vec![false; players.len()];
        for (_, p, s) in pairs {
            if !placed[p] && starters[s].is_none() {
                starters[s] = Some(players[p].id);
                placed[p] = true;
            }
        }
        sel.starters = starters;
        Ok(())
    }

    /// Antes do jogo: troca os titulares lesionados/suspensos (e as funções vazias) pelo
    /// melhor suplente disponível para a função, senão das reservas. Devolve (saiu, entrou);
    /// `saiu` é `None` quando a função estava vazia.
    pub fn cover_unavailable(&self, id: i32, sel: &mut Selection, state: &SquadState) -> Result<Vec<(Option<i32>, i32)>> {
        let Squad { pool, .. } = self.squad(id, Some(state))?;
        let layout = layout_for(sel);
        sel.starters.resize(layout.len(), None);
        let can_play = |pid: i32| pool.iter().any(|c| c.id == pid && c.state.can_play());
        let mut changes = Vec::new();
        for (i, &slot) in layout.iter().enumerate() {
            let current = sel.starters[i];
            if current.is_some_and(can_play) {
                continue;
            }
            let taken: Vec<i32> = sel.starters.iter().flatten().copied().collect();
            let pick = |from_bench: bool| {
                pool.iter()
                    .filter(|c| c.state.can_play() && !taken.contains(&c.id) && sel.bench.contains(&c.id) == from_bench)
                    .max_by_key(|c| (c.score(slot), c.ca))
                    .map(|c| c.id)
            };
            let Some(new) = pick(true).or_else(|| pick(false)) else { continue };
            sel.bench.retain(|&b| b != new);
            sel.starters[i] = Some(new);
            changes.push((current, new));
        }
        Ok(changes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_orders_change_nothing() {
        let o = PlayerOrders::default();
        assert_eq!((o.shot_weight(), o.assist_weight(), o.booking_weight(Tackling::Hard), o.extra_drain(true)), (1.0, 1.0, 1.0, 0.0));
        let hard = PlayerOrders { tackling: Some(Tackling::Hard), marking: Marking::ManToMan, ..o };
        assert!(hard.booking_weight(Tackling::Normal) > 1.5);
        let runner = PlayerOrders { forward_runs: true, long_shots: true, pressing: Some(true), ..o };
        assert!(runner.shot_weight() > 1.3 && runner.extra_drain(false) == 4.0);
    }

    #[test]
    fn formations_roles_follow_the_pitch() {
        for (f, name) in FORMATIONS.iter().enumerate().skip(1) {
            for (pos, side, x, y) in slots(f) {
                assert_eq!(role_at(x, y), (pos, side), "{name} em ({x}, {y})");
            }
        }
        // Um avançado arrastado para o meio-campo vira médio
        assert_eq!(role_at(50, 45), (M, CENTRE));
        assert_eq!(role_at(85, 20), (A, RIGHT));
    }

    #[test]
    fn starters_come_in_cm_order() {
        let mut layout = slots(3);
        layout.sort_by_key(slot_order);
        let roles: Vec<String> = layout.iter().map(|&(p, s, ..)| role_label(p, s)).collect();
        assert_eq!(roles, ["GR", "D E", "D D", "D C", "D C", "M E", "M D", "M C", "M C", "A C", "A C"]);
    }

    #[test]
    fn every_formation_has_eleven() {
        for (f, name) in FORMATIONS.iter().enumerate() {
            assert_eq!(slots(f).len(), 11, "{name}");
        }
    }

    #[test]
    fn known_club_tactics() {
        let Some(path) = World::locate(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let w = World::open(&path).unwrap();
        // Palmeiras: Abel Ferreira prefere 4-3-3
        let t = w.get_club_tactics(7568).unwrap();
        assert_eq!(t.formation, "4-3-3");
        assert_eq!(t.coach.as_deref(), Some("Abel Ferreira"));
        assert_eq!(t.starters.len(), 11);
        assert!(t.starters.iter().all(|s| s.player.is_some()));
        assert_eq!(t.starters[0].role, "GR");
        assert!(t.starters[0].player.as_ref().unwrap().fit.unwrap() >= 15);
        assert_eq!(t.bench.len(), BENCH);
        let ids: std::collections::HashSet<_> =
            t.starters.iter().filter_map(|s| s.player.as_ref().map(|p| p.id)).chain(t.bench.iter().map(|p| p.id)).collect();
        assert_eq!(ids.len(), 11 + BENCH, "ninguém aparece duas vezes");
    }
}

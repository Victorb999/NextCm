//! Os outros motivos de insatisfação do CM (depois do 3.9b e do 4.9): o treinador e o
//! auxiliar, a vida na cidade, problemas pessoais, o papel e o salário, o tratamento a um
//! amigo, as finanças, e as queixas do clube (posições, concorrência, o treinador que não
//! ouve, disciplina, harmonia, árbitros). Correm às segundas em todos os clubes das ligas
//! vivas, como os outros. Números em docs/roadmap/3.09b-insatisfacao-e-pedidos-para-sair.md.

use std::collections::{HashMap, HashSet};

use rusqlite::{OptionalExtension, params};

use super::Game;
use super::unhappy::Unhappy;
use crate::engine::{match_rng, uniform};
use crate::{Result, date, personality};

/// Jogos seguidos fora da melhor posição (save 86).
pub(super) const OFFBEST_SCHEMA: &str = "ALTER TABLE player_state ADD COLUMN offbest INTEGER NOT NULL DEFAULT 0;";
/// Jogos seguidos fora de posição (save 88).
pub(super) const OUTPOS_SCHEMA: &str = "ALTER TABLE player_state ADD COLUMN outpos INTEGER NOT NULL DEFAULT 0;";

/// Uma função boa (13+) com tantos pontos abaixo da melhor dele, e os jogos seguidos assim
/// até achar que a melhor posição é outra.
pub(super) const OFF_BEST: i32 = 3;
pub(super) const OFF_BEST_GAMES: i32 = 4;
/// Titulares fora da melhor posição num jogo para os veteranos (28+) acharem que o time
/// renderia mais.
pub(super) const WASTED_STARTERS: usize = 4;
pub(super) const WASTED_AGE: i32 = 28;

/// Adaptabilidade até à qual um estrangeiro acabado de chegar estranha a vida na cidade, os
/// dias em que isso dura e o peso da cidade (como no `city.rs`) a partir do qual estranha.
const LIFESTYLE_ADAPTABILITY: i32 = 8;
const LIFESTYLE_SETTLE: i32 = 14;
const LIFESTYLE_DAYS: i32 = 150;
const LIFESTYLE_PULL: i32 = -160;
/// Problemas pessoais: probabilidade por segunda-feira (o dobro com profissionalismo até 8).
const PERSONAL_CHANCE: f64 = 0.0003;
const PERSONAL_PROFESSIONALISM: i32 = 8;
/// Merece um papel mais importante: avaliado só duas vezes por época (a primeira segunda-feira
/// de janeiro, pela época que acabou, e a de julho, pela primeira metade). Titular em 2/3 dos
/// jogos do time (pelo menos [`ROLE_MIN_GAMES`]) com esta nota média; abaixo de
/// [`ROLE_MIN_AMBITION`] nunca, e os jovens só se ambiciosos, titulares em 3/4 e com nota
/// [`ROLE_YOUNG_RATING`].
const ROLE_MIN_GAMES: i64 = 10;
const ROLE_AMBITIOUS: i32 = 15;
const ROLE_MIN_AMBITION: i32 = 10;
const ROLE_YOUNG_AGE: i32 = 21;
const ROLE_RATING: f64 = 7.3;
const ROLE_YOUNG_RATING: f64 = 7.5;

/// Uma função abaixo de titular (quem a tem e joga sempre pode achar que merece mais).
pub(super) fn lesser_role(role: &str) -> bool {
    matches!(role, "rotation" | "backup" | "prospect" | "youngster" | "notneeded")
}
/// Merece ganhar mais: dos 11 melhores, a ganhar menos desta parte da média dos 3 colegas de
/// CA mais parecido (até 10 pontos).
const PAID_SHARE: f64 = 0.5;
pub(super) const PAID_CA_GAP: i32 = 10;
/// Dias depois de assinar (chegada ou renovação) antes de achar que merece ganhar mais.
const PAID_AFTER_SIGNING: i32 = 180;
/// Dias em que uma multa ou uma crítica a um amigo magoa; idade a partir da qual mandar o
/// amigo para as reservas também.
const TREATED_DAYS: i32 = 30;
const TREATED_RESERVE_AGE: i32 = 24;
/// A crise financeira (proibido de contratar pelo fair-play) pesa nos 8 melhores.
const FINANCES_RANK: usize = 8;
/// Concorrência demais: fora do onze, tantos colegas da linha, também fora do onze, com o
/// mesmo CA ou mais.
const COMPETITION_RIVALS: usize = 4;
/// O treinador não ouve: pedidos recusados no elenco nestes dias.
const LISTEN_REFUSED: i64 = 4;
const LISTEN_DAYS: i32 = 90;
/// Falta de disciplina: expulsões no elenco nestes dias com no máximo uma multa; só os
/// profissionais se preocupam.
const DISCIPLINE_REDS: i32 = 5;
const DISCIPLINE_DAYS: i32 = 60;
const DISCIPLINE_PROFESSIONALISM: i32 = 16;
/// Falta de harmonia: tantos do elenco com motivos pessoais.
const HARMONY_UNHAPPY: i64 = 8;
const HARMONY_PROFESSIONALISM: i32 = 14;
/// Os árbitros perseguem-no: expulsões dele nos últimos [`DISCIPLINE_DAYS`] dias, com mau feitio.
const REFEREE_REDS: i32 = 2;
const REFEREE_TEMPERAMENT: i32 = 8;
/// Os motivos ligados ao treinador; com tantos ao mesmo tempo, está descontente com ele.
const MANAGER_REASONS: &str = "'manager', 'trust', 'support', 'unfair', 'blocked', 'obstruct', 'dislikes_manager'";
const MANAGER_UNHAPPY: i64 = 3;

/// A nota (1–20) na melhor função, sobre `players pl`: o goleiro, ou a melhor posição de campo
/// com o melhor lado (como `tactics::fit_for_role`).
pub(super) fn best_fit_sql() -> &'static str {
    "MAX(COALESCE(pl.pos_goalkeeper, 1),
         MIN(MAX(COALESCE(pl.pos_sweeper, 1), COALESCE(pl.pos_defender, 1), COALESCE(pl.pos_defensive_midfielder, 1),
                 COALESCE(pl.pos_midfielder, 1), COALESCE(pl.pos_attacking_midfielder, 1), COALESCE(pl.pos_attacker, 1),
                 COALESCE(pl.pos_wing_back, 1)),
             MAX(COALESCE(pl.pos_right_side, 1), COALESCE(pl.pos_left_side, 1), COALESCE(pl.pos_central, 1))))"
}

/// O que o clube é esta semana, para os motivos novos.
pub(super) struct MoodContext {
    coach: Option<i32>,
    assistants: Vec<i32>,
    attraction: i32,
    banned: bool,
    pub(super) starters: HashSet<i32>,
    /// Os titulares do último jogo (o onze de verdade, que pode fugir aos 10 melhores de `starters`).
    lineup: HashSet<i32>,
    /// id, linha, CA, salário e idade de cada um do elenco.
    squad: Vec<(i32, i32, i32, i64, i32)>,
    /// A posição de cada um (e se é polivalente), os jogos na época e os da equipa.
    pos: HashMap<i32, PosInfo>,
    played: HashMap<i32, i64>,
    club_games: i64,
    /// Os da equipa de reservas (não contam como rivais).
    reserve: HashSet<i32>,
    /// Do elenco com motivos pessoais (da semana passada).
    unhappy: i64,
    /// Expulsões de cada um nos últimos dias, o total e as multas.
    reds: HashMap<i32, i32>,
    reds_total: i32,
    fines: i64,
    /// Pedidos recusados no elenco.
    refused: i64,
    /// Na semana em que o papel se avalia: desde quando contam os jogos e quantos o time fez.
    role_check: Option<(String, i64)>,
}

impl Game {
    pub(super) fn mood_context(&self, club: i32, coach: Option<i32>, squad: &[Unhappy]) -> Result<MoodContext> {
        let conn = &self.world.conn;
        let assistants: Vec<i32> = conn
            .prepare_cached("SELECT id FROM people WHERE club_id = ? AND club_job = 6")?
            .query_map([club], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let ids = squad.iter().map(|p| p.id.to_string()).collect::<Vec<_>>().join(",");
        let since = date::add_days(&self.date, -DISCIPLINE_DAYS).unwrap_or_default();
        let reds: HashMap<i32, i32> = conn
            // Pelo elenco (índice person_id, date): só com o clube varria todos os jogos guardados
            .prepare(&format!(
                "SELECT person_id, COUNT(*) FROM player_matches WHERE person_id IN ({ids}) AND club = ? AND cards = 2 AND date >= ?
                 GROUP BY person_id"
            ))?
            .query_map(params![club, since], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let fines: i64 = conn.query_row(
            &format!("SELECT COUNT(*) FROM player_log WHERE kind = 'discipline' AND date >= ? AND person_id IN ({ids})"),
            [&since],
            |r| r.get(0),
        )?;
        let unhappy: i64 = conn.query_row(
            &format!("SELECT COUNT(DISTINCT person_id) FROM unhappy WHERE substr(reason, 1, 5) <> 'club_' AND person_id IN ({ids})"),
            [],
            |r| r.get(0),
        )?;
        let refused: i64 = conn.query_row(
            &format!("SELECT COUNT(*) FROM unhappy WHERE reason = 'blocked' AND since >= ? AND person_id IN ({ids})"),
            [date::add_days(&self.date, -LISTEN_DAYS).unwrap_or_default()],
            |r| r.get(0),
        )?;
        let (year, month_day) = self.date.split_at(4);
        let since = match &month_day[1..] {
            d if ("01-01"..="01-07").contains(&d) => year.parse::<i32>().ok().map(|y| format!("{}-01-01", y - 1)),
            d if ("07-01"..="07-07").contains(&d) => Some(format!("{year}-01-01")),
            _ => None,
        };
        let role_check = match since {
            Some(since) => {
                let games = conn.query_row(
                    &format!("SELECT COUNT(DISTINCT fixture) FROM player_matches WHERE person_id IN ({ids}) AND club = ? AND date >= ?"),
                    params![club, since],
                    |r| r.get(0),
                )?;
                Some((since, games))
            }
            None => None,
        };
        // A posição de cada um (ver `pos_info`) e os jogos desta época, pelo calendário do ano
        let season = format!("{}-01-01", &self.date[..4]);
        let pos_rows = conn
            .prepare(&format!(
                "SELECT p.id, COALESCE(pl.pos_goalkeeper, 1), COALESCE(pl.pos_sweeper, 1), COALESCE(pl.pos_defender, 1),
                        COALESCE(pl.pos_wing_back, 1), COALESCE(pl.pos_defensive_midfielder, 1), COALESCE(pl.pos_midfielder, 1),
                        COALESCE(pl.pos_attacking_midfielder, 1), COALESCE(pl.pos_attacker, 1), COALESCE(pl.pos_right_side, 1),
                        COALESCE(pl.pos_left_side, 1), COALESCE(pl.pos_central, 1)
                 FROM people p JOIN players pl ON pl.person_id = p.id WHERE p.id IN ({ids})"
            ))?
            .query_map([], |r| {
                let g: Vec<i64> = (1..=11).map(|i| r.get::<_, i64>(i)).collect::<rusqlite::Result<_>>()?;
                Ok((r.get::<_, i32>(0)?, pos_info(&g)))
            })?
            .collect::<rusqlite::Result<HashMap<i32, PosInfo>>>()?;
        let club_games: i64 = conn.query_row(
            "SELECT COUNT(DISTINCT fixture) FROM player_matches WHERE club = ? AND date >= ?",
            params![club, season],
            |r| r.get(0),
        )?;
        let played: HashMap<i32, i64> = conn
            .prepare(&format!(
                "SELECT person_id, COUNT(DISTINCT fixture) FROM player_matches WHERE person_id IN ({ids}) AND club = ? AND date >= ?
                 GROUP BY person_id"
            ))?
            .query_map(params![club, season], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let reserve: HashSet<i32> = squad.iter().filter(|p| self.squads.state(p.id).reserve).map(|p| p.id).collect();
        Ok(MoodContext {
            role_check,
            pos: pos_rows,
            played,
            club_games,
            reserve,
            coach,
            assistants,
            attraction: self.city_attraction(club)?,
            banned: self.fair_play_banned(club)?,
            starters: self.starters_of(club)?.into_iter().map(|s| s.id).collect(),
            lineup: self.last_lineup_starters(club)?,
            squad: squad.iter().map(|p| (p.id, p.line, p.ca, p.wage, p.age)).collect(),
            unhappy,
            reds_total: reds.values().sum(),
            reds,
            fines,
            refused,
        })
    }

    /// Os motivos pessoais novos de um jogador; devolve os que nasceram hoje.
    pub(super) fn personal_moods(&self, p: &Unhappy, ctx: &MoodContext, today: i32) -> Result<Vec<&'static str>> {
        let conn = &self.world.conn;
        let mut new = Vec::new();
        // Quem ele detesta e de quem gosta (as Preferências)
        // Ordenado aqui: com ORDER BY no SQL o SQLite usa o índice (kind, target_id) e varre tudo
        let mut prefs: Vec<(i32, bool)> = conn
            .prepare_cached("SELECT target_id, liked FROM preferences WHERE person_id = ? AND kind = 'person'")?
            .query_map([p.id], |r| Ok((r.get(0)?, r.get::<_, i32>(1)? != 0)))?
            .collect::<rusqlite::Result<_>>()?;
        prefs.sort_unstable();
        let hates = |id: i32| prefs.iter().any(|&(t, liked)| t == id && !liked);
        let mut on = vec![
            ("dislikes_manager", ctx.coach.is_some_and(hates)),
            ("dislikes_assistant", ctx.assistants.iter().any(|&a| hates(a))),
            ("finances", ctx.banned && p.rank < FINANCES_RANK),
        ];
        // A vida na cidade: o estrangeiro acabado de chegar, longe da língua dele, numa cidade
        // pouco atraente
        let days = p.joined.as_deref().and_then(date::parse).map_or(i32::MAX, |j| today - j);
        let mut lifestyle = false;
        if p.moved_abroad && p.adaptability <= LIFESTYLE_ADAPTABILITY && (LIFESTYLE_SETTLE..LIFESTYLE_DAYS).contains(&days) {
            let weight = self.city_weight(p.id, self.person_club(p.id)?)?;
            lifestyle = weight > personality::CITY_HOME && personality::city_pull(ctx.attraction, weight) <= LIFESTYLE_PULL;
        }
        on.push(("lifestyle", lifestyle));
        // O papel: joga como titular e bem, mas a função (ou o lugar no elenco) é de reserva
        let lesser = match p.role.as_deref() {
            Some(r) => lesser_role(r),
            // Sem função: fora do onze por posição (o melhor goleiro e os 10 melhores da linha)
            None => !ctx.starters.contains(&p.id),
        };
        // Fora das duas semanas de avaliação, a queixa fica como está
        if let Some((since, total)) = &ctx.role_check {
            let mut role = false;
            if lesser
                && !p.loaned_in
                && *total >= ROLE_MIN_GAMES
                && p.ambition >= ROLE_MIN_AMBITION
                && (p.ambition >= ROLE_AMBITIOUS || p.age > ROLE_YOUNG_AGE)
            {
                let (starts, rating): (i64, f64) = conn
                    .prepare_cached(
                        "SELECT COUNT(*), COALESCE(AVG(rating), 0) FROM player_matches
                         WHERE person_id = ? AND club = ? AND date >= ? AND sub = 0",
                    )?
                    .query_row(params![p.id, self.person_club(p.id)?, since], |r| Ok((r.get(0)?, r.get(1)?)))?;
                role = if p.age > ROLE_YOUNG_AGE {
                    3 * starts >= 2 * total && rating >= ROLE_RATING
                } else {
                    4 * starts >= 3 * total && rating >= ROLE_YOUNG_RATING
                };
            }
            on.push(("role", role));
        }
        // O salário: bem abaixo dos colegas de CA parecido
        let mut paid = false;
        // Com o contrato assinado há menos de 6 meses (na chegada ou na renovação), ainda não
        let signed = date::add_days(&self.date, -PAID_AFTER_SIGNING).unwrap_or_default();
        if p.rank < 11
            && p.age >= 21
            && !p.loaned_in
            && p.wage > 0
            && days >= PAID_AFTER_SIGNING
            && !conn
                .prepare_cached("SELECT COUNT(*) > 0 FROM player_log WHERE person_id = ? AND kind = 'renewed' AND date >= ?")?
                .query_row(params![p.id, signed], |r| r.get::<_, bool>(0))?
        {
            let mut peers: Vec<(i32, i64)> = ctx
                .squad
                .iter()
                .filter(|m| m.0 != p.id && m.3 > 0 && (m.2 - p.ca).abs() <= PAID_CA_GAP)
                .map(|m| ((m.2 - p.ca).abs(), m.3))
                .collect();
            peers.sort_unstable();
            peers.truncate(3);
            if peers.len() >= 2 {
                let avg = peers.iter().map(|m| m.1).sum::<i64>() as f64 / peers.len() as f64;
                paid = (p.wage as f64) < PAID_SHARE * avg;
            }
        }
        on.push(("paid", paid));
        for (key, yes) in on {
            if self.set_unhappy(p.id, key, yes)? {
                new.push(key);
            }
        }
        // Um amigo multado, criticado ou mandado para as reservas
        let since = date::add_days(&self.date, -TREATED_DAYS).unwrap_or_default();
        let mut treated = None;
        for &(friend, liked) in &prefs {
            let Some(m) = ctx.squad.iter().find(|m| m.0 == friend) else { continue };
            if !liked {
                continue;
            }
            let logged: bool = conn
                .prepare_cached(
                    "SELECT COUNT(*) > 0 FROM player_log WHERE person_id = ? AND kind IN ('discipline', 'criticise') AND date >= ?",
                )?
                .query_row(params![friend, since], |r| r.get(0))?;
            if logged || (self.squads.state(friend).reserve && m.4 >= TREATED_RESERVE_AGE) {
                treated = Some(friend);
                break;
            }
        }
        match treated {
            Some(friend) => {
                let name = self.person_name(friend)?;
                if self.add_unhappy_with(p.id, "mate_treated", Some(&name))? {
                    new.push("mate_treated");
                }
            }
            None => self.remove_unhappy(p.id, "mate_treated")?,
        }
        // Problemas pessoais: raros, ao acaso (passam com o tempo)
        let mut rng = match_rng(self.seed ^ 0xA_404, p.id ^ today);
        let chance = PERSONAL_CHANCE * if p.professionalism <= PERSONAL_PROFESSIONALISM { 2.0 } else { 1.0 };
        if uniform(&mut rng) < chance && self.add_unhappy(p.id, "personal")? {
            new.push("personal");
        }
        Ok(new)
    }

    /// As queixas novas do clube de um jogador (ligadas e desligadas por `mood_reasons`).
    pub(super) fn club_moods(&self, p: &Unhappy, ctx: &MoodContext) -> Result<Vec<(&'static str, bool)>> {
        let titular = |id: i32| ctx.starters.contains(&id) || ctx.lineup.contains(&id);
        let starter = titular(p.id);
        // Rival: outro da mesma posição (não polivalente, não da equipa de reservas), fora do
        // onze, com o mesmo CA ou mais e com pelo menos um terço dos jogos da equipa na época
        let key = ctx.pos.get(&p.id).map(|q| q.key);
        let rivals = ctx
            .squad
            .iter()
            .filter(|m| {
                m.0 != p.id
                    && m.2 >= p.ca
                    && !titular(m.0)
                    && !ctx.reserve.contains(&m.0)
                    && ctx.pos.get(&m.0).is_some_and(|q| !q.versatile && Some(q.key) == key)
                    && ctx.club_games > 0
                    && ctx.played.get(&m.0).copied().unwrap_or(0) * 3 >= ctx.club_games
            })
            .count();
        let reds = ctx.reds.get(&p.id).copied().unwrap_or(0);
        Ok(vec![
            ("club_competition", !starter && p.age >= 20 && p.rank < 18 && rivals >= COMPETITION_RIVALS),
            ("club_listen", p.rank < 11 && ctx.refused >= LISTEN_REFUSED),
            ("club_discipline", ctx.reds_total >= DISCIPLINE_REDS && ctx.fines <= 1 && p.professionalism >= DISCIPLINE_PROFESSIONALISM),
            ("club_harmony", ctx.unhappy >= HARMONY_UNHAPPY && p.professionalism >= HARMONY_PROFESSIONALISM),
            ("club_referees", reds >= REFEREE_REDS && p.temperament <= REFEREE_TEMPERAMENT),
        ])
    }

    /// Vários motivos com o treinador ao mesmo tempo: descontente com ele. Devolve se é novo.
    pub(super) fn manager_moods(&self, person: i32) -> Result<bool> {
        let count: i64 = self
            .world
            .conn
            .prepare_cached(&format!("SELECT COUNT(*) FROM unhappy WHERE person_id = ? AND reason IN ({MANAGER_REASONS})"))?
            .query_row([person], |r| r.get(0))?;
        self.set_unhappy(person, "manager_unhappy", count >= MANAGER_UNHAPPY)
    }

    /// Os titulares do último jogo do clube (vazio se ainda não jogou).
    fn last_lineup_starters(&self, club: i32) -> Result<HashSet<i32>> {
        let json: Option<String> =
            self.world.conn.query_row("SELECT selection FROM last_lineups WHERE club_id = ?", [club], |r| r.get(0)).optional()?;
        Ok(json.map(|j| lineup_ids(&j)).unwrap_or_default())
    }

    fn person_club(&self, person: i32) -> Result<i32> {
        Ok(self.world.conn.prepare_cached("SELECT COALESCE(club_id, 0) FROM people WHERE id = ?")?.query_row([person], |r| r.get(0))?)
    }
}

/// A posição principal de um jogador (função e lado, índices de `pos_info`) e se é polivalente.
#[derive(Clone, Copy)]
pub(super) struct PosInfo {
    key: (usize, usize),
    versatile: bool,
}

/// Lê as notas de `g`: as 8 funções (goleiro, líbero, defesa, ala, volante, meio, meia, atacante)
/// e os 3 lados (direito, esquerdo, central). Polivalente: 15 ou mais em 3 funções.
fn pos_info(g: &[i64]) -> PosInfo {
    let first_max = |v: &[i64]| (0..v.len()).max_by_key(|&i| (v[i], std::cmp::Reverse(i))).unwrap_or(0);
    PosInfo { key: (first_max(&g[..8]), first_max(&g[8..11])), versatile: g[..8].iter().filter(|&&v| v >= 15).count() >= 3 }
}

/// Os ids dos titulares numa escalação guardada (JSON de `Selection`); vazio se não se lê.
fn lineup_ids(json: &str) -> HashSet<i32> {
    serde_json::from_str::<crate::tactics::Selection>(json).map(|s| s.starters.into_iter().flatten().collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::super::unhappy::reason_text;
    use super::*;

    const PALMEIRAS: i32 = 7568;
    const FLAMENGO: i32 = 3675;

    #[test]
    fn pos_info_takes_the_main_position_and_versatility() {
        // Ala esquerdo (ala 18, lado esquerdo 17) e nada mais: posição (3, 1), não polivalente
        let ala = [1, 1, 8, 18, 5, 9, 9, 6, 2, 17, 2];
        assert!(pos_info(&ala).key == (3, 1) && !pos_info(&ala).versatile);
        // Três funções com 15 ou mais: polivalente
        let poli = [1, 1, 16, 15, 15, 5, 5, 5, 10, 10, 10];
        assert!(pos_info(&poli).versatile);
        // Empate na função fica com a primeira
        assert_eq!(pos_info(&[1, 1, 12, 12, 1, 1, 1, 1, 1, 1, 1]).key.0, 2);
    }

    #[test]
    fn lineup_starters_come_from_the_last_match() {
        use crate::tactics::{Instructions, Selection, Takers};
        // Um titular fora dos 10 melhores por CA tem de contar como titular
        let sel = Selection {
            formation: 4,
            starters: vec![Some(1), None, Some(42)],
            bench: vec![9],
            instructions: Instructions::default(),
            auto: false,
            positions: vec![],
            runs: vec![],
            takers: Takers::default(),
            orders: vec![],
        };
        let json = serde_json::to_string(&sel).unwrap();
        assert_eq!(lineup_ids(&json), HashSet::from([1, 42]));
        assert!(lineup_ids("não é json").is_empty());
    }

    #[test]
    fn ai_squads_have_moods_and_ask_to_leave() {
        let Some(path) = crate::World::locate(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = crate::TempDir::new(format!("nextcm-motivos-ia-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let new = crate::NewGame {
            save_name: "Motivos IA".into(),
            first_name: "Victor".into(),
            last_name: "Araujo".into(),
            birth_date: None,
            nation_id: None,
            club_id: PALMEIRAS,
            leagues: Vec::new(),
            start: Default::default(),
            license: 0,
            real_players: true,
            masking: true,
            experience: 0,
            favourite_club: None,
        };
        let mut g = Game::create(&path, &dir, &new, 7).unwrap();
        assert!(g.living_clubs().unwrap().contains(&FLAMENGO));
        let monday = |g: &mut Game, d: &str| {
            g.date = d.into();
            let (mut fresh, mut id) = (Vec::new(), 1000);
            g.unhappy_day(&mut fresh, &mut id).unwrap();
            fresh
        };
        let has = |g: &Game, id: i32, key: &str| {
            let text = reason_text(key).to_string();
            g.unhappy_reasons(id).unwrap().contains(&text) || g.club_unhappy_reasons(id).unwrap().contains(&text)
        };
        let squad = g.squad_unhappy(FLAMENGO).unwrap();
        let pick = |from: usize, to: usize, skip: &[i32]| {
            squad.iter().find(|p| (from..to).contains(&p.rank) && p.age >= 21 && !p.loaned_in && !skip.contains(&p.id)).unwrap().id
        };
        let star = pick(0, 11, &[]);
        let cheap = pick(0, 11, &[star]);
        let bench = pick(11, 18, &[]);
        let coach = g.coach_of(FLAMENGO).unwrap().expect("técnico").0;
        // Detesta o técnico; ganha bem menos que os colegas de CA parecido
        g.world.conn.execute("DELETE FROM preferences WHERE person_id = ?", [star]).unwrap();
        g.world
            .conn
            .execute("INSERT INTO preferences (person_id, kind, target_id, liked) VALUES (?, 'person', ?, 0)", [star, coach])
            .unwrap();
        g.world.conn.execute("UPDATE people SET wage = 1, club_joined = '2024-01-01' WHERE id = ?", [cheap]).unwrap();
        // Renovou há pouco: ainda não se queixa do salário
        g.world.conn.execute("INSERT INTO player_log (person_id, kind, date) VALUES (?, 'renewed', '2025-06-01')", [cheap]).unwrap();
        monday(&mut g, "2025-06-30");
        assert!(!has(&g, cheap, "paid"), "renovou há menos de 6 meses");
        g.world.conn.execute("DELETE FROM player_log WHERE person_id = ?", [cheap]).unwrap();
        let news = monday(&mut g, "2025-07-07");
        assert!(has(&g, star, "dislikes_manager"));
        assert!(has(&g, cheap, "paid"));
        assert!(news.iter().all(|n| !n.body.contains(&g.person_name(star).unwrap())), "sem notícias dos outros clubes");

        // Quem pede para sair e não é indispensável vai para a lista a pedido; o indispensável fica
        g.world
            .conn
            .execute(
                "UPDATE people SET ambition = 15, contract_expires = '2029-06-30', club_joined = '2024-01-01' WHERE id IN (?, ?)",
                [star, bench],
            )
            .unwrap();
        for id in [star, bench] {
            g.world.conn.execute("DELETE FROM transfer_list WHERE person_id = ?", [id]).unwrap();
            g.world
                .conn
                .execute("INSERT OR REPLACE INTO unhappy (person_id, reason, since) VALUES (?, 'challenge', '2025-06-01')", [id])
                .unwrap();
        }
        monday(&mut g, "2025-07-14");
        let requested: bool = g
            .world
            .conn
            .query_row("SELECT requested = 1 FROM transfer_list WHERE person_id = ? AND transfer = 1", [bench], |r| r.get(0))
            .unwrap_or(false);
        assert!(requested, "listado a pedido");
        assert!(has(&g, star, "blocked"), "o clube não deixou sair");

        // Fora da melhor posição jogo após jogo
        let line = |id: i32, fit: i32| crate::live::PlayerLine {
            id,
            rating: 6.5,
            goals: 0,
            assists: 0,
            sub: false,
            stats: Default::default(),
            on: 0,
            off: None,
            yellow: false,
            red: false,
            injured: false,
            fit,
        };
        g.world
            .conn
            .execute("UPDATE players SET pos_midfielder = 20, pos_central = 20, pos_attacker = 13 WHERE person_id = ?", [star])
            .unwrap();
        for _ in 0..OFF_BEST_GAMES {
            g.match_moods(FLAMENGO, &[line(star, 14)], "Santos").unwrap();
        }
        assert!(has(&g, star, "club_best_position"));
        // Entrar do banco na posição dele também zera a sequência
        g.match_moods(FLAMENGO, &[crate::live::PlayerLine { sub: true, on: 60, ..line(star, 20) }], "Santos").unwrap();
        assert!(!has(&g, star, "club_best_position"));
        g.match_moods(FLAMENGO, &[line(star, 14)], "Santos").unwrap();
        assert!(!has(&g, star, "club_best_position"), "um jogo fora não basta");

        // Mudar de clube leva os motivos
        g.world
            .conn
            .execute("UPDATE people SET club_id = ?, club_joined = '2025-07-20', wage = 10000000 WHERE id = ?", [PALMEIRAS, cheap])
            .unwrap();
        monday(&mut g, "2025-07-21");
        assert!(!has(&g, cheap, "paid"));
        assert!(!has(&g, star, "club_best_position") && has(&g, star, "dislikes_manager"));

        // O papel: com função de rotação e titular em 2/3 dos jogos da época, queixa-se só na
        // avaliação (janeiro e julho); dar-lhe uma função de titular tira a queixa na hora
        let sub = g.squad_unhappy(PALMEIRAS).unwrap().into_iter().find(|p| p.rank >= 11 && p.age > 21 && !p.loaned_in).unwrap().id;
        g.set_squad_role(sub, "rotation").unwrap();
        for i in 0..20 {
            g.world
                .conn
                .execute(
                    "INSERT INTO player_matches (person_id, fixture, date, competition, club, rating, goals, assists, sub)
                     VALUES (?, ?, ?, 1, ?, 7.6, 0, 0, ?)",
                    params![sub, 900_000 + i, format!("2026-02-{:02}", i + 1), PALMEIRAS, i32::from(i < 4)],
                )
                .unwrap();
        }
        g.world.conn.execute("UPDATE people SET ambition = 16 WHERE id = ?", [sub]).unwrap();
        monday(&mut g, "2026-03-02");
        assert!(!has(&g, sub, "role"), "fora da avaliação não nasce");
        monday(&mut g, "2026-07-06");
        assert!(has(&g, sub, "role"));
        g.set_squad_role(sub, "important").unwrap();
        assert!(!has(&g, sub, "role"));
    }
}

//! A reputação dos jogadores pela temporada (marco 4.9): até aqui só os prémios individuais a
//! mexiam, e um campeão europeu acabava a temporada com o elenco como estava. No fim de cada
//! competição, quem jogou pelo menos 1/3 dos jogos do campeão ganha pelo título; no fim de cada
//! liga jogada, a nota média boa sobe e quem quase não jogou (sendo conhecido) desce um pouco.

use std::collections::HashMap;

use rusqlite::params;

use super::Game;
use super::leagues::LeagueMode;
use crate::Result;
use crate::regulation;

/// A parte dos jogos do clube na competição que conta como ter jogado.
const SHARE: f64 = 1.0 / 3.0;
/// Liga: atual e mundial (esta vezes o peso da liga).
const LEAGUE: (f64, f64) = (3.0, 3.0);
/// Continental: atual e mundial, vezes o peso (reputação da competição ÷ 20).
const CONTINENTAL: (f64, f64) = (5.0, 5.0);
const CUP: (f64, f64) = (1.0, 0.0);
/// A nota média que sobe, e quanto.
const GOOD_RATING: f64 = 7.2;
const FORM: (i32, i32) = (2, 1);
/// Quem jogou menos que isto na liga (ou que 1/3 dos jogos do clube, se for menos), com pelo menos
/// `KNOWN` de reputação atual, desce.
const FEW_GAMES: i64 = 5;
const KNOWN: i32 = 120;
const BENCHED: (i32, i32) = (-2, -1);
/// A reputação do treinador (0–10.000) pelo título continental (vezes o peso) e pela copa
/// nacional; a liga já conta no balanço da Diretoria.
const MANAGER_CONTINENTAL: f64 = 500.0;
const MANAGER_CUP: i32 = 100;

/// O que o título vale para a reputação do treinador.
fn manager_title_bonus(continental: bool, cup: bool, weight: f64) -> i32 {
    if continental {
        (MANAGER_CONTINENTAL * weight).round() as i32
    } else if cup {
        MANAGER_CUP
    } else {
        0
    }
}

impl Game {
    /// Soma reputação (atual, mundial) aos jogadores, entre 0 e 200.
    fn bump_players(&self, ids: &[i32], current: i32, world: i32) -> Result<()> {
        if current == 0 && world == 0 {
            return Ok(());
        }
        let mut stmt = self.world.conn.prepare_cached(
            "UPDATE players SET current_reputation = MAX(0, MIN(200, COALESCE(current_reputation, 0) + ?1)),
                    world_reputation = MAX(0, MIN(200, COALESCE(world_reputation, 0) + ?2)) WHERE person_id = ?3",
        )?;
        for &id in ids {
            stmt.execute(params![current, world, id])?;
        }
        Ok(())
    }

    /// Uma competição acabou: os jogadores do campeão que jogaram ganham pelo título (as
    /// supercopas, de um ou dois jogos, não contam).
    pub(super) fn title_reputation(&self, comp: i32) -> Result<()> {
        let year = self.current_season(comp);
        let Some((winner, _, _)) = self.podium(comp, year) else { return Ok(()) };
        let Some(reg) = regulation::get(comp) else { return Ok(()) };
        let games: Vec<&str> = self
            .year_matches(comp, year)
            .filter(|m| m.result.is_some() && (m.home_id == winner || m.away_id == winner))
            .map(|m| m.date.as_str())
            .collect();
        let Some(from) = games.iter().min().map(|d| d.to_string()) else { return Ok(()) };
        if games.len() <= 2 {
            return Ok(());
        }
        let weight = self.league_weight(comp);
        let continental = !self.comp_nations.contains_key(&comp);
        if winner == self.club_id && !self.sacked() {
            self.change_manager_rep(manager_title_bonus(continental, reg.is_cup(), weight))?;
        }
        let (current, world) = if continental {
            (CONTINENTAL.0 * weight, CONTINENTAL.1 * weight)
        } else if reg.is_cup() {
            CUP
        } else {
            (LEAGUE.0, LEAGUE.1 * weight)
        };
        let need = (games.len() as f64 * SHARE).ceil() as i64;
        let ids: Vec<i32> = self
            .world
            .conn
            .prepare_cached(
                "SELECT p.id FROM people p WHERE p.club_id = ?1 AND p.is_player = 1
                   AND (SELECT COUNT(*) FROM player_matches m WHERE m.person_id = p.id AND m.club = ?1 AND m.competition = ?2
                          AND m.date >= ?3) >= ?4",
            )?
            .query_map(params![winner, comp, from, need], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        self.bump_players(&ids, current.round() as i32, world.round() as i32)
    }

    /// O fim de uma liga jogada: a nota média boa sobe; quem é conhecido e quase não jogou desce.
    pub(super) fn form_reputation(&self, comp: i32) -> Result<()> {
        if self.comp_mode(comp) != LeagueMode::Play || !self.award_leagues().contains(&comp) {
            return Ok(());
        }
        let year = self.current_season(comp);
        let mut played: HashMap<i32, i64> = HashMap::new();
        let mut from: Option<&str> = None;
        for m in self.year_matches(comp, year).filter(|m| m.stage == 0 && m.result.is_some()) {
            *played.entry(m.home_id).or_default() += 1;
            *played.entry(m.away_id).or_default() += 1;
            from = Some(from.map_or(m.date.as_str(), |f| f.min(m.date.as_str())));
        }
        let Some(from) = from.map(str::to_string) else { return Ok(()) };
        let rows: Vec<(i32, i32, i64, f64)> = self
            .world
            .conn
            .prepare_cached(
                "SELECT person_id, club, COUNT(*), AVG(rating) FROM player_matches WHERE competition = ? AND date >= ?
                 GROUP BY person_id, club",
            )?
            .query_map(params![comp, from], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let good: Vec<i32> = rows
            .iter()
            .filter(|&&(_, club, n, avg)| avg >= GOOD_RATING && n as f64 >= played.get(&club).copied().unwrap_or(0) as f64 * SHARE)
            .map(|r| r.0)
            .collect();
        self.bump_players(&good, FORM.0, FORM.1)?;
        // Os do elenco dos clubes da liga com poucos jogos nela (por qualquer clube)
        let mut games: HashMap<i32, i64> = HashMap::new();
        for &(person, _, n, _) in &rows {
            *games.entry(person).or_default() += n;
        }
        let mut benched = Vec::new();
        for (&club, &n) in &played {
            let few = FEW_GAMES.min((n as f64 * SHARE).ceil() as i64);
            let squad: Vec<i32> = self
                .world
                .conn
                .prepare_cached(
                    "SELECT p.id FROM people p JOIN players pl ON pl.person_id = p.id
                     WHERE p.club_id = ? AND p.is_player = 1 AND COALESCE(pl.current_reputation, 0) >= ?",
                )?
                .query_map(params![club, KNOWN], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            benched.extend(squad.into_iter().filter(|p| games.get(p).copied().unwrap_or(0) < few));
        }
        self.bump_players(&benched, BENCHED.0, BENCHED.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::league::{Match, SERIE_A};

    const PALMEIRAS: i32 = 7568;
    const FLAMENGO: i32 = 3675;

    #[test]
    fn manager_title_bonus_by_competition() {
        assert_eq!(manager_title_bonus(true, true, 1.0), 500, "Champions");
        assert_eq!(manager_title_bonus(true, true, 0.8), 400, "Liga Europa");
        assert_eq!(manager_title_bonus(false, true, 0.5), 100, "copa nacional");
        assert_eq!(manager_title_bonus(false, false, 1.0), 0, "liga: no balanço da Diretoria");
    }

    #[test]
    fn titles_and_form_move_player_reputation() {
        let Some(path) = crate::World::locate(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = crate::TempDir::new(format!("nextcm-reputacao-jogadores-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let new = crate::NewGame {
            save_name: "Reputacao".into(),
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
        let mut g = Game::create(&path, &dir, &new, 3).unwrap();
        // Uma Série A de mentira: só três jogos, todos ganhos pelo Palmeiras
        g.matches.retain(|m| m.competition_id != SERIE_A);
        let year = g.current_season(SERIE_A);
        for (i, (home, away)) in [(PALMEIRAS, FLAMENGO), (FLAMENGO, PALMEIRAS), (PALMEIRAS, FLAMENGO)].into_iter().enumerate() {
            g.matches.push(Match {
                id: 900_000 + i as i32,
                competition_id: SERIE_A,
                stage: 0,
                round: i as i32 + 1,
                group: None,
                tie: None,
                leg: 0,
                neutral: false,
                date: format!("{year}-05-0{}", i + 1),
                home_id: home,
                away_id: away,
                result: Some(if home == PALMEIRAS { (2, 0) } else { (0, 2) }),
                pens: None,
                extra_time: false,
            });
        }
        let squad: Vec<(i32, i32)> = g
            .world
            .conn
            .prepare(
                "SELECT p.id, COALESCE(pl.current_reputation, 0) FROM people p JOIN players pl ON pl.person_id = p.id
                 WHERE p.club_id = ? AND p.is_player = 1 AND COALESCE(pl.current_reputation, 0) BETWEEN 120 AND 190 ORDER BY p.id LIMIT 2",
            )
            .unwrap()
            .query_map([PALMEIRAS], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let [(star, star_rep), (bench, bench_rep)] = squad[..] else { panic!("elenco curto: {squad:?}") };
        // O titular joga os três com nota 7,5; o outro não joga
        for i in 0..3 {
            g.world
                .conn
                .execute(
                    "INSERT INTO player_matches (person_id, fixture, date, competition, club, rating, goals, assists, cards)
                     VALUES (?, ?, ?, ?, ?, 7.5, 0, 0, 0)",
                    rusqlite::params![star, 900_000 + i, format!("{year}-05-0{}", i + 1), SERIE_A, PALMEIRAS],
                )
                .unwrap();
        }
        let rep = |id: i32| -> i32 {
            g.world.conn.query_row("SELECT current_reputation FROM players WHERE person_id = ?", [id], |r| r.get(0)).unwrap()
        };
        let manager = g.manager_rep().unwrap();
        g.title_reputation(SERIE_A).unwrap();
        assert_eq!(g.manager_rep().unwrap(), manager, "a liga do treinador conta no balanço da Diretoria, não aqui");
        assert_eq!(rep(star), (star_rep + 3).min(200), "o campeão que jogou ganha pelo título");
        assert_eq!(rep(bench), bench_rep, "quem não jogou não ganha pelo título");
        g.form_reputation(SERIE_A).unwrap();
        assert_eq!(rep(star), (star_rep + 5).min(200), "e mais 2 pela nota");
        assert_eq!(rep(bench), bench_rep - 2, "o conhecido sem jogos desce");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

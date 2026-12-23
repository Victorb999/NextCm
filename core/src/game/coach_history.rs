//! O histórico dos treinadores e do resto do staff (aba Histórico do perfil): os clubes por onde
//! passaram no jogo (`staff_moves`), com a campanha, os títulos e os prêmios de cada passagem.

use std::cmp::Ordering;

use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use ts_rs::TS;

use super::Game;
use crate::person::ClubRef;
use crate::{Result, regulation};

/// Uma passagem por um clube ou por uma seleção.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct CoachSpell {
    pub club: ClubRef,
    /// `None` = já lá estava no começo do jogo e a data se perdeu.
    pub joined: Option<String>,
    /// `None` = ainda lá está.
    pub left: Option<String>,
    /// A campanha, os títulos e os prêmios, contados no jogo; só dos treinadores.
    pub record: Option<CoachRecord>,
}

#[derive(Debug, Clone, Default, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct CoachRecord {
    pub played: i32,
    pub won: i32,
    pub drawn: i32,
    pub lost: i32,
    /// Aproveitamento: os pontos ganhos em cada 100 disputados.
    pub pct: Option<i32>,
    pub titles: Vec<String>,
    pub awards: Vec<String>,
}

type Dates = (i32, Option<String>, Option<String>);

/// As passagens pelas trocas de clube, da mais antiga à mais recente.
fn spells(moves: Vec<(String, Option<i32>, Option<i32>)>) -> Vec<Dates> {
    let mut out: Vec<Dates> = Vec::new();
    for (date, from, to) in moves {
        if let Some(club) = from {
            match out.last_mut().filter(|s| s.0 == club && s.2.is_none()) {
                Some(s) => s.2 = Some(date.clone()),
                None => out.push((club, None, Some(date.clone()))),
            }
        }
        if let Some(club) = to {
            out.push((club, Some(date), None));
        }
    }
    out
}

impl Game {
    /// As passagens de alguém do staff, da mais recente à mais antiga (vazio para os jogadores).
    pub(super) fn coach_spells(&self, person: i32) -> Result<Vec<CoachSpell>> {
        type Now = (Option<i32>, Option<i32>, Option<String>, Option<i32>, Option<i32>);
        let now: Option<Now> = self
            .world
            .conn
            .query_row(
                "SELECT club_id, club_job, club_joined, national_team_id, national_team_job FROM people WHERE id = ? AND is_player = 0",
                [person],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;
        let Some((club, job, joined, nation, nation_job)) = now else { return Ok(Vec::new()) };
        let mut dates = if person == self.manager_id {
            self.world
                .conn
                .prepare_cached("SELECT club_id, joined, left FROM manager_history ORDER BY id")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<_>>()?
        } else {
            spells(
                self.world
                    .conn
                    .prepare_cached("SELECT date, from_club, to_club FROM staff_moves WHERE person_id = ? ORDER BY id")?
                    .query_map([person], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect::<rusqlite::Result<_>>()?,
            )
        };
        if let Some(club) = club
            && !dates.iter().any(|d| d.0 == club && d.2.is_none())
        {
            dates.push((club, joined, None));
        }
        // Quem se aposentou deixou o clube nesse dia
        if club.is_none() {
            let retired: Option<String> =
                self.world.conn.query_row("SELECT date FROM retired WHERE person_id = ?", [person], |r| r.get(0)).optional()?;
            dates.iter_mut().filter(|d| d.2.is_none()).for_each(|d| d.2 = retired.clone());
        }
        // shortcut: `staff_moves` não guarda a função; conta como treinador quem a tem hoje ou ficou
        // sem nenhuma (os treinadores saem com ela vazia). Guardar a função se errar.
        let coach = job.is_none_or(|j| matches!(j, 5 | 15));
        let mut out = Vec::new();
        if let Some(team) = nation.filter(|_| nation_job == Some(5)) {
            out.push(CoachSpell {
                club: self.club(team),
                joined: None,
                left: None,
                record: Some(self.coach_record(person, team, None, None)?),
            });
        }
        for (club, joined, left) in dates.into_iter().rev() {
            let record = coach.then(|| self.coach_record(person, club, joined.as_deref(), left.as_deref())).transpose()?;
            out.push(CoachSpell { club: self.club(club), joined, left, record });
        }
        Ok(out)
    }

    /// A campanha de um treinador numa equipe entre duas datas (os jogos oficiais do save; no dia
    /// em que sai já não conta).
    fn coach_record(&self, person: i32, team: i32, from: Option<&str>, to: Option<&str>) -> Result<CoachRecord> {
        let (from, to) = (from.unwrap_or(""), to.unwrap_or("9999-12-31"));
        let mut r = CoachRecord::default();
        for m in self.matches.iter().filter(|m| m.home_id == team || m.away_id == team) {
            let Some((h, a)) = m.result else { continue };
            if m.date.as_str() < from || m.date.as_str() >= to || m.competition_id == regulation::CLUB_FRIENDLY {
                continue;
            }
            let (us, them) = if m.home_id == team { (h, a) } else { (a, h) };
            r.played += 1;
            match us.cmp(&them) {
                Ordering::Greater => r.won += 1,
                Ordering::Equal => r.drawn += 1,
                Ordering::Less => r.lost += 1,
            }
        }
        r.pct = (r.played > 0).then(|| ((3 * r.won + r.drawn) as f64 * 100.0 / (3 * r.played) as f64).round() as i32);
        r.titles = self
            .world
            .conn
            .prepare_cached(
                "SELECT DISTINCT competition, date FROM player_honours
                 WHERE club = ? AND kind IN ('champion', 'winner') AND date >= ? AND date < ? ORDER BY date",
            )?
            .query_map(params![team, from, to], |r| Ok((r.get::<_, i32>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .map(|(c, d)| format!("{} {}", self.competition_name(c), regulation::season_label(c, regulation::season_of(c, &d))))
            .collect();
        r.awards = self.career_awards(person, team, from, to)?;
        Ok(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spells_from_moves() {
        let day = |d: &str| Some(d.to_string());
        let moves = vec![
            ("2027-07-01".into(), Some(1), None),
            ("2027-07-15".into(), None, Some(2)),
            ("2028-01-01".into(), Some(2), None),
            ("2028-02-01".into(), None, Some(1)),
        ];
        let expected = vec![(1, None, day("2027-07-01")), (2, day("2027-07-15"), day("2028-01-01")), (1, day("2028-02-01"), None)];
        assert_eq!(spells(moves), expected);
    }

    #[test]
    fn coach_history_has_the_clubs_and_the_record() {
        let Some(path) = crate::World::locate(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = crate::TempDir::new(format!("nextcm-historico-staff-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let new = crate::NewGame {
            save_name: "Histórico".into(),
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
        let mut g = Game::create(&path, &dir, &new, 5).unwrap();
        let club = g.managed_clubs().unwrap().into_iter().find(|&c| c != 7568 && g.coach_of(c).unwrap().is_some()).unwrap();
        let coach = g.coach_of(club).unwrap().unwrap().0;
        let s = g.coach_spells(coach).unwrap();
        assert_eq!((s.len(), s[0].club.id, s[0].left.is_none()), (1, club, true));
        // Uma vitória, um empate e um jogo no dia da saída (já não conta)
        let mut ids = (0..g.matches.len()).filter(|&i| {
            let m = &g.matches[i];
            m.home_id == club && m.competition_id != regulation::CLUB_FRIENDLY
        });
        let picked = [ids.next().unwrap(), ids.next().unwrap(), ids.next().unwrap()];
        drop(ids);
        for (i, day, result) in [(0, "2030-01-01", (2, 0)), (1, "2030-01-02", (1, 1)), (2, "2030-01-03", (0, 3))] {
            g.matches[picked[i]].date = day.into();
            g.matches[picked[i]].result = Some(result);
        }
        g.date = "2030-01-03".into();
        g.world.conn.execute("UPDATE people SET club_id = NULL, club_job = NULL WHERE id = ?", [coach]).unwrap();
        g.log_staff_move(coach, Some(club), None).unwrap();
        let s = g.coach_spells(coach).unwrap();
        assert_eq!((s.len(), s[0].left.as_deref()), (1, Some("2030-01-03")));
        let r = s[0].record.as_ref().unwrap();
        assert_eq!((r.played, r.won, r.drawn, r.lost, r.pct), (2, 1, 1, 0, Some(67)));
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

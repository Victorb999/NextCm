//! Os laços entre jogadores e técnicos: os jogadores-modelo de cada técnico (os "Preferred player
//! models" do editor, `player_models`) e os favoritos que nascem durante o jogo. No fim de cada
//! temporada, o melhor jogador de um técnico e ele podem passar a gostar um do outro, e dois
//! colegas de sempre também (`preferences`). O mercado da IA usa os dois: o técnico procura quem
//! se parece com o modelo da posição e chama os favoritos dele.

use rusqlite::params;

use super::Game;
use crate::engine::uniform;
use crate::person::PersonProfile;
use crate::regulation::SeasonKind;
use crate::tactics::{NATURAL, fit_for_role};
use crate::{Result, date};

/// Os modelos por posição: a ordem das notas de posição (GR, L, D, MD, M, MA, A, AL).
pub(super) const MODELS_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS player_models (person_id INTEGER NOT NULL, position INTEGER NOT NULL, target_id INTEGER NOT NULL,
                                          PRIMARY KEY (person_id, position));
";

const MODEL_NAMES: [&str; 8] = ["Goleiro", "Líbero", "Zagueiro", "Volante", "Meia", "Meia ofensivo", "Atacante", "Lateral"];
/// Pessoas de que alguém gosta, no máximo (as 3 do CM).
const MAX_FRIENDS: i64 = 3;
/// Jogos como titular na temporada e a nota média para o técnico se afeiçoar a um jogador.
const BOND_STARTS: i64 = 25;
const BOND_RATING: f64 = 7.0;
const BOND_CHANCE: f64 = 0.5;
/// Dois colegas do mesmo país, juntos no clube há estes dias e titulares: podem ficar amigos.
const MATES_DAYS: i32 = 600;
const MATES_CHANCE: f64 = 0.25;
/// Com mau feitio ninguém faz amigos.
const EASY_TEMPER: i32 = 8;
/// A vantagem (em CA) de um jogador igual ao modelo do técnico, e a de um favorito dele.
const MODEL_EDGE: f64 = 10.0;
pub(super) const FRIEND_EDGE: i32 = 10;
/// A diferença média dos atributos: até `SAME` é igual ao modelo; a partir de `UNLIKE` nada tem dele.
const SAME: f64 = 2.0;
const UNLIKE: f64 = 5.0;
/// Os atributos que fazem um tipo de jogador.
const TYPE_ATTRIBUTES: &str = "acceleration, pace, agility, aggression, anticipation, bravery, vision, crossing, decisions, dribbling,
    finishing, flair, heading, jumping, long_shots, marking, off_the_ball, passing, positioning, stamina, strength, tackling, teamwork,
    technique, work_rate, handling, reflexes, one_on_ones";
const TYPE_COUNT: usize = 28;

/// Os gostos do técnico de um clube, para o mercado.
#[derive(Default)]
pub(super) struct CoachTaste {
    /// De quem ele gosta, e quem não gosta dele.
    pub friends: Vec<i32>,
    pub hated_by: Vec<i32>,
    /// Os modelos: (posição, jogador).
    models: Vec<(usize, i32)>,
}

/// A posição do modelo que conta para uma função: os lados da defesa são laterais e os do meio e
/// do ataque são meias ofensivos (o ponta), como nos modelos do banco.
fn model_position(slot: &str) -> usize {
    let (position, side) = slot.split_once(' ').unwrap_or((slot, "C"));
    match (position, side) {
        ("GR", _) => 0,
        ("L", _) => 1,
        ("D", "C") => 2,
        ("D" | "AL", _) => 7,
        ("MD", _) => 3,
        ("M", "C") => 4,
        ("A", "C") => 6,
        _ => 5,
    }
}

/// Quanto um jogador se parece com o modelo, em CA.
fn likeness(model: &[Option<i32>], player: &[Option<i32>]) -> i32 {
    let gaps: Vec<i32> = model.iter().zip(player).filter_map(|(a, b)| Some((a.as_ref()? - b.as_ref()?).abs())).collect();
    if gaps.is_empty() {
        return 0;
    }
    let mean = gaps.iter().sum::<i32>() as f64 / gaps.len() as f64;
    (MODEL_EDGE * ((UNLIKE - mean) / (UNLIKE - SAME)).clamp(0.0, 1.0)).round() as i32
}

impl Game {
    fn ids(&self, sql: &str, of: i32) -> Result<Vec<i32>> {
        Ok(self.world.conn.prepare_cached(sql)?.query_map([of], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    fn liked_by(&self, person: i32) -> Result<Vec<i32>> {
        self.ids("SELECT target_id FROM preferences WHERE person_id = ? AND kind = 'person' AND liked = 1 ORDER BY rowid", person)
    }

    fn models_of(&self, coach: i32) -> Result<Vec<(usize, i32)>> {
        Ok(self
            .world
            .conn
            .prepare_cached("SELECT position, target_id FROM player_models WHERE person_id = ? ORDER BY position")?
            .query_map([coach], |r| Ok((r.get::<_, i64>(0)? as usize, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub(super) fn coach_taste(&self, club: i32) -> Result<CoachTaste> {
        let Some((coach, _)) = self.coach_of(club)? else { return Ok(CoachTaste::default()) };
        Ok(CoachTaste {
            friends: self.liked_by(coach)?,
            hated_by: self
                .ids("SELECT person_id FROM preferences WHERE kind = 'person' AND target_id = ? AND liked = 0 ORDER BY person_id", coach)?,
            models: self.models_of(coach)?,
        })
    }

    fn player_type(&self, person: i32) -> Result<Vec<Option<i32>>> {
        Ok(self
            .world
            .conn
            .prepare_cached(&format!("SELECT {TYPE_ATTRIBUTES} FROM players WHERE person_id = ?"))?
            .query_row([person], |r| (0..TYPE_COUNT).map(|i| r.get(i)).collect())?)
    }

    /// O modelo do técnico para uma função: o dele ou, sem nenhum, um favorito que jogue ali.
    pub(super) fn model_for(&self, taste: &CoachTaste, slot: &str) -> Result<Option<Vec<Option<i32>>>> {
        let position = model_position(slot);
        if let Some(&(_, id)) = taste.models.iter().find(|m| m.0 == position) {
            return self.player_type(id).map(Some);
        }
        for &id in &taste.friends {
            let notes: Option<[Option<i32>; 12]> = rusqlite::OptionalExtension::optional(
                self.world
                    .conn
                    .prepare_cached(
                        "SELECT pos_goalkeeper, pos_sweeper, pos_defender, pos_defensive_midfielder, pos_midfielder,
                                pos_attacking_midfielder, pos_attacker, pos_wing_back, pos_right_side, pos_left_side, pos_central,
                                pos_free_role FROM players WHERE person_id = ?",
                    )?
                    .query_row([id], |r| {
                        let mut notes = [None; 12];
                        for (i, n) in notes.iter_mut().enumerate() {
                            *n = r.get(i)?;
                        }
                        Ok(notes)
                    }),
            )?;
            if notes.is_some_and(|n| fit_for_role(&n, slot) >= NATURAL) {
                return self.player_type(id).map(Some);
            }
        }
        Ok(None)
    }

    /// A vantagem (em CA) que um jogador tem para o técnico por se parecer com o modelo dele.
    pub(super) fn model_edge(&self, model: &[Option<i32>], person: i32) -> Result<i32> {
        Ok(likeness(model, &self.player_type(person)?))
    }

    /// `a` passa a gostar de `b`, se não tinha já opinião dele. Com 3 favoritos, sai o mais antigo
    /// com quem já não trabalha; se está com os 3, fica como está.
    fn befriend(&self, a: i32, b: i32) -> Result<()> {
        self.world.conn.execute(
            "DELETE FROM preferences WHERE rowid = (
               SELECT f.rowid FROM preferences f JOIN people me ON me.id = f.person_id LEFT JOIN people q ON q.id = f.target_id
               WHERE f.person_id = ?1 AND f.kind = 'person' AND f.liked = 1 AND q.club_id IS NOT me.club_id ORDER BY f.rowid LIMIT 1)
             AND (SELECT COUNT(*) FROM preferences WHERE person_id = ?1 AND kind = 'person' AND liked = 1) >= ?3
             AND NOT EXISTS (SELECT 1 FROM preferences WHERE person_id = ?1 AND kind = 'person' AND target_id = ?2)",
            params![a, b, MAX_FRIENDS],
        )?;
        self.world.conn.execute(
            "INSERT INTO preferences (person_id, kind, target_id, liked)
             SELECT ?1, 'person', ?2, 1
             WHERE (SELECT COUNT(*) FROM preferences WHERE person_id = ?1 AND kind = 'person' AND liked = 1) < ?3
               AND NOT EXISTS (SELECT 1 FROM preferences WHERE person_id = ?1 AND kind = 'person' AND target_id = ?2)",
            params![a, b, MAX_FRIENDS],
        )?;
        Ok(())
    }

    /// Os laços que a temporada criou: a 15/6 nos clubes da Europa e a 15/12 nos de ano civil.
    pub(super) fn bonds_day(&mut self) -> Result<()> {
        let kind = match &self.date[5..] {
            "06-15" => SeasonKind::European,
            "12-15" => SeasonKind::Calendar,
            _ => return Ok(()),
        };
        let since = date::add_days(&self.date, -365).unwrap_or_default();
        let long_ago = date::add_days(&self.date, -MATES_DAYS).unwrap_or_default();
        let clubs: Vec<i32> = self
            .world
            .conn
            .prepare(&format!("SELECT id FROM clubs WHERE division_id IN ({}) ORDER BY id", self.managed_sql(Some(kind))))?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut rng = self.season_rng(0xB0_4D5);
        for club in clubs {
            // Os sorteios saem sempre, para um clube não mexer nos dos outros
            let (with_coach, with_mate) = (uniform(&mut rng) < BOND_CHANCE, uniform(&mut rng) < MATES_CHANCE);
            let coach: Option<(i32, Option<String>)> = rusqlite::OptionalExtension::optional(self.world.conn.query_row(
                "SELECT id, club_joined FROM people WHERE club_id = ? AND club_job = 5 LIMIT 1",
                [club],
                |r| Ok((r.get(0)?, r.get(1)?)),
            ))?;
            // Os titulares da temporada que ainda lá estão, do melhor para o pior
            let regulars = |from: &str| -> Result<Vec<(i32, f64, Option<i32>, bool)>> {
                Ok(self
                    .world
                    .conn
                    .prepare_cached(
                        "SELECT p.id, AVG(m.rating) AS mean, p.nation_id, COALESCE(p.club_joined, '') < ?4
                         FROM player_matches m JOIN people p ON p.id = m.person_id
                         WHERE m.club = ?1 AND m.date >= ?2 AND m.sub = 0 AND p.club_id = ?1 AND COALESCE(p.temperament, 10) >= ?5
                         GROUP BY p.id HAVING COUNT(*) >= ?3 ORDER BY mean DESC, p.id",
                    )?
                    .query_map(params![club, from, BOND_STARTS, long_ago, EASY_TEMPER], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                    })?
                    .collect::<rusqlite::Result<_>>()?)
            };
            if with_coach && let Some((coach, joined)) = coach {
                // Só contam os jogos com ele
                let from = joined.filter(|j| *j > since).unwrap_or_else(|| since.clone());
                let known = self.liked_by(coach)?;
                if let Some(best) = regulars(&from)?.iter().find(|p| p.1 >= BOND_RATING && !known.contains(&p.0)) {
                    self.befriend(coach, best.0)?;
                    self.befriend(best.0, coach)?;
                }
            }
            if with_mate {
                let old: Vec<_> = regulars(&since)?.into_iter().filter(|p| p.3).collect();
                let pair =
                    old.iter().enumerate().find_map(|(i, a)| old[i + 1..].iter().find(|b| a.2.is_some() && a.2 == b.2).map(|b| (a.0, b.0)));
                if let Some((a, b)) = pair {
                    self.befriend(a, b)?;
                    self.befriend(b, a)?;
                }
            }
        }
        self.unsaved = true;
        Ok(())
    }

    /// Os modelos e os favoritos no perfil do técnico.
    pub(super) fn fill_taste(&self, p: &mut PersonProfile) -> Result<()> {
        let Some(style) = p.staff.as_mut().and_then(|s| s.style.as_mut()) else { return Ok(()) };
        for (position, id) in self.models_of(p.id)? {
            let label = MODEL_NAMES.get(position).copied().unwrap_or_default();
            style.models.push(format!("{} ({label})", self.person_name(id)?));
        }
        for id in self.liked_by(p.id)? {
            style.favourites.push(self.person_name(id)?);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_by_role_and_likeness() {
        for (slot, position) in
            [("GR", 0), ("D C", 2), ("D D", 7), ("AL E", 7), ("M C", 4), ("M E", 5), ("A D", 5), ("A C", 6), ("MA C", 5)]
        {
            assert_eq!(model_position(slot), position, "{slot}");
        }
        let v = |n: i32| vec![Some(n); 4];
        assert_eq!((likeness(&v(10), &v(11)), likeness(&v(10), &v(16)), likeness(&v(10), &[None; 4])), (10, 0, 0));
        assert!(likeness(&v(10), &v(13)) > likeness(&v(10), &v(14)));
    }

    /// Uma temporada boa com o técnico faz dos dois favoritos um do outro, sem repetir nem passar de 3.
    #[test]
    fn a_good_season_makes_friends() {
        let Some(path) = crate::World::locate(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = crate::TempDir::new(format!("nextcm-lacos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let new = crate::NewGame {
            save_name: "Lacos".into(),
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
        let mut g = Game::create(&path, &dir, &new, 3).unwrap();
        // Os modelos do banco vieram com o jogo
        let models: i64 = g.world.conn.query_row("SELECT COUNT(*) FROM player_models", [], |r| r.get(0)).unwrap();
        assert!(models > 300, "{models}");
        // Todos os clubes europeus com um jogador de 30 jogos e nota 7,5
        let clubs = g.managed_sql(Some(SeasonKind::European));
        let stars = format!(
            "SELECT MIN(p.id) AS id, p.club_id AS club FROM people p JOIN clubs c ON c.id = p.club_id
             WHERE c.division_id IN ({clubs}) AND p.is_player = 1 AND COALESCE(p.temperament, 10) >= 8 GROUP BY p.club_id"
        );
        g.world.conn.execute_batch("DELETE FROM preferences").unwrap();
        for n in 0..30 {
            g.world
                .conn
                .execute(
                    &format!(
                        "INSERT INTO player_matches (person_id, fixture, date, competition, club, rating, goals, assists)
                         SELECT id, ?, '2026-03-01', 1, club, 7.5, 0, 0 FROM ({stars})"
                    ),
                    [900_000 + n],
                )
                .unwrap();
        }
        g.world.conn.execute("UPDATE people SET club_joined = '2024-07-01' WHERE club_job = 5", []).unwrap();
        g.date = "2026-06-15".into();
        g.bonds_day().unwrap();
        let count = |g: &Game| -> (i64, i64) {
            g.world
                .conn
                .query_row(
                    "SELECT COUNT(*), COALESCE(SUM(EXISTS (SELECT 1 FROM preferences b WHERE b.person_id = a.target_id AND b.target_id = a.person_id)), 0)
                     FROM preferences a",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap()
        };
        let (all, mutual) = count(&g);
        assert!(all >= 100 && all == mutual, "{all} {mutual}");
        let most: i64 = {
            for _ in 0..4 {
                g.bonds_day().unwrap();
            }
            g.world.conn.query_row("SELECT MAX(n) FROM (SELECT COUNT(*) n FROM preferences GROUP BY person_id)", [], |r| r.get(0)).unwrap()
        };
        assert_eq!(most, 1, "o mesmo par não se repete");
        // Com 3 favoritos, o novo entra no lugar do mais antigo que já não está com ele
        let club = |id: i32, c: i32| g.world.conn.execute("UPDATE people SET club_id = ? WHERE id = ?", [c, id]).unwrap();
        let ids: Vec<i32> = g.ids("SELECT id FROM people WHERE id > ? AND is_player = 1 ORDER BY id LIMIT 5", 0).unwrap();
        g.world.conn.execute("DELETE FROM preferences", []).unwrap();
        ids.iter().for_each(|&id| {
            club(id, 7568);
        });
        ids[1..4].iter().for_each(|&id| g.befriend(ids[0], id).unwrap());
        g.befriend(ids[0], ids[4]).unwrap();
        assert_eq!(g.liked_by(ids[0]).unwrap(), ids[1..4], "ainda trabalha com os três");
        club(ids[2], 8011);
        g.befriend(ids[0], ids[4]).unwrap();
        assert_eq!(g.liked_by(ids[0]).unwrap(), [ids[1], ids[3], ids[4]]);
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

//! Confiança da torcida por assunto (5.0, item 9): as abas Resumo, Competições, Finanças, Partidas,
//! Contratações e Jogadores da Confiança da Diretoria, cada uma com um porta-voz, o nível (0–100) e
//! as frases. A torcida mexe um pouco na Diretoria e na moral de quem ela critica ou pede no dia 1
//! de cada mês. Números combinados com o usuário, em docs/roadmap/5.0-features-plus.md.

use rand_chacha::ChaCha8Rng;
use rand_core::{RngCore, SeedableRng};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use ts_rs::TS;

use super::Game;
use super::board::BoardLine;
use super::friendlies::CLUB_FRIENDLY;
use crate::{Result, date};

/// Save 91: o que a torcida achou de cada chegada e saída.
pub(super) const FANS_SCHEMA: &str = "CREATE TABLE fan_moves (id INTEGER PRIMARY KEY, club_id INTEGER NOT NULL, date TEXT NOT NULL,
    person_id INTEGER NOT NULL, delta INTEGER NOT NULL, text TEXT NOT NULL);";

/// Um nome de reputação acima do elenco, vender um ídolo (ou um dos mais valiosos) e, a mais,
/// vender para um rival.
const NAME_SIGNED: i32 = 4;
pub(super) const IDOL_SOLD: i32 = 8;
const RIVAL_SALE: i32 = 6;
/// Os ídolos: os que têm mais jogos e gols pelo clube, com um mínimo de jogos.
const IDOLS: usize = 3;
const IDOL_APPS: i32 = 50;
/// A Diretoria ouve a torcida abaixo e acima disto (±1 de confiança por mês).
const ANGRY: i32 = 30;
const HAPPY: i32 = 75;
/// As notas: a média dos últimos 5 jogos (dos últimos 2 meses, para não contar a temporada
/// passada); o reserva foi titular em até 2 deles.
const GAMES: usize = 5;
const RECENT_DAYS: i32 = 60;
const BAD: f64 = 6.3;
const GOOD: f64 = 7.2;
const RESERVE_STARTS: usize = 2;
/// Moral (de 1 a 20) do criticado e do reserva pedido, uma vez por mês.
const CRITICISED_MORALE: i32 = -3;
const WANTED_MORALE: i32 = 2;

/// Um assunto da torcida.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct FanTopic {
    /// "summary", "competitions", "finances", "matches", "signings" ou "players".
    pub key: String,
    pub label: String,
    /// O porta-voz da torcida neste assunto.
    pub speaker: String,
    /// Nível de 0 a 100.
    pub level: i32,
    /// As frases, a principal primeiro.
    pub lines: Vec<BoardLine>,
}

/// A forma recente de um jogador do elenco.
struct Form {
    id: i32,
    name: String,
    rating: f64,
    reserve: bool,
}

/// Uma frase da torcida, com os jogadores dela.
fn say(text: String, players: Vec<(i32, String)>) -> BoardLine {
    BoardLine { kind: "fans".into(), label: String::new(), text, level: None, players }
}

/// Uma das três frases pelo nível.
fn by_level<'a>(level: i32, good: &'a str, fair: &'a str, bad: &'a str) -> &'a str {
    match level {
        65.. => good,
        40..=64 => fair,
        _ => bad,
    }
}

/// O pior da forma, se a média for má.
fn criticised(form: &[Form]) -> Option<&Form> {
    form.first().filter(|f| f.rating < BAD)
}

/// O melhor dos reservas, se a média for boa.
fn wanted(form: &[Form]) -> Option<&Form> {
    form.iter().rev().find(|f| f.reserve && f.rating >= GOOD)
}

impl Game {
    /// Os ídolos da torcida no elenco (sem os emprestados ao clube).
    fn fan_idols(&self) -> Result<Vec<(i32, String)>> {
        Ok(self
            .world
            .conn
            .prepare_cached(
                "WITH squad AS (SELECT id, display_name FROM people WHERE club_id = ?1 AND is_player = 1
                                AND id NOT IN (SELECT person_id FROM loans) AND id NOT IN (SELECT person_id FROM ghosts)),
                      games AS (SELECT person_id, apps, goals FROM career_history
                                WHERE club_id = ?1 AND person_id IN (SELECT id FROM squad)
                                UNION ALL
                                SELECT person_id, COUNT(*), SUM(goals) FROM player_matches
                                WHERE club = ?1 AND person_id IN (SELECT id FROM squad) GROUP BY person_id)
                 SELECT s.id, s.display_name FROM squad s JOIN games g ON g.person_id = s.id
                 GROUP BY s.id HAVING SUM(g.apps) >= ?2 ORDER BY SUM(g.apps) + SUM(g.goals) DESC, s.id LIMIT ?3",
            )?
            .query_map(params![self.club_id, IDOL_APPS, IDOLS as i64], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }

    fn fan_move(&self, person: i32, delta: i32, text: &str) -> Result<()> {
        self.change_fans(delta)?;
        self.world.conn.execute(
            "INSERT INTO fan_moves (club_id, date, person_id, delta, text) VALUES (?, ?, ?, ?, ?)",
            params![self.club_id, self.date, person, delta, text],
        )?;
        Ok(())
    }

    /// Antes de vender um jogador: a torcida sente a falta de um ídolo (ou de um dos mais
    /// valiosos, `valuable`) e não perdoa a venda a um rival. Devolve se ela não gostou.
    pub(super) fn fans_on_sale(&self, person: i32, valuable: bool, buyer: Option<i32>) -> Result<bool> {
        let idol = self.fan_idols()?.iter().any(|i| i.0 == person);
        let rival = match buyer {
            Some(b) if self.are_rivals(b, self.club_id)? => Some(self.club(b).short_name),
            _ => None,
        };
        let delta = if idol || valuable { IDOL_SOLD } else { 0 } + if rival.is_some() { RIVAL_SALE } else { 0 };
        if delta == 0 {
            return Ok(false);
        }
        let name = self.person_name(person)?;
        let what = if idol {
            format!("do ídolo {name}")
        } else if valuable {
            format!("de {name}, um dos melhores do elenco,")
        } else {
            format!("de {name}")
        };
        let text = match rival {
            Some(r) => format!("A torcida não perdoa a venda {what} ao rival {r}."),
            None => format!("A torcida não gostou da venda {}.", what.trim_end_matches(',')),
        };
        self.fan_move(person, -delta, &text)?;
        Ok(true)
    }

    /// Depois de um jogador chegar: a torcida gosta de quem tem mais reputação do que a média dos
    /// 11 mais conhecidos do elenco; numa contratação sonante, gosta pelo menos de `big`.
    pub(super) fn fans_on_signing(&self, person: i32, big: i32) -> Result<()> {
        let named: bool = self.world.conn.query_row(
            "SELECT COALESCE((SELECT current_reputation FROM players WHERE person_id = ?1), 0) >
                    (SELECT COALESCE(AVG(rep), 0) FROM (SELECT COALESCE(pl.current_reputation, 0) AS rep
                     FROM people p JOIN players pl ON pl.person_id = p.id
                     WHERE p.club_id = ?2 AND p.is_player = 1 AND p.id <> ?1 ORDER BY rep DESC LIMIT 11))",
            params![person, self.club_id],
            |r| r.get(0),
        )?;
        let delta = if named { NAME_SIGNED.max(big) } else { big };
        if delta == 0 {
            return Ok(());
        }
        let text = format!("A torcida gostou da chegada de {}.", self.person_name(person)?);
        self.fan_move(person, delta, &text)
    }

    /// A média dos últimos 5 jogos de cada um do elenco (só quem tem 5 nos últimos 2 meses), da
    /// pior para a melhor.
    fn fan_form(&self) -> Result<Vec<Form>> {
        let since = date::add_days(&self.date, -RECENT_DAYS).unwrap_or_default();
        let rows: Vec<(i32, String, f64, bool)> = self
            .world
            .conn
            .prepare_cached(
                "SELECT id, display_name, rating, sub FROM (
                     SELECT p.id, p.display_name, m.rating, m.sub,
                            ROW_NUMBER() OVER (PARTITION BY p.id ORDER BY m.date DESC, m.fixture DESC) AS n
                     FROM people p JOIN player_matches m ON m.person_id = p.id AND m.club = p.club_id
                     WHERE p.club_id = ? AND p.is_player = 1 AND m.date >= ?)
                 WHERE n <= ? ORDER BY id",
            )?
            .query_map(params![self.club_id, since, GAMES as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut out: Vec<Form> = rows
            .chunk_by(|a, b| a.0 == b.0)
            .filter(|g| g.len() == GAMES)
            .map(|g| Form {
                id: g[0].0,
                name: g[0].1.clone(),
                rating: g.iter().map(|r| r.2).sum::<f64>() / GAMES as f64,
                reserve: g.iter().filter(|r| !r.3).count() <= RESERVE_STARTS,
            })
            .collect();
        out.sort_by(|a, b| a.rating.total_cmp(&b.rating).then(a.id.cmp(&b.id)));
        Ok(out)
    }

    /// No dia 1 de cada mês: a moral do jogador mais criticado e do reserva mais pedido. Devolve o
    /// peso da torcida na confiança da Diretoria.
    pub(super) fn fans_month(&mut self) -> Result<i32> {
        let form = self.fan_form()?;
        if let Some(f) = criticised(&form) {
            self.change_morale(f.id, CRITICISED_MORALE);
        }
        if let Some(f) = wanted(&form) {
            self.change_morale(f.id, WANTED_MORALE);
        }
        let fans: i32 = self.world.conn.query_row("SELECT fans FROM board WHERE id = 1", [], |r| r.get(0))?;
        Ok((fans > HAPPY) as i32 - (fans < ANGRY) as i32)
    }

    /// O porta-voz de um assunto: o nome de um e o apelido de outro do país do clube, sempre o
    /// mesmo (só conta quem já existia no começo do jogo, com id abaixo do treinador).
    fn fan_speaker(&self, topic: u64) -> Result<String> {
        let mut rng = ChaCha8Rng::seed_from_u64(self.seed as u64 ^ ((self.club_id as u64) << 8) ^ topic ^ 0x70C1_DA00);
        let max = self.manager_id.max(1);
        let mut pick = |column: &str| -> Result<String> {
            let from = (rng.next_u64() % max as u64) as i32;
            Ok(self
                .world
                .conn
                .query_row(
                    &format!(
                        "SELECT {column} FROM people WHERE nation_id IS (SELECT nation_id FROM clubs WHERE id = ?1) AND {column} <> ''
                         AND id < ?3 ORDER BY id < ?2, id LIMIT 1"
                    ),
                    params![self.club_id, from, max],
                    |r| r.get(0),
                )
                .optional()?
                .unwrap_or_default())
        };
        let first = pick("first_name")?;
        let last = pick("second_name")?;
        Ok(format!("{} {last}", first.split_whitespace().next().unwrap_or("João")).trim().to_string())
    }

    /// Competições: a posição na liga contra a que a Diretoria espera.
    fn fans_on_league(&self) -> Result<(i32, String)> {
        let target: i32 = self.world.conn.query_row("SELECT target FROM board WHERE id = 1", [], |r| r.get(0))?;
        let row = self
            .division_of(self.club_id)?
            .and_then(|d| self.table(d).into_iter().find(|r| r.club.id == self.club_id && r.played >= 4).map(|r| (d, r)));
        let Some((division, row)) = row else {
            return Ok((60, "A torcida espera os primeiros jogos da liga para avaliar a campanha.".into()));
        };
        let level = (60 + 6 * (target - row.position)).clamp(0, 100);
        let mood = by_level(
            level,
            "A torcida está empolgada com a campanha",
            "A torcida aceita a campanha, mas quer mais",
            "A torcida está decepcionada com a campanha",
        );
        Ok((level, format!("{mood}: o time está em {}º lugar ({}).", row.position, self.competition_name(division))))
    }

    /// Partidas: os últimos 5 resultados oficiais.
    fn fans_on_results(&self) -> (i32, String) {
        let mut games: Vec<(&str, i32)> = self
            .matches
            .iter()
            .filter(|m| m.competition_id != CLUB_FRIENDLY && (m.home_id == self.club_id || m.away_id == self.club_id))
            .filter_map(|m| {
                let (h, a) = m.result?;
                let diff = (h as i32 - a as i32).signum();
                Some((m.date.as_str(), if m.home_id == self.club_id { diff } else { -diff }))
            })
            .collect();
        games.sort();
        let last = &games[games.len().saturating_sub(GAMES)..];
        if last.is_empty() {
            return (50, "A torcida está ansiosa pelo primeiro jogo.".into());
        }
        let count = |v: i32, one: &str, many: &str| {
            let n = last.iter().filter(|g| g.1 == v).count();
            format!("{n} {}", if n == 1 { one } else { many })
        };
        let level = 50 + 10 * last.iter().map(|g| g.1).sum::<i32>();
        let mood = by_level(
            level,
            "A torcida está feliz com os resultados",
            "A torcida acha os resultados irregulares",
            "A torcida está irritada com os resultados",
        );
        let text = format!(
            "{mood}. Últimos jogos: {}, {} e {}.",
            count(1, "vitória", "vitórias"),
            count(0, "empate", "empates"),
            count(-1, "derrota", "derrotas")
        );
        (level, text)
    }

    /// Contratações: quem chegou e saiu no último ano.
    fn fans_on_market(&self) -> Result<(i32, Vec<BoardLine>)> {
        let since = date::add_days(&self.date, -365).unwrap_or_default();
        let moves: Vec<(i32, i32, String)> = self
            .world
            .conn
            .prepare_cached("SELECT person_id, delta, text FROM fan_moves WHERE club_id = ? AND date > ? ORDER BY date DESC, id DESC")?
            .query_map(params![self.club_id, since], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let level = (50 + 3 * moves.iter().map(|m| m.1).sum::<i32>()).clamp(0, 100);
        let text = if moves.is_empty() {
            "A torcida não tem opinião sobre o mercado: ninguém de nome chegou e nenhum ídolo saiu."
        } else {
            by_level(
                level,
                "A torcida aprova o trabalho do clube no mercado.",
                "A torcida está dividida sobre o trabalho do clube no mercado.",
                "A torcida está revoltada com o trabalho do clube no mercado.",
            )
        };
        let mut lines = vec![say(text.into(), Vec::new())];
        for (id, _, text) in moves.into_iter().take(6) {
            lines.push(say(text, vec![(id, self.person_name(id)?)]));
        }
        Ok((level, lines))
    }

    /// Jogadores: a forma do elenco, quem ela critica, quem pede e os ídolos.
    fn fans_on_players(&self) -> Result<(i32, Vec<BoardLine>)> {
        let form = self.fan_form()?;
        let (level, text) = if form.is_empty() {
            (50, "A torcida ainda não viu jogos suficientes para avaliar os jogadores.")
        } else {
            let mean = form.iter().map(|f| f.rating).sum::<f64>() / form.len() as f64;
            let level = (50.0 + 40.0 * (mean - 6.7)).clamp(0.0, 100.0) as i32;
            let text = by_level(
                level,
                "A torcida está encantada com a forma dos jogadores.",
                "A torcida não tem queixas da forma dos jogadores.",
                "A torcida acha que os jogadores estão devendo.",
            );
            (level, text)
        };
        let mut lines = vec![say(text.into(), Vec::new())];
        let rating = |f: &Form| format!("{:.2}", f.rating).replace('.', ",");
        if let Some(f) = criticised(&form) {
            let text = format!("A torcida pega no pé de {}: média {} nos últimos {GAMES} jogos.", f.name, rating(f));
            lines.push(say(text, vec![(f.id, f.name.clone())]));
        }
        if let Some(f) = wanted(&form) {
            let text = format!("A torcida pede {} no time titular: média {} nos últimos {GAMES} jogos.", f.name, rating(f));
            lines.push(say(text, vec![(f.id, f.name.clone())]));
        }
        let idols = self.fan_idols()?;
        if !idols.is_empty() {
            let names: Vec<String> = idols.iter().map(|i| i.1.clone()).collect();
            lines.push(say(format!("Ídolos da torcida: {}.", super::season::join_names(&names)), idols));
        }
        Ok((level, lines))
    }

    /// As abas da torcida. `money` é o nível das finanças (o mesmo da Diretoria) e `fans` a
    /// satisfação geral.
    pub(super) fn fan_topics(&self, fans: i32, money: i32) -> Result<Vec<FanTopic>> {
        let one = |(level, text): (i32, String)| (level, vec![say(text, Vec::new())]);
        let summary = match fans {
            f if f > HAPPY => "A torcida está do seu lado.",
            50.. => "A torcida está contente com o rumo do clube.",
            ANGRY.. => "A torcida começa a ficar impaciente.",
            _ => "A torcida está descontente e cobra a Diretoria.",
        };
        let finances = by_level(
            money,
            "A torcida não tem queixas das finanças do clube.",
            "A torcida acha que as finanças do clube estão sob controle.",
            "A torcida está preocupada com as finanças do clube.",
        );
        [
            ("summary", "Resumo", one((fans, summary.into()))),
            ("competitions", "Competições", one(self.fans_on_league()?)),
            ("finances", "Finanças", one((money, finances.into()))),
            ("matches", "Partidas", one(self.fans_on_results())),
            ("signings", "Contratações", self.fans_on_market()?),
            ("players", "Jogadores", self.fans_on_players()?),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (key, label, (level, lines)))| {
            Ok(FanTopic { key: key.into(), label: label.into(), speaker: self.fan_speaker(i as u64)?, level, lines })
        })
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PALMEIRAS: i32 = 7568;
    const ROMA: i32 = 8609;

    #[test]
    fn fans_judge_the_market_and_the_players() {
        let Some(path) = crate::World::locate(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = crate::TempDir::new(format!("nextcm-torcida-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let new = crate::NewGame {
            save_name: "Torcida".into(),
            first_name: "A".into(),
            last_name: "B".into(),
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
        let fans = |g: &Game| g.board_confidence().unwrap().fans;
        let set_fans = |g: &Game, v: i32| g.world.conn.execute("UPDATE board SET fans = ?", [v]).unwrap();
        let topic = |g: &Game, key: &str| g.board_confidence().unwrap().supporters.into_iter().find(|t| t.key == key).unwrap();

        let all = g.board_confidence().unwrap().supporters;
        let keys: Vec<&str> = all.iter().map(|t| t.key.as_str()).collect();
        assert_eq!(keys, ["summary", "competitions", "finances", "matches", "signings", "players"]);
        assert!(all.iter().all(|t| t.speaker.contains(' ') && !t.lines.is_empty()), "{all:?}");
        assert_eq!(all[0].speaker, topic(&g, "summary").speaker, "sempre o mesmo");

        // Três do elenco fora dos mais valiosos: um ídolo, um sem história no clube e um nome
        let valuable = g.valuable_players().unwrap();
        let squad: Vec<i32> = g
            .world
            .conn
            .prepare("SELECT id FROM people WHERE club_id = ? AND is_player = 1 AND id NOT IN (SELECT person_id FROM loans) ORDER BY id")
            .unwrap()
            .query_map([PALMEIRAS], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let mut others = squad.into_iter().filter(|id| !valuable.contains(id));
        let (idol, modest, star) = (others.next().unwrap(), others.next().unwrap(), others.next().unwrap());
        g.world.conn.execute("DELETE FROM career_history WHERE person_id = ?", [modest]).unwrap();
        g.world
            .conn
            .execute(
                "INSERT INTO career_history (person_id, year, club_id, on_loan, apps, goals) VALUES (?, 2020, ?, 0, 900, 90)",
                [idol, PALMEIRAS],
            )
            .unwrap();

        // As vendas: o modesto só custa se for para um rival; o ídolo, as duas coisas
        let rival: i32 = g.world.conn.query_row("SELECT rival1_id FROM clubs WHERE id = ?", [PALMEIRAS], |r| r.get(0)).unwrap();
        let confidence = g.board_view().unwrap().confidence;
        set_fans(&g, 60);
        assert!(g.idol_sold(modest, Some(ROMA)).unwrap().is_none());
        assert_eq!(fans(&g), 60);
        assert!(g.idol_sold(modest, Some(rival)).unwrap().is_some());
        assert_eq!(fans(&g), 60 - RIVAL_SALE);
        assert!(g.idol_sold(idol, Some(rival)).unwrap().is_some());
        let left = 60 - 2 * RIVAL_SALE - IDOL_SOLD;
        assert_eq!(fans(&g), left);
        assert_eq!(g.board_view().unwrap().confidence, confidence, "a Diretoria só sente os valiosos");
        let t = topic(&g, "signings");
        assert!(t.level < 40 && t.lines[1].text.contains("do ídolo") && t.lines.len() == 3, "{t:?}");

        // As chegadas: um nome acima do elenco conta uma vez, mesmo numa contratação sonante
        let reputation = |g: &Game, id: i32, v: i32| {
            g.world.conn.execute("UPDATE players SET current_reputation = ? WHERE person_id = ?", [v, id]).unwrap()
        };
        reputation(&g, star, 200);
        g.fans_on_signing(star, 3).unwrap();
        assert_eq!(fans(&g), left + NAME_SIGNED);
        reputation(&g, modest, 1);
        g.fans_on_signing(modest, 0).unwrap();
        assert_eq!(topic(&g, "signings").lines.len(), 4);

        // As notas: o titular mal e o reserva bem aparecem na aba e mexem na moral
        for (id, rating, sub) in [(modest, 5.9, false), (star, 7.5, true), (idol, 7.9, false)] {
            for i in 0..5 {
                g.world
                    .conn
                    .execute(
                        "INSERT INTO player_matches (person_id, fixture, date, competition, club, goals, assists, rating, sub)
                         VALUES (?, ?, ?, 1, ?, 0, 0, ?, ?)",
                        params![id, 900_000 + i, g.date, PALMEIRAS, rating, sub],
                    )
                    .unwrap();
            }
        }
        let t = topic(&g, "players");
        assert!(t.lines[1].text.contains("pega no pé") && t.lines[1].players[0].0 == modest, "{t:?}");
        assert!(t.lines[2].text.contains("pede") && t.lines[2].players[0].0 == star, "{t:?}");
        assert!(t.lines[3].players.iter().any(|p| p.0 == idol), "{t:?}");
        for (fans, weight) in [(29, -1), (30, 0), (75, 0), (76, 1)] {
            set_fans(&g, fans);
            for id in [modest, star] {
                g.squads.states.entry(id).or_default().morale = 12;
            }
            assert_eq!(g.fans_month().unwrap(), weight, "{fans}");
            assert_eq!(g.squads.states[&modest].morale, 12 + CRITICISED_MORALE);
            assert_eq!(g.squads.states[&star].morale, 12 + WANTED_MORALE);
        }
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

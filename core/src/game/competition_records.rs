//! Os recordes de uma competição (o Histórico do CM): os de sempre e os da temporada em curso
//! (Registros), e o recordista de cada temporada em Público, Resultados, Sequências, Equipes e
//! Jogadores. Tudo sai dos jogos guardados (`fixtures`, `player_matches`) e do Historial dos
//! campeões; o público é a mesma conta da bilheteira (sempre o mesmo para cada jogo).

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;
use ts_rs::TS;

use super::Game;
use super::season::age_on;
use crate::league::Match;
use crate::regulation::{self, StageKind};
use crate::{Result, date};

/// Um recorde: o texto como no CM ("103 - Inter") e a temporada em que foi feito.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct RecordEntry {
    pub season: String,
    pub text: String,
    /// O clube ou o jogador do recorde, para abrir a ficha.
    pub club: Option<i32>,
    pub person: Option<i32>,
}

/// Um recorde e os recordistas de cada temporada.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct RecordCategory {
    pub key: String,
    /// A aba: "titles", "teams", "crowd", "results", "streaks" ou "players".
    pub group: String,
    pub label: String,
    /// O de sempre.
    pub best: Option<RecordEntry>,
    /// O da temporada em curso.
    pub current: Option<RecordEntry>,
    /// Um por temporada, da mais recente para a mais antiga.
    pub seasons: Vec<RecordEntry>,
}

/// Uma linha candidata: (valor para comparar, texto, clube, jogador).
pub(super) type Pick = (f64, String, Option<i32>, Option<i32>);

/// O melhor da lista (no empate, o primeiro).
pub(super) fn top(items: impl IntoIterator<Item = Pick>) -> Option<Pick> {
    items.into_iter().fold(None, |best: Option<Pick>, p| if best.as_ref().is_none_or(|b| p.0 > b.0) { Some(p) } else { best })
}

/// "2026-09-26" → "26.9.26", como as datas dos recordes do CM.
pub(super) fn short(d: &str) -> String {
    let n = |r: std::ops::Range<usize>| d.get(r).and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    format!("{}.{}.{:02}", n(8..10), n(5..7), n(2..4))
}

/// O dia do nascimento, para desempatar os da mesma idade (sem ele, o meio do ano).
pub(super) fn born_day(birth: Option<&str>, year: Option<i32>) -> f64 {
    let b = birth.filter(|b| b.len() >= 10).map_or_else(|| format!("{}-07-01", year.unwrap_or(1990)), str::to_string);
    let n = |r: std::ops::Range<usize>| b.get(r).and_then(|s| s.parse::<u32>().ok()).unwrap_or(1);
    date::days_from_civil(n(0..4) as i32, n(5..7), n(8..10)) as f64
}

/// Os números de um jogador numa temporada.
#[derive(Default)]
struct Agg {
    name: String,
    club: i32,
    games: i64,
    goals: i64,
    assists: i64,
    rating: f64,
    mom: i64,
    yellows: i64,
    reds: i64,
    birth: Option<String>,
    birth_year: Option<i32>,
    first: String,
}

/// Os jogos de um clube numa série: tamanho, primeiro e último dia.
#[derive(Clone, Default)]
struct Run {
    len: i32,
    from: String,
    to: String,
}

impl Game {
    /// Os recordes de uma competição (a aba Histórico).
    pub fn competition_records(&self, comp: i32) -> Result<Vec<RecordCategory>> {
        let league = regulation::get(comp).and_then(|r| r.stages.first()).is_some_and(|s| s.kind == StageKind::League);
        let mut played: Vec<&Match> = self.matches.iter().filter(|m| m.competition_id == comp && m.result.is_some()).collect();
        played.sort_by(|a, b| a.date.cmp(&b.date).then(a.id.cmp(&b.id)));
        let mut by_season: BTreeMap<i32, Vec<&Match>> = BTreeMap::new();
        for m in &played {
            by_season.entry(regulation::season_of(comp, &m.date)).or_default().push(m);
        }
        let current = self.current_season(comp);
        let by_id: HashMap<i32, &Match> = played.iter().map(|m| (m.id, *m)).collect();
        let name = |club: i32| self.club(club).short_name;
        let game_text = |m: &Match| {
            let (h, a) = m.result.unwrap_or_default();
            format!("{h}-{a} - {} v {} {}", name(m.home_id), name(m.away_id), short(&m.date))
        };

        // Os jogadores: uma linha por jogo
        type Row = (i32, i32, String, i32, f64, i64, i64, i64, Option<i64>, String, Option<String>, Option<i32>);
        let rows: Vec<Row> = self
            .world
            .conn
            .prepare_cached(
                "SELECT m.person_id, m.club, m.date, m.fixture, m.rating, m.goals, m.assists, m.mom, m.cards,
                        p.display_name, p.birth_date, p.birth_year
                 FROM player_matches m JOIN people p ON p.id = m.person_id WHERE m.competition = ? ORDER BY m.date, m.fixture, m.person_id",
            )?
            .query_map([comp], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                    r.get(10)?,
                    r.get(11)?,
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        // Por temporada: os números de cada jogador, os cartões de cada clube e o jogo com mais golos de um jogador
        let mut players: BTreeMap<i32, BTreeMap<i32, Agg>> = BTreeMap::new();
        let mut team_cards: BTreeMap<i32, BTreeMap<i32, (i64, i64)>> = BTreeMap::new();
        let mut hauls: BTreeMap<i32, Vec<Pick>> = BTreeMap::new();
        for (person, club, day, fixture, rating, goals, assists, mom, cards, pname, birth, birth_year) in rows {
            let season = regulation::season_of(comp, &day);
            let a = players.entry(season).or_default().entry(person).or_default();
            if a.games == 0 {
                (a.name, a.birth, a.birth_year, a.first) = (pname.clone(), birth, birth_year, day.clone());
            }
            a.club = club;
            a.games += 1;
            a.goals += goals;
            a.assists += assists;
            a.rating += rating;
            a.mom += mom;
            let (y, r) = match cards.unwrap_or(0) {
                2 => (0, 1),
                1 => (1, 0),
                _ => (0, 0),
            };
            a.yellows += y;
            a.reds += r;
            let t = team_cards.entry(season).or_default().entry(club).or_default();
            t.0 += y;
            t.1 += r;
            if goals > 0 {
                let rival = by_id.get(&fixture).map(|m| if m.home_id == club { m.away_id } else { m.home_id });
                let vs = rival.map(|c| format!(" v {}", name(c))).unwrap_or_default();
                let text = format!("{goals} - {pname} ({}){vs} {}", name(club), short(&day));
                hauls.entry(season).or_default().push((goals as f64, text, Some(club), Some(person)));
            }
        }

        let mut cats: Vec<(&str, &str, &str, Vec<(i32, Pick)>)> = Vec::new();
        let mut add = |key: &'static str, group: &'static str, label: &'static str, list: Vec<(i32, Pick)>| {
            cats.push((key, group, label, list));
        };

        let seasons: Vec<i32> = by_season.keys().copied().collect();
        let mut points = Vec::new();
        let mut gf = Vec::new();
        let mut ga = Vec::new();
        let mut dirty = Vec::new();
        let mut crowd_max = Vec::new();
        let mut crowd_min = Vec::new();
        let mut crowd_avg = Vec::new();
        let mut wins = Vec::new();
        let mut goals = Vec::new();
        let mut streaks: [Vec<(i32, Pick)>; 4] = Default::default();
        for &season in &seasons {
            let games = &by_season[&season];
            // Equipes: pontos e golos (nas ligas, só a fase de pontos corridos)
            let mut table: BTreeMap<i32, (i32, i32, i32)> = BTreeMap::new();
            for m in games.iter().filter(|m| !league || m.stage == 0) {
                let (h, a) = m.result.unwrap_or_default();
                let (ph, pa) = match h.cmp(&a) {
                    std::cmp::Ordering::Greater => (3, 0),
                    std::cmp::Ordering::Equal => (1, 1),
                    std::cmp::Ordering::Less => (0, 3),
                };
                for (club, p, f, c) in [(m.home_id, ph, h, a), (m.away_id, pa, a, h)] {
                    let e = table.entry(club).or_default();
                    (e.0, e.1, e.2) = (e.0 + p, e.1 + f as i32, e.2 + c as i32);
                }
            }
            let line = |v: i32, c: i32| (v as f64, format!("{v} - {}", name(c)), Some(c), None);
            if league {
                points.extend(top(table.iter().map(|(&c, t)| line(t.0, c))).map(|p| (season, p)));
            }
            gf.extend(top(table.iter().map(|(&c, t)| line(t.1, c))).map(|p| (season, p)));
            ga.extend(top(table.iter().map(|(&c, t)| line(t.2, c))).map(|p| (season, p)));
            let cards = team_cards.get(&season).into_iter().flatten();
            dirty.extend(
                top(cards.map(|(&c, &(y, r))| {
                    let text = format!("{} - {y} cartões amarelos / {r} cartões vermelhos", name(c));
                    ((y + 3 * r) as f64, text, Some(c), None)
                }))
                .map(|p| (season, p)),
            );

            // Público
            let crowds: Vec<(&Match, i32)> = games.iter().filter_map(|m| self.attendance(m).ok().map(|n| (*m, n))).collect();
            let crowd = |m: &Match, n: i32, sign: f64| {
                (sign * n as f64, format!("{n} - {} v {} {}", name(m.home_id), name(m.away_id), short(&m.date)), Some(m.home_id), None)
            };
            crowd_max.extend(top(crowds.iter().map(|&(m, n)| crowd(m, n, 1.0))).map(|p| (season, p)));
            crowd_min.extend(top(crowds.iter().map(|&(m, n)| crowd(m, n, -1.0))).map(|p| (season, p)));
            let mut homes: BTreeMap<i32, (i64, i64)> = BTreeMap::new();
            for &(m, n) in crowds.iter().filter(|(m, _)| !m.neutral) {
                let e = homes.entry(m.home_id).or_default();
                (e.0, e.1) = (e.0 + n as i64, e.1 + 1);
            }
            crowd_avg.extend(
                top(homes.iter().map(|(&c, &(sum, n))| {
                    let avg = sum / n.max(1);
                    (avg as f64, format!("{avg} - {}", name(c)), Some(c), None)
                }))
                .map(|p| (season, p)),
            );

            // Resultados
            wins.extend(
                top(games.iter().map(|m| {
                    let (h, a) = m.result.unwrap_or_default();
                    let winner = if h >= a { m.home_id } else { m.away_id };
                    ((h as f64 - a as f64).abs() * 100.0 + h.max(a) as f64, game_text(m), Some(winner), None)
                }))
                .map(|p| (season, p)),
            );
            goals.extend(
                top(games.iter().map(|m| {
                    let (h, a) = m.result.unwrap_or_default();
                    ((h + a) as f64, game_text(m), Some(m.home_id), None)
                }))
                .map(|p| (season, p)),
            );

            // Sequências: vitórias, derrotas, sem perder, sem ganhar (os pênaltis não contam)
            let mut runs: BTreeMap<i32, [(Run, Run); 4]> = BTreeMap::new();
            for m in games {
                let (h, a) = m.result.unwrap_or_default();
                for (club, f, c) in [(m.home_id, h, a), (m.away_id, a, h)] {
                    let hit = [f > c, f < c, f >= c, f <= c];
                    for (i, (now, best)) in runs.entry(club).or_default().iter_mut().enumerate() {
                        if hit[i] {
                            if now.len == 0 {
                                now.from = m.date.clone();
                            }
                            now.len += 1;
                            now.to = m.date.clone();
                            if now.len > best.len {
                                *best = now.clone();
                            }
                        } else {
                            now.len = 0;
                        }
                    }
                }
            }
            for (i, list) in streaks.iter_mut().enumerate() {
                list.extend(
                    top(runs.iter().map(|(&c, r)| {
                        let (now, best) = &r[i];
                        // A série que ainda dura na temporada em curso fica "até ?"
                        let open = season == current && now.len == best.len && now.from == best.from;
                        let end = if open { "?".into() } else { short(&best.to) };
                        let text = if best.len == 1 && !open {
                            format!("1 - {} {}", name(c), short(&best.from))
                        } else {
                            format!("{} - {} {} até {end}", best.len, name(c), short(&best.from))
                        };
                        (best.len as f64, text, Some(c), None)
                    }))
                    .filter(|p| p.0 > 0.0)
                    .map(|p| (season, p)),
                );
            }
        }

        // Jogadores
        let mut scorers = Vec::new();
        let mut haul = Vec::new();
        let mut assists = Vec::new();
        let mut rating = Vec::new();
        let mut moms = Vec::new();
        let mut cards = Vec::new();
        let mut youngest = Vec::new();
        let mut oldest = Vec::new();
        for (&season, list) in &players {
            let who = |id: i32, a: &Agg| (Some(a.club), Some(id), format!("{} ({})", a.name, name(a.club)));
            let best = |value: &dyn Fn(&Agg) -> Option<(f64, String)>| {
                top(list.iter().filter_map(|(&id, a)| {
                    let (v, tail) = value(a)?;
                    let (club, person, w) = who(id, a);
                    Some((v, format!("{w} - {tail}"), club, person))
                }))
                .map(|p| (season, p))
            };
            // Empate: o de menos jogos, como o prêmio de Artilheiro
            scorers.extend(best(&|a| (a.goals > 0).then(|| (a.goals as f64 - a.games as f64 * 0.001, a.goals.to_string()))));
            assists.extend(best(&|a| (a.assists > 0).then(|| (a.assists as f64, a.assists.to_string()))));
            moms.extend(best(&|a| (a.mom > 0).then(|| (a.mom as f64, a.mom.to_string()))));
            cards.extend(best(&|a| {
                (a.yellows + a.reds > 0)
                    .then(|| ((a.yellows + 3 * a.reds) as f64, format!("{} amarelos / {} vermelhos", a.yellows, a.reds)))
            }));
            // A nota média de quem jogou pelo menos metade dos jogos do que mais jogou
            let most = list.values().map(|a| a.games).max().unwrap_or(0);
            rating.extend(best(&|a| {
                let avg = a.rating / a.games.max(1) as f64;
                (a.games * 2 >= most).then(|| (avg, format!("{avg:.2}").replace('.', ",")))
            }));
            let age = |a: &Agg| age_on(a.birth.as_deref(), a.birth_year, &a.first);
            let born = |a: &Agg| born_day(a.birth.as_deref(), a.birth_year);
            youngest.extend(best(&|a| (a.birth.is_some() || a.birth_year.is_some()).then(|| (born(a), format!("{} anos", age(a))))));
            oldest.extend(best(&|a| (a.birth.is_some() || a.birth_year.is_some()).then(|| (-born(a), format!("{} anos", age(a))))));
        }
        for (&season, list) in &hauls {
            haul.extend(top(list.iter().cloned()).map(|p| (season, p)));
        }

        // Títulos: o Historial (os do banco e os ganhos no jogo)
        let titles: Option<(i32, i64)> = self
            .world
            .conn
            .query_row(
                "SELECT winner_id, COUNT(*) n FROM competition_history WHERE competition_id = ? AND winner_id IS NOT NULL
                 GROUP BY winner_id ORDER BY n DESC, MAX(year) DESC LIMIT 1",
                [comp],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok();
        if let Some((club, n)) = titles {
            add("titles", "titles", "Recorde de Títulos", vec![(0, (n as f64, format!("{} - {n}", name(club)), Some(club), None))]);
        }
        add("points", "teams", "Recorde de Pontos", points);
        add("goals_for", "teams", "Recorde de Gols Marcados", gf);
        add("goals_against", "teams", "Recorde de Gols Sofridos", ga);
        add("team_discipline", "teams", "Equipe Pior Disciplinada", dirty);
        add("crowd_max", "crowd", "Maior Público", crowd_max);
        add("crowd_min", "crowd", "Menor Público", crowd_min);
        add("crowd_avg", "crowd", "Maior Média de Público", crowd_avg);
        add("biggest_win", "results", "Maior Vitória", wins);
        add("most_goals", "results", "Jogo Com Mais Gols", goals);
        let [w, l, u, n] = streaks;
        add("win_streak", "streaks", "Maior Série de Vitórias", w);
        add("loss_streak", "streaks", "Maior Série de Derrotas", l);
        add("unbeaten", "streaks", "Maior Série de Jogos sem Perder", u);
        add("winless", "streaks", "Maior Série de Jogos sem Ganhar", n);
        add("top_scorer", "players", "Artilheiro", scorers);
        add("haul", "players", "Mais Gols Num Jogo", haul);
        add("assists", "players", "Mais Assistências", assists);
        add("rating", "players", "Melhor Classificação Média", rating);
        add("mom", "players", "Mais Vezes Homem do Jogo", moms);
        add("discipline", "players", "Pior Disciplina", cards);
        add("youngest", "players", "Jogador Mais Novo", youngest);
        add("oldest", "players", "Jogador Mais Velho", oldest);

        let label = |season: i32| if season == 0 { String::new() } else { regulation::season_label(comp, season) };
        let line = |season: i32, p: &Pick| RecordEntry { season: label(season), text: p.1.clone(), club: p.2, person: p.3 };
        Ok(cats
            .into_iter()
            .filter(|c| !c.3.is_empty())
            .map(|(key, group, title, list)| {
                let best = list.iter().fold(None, |b: Option<&(i32, Pick)>, x| if b.is_none_or(|b| x.1.0 > b.1.0) { Some(x) } else { b });
                RecordCategory {
                    key: key.into(),
                    group: group.into(),
                    label: title.into(),
                    best: best.map(|(s, p)| line(*s, p)),
                    current: list.iter().find(|(s, _)| *s == current && key != "titles").map(|(s, p)| line(*s, p)),
                    seasons: if key == "titles" { Vec::new() } else { list.iter().rev().map(|(s, p)| line(*s, p)).collect() },
                }
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::league::SERIE_A;

    const PALMEIRAS: i32 = 7568;
    const FLAMENGO: i32 = 3675;

    #[test]
    fn records_by_season_and_all_time() {
        let Some(path) = crate::World::locate(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = crate::TempDir::new(format!("nextcm-recordes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let new = crate::NewGame {
            save_name: "Recordes".into(),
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
        // Duas temporadas: 2024 com um 6-0 e 2025 (a em curso) com dois jogos
        let game = |id: i32, date: &str, home: i32, away: i32, result: (u8, u8)| Match {
            id: 900_000 + id,
            competition_id: SERIE_A,
            stage: 0,
            round: id,
            group: None,
            tie: None,
            leg: 0,
            neutral: false,
            date: date.into(),
            home_id: home,
            away_id: away,
            result: Some(result),
            pens: None,
            extra_time: false,
        };
        g.matches.push(game(1, "2024-08-10", FLAMENGO, PALMEIRAS, (6, 0)));
        g.matches.push(game(2, "2025-08-10", PALMEIRAS, FLAMENGO, (2, 1)));
        g.matches.push(game(3, "2025-08-17", FLAMENGO, PALMEIRAS, (0, 1)));
        let star: i32 =
            g.world.conn.query_row("SELECT id FROM people WHERE club_id = ? AND is_player = 1 LIMIT 1", [PALMEIRAS], |r| r.get(0)).unwrap();
        for (fixture, date, goals) in [(900_002, "2025-08-10", 2), (900_003, "2025-08-17", 1)] {
            g.world
                .conn
                .execute(
                    "INSERT INTO player_matches (person_id, fixture, date, competition, club, rating, goals, assists, cards)
                     VALUES (?, ?, ?, ?, ?, 7.5, ?, 0, 1)",
                    rusqlite::params![star, fixture, date, SERIE_A, PALMEIRAS, goals],
                )
                .unwrap();
        }
        let recs = g.competition_records(SERIE_A).unwrap();
        let get = |k: &str| recs.iter().find(|c| c.key == k).unwrap_or_else(|| panic!("falta {k}: {recs:?}"));
        // O de sempre é o 6-0 de 2024; o da temporada, o 2-1
        assert!(get("biggest_win").best.as_ref().unwrap().text.starts_with("6-0 - Flamengo v Palmeiras"), "{:?}", get("biggest_win"));
        assert!(get("biggest_win").current.as_ref().unwrap().text.starts_with("2-1"));
        assert_eq!(get("biggest_win").seasons.len(), 2);
        // Duas vitórias seguidas do Palmeiras que ainda duram
        assert!(get("win_streak").current.as_ref().unwrap().text.starts_with("2 - Palmeiras 10.8.25 até ?"), "{:?}", get("win_streak"));
        assert!(get("top_scorer").current.as_ref().unwrap().text.ends_with("(Palmeiras) - 3"));
        assert!(get("haul").current.as_ref().unwrap().text.starts_with("2 - "));
        assert!(get("discipline").current.as_ref().unwrap().text.ends_with("2 amarelos / 0 vermelhos"));
        assert!(get("points").current.as_ref().unwrap().text == "6 - Palmeiras");
        let n = |k: &str| get(k).best.as_ref().unwrap().text.split(" - ").next().unwrap().parse::<i32>().unwrap();
        assert!(n("crowd_min") <= n("crowd_max"));
        assert!(get("titles").seasons.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

//! O Histórico do clube como no CM: Marcos Significativos, Registros (os de sempre e os da
//! temporada), Classificações, Público, Resultados, Sequências, Jogadores e Transferências, com
//! o recordista de cada temporada no Ver. Sai dos jogos guardados (`fixtures`, `player_matches`),
//! das `transfers`, dos títulos (`player_honours`) e das trocas de treinador (`staff_moves`).
//! A temporada é a do clube (a da liga dele, como na aba Transferências).

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::Serialize;
use ts_rs::TS;

use super::Game;
use super::competition_records::{Pick, RecordCategory, RecordEntry, born_day, short, top};
use super::market::money_text;
use super::season::age_on;
use crate::league::Match;
use crate::regulation::{self, CLUB_FRIENDLY, StageKind};
use crate::{Result, finance};

/// O Histórico de um clube.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ClubRecords {
    /// Os recordes; `group`: "positions", "crowd", "results", "streaks", "players" ou "transfers".
    pub records: Vec<RecordCategory>,
    /// Títulos, finais perdidas e trocas de treinador, do mais recente ("season" é o dia: "29.12.32").
    pub milestones: Vec<RecordEntry>,
}

/// Os números de um jogador pelo clube numa temporada.
#[derive(Default)]
struct Agg {
    name: String,
    games: i64,
    goals: i64,
    league_goals: i64,
    assists: i64,
    rating: f64,
    mom: i64,
    yellows: i64,
    reds: i64,
    birth: Option<String>,
    birth_year: Option<i32>,
    first: String,
}

/// Uma série do clube: tamanho, primeiro e último dia.
#[derive(Clone, Default)]
struct Run {
    len: i32,
    from: String,
    to: String,
}

impl Game {
    /// O Histórico de um clube (as abas além das Competições).
    pub fn club_records(&self, club: i32) -> Result<ClubRecords> {
        let kind = self.kind_of(club)?;
        let season_of = |d: &str| Self::move_season(kind, d);
        let now = season_of(&self.date);
        let name = |c: i32| self.club(c).short_name;
        let comp = |c: i32| self.competition_name(c).to_string();
        // As ligas da própria divisão (sem estaduais, taças e continentais)
        let leagues: HashSet<i32> = regulation::all()
            .iter()
            .filter(|r| r.stages.first().is_some_and(|s| s.kind == StageKind::League && s.entrants.divisions == [r.competition]))
            .map(|r| r.competition)
            .collect();
        let league_game = |m: &Match| leagues.contains(&m.competition_id) && m.stage == 0;

        let mut games: Vec<&Match> = self
            .matches
            .iter()
            .filter(|m| m.result.is_some() && m.competition_id != CLUB_FRIENDLY && (m.home_id == club || m.away_id == club))
            .collect();
        games.sort_by(|a, b| a.date.cmp(&b.date).then(a.id.cmp(&b.id)));
        let mut by_season: BTreeMap<i32, Vec<&Match>> = BTreeMap::new();
        for m in &games {
            by_season.entry(season_of(&m.date)).or_default().push(m);
        }
        let by_id: HashMap<i32, &Match> = games.iter().map(|m| (m.id, *m)).collect();
        // Os golos do clube e do adversário, o adversário e "C", "F" ou "N"
        let side = |m: &Match| {
            let (h, a) = m.result.unwrap_or_default();
            let venue = if m.neutral {
                "N"
            } else if m.home_id == club {
                "C"
            } else {
                "F"
            };
            if m.home_id == club { (h as i32, a as i32, m.away_id, venue) } else { (a as i32, h as i32, m.home_id, venue) }
        };
        let game_text = |m: &Match| {
            let (f, a, rival, venue) = side(m);
            format!("{f}-{a} v {} ({venue}) {} {}", name(rival), comp(m.competition_id), short(&m.date))
        };
        let reputation: i32 = self.world.conn.query_row("SELECT COALESCE(reputation, 0) FROM clubs WHERE id = ?", [club], |r| r.get(0))?;
        let ticket = finance::ticket_price(reputation);

        let mut cats: Vec<(&str, &str, &str, Vec<(i32, Pick)>)> = Vec::new();
        let mut positions = (Vec::new(), Vec::new());
        let mut crowd = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut results: [Vec<(i32, Pick)>; 5] = Default::default();
        let mut streaks: [Vec<(i32, Pick)>; 4] = Default::default();
        for (&season, list) in &by_season {
            // Classificações: a posição na liga (a divisão de mais reputação decide entre ligas)
            let mut seen = HashSet::new();
            for m in list.iter().filter(|m| league_game(m) && seen.insert(m.competition_id)) {
                let year = regulation::season_of(m.competition_id, &m.date);
                let Some(row) = self.stage_table(m.competition_id, year, 0, None).into_iter().find(|r| r.club.id == club) else { continue };
                let weight: i32 = self
                    .world
                    .conn
                    .query_row("SELECT COALESCE(reputation, 0) FROM competitions WHERE id = ?", [m.competition_id], |r| r.get(0))
                    .unwrap_or(0);
                let text = format!("{}º {}", row.position, comp(m.competition_id));
                let value = weight as f64 * 1000.0 - row.position as f64;
                positions.0.push((season, (value, text.clone(), None, None)));
                positions.1.push((season, (-value, text, None, None)));
            }

            // Público e receita: os jogos em casa
            let homes: Vec<(&Match, i32)> =
                list.iter().filter(|m| m.home_id == club && !m.neutral).filter_map(|m| self.attendance(m).ok().map(|n| (*m, n))).collect();
            let crowd_line = |m: &Match, head: String, v: f64| {
                (v, format!("{head} v {} {} {}", name(m.away_id), comp(m.competition_id), short(&m.date)), Some(m.away_id), None)
            };
            crowd.0.extend(top(homes.iter().map(|&(m, n)| crowd_line(m, n.to_string(), n as f64))).map(|p| (season, p)));
            crowd.1.extend(
                top(homes.iter().map(|&(m, n)| {
                    let money = (n as f64 * ticket).round() as i64;
                    crowd_line(m, money_text(money), money as f64)
                }))
                .map(|p| (season, p)),
            );
            crowd.2.extend(top(homes.iter().map(|&(m, n)| crowd_line(m, n.to_string(), -n as f64))).map(|p| (season, p)));
            if !homes.is_empty() {
                let avg = homes.iter().map(|&(_, n)| n as i64).sum::<i64>() / homes.len() as i64;
                crowd.3.push((season, (avg as f64, avg.to_string(), None, None)));
            }

            // Resultados: vitória (todas e na liga), derrota, mais golos (todos e na liga)
            let pick = |filter: &dyn Fn(&Match) -> bool, value: &dyn Fn(i32, i32) -> Option<f64>| {
                top(list.iter().filter(|m| filter(m)).filter_map(|m| {
                    let (f, a, rival, _) = side(m);
                    value(f, a).map(|v| (v, game_text(m), Some(rival), None))
                }))
                .map(|p| (season, p))
            };
            let win = |f: i32, a: i32| (f > a).then(|| ((f - a) * 100 + f) as f64);
            let goals = |f: i32, a: i32| (f + a > 0).then(|| ((f + a) * 100 + f) as f64);
            results[0].extend(pick(&|_| true, &win));
            results[1].extend(pick(&league_game, &win));
            results[2].extend(pick(&|_| true, &|f, a| (a > f).then(|| ((a - f) * 100 + a) as f64)));
            results[3].extend(pick(&|_| true, &goals));
            results[4].extend(pick(&league_game, &goals));

            // Sequências: vitórias, derrotas, sem perder, sem ganhar (os pênaltis não contam)
            let mut runs: [(Run, Run); 4] = Default::default();
            for m in list {
                let (f, a, _, _) = side(m);
                for (i, hit) in [f > a, f < a, f >= a, f <= a].into_iter().enumerate() {
                    let (now_run, best) = &mut runs[i];
                    if !hit {
                        now_run.len = 0;
                        continue;
                    }
                    if now_run.len == 0 {
                        now_run.from = m.date.clone();
                    }
                    now_run.len += 1;
                    now_run.to = m.date.clone();
                    if now_run.len > best.len {
                        *best = now_run.clone();
                    }
                }
            }
            for (i, (now_run, best)) in runs.iter().enumerate() {
                if best.len == 0 {
                    continue;
                }
                // A série que ainda dura na temporada em curso fica "a ?"
                let open = season == now && now_run.len == best.len && now_run.from == best.from;
                let end = if open { "?".into() } else { short(&best.to) };
                let text = if best.len == 1 && !open {
                    format!("1 - {}", short(&best.from))
                } else {
                    format!("{} - {} a {end}", best.len, short(&best.from))
                };
                streaks[i].push((season, (best.len as f64, text, None, None)));
            }
        }

        // Jogadores: uma linha por jogo pelo clube
        type Row = (i32, String, i32, i32, f64, i64, i64, i64, Option<i64>, String, Option<String>, Option<i32>);
        let rows: Vec<Row> = self
            .world
            .conn
            .prepare_cached(
                "SELECT m.person_id, m.date, m.competition, m.fixture, m.rating, m.goals, m.assists, m.mom, m.cards,
                        p.display_name, p.birth_date, p.birth_year
                 FROM player_matches m JOIN people p ON p.id = m.person_id WHERE m.club = ? ORDER BY m.date, m.fixture, m.person_id",
            )?
            .query_map([club], |r| {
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
        let mut players: BTreeMap<i32, BTreeMap<i32, Agg>> = BTreeMap::new();
        let mut hauls: BTreeMap<i32, Vec<Pick>> = BTreeMap::new();
        for (person, day, competition, fixture, rating, goals, assists, mom, cards, pname, birth, birth_year) in rows {
            if competition == CLUB_FRIENDLY {
                continue;
            }
            let season = season_of(&day);
            let a = players.entry(season).or_default().entry(person).or_default();
            if a.games == 0 {
                (a.name, a.birth, a.birth_year, a.first) = (pname.clone(), birth, birth_year, day.clone());
            }
            a.games += 1;
            a.goals += goals;
            if leagues.contains(&competition) {
                a.league_goals += goals;
            }
            a.assists += assists;
            a.rating += rating;
            a.mom += mom;
            match cards.unwrap_or(0) {
                2 => a.reds += 1,
                1 => a.yellows += 1,
                _ => {}
            }
            if goals > 0 {
                let vs = by_id.get(&fixture).map(|m| format!(" v {}", name(side(m).2))).unwrap_or_default();
                hauls.entry(season).or_default().push((goals as f64, format!("{pname} - {goals}{vs} {}", short(&day)), None, Some(person)));
            }
        }
        let mut p: [Vec<(i32, Pick)>; 11] = Default::default();
        // Pelo clube: as presenças e os golos somados desde o começo do jogo
        let mut career: BTreeMap<i32, (String, i64, i64)> = BTreeMap::new();
        for (&season, list) in &players {
            let best = |value: &dyn Fn(&Agg) -> Option<(f64, String)>| {
                top(list.iter().filter_map(|(&id, a)| {
                    let (v, tail) = value(a)?;
                    Some((v, format!("{} - {tail}", a.name), None, Some(id)))
                }))
                .map(|x| (season, x))
            };
            // Empate: o de menos jogos, como o prêmio de Artilheiro
            p[0].extend(best(&|a| (a.goals > 0).then(|| (a.goals as f64 - a.games as f64 * 0.001, a.goals.to_string()))));
            p[1].extend(best(&|a| {
                (a.league_goals > 0).then(|| (a.league_goals as f64 - a.games as f64 * 0.001, a.league_goals.to_string()))
            }));
            p[3].extend(best(&|a| (a.assists > 0).then(|| (a.assists as f64, a.assists.to_string()))));
            let most = list.values().map(|a| a.games).max().unwrap_or(0);
            p[4].extend(best(&|a| {
                let avg = a.rating / a.games.max(1) as f64;
                (a.games * 2 >= most).then(|| (avg, format!("{avg:.2}").replace('.', ",")))
            }));
            p[5].extend(best(&|a| (a.mom > 0).then(|| (a.mom as f64, a.mom.to_string()))));
            p[6].extend(best(&|a| {
                (a.yellows + a.reds > 0)
                    .then(|| ((a.yellows + 3 * a.reds) as f64, format!("{} amarelos / {} vermelhos", a.yellows, a.reds)))
            }));
            for (&id, a) in list {
                let c = career.entry(id).or_insert_with(|| (a.name.clone(), 0, 0));
                (c.1, c.2) = (c.1 + a.games, c.2 + a.goals);
            }
            p[7].extend(top(career.iter().map(|(&id, c)| (c.1 as f64, format!("{} - {}", c.0, c.1), None, Some(id)))).map(|x| (season, x)));
            p[8].extend(
                top(career.iter().filter(|c| c.1.2 > 0).map(|(&id, c)| (c.2 as f64, format!("{} - {}", c.0, c.2), None, Some(id))))
                    .map(|x| (season, x)),
            );
            let known = |a: &Agg| a.birth.is_some() || a.birth_year.is_some();
            let age = |a: &Agg| format!("{} anos", age_on(a.birth.as_deref(), a.birth_year, &a.first));
            p[9].extend(best(&|a| known(a).then(|| (born_day(a.birth.as_deref(), a.birth_year), age(a)))));
            p[10].extend(best(&|a| known(a).then(|| (-born_day(a.birth.as_deref(), a.birth_year), age(a)))));
        }
        for (&season, list) in &hauls {
            p[2].extend(top(list.iter().cloned()).map(|x| (season, x)));
        }

        // Transferências: as compras e as vendas com valor
        let moves: Vec<(String, i32, Option<i32>, Option<i32>, i64)> = self
            .world
            .conn
            .prepare_cached(
                "SELECT date, person_id, from_club, to_club, fee FROM transfers
                 WHERE (from_club = ?1 OR to_club = ?1) AND kind = 'transfer' AND fee > 0 ORDER BY date, id",
            )?
            .query_map([club], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut t: [Vec<(i32, Pick)>; 4] = Default::default();
        let mut deals: BTreeMap<i32, Vec<(bool, Pick)>> = BTreeMap::new();
        for (day, person, from, to, fee) in moves {
            let buy = to == Some(club);
            let other = if buy { from } else { to };
            let text =
                format!("{} - {} {} - {}", money_text(fee), self.person_name(person)?, other.map(name).unwrap_or_default(), short(&day));
            deals.entry(season_of(&day)).or_default().push((buy, (fee as f64, text, other, Some(person))));
        }
        for (&season, list) in &deals {
            for (i, buy) in [true, false].into_iter().enumerate() {
                let side: Vec<&Pick> = list.iter().filter(|d| d.0 == buy).map(|d| &d.1).collect();
                if side.is_empty() {
                    continue;
                }
                t[i].extend(top(side.iter().map(|&x| x.clone())).map(|x| (season, x)));
                let sum = side.iter().map(|x| x.0 as i64).sum::<i64>();
                t[i + 2].push((season, (sum as f64, money_text(sum), None, None)));
            }
        }

        let (best_pos, worst_pos) = positions;
        cats.push(("best_position", "positions", "Melhor Posição no Campeonato", best_pos));
        cats.push(("worst_position", "positions", "Pior Posição no Campeonato", worst_pos));
        let (max, money, min, avg) = crowd;
        cats.push(("crowd_max", "crowd", "Maior Público", max));
        cats.push(("revenue_max", "crowd", "Maior Receita", money));
        cats.push(("crowd_min", "crowd", "Menor Público", min));
        cats.push(("crowd_avg", "crowd", "Público Médio", avg));
        let [win, league_win, loss, goals, league_goals] = results;
        cats.push(("biggest_win", "results", "Maior Vitória", win));
        cats.push(("biggest_league_win", "results", "Maior Vitória no Campeonato", league_win));
        cats.push(("biggest_loss", "results", "Maior Derrota", loss));
        cats.push(("most_goals", "results", "Jogo Com Mais Gols", goals));
        cats.push(("most_goals_league", "results", "Jogo do Campeonato Com Mais Gols", league_goals));
        let [w, l, u, n] = streaks;
        cats.push(("win_streak", "streaks", "Maior Série de Vitórias", w));
        cats.push(("loss_streak", "streaks", "Maior Série de Derrotas", l));
        cats.push(("unbeaten", "streaks", "Maior Série de Jogos sem Perder", u));
        cats.push(("winless", "streaks", "Maior Série de Jogos sem Ganhar", n));
        let [scorer, league_scorer, haul, assists, rating, mom, discipline, apps, club_goals, youngest, oldest] = p;
        cats.push(("top_scorer", "players", "Artilheiro", scorer));
        cats.push(("top_scorer_league", "players", "Artilheiro do Campeonato", league_scorer));
        cats.push(("haul", "players", "Mais Gols Num Jogo", haul));
        cats.push(("assists", "players", "Mais Assistências", assists));
        cats.push(("rating", "players", "Melhor Classificação Média", rating));
        cats.push(("mom", "players", "Mais Vezes Homem do Jogo", mom));
        cats.push(("discipline", "players", "Pior Disciplina", discipline));
        cats.push(("apps", "players", "Mais Presenças Pelo Clube", apps));
        cats.push(("club_goals", "players", "Mais Gols Pelo Clube", club_goals));
        cats.push(("youngest", "players", "Jogador Mais Novo", youngest));
        cats.push(("oldest", "players", "Jogador Mais Velho", oldest));
        let [paid, received, spent, earned] = t;
        cats.push(("fee_paid", "transfers", "Maior Transferência Paga", paid));
        cats.push(("fee_received", "transfers", "Maior Transferência Recebida", received));
        cats.push(("total_spent", "transfers", "Total Gastos em Transferências", spent));
        cats.push(("total_received", "transfers", "Total Receitas de Transferências", earned));

        let label = |season: i32| Self::move_season_range(kind, season).2;
        let line = |season: i32, x: &Pick| RecordEntry { season: label(season), text: x.1.clone(), club: x.2, person: x.3 };
        let records = cats
            .into_iter()
            .filter(|c| !c.3.is_empty())
            .map(|(key, group, title, list)| {
                let best = list.iter().fold(None, |b: Option<&(i32, Pick)>, x| if b.is_none_or(|b| x.1.0 > b.1.0) { Some(x) } else { b });
                RecordCategory {
                    key: key.into(),
                    group: group.into(),
                    label: title.into(),
                    best: best.map(|(s, x)| line(*s, x)),
                    current: list.iter().find(|(s, _)| *s == now).map(|(s, x)| line(*s, x)),
                    seasons: list.iter().rev().map(|(s, x)| line(*s, x)).collect(),
                }
            })
            .collect();
        Ok(ClubRecords { records, milestones: self.club_milestones(club)? })
    }

    /// Marcos Significativos: os títulos e as finais perdidas no jogo, e as trocas de treinador.
    fn club_milestones(&self, club: i32) -> Result<Vec<RecordEntry>> {
        let mut out: Vec<(String, RecordEntry)> = Vec::new();
        let honours: Vec<(String, i32, String)> = self
            .world
            .conn
            .prepare_cached("SELECT DISTINCT date, competition, kind FROM player_honours WHERE club = ?")?
            .query_map([club], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (day, competition, kind) in honours {
            let head = match kind.as_str() {
                "champion" => "Campeão",
                "winner" => "Vencedor",
                _ => "Finalista vencido",
            };
            let text = format!("{head} {}", self.competition_name(competition));
            out.push((day.clone(), RecordEntry { season: short(&day), text, club: None, person: None }));
        }
        // shortcut: `staff_moves` não guarda a função; é treinador o do jogo, quem tem a função 5
        // hoje ou ficou sem nenhuma (os treinadores saem com ela vazia). Guardar a função se errar.
        let moves: Vec<(String, i32, Option<i32>, Option<i32>, Option<i32>)> = self
            .world
            .conn
            .prepare_cached(
                "SELECT s.date, s.person_id, s.from_club, s.to_club, p.club_job FROM staff_moves s JOIN people p ON p.id = s.person_id
                 WHERE s.from_club = ?1 OR s.to_club = ?1 ORDER BY s.id",
            )?
            .query_map([club], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (day, person, from, to, job) in moves {
            if person != self.manager_id && job.is_some_and(|j| j != 5) {
                continue;
            }
            let who = self.person_name(person)?;
            let text = match (from == Some(club), to) {
                (false, _) => format!("Contratou {who}"),
                (true, Some(other)) => format!("{who} saiu para o {}", self.club(other).short_name),
                (true, None) => format!("Despediu {who}"),
            };
            out.push((day.clone(), RecordEntry { season: short(&day), text, club: None, person: Some(person) }));
        }
        // O treinador do jogo no clube desde o começo (as mudanças de clube já estão acima)
        let joined: Vec<String> = self
            .world
            .conn
            .prepare_cached("SELECT joined FROM manager_history WHERE club_id = ?")?
            .query_map([club], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let me = self.person_name(self.manager_id)?;
        for day in joined {
            let text = format!("Contratou {me}");
            if !out.iter().any(|(d, e)| *d == day && e.text == text) {
                out.push((day.clone(), RecordEntry { season: short(&day), text, club: None, person: Some(self.manager_id) }));
            }
        }
        out.sort_by(|a, b| b.0.cmp(&a.0));
        Ok(out.into_iter().map(|x| x.1).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::league::SERIE_A;

    const PALMEIRAS: i32 = 7568;
    const FLAMENGO: i32 = 3675;

    #[test]
    fn club_records_and_milestones() {
        let Some(path) = crate::World::locate(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = crate::TempDir::new(format!("nextcm-historico-clube-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let new = crate::NewGame {
            save_name: "Historico".into(),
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
        // 2024 com uma derrota por 6-0; 2025 (a em curso) com duas vitórias
        g.matches.push(game(1, "2024-08-10", FLAMENGO, PALMEIRAS, (6, 0)));
        g.matches.push(game(2, "2025-08-10", PALMEIRAS, FLAMENGO, (3, 1)));
        g.matches.push(game(3, "2025-08-17", FLAMENGO, PALMEIRAS, (0, 1)));
        let star: i32 =
            g.world.conn.query_row("SELECT id FROM people WHERE club_id = ? AND is_player = 1 LIMIT 1", [PALMEIRAS], |r| r.get(0)).unwrap();
        for (fixture, date, goals) in [(900_002, "2025-08-10", 2), (900_003, "2025-08-17", 1)] {
            g.world
                .conn
                .execute(
                    "INSERT INTO player_matches (person_id, fixture, date, competition, club, rating, goals, assists, cards)
                     VALUES (?, ?, ?, ?, ?, 7.5, ?, 0, 0)",
                    rusqlite::params![star, fixture, date, SERIE_A, PALMEIRAS, goals],
                )
                .unwrap();
        }
        g.world
            .conn
            .execute(
                "INSERT INTO transfers (date, person_id, from_club, to_club, fee, kind) VALUES ('2025-07-02', ?, ?, ?, 5000000, 'transfer')",
                rusqlite::params![star, FLAMENGO, PALMEIRAS],
            )
            .unwrap();
        g.world
            .conn
            .execute(
                "INSERT INTO player_honours (person_id, date, club, competition, kind) VALUES (?, '2025-12-07', ?, ?, 'champion')",
                rusqlite::params![star, PALMEIRAS, SERIE_A],
            )
            .unwrap();
        g.log_staff_move(g.manager_id, None, Some(PALMEIRAS)).unwrap();

        let h = g.club_records(PALMEIRAS).unwrap();
        let get = |k: &str| h.records.iter().find(|c| c.key == k).unwrap_or_else(|| panic!("falta {k}: {:?}", h.records));
        assert!(get("biggest_loss").best.as_ref().unwrap().text.starts_with("0-6 v Flamengo (F)"), "{:?}", get("biggest_loss"));
        assert!(get("biggest_win").current.as_ref().unwrap().text.starts_with("3-1 v Flamengo (C)"));
        assert_eq!(get("win_streak").current.as_ref().unwrap().text, "2 - 10.8.25 a ?");
        assert!(get("top_scorer").current.as_ref().unwrap().text.ends_with(" - 3"));
        assert!(get("club_goals").best.as_ref().unwrap().text.ends_with(" - 3"));
        assert!(get("fee_paid").best.as_ref().unwrap().text.starts_with("€5,0M - "));
        assert_eq!(get("total_spent").best.as_ref().unwrap().text, "€5,0M");
        assert_eq!(get("best_position").seasons.len(), 2);
        assert!(get("crowd_avg").best.is_some());
        assert!(h.milestones[0].text.starts_with("Campeão "), "{:?}", h.milestones);
        assert_eq!(h.milestones.iter().filter(|m| m.text == "Contratou Victor Araujo").count(), 1, "{:?}", h.milestones);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

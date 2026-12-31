//! Épocas (marco 3.5; ano civil desde o 3.6, europeias desde o 3.7). Ano civil: fim de época
//! a 20 de dezembro (subidas e descidas, historial, contratos, reformas e plantéis mínimos) e
//! nova época a 1 de janeiro (sorteios e calendários). Época europeia: fim a 10 de junho e nova
//! a 1 de julho. Os contratos de meio do ano a 30 de junho, a evolução do CA no dia 1 de cada
//! mês e os juniores a 1 de março. Regras e números em docs/roadmap/ (3.05, 3.06 e 3.07).
//! Tudo sorteado com a seed do jogo e a data, então a mesma seed dá a mesma carreira.

use std::collections::{HashMap, HashSet};

use rand_chacha::ChaCha8Rng;
use rand_core::{RngCore, SeedableRng};
use rusqlite::{OptionalExtension, params};

use super::leagues::LeagueMode;
use super::regen::{self, PLAYER_JOB};
use super::{Game, NewsItem, club_refs, competition_names, league_club_ids};
use crate::engine::{expected_goals, poisson, uniform};
use crate::league::{self, SERIE_A, SERIE_C, StandingRow};
use crate::person::ClubRef;
use crate::regulation::{Regulation, SeasonKind, StageKind};
use crate::squad::Squads;
use crate::{Result, personality, regulation};

/// Quantos sobem e descem entre duas divisões.
const SWAP: usize = 4;
/// Abaixo disto o clube contrata jogadores livres (até [`FILL_TO`]).
const MIN_SQUAD: usize = 24;
/// O clube renova com quem estiver entre os melhores tantos do plantel...
const KEEP_BEST: usize = 25;
/// ...e, com 34 ou 35 anos, só se estiver entre estes.
const VETERAN_RANK: usize = 16;
/// Um júnior (até 20 anos) só renova se estiver entre estes; os outros procuram clube abaixo.
const YOUTH_RANK: usize = 18;
/// Um plantel curto completa-se até aqui.
const FILL_TO: usize = 27;
/// Reputação a partir da qual quem recusa renovar num clube da IA vai para a notícia.
const NOTABLE_REFUSAL: i32 = 100;

/// Um jogador do plantel na hora de tratar o contrato.
struct ContractRow {
    id: i32,
    name: String,
    expires: Option<String>,
    birth: Option<String>,
    birth_year: Option<i32>,
    ca: i32,
    pa: i32,
    loyalty: i32,
    ambition: i32,
    joined: Option<String>,
    rep: i32,
}

/// Números de uma divisão (CLI `sim`).
#[derive(Debug, Clone)]
pub struct DivisionStats {
    pub clubs: usize,
    pub players: usize,
    pub avg_ca: f64,
    /// CA médio dos 18 melhores de cada clube (a força real da divisão, sem os juniores).
    pub avg_ca_top: f64,
    pub avg_age: f64,
    pub min_squad: usize,
    pub max_squad: usize,
    /// Saldo médio dos clubes (€) e quantos estão negativos.
    pub avg_cash: f64,
    pub in_debt: usize,
}

/// Idade numa data ("AAAA-MM-DD").
/// Potencial dos juniores por ponto das instalações de juniores acima do normal para a reputação do clube.
const YOUTH_FACILITIES: f64 = 0.8;
/// Potencial dos juniores numa safra boa (+) ou fraca (−).
const VINTAGE_PA: f64 = 12.0;

pub(crate) fn age_on(birth_date: Option<&str>, birth_year: Option<i32>, on: &str) -> i32 {
    let year: i32 = on.get(0..4).and_then(|y| y.parse().ok()).unwrap_or(0);
    match birth_date.filter(|b| b.len() >= 10) {
        Some(b) => year - b[0..4].parse::<i32>().unwrap_or(year) - (b[5..10] > on[5..10]) as i32,
        None => birth_year.map_or(25, |y| year - y),
    }
}

/// Lista "A, B e C".
pub(super) fn join_names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} e {last}", rest.join(", ")),
    }
}

/// Idade até à qual uma renovação da IA sobe o salário.
const RAISE_UNTIL: i32 = 30;

impl Game {
    /// Uma renovação da IA: o salário passa ao que o jogador pede pelo valor de hoje, sem a folha
    /// passar do teto (`Game::wage_cap`); um clube já acima dele renova sem
    /// aumento (3.22: sem isto a folha dos clubes subia ~4% ao ano até ao fair-play).
    fn renewal_raise(&self, id: i32, club: i32) -> Result<()> {
        let bill: i64 =
            self.world
                .conn
                .query_row("SELECT COALESCE(SUM(wage), 0) FROM people WHERE club_id = ? AND is_player = 1", [club], |r| r.get(0))?;
        let room = self.wage_cap(club)? as i64 - bill;
        if room <= 0 {
            return Ok(());
        }
        let (wage, ca, birth, birth_year): (i64, i32, Option<String>, Option<i32>) = self.world.conn.query_row(
            "SELECT COALESCE(p.wage, 0), COALESCE(pl.current_ability, 1), p.birth_date, p.birth_year
             FROM people p JOIN players pl ON pl.person_id = p.id WHERE p.id = ?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        let age = age_on(birth.as_deref(), birth_year, &self.date);
        let value = self.world.market_value_of(id, &self.date)?.unwrap_or(0);
        let ask = crate::finance::wage_demand(value.max(ca as i64 * 20_000), wage, self.wage_wealth(club)?, age);
        self.world.conn.execute("UPDATE people SET wage = ? WHERE id = ?", params![ask.min(wage + room).max(wage), id])?;
        Ok(())
    }

    /// RNG de um acontecimento do calendário: a seed do jogo, a data e uma etiqueta.
    pub(super) fn season_rng(&self, tag: u64) -> ChaCha8Rng {
        let day = self.date.bytes().fold(0u64, |h, b| h.wrapping_mul(31).wrapping_add(b as u64));
        ChaCha8Rng::seed_from_u64((self.seed as u64) ^ day.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ tag)
    }

    /// O que o calendário traz num dia (chamado no início de `advance_day`, antes dos jogos).
    pub(super) fn calendar_events(&mut self, fresh: &mut Vec<NewsItem>, next_id: &mut i32) -> Result<()> {
        if self.date.ends_with("-01") {
            self.develop()?;
            self.learn_positions()?;
            self.train_attributes()?;
            self.monthly_awards(fresh, next_id)?;
        }
        if self.date[5..] == *super::awards::BALLON_DAY {
            self.ballon_dor(fresh, next_id)?;
        }
        match &self.date[5..] {
            "02-01" => {
                self.announce_retirements(SeasonKind::European, fresh, next_id)?;
                self.vintage_news(fresh, next_id)?;
            }
            "03-01" => self.youth_intake(fresh, next_id)?,
            // Contratos que acabam a meio do ano (o fim de época trata os de dezembro)
            "06-30" => {
                let today = self.date.clone();
                self.contracts(fresh, next_id, &today, false)?;
                self.clean_selection()?;
            }
            "06-10" => self.season_end_with_clauses(SeasonKind::European, fresh, next_id)?,
            "07-01" => self.new_season(SeasonKind::European, fresh, next_id)?,
            "08-01" => {
                self.new_international_season(fresh, next_id)?;
                self.announce_retirements(SeasonKind::Calendar, fresh, next_id)?;
            }
            "12-20" => self.season_end_with_clauses(SeasonKind::Calendar, fresh, next_id)?,
            "01-01" => self.new_season(SeasonKind::Calendar, fresh, next_id)?,
            _ => {}
        }
        Ok(())
    }

    /// O fim de época e, se for a do clube do treinador, as cláusulas de dispensa dos contratos.
    fn season_end_with_clauses(&mut self, kind: SeasonKind, fresh: &mut Vec<NewsItem>, next_id: &mut i32) -> Result<()> {
        let mine = !self.sacked() && self.kind_of(self.club_id)? == kind;
        let before = self.division_of(self.club_id)?;
        self.fair_play_review(kind, fresh, next_id)?;
        self.end_of_season(kind, fresh, next_id)?;
        if mine {
            self.release_by_clauses(before, fresh, next_id)?;
        }
        Ok(())
    }

    pub(super) fn push_news(&self, fresh: &mut Vec<NewsItem>, next_id: &mut i32, kind: &str, title: String, body: String) {
        fresh.push(self.news_item(*next_id, kind, title, body));
        *next_id += 1;
    }

    pub(super) fn managed_clubs(&self) -> Result<Vec<i32>> {
        let sql = format!("SELECT id FROM clubs WHERE division_id IN ({}) ORDER BY id", self.managed_sql(None));
        Ok(self.world.conn.prepare(&sql)?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    fn club_short(&self, id: i32) -> String {
        self.world.club_ref(Some(id)).ok().flatten().map_or_else(|| format!("clube {id}"), |c| c.short_name)
    }

    /// Números de uma divisão para a CLI: clubes, jogadores, CA e idade médios, plantéis.
    pub fn division_stats(&self, division: i32) -> Result<DivisionStats> {
        let today = self.date.clone();
        let rows: Vec<(i32, Option<i32>, Option<String>, Option<i32>)> = self
            .world
            .conn
            .prepare(
                "SELECT p.club_id, pl.current_ability, p.birth_date, p.birth_year FROM people p
                 JOIN players pl ON pl.person_id = p.id JOIN clubs c ON c.id = p.club_id
                 WHERE c.division_id = ? AND p.is_player = 1",
            )?
            .query_map([division], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut squads: HashMap<i32, usize> = HashMap::new();
        let mut by_club: HashMap<i32, Vec<i32>> = HashMap::new();
        let (mut ca, mut age) = (0.0, 0.0);
        for (club, c, birth, birth_year) in &rows {
            *squads.entry(*club).or_default() += 1;
            by_club.entry(*club).or_default().push(c.unwrap_or(0));
            ca += c.unwrap_or(0) as f64;
            age += age_on(birth.as_deref(), *birth_year, &today) as f64;
        }
        let n = rows.len().max(1) as f64;
        let cash: Vec<i64> = self
            .world
            .conn
            .prepare("SELECT COALESCE(cash, 0) FROM clubs WHERE division_id = ?")?
            .query_map([division], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let avg_cash = cash.iter().sum::<i64>() as f64 / cash.len().max(1) as f64;
        let in_debt = cash.iter().filter(|&&c| c < 0).count();
        let top: Vec<i32> = by_club
            .into_values()
            .flat_map(|mut v| {
                v.sort_unstable_by(|a, b| b.cmp(a));
                v.truncate(18);
                v
            })
            .collect();
        Ok(DivisionStats {
            clubs: squads.len(),
            players: rows.len(),
            avg_ca: ca / n,
            avg_ca_top: top.iter().sum::<i32>() as f64 / top.len().max(1) as f64,
            avg_age: age / n,
            min_squad: squads.values().copied().min().unwrap_or(0),
            max_squad: squads.values().copied().max().unwrap_or(0),
            avg_cash,
            in_debt,
        })
    }

    /// Totais da carreira para a CLI: maior id de pessoa (os juniores são ids novos),
    /// reformados e jogadores livres.
    pub fn career_counts(&self) -> Result<(i32, i64, i64)> {
        Ok(self.world.conn.query_row(
            "SELECT (SELECT MAX(id) FROM people), (SELECT COUNT(*) FROM retirements),
                    (SELECT COUNT(*) FROM people WHERE is_player = 1 AND club_id IS NULL)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?)
    }

    // ---- Fim de época (20 de dezembro) ----

    fn short_name(&self, comp: i32) -> String {
        self.world
            .conn
            .query_row("SELECT name, short_name FROM competitions WHERE id = ?", [comp], |r| {
                let (name, short): (String, String) = (r.get(0)?, r.get(1)?);
                Ok(if short.is_empty() { name } else { short })
            })
            .unwrap_or_else(|_| format!("competição {comp}"))
    }

    /// Fim de uma época do ano civil (20/12) ou europeia (10/6): historial, posições finais,
    /// subidas e descidas, reformas e plantéis mínimos das divisões desse tipo de época.
    fn end_of_season(&mut self, kind: SeasonKind, fresh: &mut Vec<NewsItem>, next_id: &mut i32) -> Result<()> {
        // A época que acaba: o ano, ou a europeia que começou no ano anterior
        let year = if kind == SeasonKind::European { self.season() - 1 } else { self.season() };
        // As ligas fora do jogo não acabam época (não jogaram)
        let regs: Vec<&'static Regulation> =
            regulation::all().iter().filter(|r| r.season == kind && self.comp_mode(r.competition) != LeagueMode::Off).collect();
        match kind {
            SeasonKind::Calendar if self.comp_mode(SERIE_A) != LeagueMode::Off => {
                let a = self.table(SERIE_A);
                if a.is_empty() || a.iter().any(|r| r.played == 0) {
                    return Ok(()); // a época não chegou a ser jogada
                }
            }
            // Um save de antes do 3.7 não tem as ligas europeias
            _ => {
                if !regs.iter().any(|r| r.managed && self.year_matches(r.competition, year).next().is_some()) {
                    return Ok(());
                }
            }
        }
        let label = regulation::season_label(regs[0].competition, year);
        // O historial guarda o ano em que a época acaba, como os anos do patch
        let history_year = if kind == SeasonKind::European { year + 1 } else { year };

        // Historial: as competições vivas acabadas (a Série C, se não jogou, calculada com o motor v1)
        let c_virtual = if kind == SeasonKind::Calendar && self.year_matches(SERIE_C, year).next().is_none() {
            Some(self.virtual_league(SERIE_C)?)
        } else {
            None
        };
        let mut podiums: Vec<(i32, (i32, Option<i32>, Option<i32>))> =
            regs.iter().filter_map(|r| self.podium(r.competition, year).map(|p| (r.competition, p))).collect();
        if let Some(c) = &c_virtual {
            let at = |i: usize| c.get(i).map(|r| r.club.id);
            podiums.push((SERIE_C, (c[0].club.id, at(1), at(2))));
        }
        for (comp, (winner, second, third)) in &podiums {
            self.world
                .conn
                .execute("DELETE FROM competition_history WHERE competition_id = ? AND year = ?", params![comp, history_year])?;
            self.world.conn.execute(
                "INSERT INTO competition_history (competition_id, year, winner_id, runner_up_id, third_id) VALUES (?, ?, ?, ?, ?)",
                params![comp, history_year, winner, second, third],
            )?;
        }
        // Posição final de cada clube nas divisões com tabela (e a do treinador, para a direção)
        let mut our_position = None;
        for reg in regs.iter().filter(|r| r.managed && r.stages[0].kind == StageKind::League) {
            let div = reg.competition;
            let table = match (&c_virtual, div) {
                (Some(c), SERIE_C) => c.clone(),
                _ => self.stage_table(div, year, 0, None),
            };
            for r in &table {
                self.world.conn.execute(
                    "UPDATE clubs SET last_division_id = ?, last_position = ? WHERE id = ?",
                    params![div, r.position, r.club.id],
                )?;
                if r.club.id == self.club_id {
                    our_position = Some(r.position);
                }
            }
        }

        // Subidas e descidas pelos regulamentos (calculadas todas antes de mexer nas divisões).
        // Uma divisão que não jogou (a C e a D na transição) usa a tabela do motor v1 ou o
        // sorteio; das 3ªs divisões paradas sobe-se por sorteio (`draw_up`).
        let mut moves: Vec<(Vec<i32>, i32, String)> = Vec::new();
        // Falências (3.8): clubes da IA com dívidas acima de 60% das receitas de uma época descem
        // no lugar do melhor dos que desciam, e as dívidas ficam a zero
        let mut bankrupt: Vec<(i32, Option<i32>)> = Vec::new();
        for reg in regs.iter().filter(|r| r.managed) {
            let clubs: Vec<(i32, i64)> = self
                .world
                .conn
                .prepare("SELECT id, COALESCE(cash, 0) FROM clubs WHERE division_id = ? ORDER BY id")?
                .query_map([reg.competition], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            for (id, cash) in clubs {
                if id != self.club_id && (cash as f64) < -super::market::BANKRUPT_DEBT * self.club_base(id)? {
                    bankrupt.push((id, Some(reg.competition)));
                }
            }
        }
        let mut relegated_for_debt: Vec<i32> = Vec::new();
        for reg in regs.iter().filter(|r| r.promotion.is_some() || r.relegation.is_some() || r.draw_up.is_some()) {
            let div = reg.competition;
            let played = self.year_matches(div, year).next().is_some();
            // Quem sobe não desce por dívidas (um clube não pode ir para dois lados)
            let promoted = match &reg.promotion {
                Some(mv) if played => self.promoted(div, mv, year)?,
                _ => Vec::new(),
            };
            for (mv, up) in [(&reg.relegation, false), (&reg.promotion, true)] {
                let Some(mv) = mv else { continue };
                let count = mv.count.unwrap_or(SWAP);
                let clubs = if played && up {
                    promoted.clone()
                } else if played {
                    self.pick(reg.competition, &mv.pick, 0, year)?
                } else if let Some(c) = c_virtual.as_ref().filter(|_| div == SERIE_C) {
                    let ids = c.iter().map(|r| r.club.id);
                    if up { ids.take(count).collect() } else { ids.rev().take(count).collect() }
                } else if up {
                    self.promoted_by_draw(&[div], count)?
                } else {
                    continue;
                };
                let mut clubs = clubs;
                if !up && played {
                    let table = self.stage_table(div, year, 0, None);
                    let pos = |id: i32| table.iter().find(|r| r.club.id == id).map_or(i32::MAX, |r| r.position);
                    let here: Vec<i32> = bankrupt
                        .iter()
                        .filter(|(b, d)| *d == Some(div) && !clubs.contains(b) && !promoted.contains(b))
                        .map(|b| b.0)
                        .collect();
                    for b in here {
                        // Fica o melhor colocado dos que desciam
                        let spared = (0..clubs.len()).filter(|&i| !relegated_for_debt.contains(&clubs[i])).min_by_key(|&i| pos(clubs[i]));
                        if let Some(i) = spared {
                            clubs[i] = b;
                            relegated_for_debt.push(b);
                        }
                    }
                }
                let label = format!("{} à {}", if up { "Sobem" } else { "Descem" }, self.short_name(mv.to));
                moves.push((clubs, mv.to, label));
            }
            if let Some(d) = &reg.draw_up {
                let clubs = self.promoted_by_draw(&d.from, d.count)?;
                moves.push((clubs, div, format!("Sobem à {}", self.short_name(div))));
            }
        }
        let mut lines = Vec::new();
        let mut ours = None;
        for (clubs, to, label) in &moves {
            for &id in clubs {
                self.world.conn.execute("UPDATE clubs SET division_id = ? WHERE id = ?", params![to, id])?;
                if id == self.club_id {
                    ours = Some(label.clone());
                }
            }
            let names: Vec<String> = clubs.iter().map(|&id| self.club_short(id)).collect();
            lines.push(format!("{label}: {}.", join_names(&names)));
        }
        // A reputação dos clubes: o lugar, os títulos, o acesso e a queda
        let moved =
            |prefix: &str| -> Vec<i32> { moves.iter().filter(|m| m.2.starts_with(prefix)).flat_map(|m| m.0.iter().copied()).collect() };
        let (went_up, went_down) = (moved("Sobem"), moved("Descem"));
        self.club_reputations(&regs, year, &podiums, &went_up, &went_down, fresh, next_id)?;
        for &(id, _) in &bankrupt {
            self.world.conn.execute("UPDATE clubs SET cash = 0 WHERE id = ?", [id])?;
            let what = if relegated_for_debt.contains(&id) {
                "desce de divisão administrativamente"
            } else {
                "fica com as dívidas reestruturadas"
            };
            lines.push(format!("Falência: o {} {what}.", self.club_short(id)));
        }
        // A notícia só para quem tem o clube num campeonato deste tipo de época
        let ours_here =
            regs.iter().any(|r| self.year_matches(r.competition, year).any(|m| m.home_id == self.club_id || m.away_id == self.club_id));
        if ours_here || kind == SeasonKind::Calendar {
            let us = self.club_short(self.club_id);
            let mut body = format!("A temporada {label} chegou ao fim.\n\n{}", lines.join("\n"));
            if let Some(l) = &ours {
                body += &format!("\n\nO {us} {}.", l.to_lowercase().replacen("sobem", "sobe", 1).replacen("descem", "desce", 1));
            }
            self.push_news(fresh, next_id, "competition", format!("Fim da temporada {label}"), body);
        }
        if let Some(pos) = our_position {
            let (up, down) = ours.as_deref().map_or((false, false), |l| (l.starts_with("Sobem"), l.starts_with("Descem")));
            self.board_season_end(pos, up, down, fresh, next_id)?;
        }

        // Os contratos de dezembro tratam-se aqui; os de junho já foram a 30/6
        if kind == SeasonKind::Calendar {
            self.contracts(fresh, next_id, &format!("{year}-12-31"), false)?;
        }
        self.retirements(kind, fresh, next_id)?;
        self.fill_squads(kind, fresh, next_id)?;
        self.clean_selection()?;
        self.unsaved = true;
        Ok(())
    }

    /// Turno e returno calculado com o motor v1 (força dos clubes, sem estado), para as
    /// divisões que não estão vivas.
    fn virtual_league(&self, comp: i32) -> Result<Vec<StandingRow>> {
        let ids = league_club_ids(&self.world, comp)?;
        let strength: HashMap<i32, _> = ids.iter().map(|&id| Ok((id, self.world.team_strength(id)?))).collect::<Result<_>>()?;
        let mut rng = self.season_rng(comp as u64);
        let dates = regulation::dates(self.season(), "w15-w49 m24 m33 m42");
        let mut matches = league::round_robin(comp, &ids, &dates, 2, 1, &mut rng)?;
        for m in &mut matches {
            let (xh, xa) = expected_goals(&strength[&m.home_id], &strength[&m.away_id]);
            m.result = Some((poisson(xh, &mut rng), poisson(xa, &mut rng)));
        }
        let clubs: Vec<ClubRef> = ids.iter().filter_map(|&id| self.world.club_ref(Some(id)).ok().flatten()).collect();
        Ok(league::standings(&matches, &clubs))
    }

    /// Os `n` que sobem de divisões sem tabela: sorteio pesado pela força de cada clube.
    fn promoted_by_draw(&self, divisions: &[i32], n: usize) -> Result<Vec<i32>> {
        let mut rng = self.season_rng(divisions.first().copied().unwrap_or(0) as u64);
        let mut scored = Vec::new();
        for &comp in divisions {
            for id in league_club_ids(&self.world, comp)? {
                let s = self.world.team_strength(id)?;
                scored.push((id, (s.attack + s.midfield + s.defence) * (0.85 + 0.3 * uniform(&mut rng))));
            }
        }
        scored.sort_by(|x, y| y.1.total_cmp(&x.1).then(x.0.cmp(&y.0)));
        Ok(scored.into_iter().take(n).map(|s| s.0).collect())
    }

    /// Começando um ano depois do patch: os contratos que acabaram a 30/6 tratam-se como num
    /// fim de época.
    pub(super) fn start_contracts(&mut self, fresh: &mut Vec<NewsItem>, next_id: &mut i32) -> Result<()> {
        let cutoff = format!("{}-06-30", self.world.start_year());
        self.contracts(fresh, next_id, &cutoff, true)
    }

    /// Contratos que acabam até `cutoff`: o clube quer renovar com quem está entre os melhores do
    /// plantel e não é velho, e o jogador aceita ou não pela vontade dele
    /// (`personality::renewal_stay_chance`); os outros saem livres. No clube do treinador renova só
    /// quem o treinador renovou (3.8); os contratos sem data, aí e nos outros, só se tratam no fim
    /// da época. Nas ligas não jogáveis o clube quer todos (não contrata ninguém) e só a vontade do
    /// jogador decide. `start`: ao criar o jogo um ano depois do patch (o plantel do treinador
    /// renova como os outros).
    fn contracts(&mut self, fresh: &mut Vec<NewsItem>, next_id: &mut i32, cutoff: &str, start: bool) -> Result<()> {
        let today = self.date.clone();
        let year_end = today.ends_with("12-20");
        let year: i32 = today[0..4].parse().unwrap_or(0);
        let mut rng = self.season_rng(0xC0DE);
        // A vontade do jogador sorteia-se à parte: os anos dos contratos continuam os mesmos
        let mut mood_rng = self.season_rng(0xC0DE_57A1);
        // Quem assinou um pré-contrato (com o treinador ou um clube da IA) não renova: vai-se
        // embora no fim do contrato
        let mut precontracted = self.precontracted()?;
        precontracted.extend(
            self.world
                .conn
                .prepare("SELECT person_id FROM ai_agreements")?
                .query_map([], |r| r.get::<_, i32>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?,
        );
        let unhappy: HashSet<i32> = self
            .world
            .conn
            // Querer um contrato novo não é querer sair; as queixas do clube pesam pouco
            .prepare("SELECT DISTINCT person_id FROM unhappy WHERE reason <> 'contract' AND substr(reason, 1, 5) <> 'club_'")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        // Os de enchimento são temporários: no fim do contrato saem sem aviso e são apagados
        let ghosts: HashSet<i32> =
            self.world.conn.prepare("SELECT person_id FROM ghosts")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        let managed = self.managed_clubs()?;
        let unmanaged: Vec<i32> = self
            .world
            .conn
            .prepare(&format!(
                "SELECT DISTINCT p.club_id FROM people p JOIN clubs c ON c.id = p.club_id
                 WHERE p.is_player = 1 AND p.contract_expires <= ? AND c.is_national_team = 0
                   AND (c.division_id IS NULL OR c.division_id NOT IN ({})) ORDER BY p.club_id",
                self.managed_ids()
            ))?
            .query_map([cutoff], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut refused: Vec<(i32, i32, String, i32)> = Vec::new();
        let mut stars_renewed: Vec<(i32, i32, String, i32, i32)> = Vec::new();
        let mut short = Vec::new();
        for (club, playable) in managed.into_iter().map(|c| (c, true)).chain(unmanaged.into_iter().map(|c| (c, false))) {
            let mut rows: Vec<ContractRow> = self
                .world
                .conn
                .prepare_cached(
                    "SELECT p.id, p.display_name, p.contract_expires, p.birth_date, p.birth_year,
                            COALESCE(pl.current_ability, 1), COALESCE(pl.potential_ability, 0),
                            COALESCE(p.loyalty, 10), COALESCE(p.ambition, 10), p.club_joined,
                            COALESCE(pl.current_reputation, 0)
                     FROM people p JOIN players pl ON pl.person_id = p.id
                     WHERE p.club_id = ? AND p.is_player = 1 ORDER BY p.id",
                )?
                .query_map([club], |r| {
                    Ok(ContractRow {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        expires: r.get(2)?,
                        birth: r.get(3)?,
                        birth_year: r.get(4)?,
                        ca: r.get(5)?,
                        pa: r.get(6)?,
                        loyalty: r.get(7)?,
                        ambition: r.get(8)?,
                        joined: r.get(9)?,
                        rep: r.get(10)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
            // O que cada um vale para o clube: o CA e, até aos 20 anos, um terço do que ainda pode crescer
            let worth = |r: &ContractRow| {
                let age = age_on(r.birth.as_deref(), r.birth_year, &today);
                let pa = if r.pa > 0 { r.pa } else { r.ca + 20 };
                r.ca + if age <= 20 { (pa - r.ca).max(0) / 3 } else { 0 }
            };
            // O nível do plantel: a média dos 11 melhores CA
            let level = {
                let mut cas: Vec<i32> = rows.iter().map(|r| r.ca).collect();
                cas.sort_unstable_by(|a, b| b.cmp(a));
                cas.truncate(11);
                if cas.is_empty() { 0 } else { cas.iter().sum::<i32>() / cas.len() as i32 }
            };
            rows.sort_by_key(|r| (std::cmp::Reverse(worth(r)), r.id));
            let (mut renewed, mut left, mut said_no) = (Vec::new(), Vec::new(), Vec::new());
            for (rank, r) in rows.into_iter().enumerate() {
                if precontracted.contains(&r.id) {
                    continue;
                }
                match r.expires.as_deref() {
                    Some(e) if e > cutoff => continue,
                    None if !year_end || !playable => continue,
                    _ => {}
                }
                if ghosts.contains(&r.id) {
                    self.world
                        .conn
                        .execute("UPDATE people SET club_id = NULL, club_job = NULL, contract_expires = NULL WHERE id = ?", [r.id])?;
                    continue;
                }
                let age = age_on(r.birth.as_deref(), r.birth_year, &today);
                // Fica quem é dos melhores do plantel; os veteranos só se forem titulares e os
                // juniores só se já forem do grupo principal
                let wanted = match age {
                    _ if club == self.club_id && r.expires.is_some() && !start => false,
                    _ if !playable => true,
                    ..=20 => rank < YOUTH_RANK,
                    21..=33 => rank < KEEP_BEST,
                    _ => rank < VETERAN_RANK && age < 36,
                };
                let stays = wanted && {
                    let mood = personality::RenewalMood {
                        loyalty: r.loyalty as f64,
                        ambition: r.ambition as f64,
                        seasons: r.joined.as_deref().filter(|j| j.len() >= 10).map_or(0, |j| age_on(Some(j), None, &today).max(0)),
                        morale: self.squads.states.get(&r.id).map(|s| s.morale),
                        unhappy: unhappy.contains(&r.id),
                        above_squad: r.ca - level,
                        age,
                    };
                    uniform(&mut mood_rng) < personality::renewal_stay_chance(&mood)
                };
                if stays {
                    let years = match age {
                        ..=23 => 3 + rng.next_u32() % 2,
                        24..=29 => 2 + rng.next_u32() % 3,
                        _ => 1 + rng.next_u32() % 2,
                    } as i32;
                    let until = format!("{}-06-30", year + years);
                    self.world.conn.execute("UPDATE people SET contract_expires = ? WHERE id = ?", params![until, r.id])?;
                    self.world
                        .conn
                        .execute("INSERT INTO player_log (person_id, kind, date) VALUES (?, 'renewed', ?)", params![r.id, self.date])?;
                    self.remove_unhappy(r.id, "contract")?;
                    self.remove_unhappy(r.id, "paid")?;
                    // O salário novo: até aos 30, o que pede pelo valor de hoje (pelo menos +10%);
                    // os mais velhos ficam com o que têm
                    if age <= RAISE_UNTIL && playable {
                        self.renewal_raise(r.id, club)?;
                    }
                    if club != self.club_id && r.rep >= super::rumours::STAR_REP {
                        stars_renewed.push((r.rep, r.id, r.name.clone(), club, years));
                    }
                    renewed.push(format!("{} (até {})", r.name, super::cm_date(&until)));
                } else {
                    self.world
                        .conn
                        .execute("UPDATE people SET club_id = NULL, club_job = NULL, contract_expires = NULL WHERE id = ?", [r.id])?;
                    if !start {
                        self.log_transfer(r.id, Some(club), None, 0, "expired")?;
                    }
                    if wanted {
                        refused.push((r.rep, r.id, r.name.clone(), club));
                        said_no.push(r.name);
                    } else {
                        left.push(r.name);
                    }
                }
            }
            if !playable && !said_no.is_empty() {
                short.push(club);
            }
            if club == self.club_id && !(renewed.is_empty() && left.is_empty() && said_no.is_empty()) {
                let mut body = String::from(if start {
                    "Acabaram os contratos da temporada passada."
                } else {
                    "Acabaram os contratos desta temporada."
                });
                if !renewed.is_empty() {
                    body += &format!("\n\nRenovaram: {}.", join_names(&renewed));
                }
                if !said_no.is_empty() {
                    body += &format!("\n\nRecusaram renovar e saem livres: {}.", join_names(&said_no));
                }
                if !left.is_empty() {
                    body += &format!("\n\nSaem livres: {}.", join_names(&left));
                }
                self.push_news(fresh, next_id, "message", "Contratos".into(), body);
            }
        }
        // As ligas não jogáveis não contratam: quem ficou abaixo de 18 recebe jogadores de enchimento
        if !short.is_empty() {
            self.top_up_squads(short)?;
        }
        // Os de enchimento que saíram somem do save; as reservas do treinador, se ficaram curtas,
        // recebem outros (com uma "B" não há reservas)
        self.purge_free_ghosts()?;
        // Ao começar o jogo, as reservas do treinador ainda vão ser feitas (`start_reserves`)
        if !start && !self.sacked() && !matches!(self.reserve_mode()?, super::reserves::ReserveMode::BTeam(_)) {
            self.reserve_ghosts()?;
            self.clean_selection()?;
        }
        // Os nomes maiores que recusaram renovar, numa notícia para o mercado
        refused.sort_by_key(|r| (std::cmp::Reverse(r.0), r.1));
        let names: Vec<String> = refused
            .iter()
            .filter(|r| r.0 >= NOTABLE_REFUSAL && r.3 != self.club_id)
            .take(10)
            .map(|r| {
                self.cite(r.1, &r.2);
                format!("{} ({})", r.2, self.club_short(r.3))
            })
            .collect();
        if !names.is_empty() {
            let body = format!("Não quiseram renovar e estão livres para assinar com outro clube: {}.", join_names(&names));
            self.push_news(fresh, next_id, "contract", "Recusaram renovar".into(), body);
        }
        // As duas estrelas maiores que renovaram com um clube da IA, na imprensa
        stars_renewed.sort_by_key(|r| (std::cmp::Reverse(r.0), r.1));
        for (_, id, name, club, years) in stars_renewed.into_iter().take(2) {
            let wage: i64 = self.world.conn.query_row("SELECT COALESCE(wage, 0) FROM people WHERE id = ?", [id], |r| r.get(0))?;
            let team = self.club_short(club);
            self.cite(id, &name);
            let body = format!(
                "{name} assinou um novo contrato com o {team}: {years} temporadas, com um salário de {} por semana.",
                super::market::money_text(wage)
            );
            self.push_news(fresh, next_id, super::rumours::RUMOUR, format!("{name} assina novo contrato com o {team}"), body);
        }
        Ok(())
    }

    /// Plantéis com menos de [`MIN_SQUAD`] jogadores contratam livres (primeiro do país, com
    /// CA à medida do plantel, um guarda-redes se faltar). Provisório até ao mercado do 3.7.
    fn fill_squads(&mut self, kind: SeasonKind, fresh: &mut Vec<NewsItem>, next_id: &mut i32) -> Result<()> {
        let managed = self.managed_sql(Some(kind));
        let today = self.date.clone();
        let year: i32 = today[0..4].parse().unwrap_or(0);
        let mut rng = self.season_rng(0xF111);
        // Os clubes com mais reputação escolhem primeiro
        let sql = format!("SELECT id FROM clubs WHERE division_id IN ({managed}) ORDER BY reputation DESC, id");
        let clubs: Vec<i32> = self.world.conn.prepare(&sql)?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        for club in clubs {
            let (count, keepers, avg, nation): (i64, i64, Option<f64>, Option<i32>) = self.world.conn.query_row(
                "SELECT COUNT(*), SUM(pl.pos_goalkeeper >= 15), AVG(pl.current_ability), c.nation_id
                 FROM clubs c LEFT JOIN people p ON p.club_id = c.id AND p.is_player = 1
                 LEFT JOIN players pl ON pl.person_id = p.id WHERE c.id = ? GROUP BY c.id",
                [club],
                |r| Ok((r.get(0)?, r.get::<_, Option<i64>>(1)?.unwrap_or(0), r.get(2)?, r.get(3)?)),
            )?;
            let mut count = count as usize;
            let mut keepers = keepers;
            let ceiling = (avg.unwrap_or(80.0) * 1.15).round() as i32;
            let mut signed = Vec::new();
            if count >= MIN_SQUAD {
                continue;
            }
            while count < FILL_TO {
                let mut need_gk = keepers < 2;
                let free_agent = |need_gk: bool| -> Result<Option<(i32, String)>> {
                    Ok(self
                        .world
                        .conn
                        .prepare_cached(
                            "SELECT p.id, p.display_name FROM people p JOIN players pl ON pl.person_id = p.id
                         WHERE p.is_player = 1 AND p.club_id IS NULL AND p.id NOT IN (SELECT person_id FROM retired)
                           AND ?1 - COALESCE(p.birth_year, ?1 - 25) BETWEEN 18 AND 33
                           AND pl.current_ability <= ?2 AND (?3 = 0 OR pl.pos_goalkeeper >= 15)
                         ORDER BY (p.nation_id IS ?4) DESC, pl.current_ability DESC, p.id LIMIT 1",
                        )?
                        .query_row(params![year, ceiling, need_gk as i32, nation], |r| Ok((r.get(0)?, r.get(1)?)))
                        .optional()?)
                };
                let mut pick = free_agent(need_gk)?;
                if pick.is_none() && need_gk {
                    // Sem guarda-redes livres: fica com o que houver
                    need_gk = false;
                    keepers = 2;
                    pick = free_agent(false)?;
                }
                let Some((id, name)) = pick else { break };
                let until = format!("{}-06-30", year + 1 + (rng.next_u32() % 2) as i32);
                self.world.conn.execute(
                    "UPDATE people SET club_id = ?, club_job = ?, club_joined = ?, contract_expires = ? WHERE id = ?",
                    params![club, PLAYER_JOB, today, until, id],
                )?;
                count += 1;
                if need_gk {
                    keepers += 1;
                }
                signed.push(name);
            }
            if club == self.club_id && !signed.is_empty() {
                let body = format!(
                    "O elenco tinha menos de {MIN_SQUAD} jogadores: o auxiliar contratou jogadores livres: {}.",
                    join_names(&signed)
                );
                self.push_news(fresh, next_id, "message", "Reforços para o elenco".into(), body);
            }
        }
        Ok(())
    }

    /// Tira da escolha do treinador quem já não é do clube (saiu, reformou-se, foi para a equipa
    /// B); as funções vazias o adjunto preenche no dia do jogo. Os das reservas ficam: o
    /// treinador pode relacioná-los.
    pub(super) fn clean_selection(&mut self) -> Result<()> {
        if self.selection.is_none() {
            return Ok(());
        }
        let squad: Vec<i32> = self
            .world
            .conn
            .prepare("SELECT id FROM people WHERE club_id = ? AND is_player = 1")?
            .query_map([self.club_id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let Some(sel) = &mut self.selection else { return Ok(()) };
        for s in &mut sel.starters {
            if s.is_some_and(|id| !squad.contains(&id)) {
                *s = None;
            }
        }
        sel.bench.retain(|id| squad.contains(id));
        Ok(())
    }

    // ---- Nova época (1 de janeiro) ----

    /// Nova época do ano civil (1/1) ou europeia (1/7): sorteios, calendários e plantéis.
    fn new_season(&mut self, kind: SeasonKind, fresh: &mut Vec<NewsItem>, next_id: &mut i32) -> Result<()> {
        let season = self.season();
        let starts_here = |comp: i32| regulation::season_kind(comp) == kind;
        if kind == SeasonKind::Calendar {
            self.world.start_year = season; // as idades nas telas contam a partir daqui
        }
        if kind == SeasonKind::Calendar {
            self.carry_apps_bonus()?;
        }
        self.reset_bases(kind)?;
        for st in self.squads.states.values_mut() {
            if kind == SeasonKind::Calendar {
                st.apps = 0;
            }
            st.clear_cards(starts_here);
        }
        self.schedule_season(kind, season, fresh, next_id)?;
        // Clubes pequenos sem jogadores no patch ganham plantel, como no CM
        self.complete_squads()?;
        self.refresh_live()?;
        if let Some(n) = self.season_news(*next_id, kind) {
            fresh.push(n);
            *next_id += 1;
        }
        if self.kind_of(self.club_id)? == kind {
            self.archive_news()?;
            self.board_new_season(fresh, next_id)?;
            self.numbers_news(fresh, next_id)?;
        }
        Ok(())
    }

    /// Volta a ler os clubes vivos (os que jogam nesta época, mais o do treinador): nomes,
    /// números de camisola e os atributos que o estado dos jogadores usa.
    pub(super) fn refresh_live(&mut self) -> Result<()> {
        // Também os adversários dos amigáveis por jogar (de uma excursão, ou já da época seguinte)
        let friendlies = self.matches.iter().filter(|m| m.competition_id == super::friendlies::CLUB_FRIENDLY && m.result.is_none());
        let mut live: Vec<i32> =
            self.season_matches().chain(friendlies).flat_map(|m| [m.home_id, m.away_id]).chain([self.club_id]).collect();
        live.sort_unstable();
        live.dedup();
        super::numbers::fix_squad_numbers(&self.world, &live, self.seed, Some(self.club_id))?;
        let mut all: Vec<i32> = self.matches.iter().flat_map(|m| [m.home_id, m.away_id]).chain(live.iter().copied()).collect();
        all.sort_unstable();
        all.dedup();
        self.clubs = club_refs(&self.world, &all)?;
        self.competitions = competition_names(&self.world, &self.matches)?;
        self.squads.traits = Squads::load_traits(&self.world, &live)?;
        Ok(())
    }

    /// O PA "aleatório" do banco (-1, -2 no CM) sorteado de uma vez, ao criar o jogo (e nos saves
    /// de antes): sem isso a lista mostrava o número cru até à primeira virada de temporada.
    pub(super) fn resolve_random_potential(&mut self) -> Result<usize> {
        let today = self.date.clone();
        let mut rng = self.season_rng(0x9A7E);
        type Row = (i32, Option<String>, Option<i32>, Option<i32>, Option<i32>);
        let rows: Vec<Row> = self
            .world
            .conn
            .prepare(
                "SELECT p.id, p.birth_date, p.birth_year, pl.current_ability, pl.potential_ability FROM people p JOIN players pl ON pl.person_id = p.id
                 WHERE pl.potential_ability < 0 ORDER BY p.id",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut set = self.world.conn.prepare("UPDATE players SET potential_ability = ? WHERE person_id = ?")?;
        for (id, birth, birth_year, ca, pa) in &rows {
            let ca = ca.unwrap_or(1).max(1);
            set.execute([random_potential(ca, *pa, age_on(birth.as_deref(), *birth_year, &today), &mut rng), *id])?;
        }
        Ok(rows.len())
    }

    // ---- Evolução do CA (dia 1 de cada mês) ----

    fn develop(&mut self) -> Result<()> {
        let today = self.date.clone();
        let managed = self.managed_sql(None);
        let mut rng = self.season_rng(0xDE7E);
        // Jogos já feitos por cada clube nesta época, para medir quanto cada um jogou
        let mut club_games: HashMap<i32, i32> = HashMap::new();
        for m in self.season_matches().filter(|m| m.result.is_some()) {
            *club_games.entry(m.home_id).or_default() += 1;
            *club_games.entry(m.away_id).or_default() += 1;
        }
        let sql = format!(
            "SELECT p.id, p.club_id, p.birth_date, p.birth_year, pl.current_ability, pl.potential_ability, pl.pos_goalkeeper,
                    p.determination, p.professionalism
             FROM people p JOIN players pl ON pl.person_id = p.id JOIN clubs c ON c.id = p.club_id
             WHERE c.division_id IN ({managed}) AND p.is_player = 1 ORDER BY p.id"
        );
        type Row = (i32, i32, Option<String>, Option<i32>, Option<i32>, Option<i32>, Option<i32>, Option<i32>, Option<i32>);
        let rows: Vec<Row> = self
            .world
            .conn
            .prepare(&sql)?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?)))?
            .collect::<rusqlite::Result<_>>()?;
        // O treino do plantel do treinador (os outros clubes treinam "à média")
        let training = self.training_effects()?;
        let mut set_player =
            self.world.conn.prepare("UPDATE players SET current_ability = ?, potential_ability = ? WHERE person_id = ?")?;
        let mut set_person = self.world.conn.prepare("UPDATE people SET ability = ? WHERE id = ?")?;
        for (id, club, birth, birth_year, ca, pa, gk, det, prof) in rows {
            let ca = ca.unwrap_or(1).max(1);
            let age = age_on(birth.as_deref(), birth_year, &today);
            // PA negativo = "aleatório" no CM: fica fixo na primeira vez
            let pa_new = match pa {
                Some(p) if p > 0 => p.max(ca),
                _ => random_potential(ca, pa, age, &mut rng),
            };
            let keeper = gk.unwrap_or(0) >= 15;
            let gap = (pa_new - ca) as f64;
            let mut yearly = match age {
                ..=21 => gap * (0.22 + 0.12 * uniform(&mut rng)),
                22..=24 => gap * 0.15,
                25..=28 => gap * 0.08,
                29..=30 => 0.0,
                // Declínio: 1,5 por ano aos 31–32 e 3 × (idade − 32) depois (guarda-redes dois anos mais tarde)
                _ => {
                    let age = if keeper { age - 2 } else { age };
                    match age {
                        ..=30 => 0.0,
                        31..=32 => -1.5,
                        _ => -3.0 * (age - 32) as f64,
                    }
                }
            };
            if yearly > 0.0 {
                // Jogar conta: de 60% (sem jogos) a 140% (sempre a jogar); fora das ligas vivas, 100%
                let games = club_games.get(&club).copied().unwrap_or(0);
                let share = if games > 0 { (self.squads.state(id).apps as f64 / games as f64).min(1.0) } else { 0.5 };
                yearly *= 0.6 + 0.8 * share;
                let mind = (det.unwrap_or(10) + prof.unwrap_or(10)) as f64 / 2.0;
                yearly *= 0.8 + 0.4 * (mind - 1.0) / 19.0;
            }
            if let Some(t) = training.get(&id) {
                yearly *= if yearly > 0.0 { t.growth } else { t.decline };
            }
            let monthly = yearly / 12.0 + (uniform(&mut rng) - 0.5) * 0.4;
            let step = monthly.floor() as i32 + (uniform(&mut rng) < monthly - monthly.floor()) as i32;
            let new_ca = (ca + step).clamp(1, pa_new.max(ca));
            if new_ca != ca || Some(pa_new) != pa {
                set_player.execute(params![new_ca, pa_new, id])?;
                set_person.execute(params![new_ca, id])?;
            }
        }
        self.unsaved = true;
        Ok(())
    }

    // ---- Juniores (1 de março) ----

    /// O nível (PA médio) dos juniores de cada clube vivo num ano: (clube, nação, nível, safra).
    fn youth_levels(&self, year: i32) -> Result<Vec<(i32, Option<i32>, f64, i32)>> {
        let sql = format!(
            "SELECT id, nation_id, COALESCE(reputation, 3000), COALESCE(training, 4) FROM clubs WHERE division_id IN ({}) ORDER BY id",
            self.managed_sql(None)
        );
        let clubs: Vec<(i32, Option<i32>, i32, i32)> = self
            .world
            .conn
            .prepare(&sql)?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let talent = self.nation_talent()?;
        let nation_of = |n: Option<i32>| n.and_then(|n| talent.get(&n)).copied().unwrap_or(0.0);
        // O investimento da direção nas camadas jovens (Reunião com a Direcção)
        let invested: i32 =
            self.world.conn.query_row("SELECT youth_level FROM board WHERE id = 1", [], |r| r.get(0)).optional()?.unwrap_or(0);
        // A formação da nação e as instalações acompanham a reputação, que já está na base:
        // contam só o desvio do que é normal para clubes dessa reputação
        let nation_fit = linear_fit(&clubs.iter().map(|c| (c.2 as f64, nation_of(c.1))).collect::<Vec<_>>());
        let training_fit = linear_fit(&clubs.iter().map(|c| (c.2 as f64, c.3 as f64)).collect::<Vec<_>>());
        Ok(clubs
            .into_iter()
            .map(|(club, nation, reputation, training)| {
                let rep = reputation as f64;
                // Medido no patch: PA médio dos 11 melhores ≈ 84 + 0,0114 × reputação (Série A ≈ 147,
                // B ≈ 129, C ≈ 115). Tirado do próprio plantel haveria uma espiral (cada geração puxava a seguinte)
                let mut level = 84.0 + 0.0114 * rep;
                if club == self.club_id {
                    level += super::board_meeting::YOUTH_PA * invested.min(super::board_meeting::YOUTH_MAX) as f64;
                }
                level += nation_of(nation) - (nation_fit.0 + nation_fit.1 * rep);
                level += YOUTH_FACILITIES * (training as f64 - (training_fit.0 + training_fit.1 * rep));
                let vintage = self.vintage(club, year);
                level += VINTAGE_PA * vintage as f64;
                (club, nation, youth_curve(level), vintage)
            })
            .collect())
    }

    /// Saves de antes do 4.0 (save 81): sorteia de novo o PA dos juniores já criados com a conta
    /// nova. São os que entraram num 1º de março com 16 anos e ainda estão no clube de origem.
    pub(super) fn rebalance_youth(&mut self) -> Result<usize> {
        let sql = format!(
            "SELECT p.id, p.club_id, CAST(substr(p.club_joined, 1, 4) AS INTEGER), pl.current_ability
             FROM people p JOIN players pl ON pl.person_id = p.id
             WHERE p.is_player = 1 AND p.club_joined LIKE '%-03-01' AND substr(p.club_joined, 1, 4) >= '{}'
               AND p.birth_year = CAST(substr(p.club_joined, 1, 4) AS INTEGER) - 16
               AND p.id NOT IN (SELECT person_id FROM retired) AND p.id NOT IN (SELECT person_id FROM ghosts)
             ORDER BY p.id",
            self.first_year
        );
        let rows: Vec<(i32, i32, i32, i32)> = self
            .world
            .conn
            .prepare(&sql)?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut levels: HashMap<i32, HashMap<i32, f64>> = HashMap::new();
        let mut update = 0;
        for (id, club, year, ca) in rows {
            if let std::collections::hash_map::Entry::Vacant(e) = levels.entry(year) {
                e.insert(self.youth_levels(year)?.into_iter().map(|l| (l.0, l.2)).collect());
            }
            // Clube que saiu das ligas vivas: fica como está
            let Some(&level) = levels[&year].get(&club) else { continue };
            let mut rng = ChaCha8Rng::seed_from_u64((self.seed as u64) ^ (id as u64).wrapping_mul(0x9E37_79B9) ^ 0x1A7E_0081);
            let pa = youth_pa(level, ca, &mut rng).max(ca);
            update += self.world.conn.execute("UPDATE players SET potential_ability = ? WHERE person_id = ?", params![pa, id])?;
        }
        Ok(update)
    }

    fn youth_intake(&mut self, fresh: &mut Vec<NewsItem>, next_id: &mut i32) -> Result<()> {
        let year: i32 = self.date[0..4].parse().unwrap_or(0);
        let mut rng = self.season_rng(0x1A7E);
        let levels = self.youth_levels(year)?;
        let mut factory = self.player_factory()?;
        let mut ours = Vec::new();
        for (club, nation, level, vintage) in levels {
            // Um júnior por ano e, a um em cada três clubes, um segundo; numa geração de ouro, mais dois
            let extra = if vintage > 0 { 2 } else { 0 };
            for _ in 0..1 + rng.next_u32().is_multiple_of(3) as u32 + extra {
                let position = regen::random_position(&mut rng);
                let ca = 25 + (rng.next_u32() % 31) as i32;
                let pa = youth_pa(level, ca, &mut rng);
                let p = regen::NewPlayer {
                    club,
                    nation,
                    birth_year: year - 16,
                    ca,
                    pa,
                    position,
                    contract_until: format!("{}-12-31", year + 2),
                    template: None,
                };
                if let Some((id, name)) = self.create_player(&mut factory, &p, &mut rng)?
                    && club == self.club_id
                {
                    ours.push((id, format!("{name} ({})", position.1)));
                }
            }
        }
        self.refresh_live()?;
        if !ours.is_empty() {
            // Os juniores começam nas reservas
            for (id, _) in &ours {
                self.squads.states.entry(*id).or_default().reserve = true;
            }
            let names: Vec<String> = ours.into_iter().map(|o| o.1).collect();
            let body = format!(
                "Chegaram aos juniores do clube: {}.

Têm 16 anos e contrato de três anos. Começam no time de reservas.",
                join_names(&names)
            );
            self.push_news(fresh, next_id, "message", "Novos juniores".into(), body);
        }
        self.unsaved = true;
        Ok(())
    }
}

/// Acima deste nível dos juniores, cada ponto vale metade (os grandes da Europa não fazem só craques).
const YOUTH_SOFT_CAP: f64 = 150.0;
/// Chance de um júnior ser um craque fora da curva, venha de onde vier.
const YOUTH_GEM: f64 = 0.015;

fn youth_curve(level: f64) -> f64 {
    if level > YOUTH_SOFT_CAP { YOUTH_SOFT_CAP + (level - YOUTH_SOFT_CAP) / 2.0 } else { level }
}

/// PA de um júnior: o nível do clube ±15% ou, raramente, um craque (165–200) de qualquer lado.
fn youth_pa(level: f64, ca: i32, rng: &mut ChaCha8Rng) -> i32 {
    if uniform(rng) < YOUTH_GEM {
        return 165 + (rng.next_u32() % 36) as i32;
    }
    ((level * (0.85 + 0.3 * uniform(rng))).round() as i32).clamp(ca + 10, 195)
}

/// Reta dos mínimos quadrados (a, b) de y = a + b·x; sem variação em x, só a média.
fn linear_fit(points: &[(f64, f64)]) -> (f64, f64) {
    let n = points.len().max(1) as f64;
    let (mx, my) = (points.iter().map(|p| p.0).sum::<f64>() / n, points.iter().map(|p| p.1).sum::<f64>() / n);
    let var: f64 = points.iter().map(|p| (p.0 - mx).powi(2)).sum();
    let b = if var > 0.0 { points.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum::<f64>() / var } else { 0.0 };
    (my - b * mx, b)
}

/// PA de um jogador com PA "aleatório": um pouco acima do CA, com mais margem até aos 23 anos.
/// O -2 do banco é o aleatório "alto": promessa com mais folga (CA + 25 a 60 até aos 23).
fn random_potential(ca: i32, pa: Option<i32>, age: i32, rng: &mut ChaCha8Rng) -> i32 {
    let extra = match (pa == Some(-2), age <= 23) {
        (true, true) => 25 + rng.next_u32() % 36,
        (true, false) => 5 + rng.next_u32() % 11,
        (false, true) => 10 + rng.next_u32() % 31,
        (false, false) => rng.next_u32() % 8,
    };
    (ca + extra as i32).min(200)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::date;
    use crate::league::{SERIE_B, SERIE_D};
    use crate::{NewGame, World};

    #[test]
    fn youth_potential_is_rarely_elite() {
        let mut rng = ChaCha8Rng::seed_from_u64(7);
        let share = |level: f64, rng: &mut ChaCha8Rng| {
            (0..10_000).filter(|_| youth_pa(youth_curve(level), 40, rng) >= 185).count() as f64 / 10_000.0
        };
        // Um clube médio da Série A (~147) quase só dá craques pela sorte; o PSG (~187 antes da curva), uns 15%
        assert!(share(147.0, &mut rng) < 0.015);
        let psg = share(187.0, &mut rng);
        assert!((0.08..0.22).contains(&psg), "{psg}");
        assert_eq!(linear_fit(&[(0.0, 1.0), (2.0, 5.0)]), (1.0, 2.0));
        assert_eq!(linear_fit(&[(3.0, 4.0), (3.0, 6.0)]), (5.0, 0.0));
    }

    #[test]
    fn random_potential_minus_two_is_higher() {
        let mut rng = ChaCha8Rng::seed_from_u64(1);
        for _ in 0..200 {
            assert!((105..=140).contains(&random_potential(80, Some(-2), 18, &mut rng)));
            assert!((90..=120).contains(&random_potential(80, Some(-1), 18, &mut rng)));
            assert!((85..=95).contains(&random_potential(80, Some(-2), 28, &mut rng)));
            assert!((80..=87).contains(&random_potential(80, Some(-1), 28, &mut rng)));
        }
        assert_eq!(random_potential(190, Some(-2), 18, &mut rng), 200);
    }

    fn temp_dir(name: &str) -> crate::TempDir {
        crate::TempDir::new(format!("nextcm-season-{name}-{}", std::process::id()))
    }

    fn new_game(club_id: i32) -> NewGame {
        NewGame {
            save_name: "Temporada".into(),
            first_name: "Victor".into(),
            last_name: "Araujo".into(),
            birth_date: None,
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

    fn until(g: &mut Game, day: &str) {
        while g.date() < day {
            g.advance_day().unwrap();
        }
    }

    fn divisions(g: &Game) -> Vec<(i32, i32)> {
        g.world
            .conn
            .prepare("SELECT id, division_id FROM clubs WHERE division_id IN (65, 79, 80, 175) ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    #[test]
    fn age_on_counts_the_birthday() {
        assert_eq!(age_on(Some("2000-07-02"), None, "2025-07-01"), 24);
        assert_eq!(age_on(Some("2000-07-01"), None, "2025-07-01"), 25);
        assert_eq!(age_on(None, Some(1990), "2025-07-01"), 35);
    }

    #[test]
    fn a_season_ends_and_the_next_one_starts() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let run = |name: &str| {
            let dir = temp_dir(name);
            let mut g = Game::create(&world, &dir, &new_game(7568), 21).unwrap();
            let b_before = divisions(&g);
            until(&mut g, "2025-12-19");
            let b_table = g.table(SERIE_B);
            until(&mut g, "2026-01-01");
            (g, dir, b_before, b_table)
        };
        let (g, dir, before, b_table) = run("a");

        // Os 4 primeiros da B estão agora na A, e cada divisão continua com o mesmo número de clubes
        let now = divisions(&g);
        for r in b_table.iter().take(4) {
            assert!(now.contains(&(r.club.id, SERIE_A)), "{} subiu", r.club.short_name);
        }
        let count = |d: &[(i32, i32)], div: i32| d.iter().filter(|c| c.1 == div).count();
        for div in [SERIE_A, SERIE_B, SERIE_C, SERIE_D] {
            assert_eq!(count(&now, div), count(&before, div), "divisão {div}");
        }
        // Nova época 2026: todas as competições sorteadas, por jogar; idades a contar de 2026
        assert_eq!(g.season(), 2026);
        assert_eq!(g.world.start_year(), 2026);
        assert_eq!(g.fixtures(SERIE_A).len(), 380);
        assert!(g.fixtures(SERIE_A).iter().all(|f| f.home_goals.is_none()));
        assert_eq!(g.table(SERIE_B).len(), 20);
        assert_eq!(g.table(SERIE_C).len(), 20, "a C é viva, em turno único");
        assert_eq!(g.fixtures(SERIE_C).len(), 190);
        assert_eq!(g.fixtures(SERIE_D).len(), 16 * 30, "16 grupos de 6");
        assert_eq!(g.fixtures(crate::COPA_DO_BRASIL).len(), 32, "1ª fase em jogo único");
        for comp in [crate::LIBERTADORES, crate::SUL_AMERICANA] {
            let stages = g.competition_stages(comp);
            assert_eq!(stages[0].tables.len(), 8, "8 grupos");
            assert!(stages[0].tables.iter().all(|t| t.rows.len() == 4));
        }
        // Os clubes da Libertadores não estão na Sul-Americana, e o Brasil tem 6 em cada
        let clubs = |comp: i32| g.fixtures(comp).iter().flat_map(|f| [f.home.id, f.away.id]).collect::<std::collections::HashSet<_>>();
        assert!(clubs(crate::LIBERTADORES).is_disjoint(&clubs(crate::SUL_AMERICANA)));
        let brazil: Vec<i32> = g
            .world
            .conn
            .prepare("SELECT id FROM clubs WHERE nation_id = 27")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        for comp in [crate::LIBERTADORES, crate::SUL_AMERICANA] {
            assert_eq!(clubs(comp).iter().filter(|c| brazil.contains(c)).count(), 6, "competição {comp}");
        }
        let paulista = g.fixtures(67);
        assert_eq!(paulista.len(), 120, "16 clubes em turno único");
        assert!(paulista.iter().all(|f| f.date.as_str() >= "2026-01-17"));
        let history: i64 = g
            .world
            .conn
            .query_row("SELECT COUNT(*) FROM competition_history WHERE year = 2025 AND competition_id IN (65, 79, 80)", [], |r| r.get(0))
            .unwrap();
        assert_eq!(history, 3, "A, B e C");
        assert!(g.news().iter().any(|n| n.title == "Fim da temporada 2025"));
        assert!(g.news().iter().any(|n| n.title == "Calendário 2026"));

        // Mesma seed, mesma carreira
        let (again, dir2, ..) = run("b");
        assert_eq!(divisions(&again), now);
        drop((g, again));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dir2);
    }

    /// O "pronto quando" do 3.6 e do 3.7: a época de 2026 inteira com as competições do ano
    /// civil, e a época europeia de 2025/26 inteira (ligas, Liga dos Campeões e Liga Europa).
    #[test]
    fn a_full_2026_season() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = temp_dir("2026");
        let mut g = Game::create(&world, &dir, &new_game(7568), 5).unwrap();
        until(&mut g, "2026-06-09");
        // Os 3 últimos da Premier League e os 3 sorteados da League One, antes do fim da época europeia
        let pl_bottom: Vec<i32> = g.stage_table(crate::PREMIER_LEAGUE, 2025, 0, None).iter().rev().take(3).map(|r| r.club.id).collect();
        until(&mut g, "2026-12-21");
        // (a rodada inglesa do Natal, a 26/12, ainda está por jogar)
        let year: Vec<&crate::league::Match> =
            g.matches.iter().filter(|m| m.date.starts_with("2026") && m.date.as_str() < "2026-12-21").collect();
        assert!(year.len() > 2500, "{} jogos", year.len());
        assert!(year.iter().all(|m| m.result.is_some()), "todos jogados");
        // O Brasileirão e a Copa do Brasil param durante o Mundial (13/6 a 18/7)
        let paused = [SERIE_A, crate::league::SERIE_B, crate::league::SERIE_C, 68];
        let during: Vec<_> = year
            .iter()
            .filter(|m| paused.contains(&m.competition_id) && m.date.as_str() >= "2026-06-11" && m.date.as_str() <= "2026-07-19")
            .map(|m| (m.competition_id, m.round, m.date.as_str(), m.home_id, m.away_id))
            .collect();
        assert!(during.is_empty(), "jogo do Brasileirão durante o Mundial: {during:?}");
        // Ninguém joga duas vezes em menos de 3 dias
        let mut by_club: HashMap<i32, Vec<i32>> = HashMap::new();
        for m in &year {
            let day = date::parse(&m.date).unwrap();
            by_club.entry(m.home_id).or_default().push(day);
            by_club.entry(m.away_id).or_default().push(day);
        }
        for (club, mut days) in by_club {
            days.sort_unstable();
            let gap = days.windows(2).map(|w| w[1] - w[0]).min().unwrap_or(99);
            assert!(gap >= 3, "{} joga com {gap} dias de intervalo", g.club(club).short_name);
        }
        // Todas as competições acabaram, com campeão no historial: as do ano civil em 2026 e as
        // europeias na época de 2025/26 (o historial guarda o ano em que acaba, 2026)
        // (sem as de selecções, que seguem o ciclo de 4 anos)
        // (nem o Mundial de Clubes, que não se joga em 2026)
        let season_of = |r: &Regulation| if r.season == SeasonKind::European { 2025 } else { 2026 };
        let clubs: Vec<&Regulation> = regulation::all().iter().filter(|r| !r.is_national() && r.in_cycle(season_of(r))).collect();
        for r in &clubs {
            let season = season_of(r);
            assert!(g.podium(r.competition, season).is_some(), "competição {} sem campeão", r.competition);
        }
        let ids: Vec<String> = clubs.iter().map(|r| r.competition.to_string()).collect();
        let sql = format!("SELECT COUNT(*) FROM competition_history WHERE year = 2026 AND competition_id IN ({})", ids.join(","));
        let history: i64 = g.world.conn.query_row(&sql, [], |r| r.get(0)).unwrap();
        assert_eq!(history as usize, clubs.len());
        // Liga dos Campeões: 36 clubes na fase de liga, 8 jogos cada, 4 em casa e 4 fora
        let phase = g.stage_table(crate::CHAMPIONS_LEAGUE, 2025, 0, None);
        assert_eq!(phase.len(), 36);
        assert!(phase.iter().all(|r| r.played == 8));
        let homes = |club: i32| g.year_matches(crate::CHAMPIONS_LEAGUE, 2025).filter(|m| m.stage == 0 && m.home_id == club).count();
        assert!(phase.iter().all(|r| homes(r.club.id) == 4));
        // Os 3 últimos da Premier League desceram ao Championship
        let division =
            |club: i32| -> i32 { g.world.conn.query_row("SELECT division_id FROM clubs WHERE id = ?", [club], |r| r.get(0)).unwrap() };
        assert!(pl_bottom.iter().all(|&c| division(c) == 8), "desceram");
        assert_eq!(g.table(crate::PREMIER_LEAGUE).len(), 20, "a temporada 2026/27 já corre");
        // As notícias dos sorteios saem com os nomes dos clubes e das competições
        let draws: Vec<&NewsItem> = g.news().iter().filter(|n| n.title.starts_with("Sorteio")).collect();
        assert!(!draws.is_empty());
        assert!(draws.iter().all(|n| !n.body.contains("clube ") && n.title != "Sorteio da Liga"), "{:?}", draws[0].body);
        // Eliminatórias empatadas foram a penáltis
        assert!(year.iter().any(|m| m.pens.is_some()));
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn filler_players_have_no_contract_to_end() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = temp_dir("enchimento");
        let mut g = Game::create(&world, &dir, &new_game(7568), 3).unwrap();
        let ghost: i32 = g
            .world
            .conn
            .query_row("SELECT p.id FROM people p JOIN ghosts x ON x.person_id = p.id WHERE p.club_id = 7568 LIMIT 1", [], |r| r.get(0))
            .expect("as reservas têm jogadores de enchimento");
        let today = g.date.clone();
        let name = g.person_name(ghost).unwrap();
        // Não aparece nos contratos a acabar
        g.world.conn.execute("UPDATE people SET contract_expires = date(?, '+3 months') WHERE id = ?", params![today, ghost]).unwrap();
        let (mut fresh, mut id) = (Vec::new(), 1);
        g.contract_warning(&mut fresh, &mut id).unwrap();
        g.world.conn.execute("UPDATE people SET contract_expires = ? WHERE id = ?", params![today, ghost]).unwrap();
        assert!(fresh.iter().all(|n| !n.body.contains(&name)), "{:?}", fresh.iter().map(|n| &n.body).collect::<Vec<_>>());
        // No fim do contrato sai sem mensagem, e as reservas recebem outro se ficaram curtas
        g.contracts(&mut fresh, &mut id, &today, false).unwrap();
        let club: Option<i32> =
            g.world.conn.query_row("SELECT club_id FROM people WHERE id = ?", [ghost], |r| r.get(0)).optional().unwrap().flatten();
        let left: i64 = g.world.conn.query_row("SELECT COUNT(*) FROM players WHERE person_id = ?", [ghost], |r| r.get(0)).unwrap();
        assert_eq!(left, 0);
        assert_eq!(club, None, "apagado do save");
        assert!(fresh.iter().all(|n| !n.body.contains(&name)));
        let refill: i64 = g
            .world
            .conn
            .query_row(
                "SELECT COUNT(*) FROM people p JOIN ghosts x ON x.person_id = p.id WHERE p.club_id = 7568 AND p.id <> ?",
                [ghost],
                |r| r.get(0),
            )
            .unwrap();
        assert!(refill > 0, "as reservas voltam a ter enchimento");
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn contract_warning_accepts_free_shortlisted_players() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = temp_dir("aviso-livre");
        let mut g = Game::create(&world, &dir, &new_game(7568), 3).unwrap();
        // Dia do aviso de 6 meses: 15/06 para contrato em 15/12 (sem depender do fim do mês)
        g.date = "2028-06-15".into();
        // Sem clube, na lista de interesse, com contrato a acabar daqui a 6 meses
        let free: i32 = g
            .world
            .conn
            .query_row(
                "SELECT id FROM people WHERE is_player = 1 AND club_id IS NOT NULL AND id NOT IN (SELECT person_id FROM ghosts) LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        g.world.conn.execute("UPDATE people SET club_id = NULL, contract_expires = '2028-12-15' WHERE id = ?", [free]).unwrap();
        g.world.conn.execute("INSERT OR IGNORE INTO shortlist (person_id, added) VALUES (?, ?)", params![free, g.date]).unwrap();
        let (mut fresh, mut id) = (Vec::new(), 1);
        g.contract_warning(&mut fresh, &mut id).expect("o aviso não pode falhar com jogador sem clube");
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn expired_contracts_leave_a_trace() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = temp_dir("saidas-30-6");
        let mut g = Game::create(&world, &dir, &new_game(7568), 3).unwrap();
        let today = g.date.clone();
        // Todo jogador com contrato a acabar hoje; os de enchimento saem sem registro de propósito
        g.world.conn.execute("UPDATE people SET contract_expires = ? WHERE is_player = 1", [&today]).unwrap();
        let ghosts: HashSet<i32> = g
            .world
            .conn
            .prepare("SELECT person_id FROM ghosts")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let before: Vec<i32> = g
            .world
            .conn
            .prepare("SELECT id FROM people WHERE is_player = 1 AND club_id IS NOT NULL")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let (mut fresh, mut id) = (Vec::new(), 1);
        g.contracts(&mut fresh, &mut id, &today, false).unwrap();
        let mut sem_registro = Vec::new();
        for p in before.into_iter().filter(|p| !ghosts.contains(p)) {
            let club: Option<i32> = g.world.conn.query_row("SELECT club_id FROM people WHERE id = ?", [p], |r| r.get(0)).unwrap();
            if club.is_some() {
                continue;
            }
            let logged: i64 = g
                .world
                .conn
                .query_row("SELECT COUNT(*) FROM transfers WHERE person_id = ? AND kind = 'expired' AND date = ?", params![p, today], |r| {
                    r.get(0)
                })
                .unwrap();
            if logged == 0 {
                sem_registro.push(p);
            }
        }
        assert!(sem_registro.is_empty(), "saíram sem registro: {sem_registro:?}");
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn contract_warnings_and_precontracts() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = temp_dir("pre-contratos");
        let mut g = Game::create(&world, &dir, &new_game(7568), 3).unwrap();
        let today = g.date.clone();
        let squad: Vec<i32> = g
            .world
            .conn
            .prepare("SELECT id FROM people WHERE club_id = 7568 AND is_player = 1 AND id NOT IN (SELECT person_id FROM loans) AND id NOT IN (SELECT person_id FROM ghosts) ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        // O aviso: falta 6 meses para um do plantel e 1 mês para um da Lista Preferencial
        let other: i32 = g
            .world
            .conn
            .query_row("SELECT id FROM people WHERE is_player = 1 AND club_id <> 7568 AND id NOT IN (SELECT person_id FROM loans) ORDER BY id LIMIT 1", [], |r| r.get(0))
            .unwrap();
        g.world.conn.execute("UPDATE people SET contract_expires = date(?, '+6 months') WHERE id = ?", params![today, squad[0]]).unwrap();
        g.world.conn.execute("UPDATE people SET contract_expires = date(?, '+1 months') WHERE id = ?", params![today, other]).unwrap();
        g.world.conn.execute("INSERT INTO shortlist (person_id, added) VALUES (?, ?)", params![other, today]).unwrap();
        let (mut fresh, mut id) = (Vec::new(), 1);
        g.contract_warning(&mut fresh, &mut id).unwrap();
        let body = &fresh.iter().find(|n| n.title == "Contratos a acabar").expect("aviso").body;
        assert!(body.contains(&format!("Faltam 6 meses para acabar o contrato de {}", g.person_name(squad[0]).unwrap())), "{body}");
        assert!(body.contains(&format!("{}, da sua Lista Preferencial", g.person_name(other).unwrap())), "{body}");
        // Pré-contratos da IA: todo o plantel nos últimos meses, pouco leal e sem anos no clube
        let ends = crate::date::add_days(&today, 120).unwrap();
        g.world
            .conn
            .execute(
                "UPDATE people SET contract_expires = ?, loyalty = 1, club_joined = ? WHERE club_id = 7568 AND is_player = 1",
                params![ends, today],
            )
            .unwrap();
        for d in 0..60 {
            g.date = crate::date::add_days(&today, d).unwrap();
            g.ai_precontracts(&mut fresh, &mut id).unwrap();
        }
        let (gone, to): (i32, i32) = g
            .world
            .conn
            .query_row(
                "SELECT person_id, to_club FROM ai_agreements WHERE from_club = 7568 AND fee = 0 ORDER BY person_id LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .expect("algum clube assinou um pré-contrato");
        assert!(fresh.iter().any(|n| n.title.starts_with(&g.person_name(gone).unwrap()) && n.body.contains("pré-contrato")));
        // Já não renova com o treinador e sai livre no dia a seguir ao fim do contrato
        assert!(g.contract_party(gone).is_err());
        // O perfil diz com quem assinou e o elenco mostra "Trn"
        let v = g.transfer_view(gone).unwrap();
        assert!(v.availability.starts_with("Pré-contrato com o") && !v.can_renew, "{}", v.availability);
        let mut squad = g.world.get_club(7568).unwrap();
        g.fill_squad(&mut squad).unwrap();
        assert_eq!(squad.players.iter().find(|p| p.id == gone).and_then(|p| p.info.as_deref()), Some("Trn"));
        g.date = crate::date::add_days(&ends, 1).unwrap();
        g.add_unhappy(gone, "contract").unwrap();
        g.complete_agreements().unwrap();
        // As queixas com o clube antigo ficam lá
        let left: i32 = g.world.conn.query_row("SELECT COUNT(*) FROM unhappy WHERE person_id = ?", [gone], |r| r.get(0)).unwrap();
        assert_eq!(left, 0);
        let club: Option<i32> = g.world.conn.query_row("SELECT club_id FROM people WHERE id = ?", [gone], |r| r.get(0)).unwrap();
        assert_eq!(club, Some(to));
        // Um emprestado ao clube do treinador, no fim do contrato com o dono: pré-contrato
        g.date = today.clone();
        let (lent, parent): (i32, i32) =
            (other, g.world.conn.query_row("SELECT club_id FROM people WHERE id = ?", [other], |r| r.get(0)).unwrap());
        g.world.conn.execute("UPDATE people SET club_id = 7568 WHERE id = ?", [lent]).unwrap();
        g.world.conn.execute("INSERT INTO loans (person_id, parent_id, until) VALUES (?, ?, ?)", params![lent, parent, ends]).unwrap();
        assert!(matches!(g.contract_party(lent).unwrap().2, super::super::deals::Party::Precontract));
        // Assinado o pré-contrato: o perfil diz que chega e não há mais propostas a fazer
        g.world
            .conn
            .execute(
                "INSERT INTO offers (person_id, buyer, kind, status, fee, created) VALUES (?, 7568, 'contract', 'signed', 0, ?)",
                params![lent, today],
            )
            .unwrap();
        assert!(g.contract_party(lent).is_err());
        let v = g.transfer_view(lent).unwrap();
        assert!(v.availability.starts_with("Pré-contrato com o") && !v.can_offer && !v.can_send_back, "{}", v.availability);
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn leaving_without_saving_undoes_the_world_changes() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = temp_dir("rollback");
        let mut g = Game::create(&world, &dir, &new_game(7568), 3).unwrap();
        let path = g.path().to_path_buf();
        let ca = |g: &Game| -> i64 { g.world.conn.query_row("SELECT SUM(current_ability) FROM players", [], |r| r.get(0)).unwrap() };
        let original = ca(&g);
        until(&mut g, "2025-09-02"); // duas evoluções mensais
        assert_ne!(ca(&g), original, "o CA mudou");
        drop(g); // sair sem gravar
        let g = Game::load(&path).unwrap();
        assert_eq!(ca(&g), original, "nada ficou salvo");
        assert_eq!(g.date(), "2025-07-01");
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn start_in_2026_27_and_brazil_2026() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = temp_dir("inicio");
        // Europa 26/27: um ano depois do patch, com o Brasil a meio de 2026
        let mut new = new_game(7568);
        new.start = crate::StartSeason::Europe;
        let g = Game::create(&world, &dir, &new, 3).unwrap();
        assert_eq!(g.date(), "2026-07-01");
        assert_eq!(g.world.start_year(), 2026);
        let first = |comp: i32| g.matches.iter().filter(|m| m.competition_id == comp).map(|m| m.date.clone()).min().unwrap();
        assert!(first(crate::league::SERIE_A).starts_with("2026-08"), "a Série A de 2026 joga-se com as datas da transição");
        assert!(first(7).starts_with("2026-08"), "a Premier League de 2026/27");
        // Os contratos dos jogadores que acabaram a 30/6/2026 já foram tratados e os empréstimos de 2025/26 acabaram
        let expired: i64 = g
            .world
            .conn
            .query_row(
                &format!("SELECT COUNT(*) FROM people p JOIN clubs c ON c.id = p.club_id WHERE c.division_id IN ({}) AND p.is_player = 1 AND p.contract_expires < '2026-07-01'", g.managed_ids()),
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(expired, 0);
        let loans: i64 = g.world.conn.query_row("SELECT COUNT(*) FROM loans WHERE until < '2026-07-01'", [], |r| r.get(0)).unwrap();
        assert_eq!(loans, 0);
        let squad: i64 =
            g.world.conn.query_row("SELECT COUNT(*) FROM people WHERE club_id = 7568 AND is_player = 1", [], |r| r.get(0)).unwrap();
        assert!(squad >= 22, "o elenco do treinador não se esvazia ({squad})");
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
        // Brasil 2026: do patch, o 2º semestre de 2025 já jogado, o treinador chega a 1/1/2026
        new.start = crate::StartSeason::Brazil;
        let g = Game::create(&world, &dir, &new, 3).unwrap();
        assert_eq!(g.date(), "2026-01-01");
        assert!(g.year_matches(crate::league::SERIE_A, 2025).all(|m| m.result.is_some()));
        assert!(g.year_matches(crate::league::SERIE_A, 2026).count() > 0);
        assert!(!g.sacked());
        assert!(g.news[0].title.starts_with("Bem-vindo"));
        let file = g.path().to_path_buf();
        drop(g);
        let g = Game::load(&file).unwrap();
        assert_eq!(g.first_year, 2025);
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn national_cups_have_champions_without_clashes() {
        let Some(world) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = temp_dir("copas");
        let mut g = Game::create(&world, &dir, &new_game(7568), 23).unwrap();
        until(&mut g, "2026-06-01");
        // Cada copa europeia (e a Saudita) tem campeão; as supertaças de agosto também
        for comp in [351, 352, 348, 339, 337, 335, 347, 371, 338, 377, 353, 91, 96, 99, 102, 349, 341, 397, 329] {
            assert!(g.podium(comp, 2025).is_some(), "copa {comp} sem campeão");
        }
        // A Conference, as duas da Ásia e a Intercontinental de dezembro; o Troféu dos Campeões de janeiro
        for (comp, year) in [(327, 2025), (110, 2025), (62, 2025), (325, 2025), (181, 2026)] {
            assert!(g.podium(comp, year).is_some(), "competição {comp} sem campeão");
        }
        assert_eq!(g.year_matches(325, 2025).count(), 4, "Intercontinental: 2 da 1ª fase, a Challenge e a final");
        // Na FA Cup, a Premier League só entra na 2ª ronda (a 3ª fase é da Championship)
        let premier: Vec<i32> = g
            .world
            .conn
            .prepare("SELECT id FROM clubs WHERE division_id = 7")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let fa: Vec<&crate::league::Match> = g.year_matches(351, 2025).collect();
        assert_eq!(fa.iter().filter(|m| m.round == 1).count(), 12);
        assert!(fa.iter().filter(|m| m.round == 1).all(|m| !premier.contains(&m.home_id) && !premier.contains(&m.away_id)));
        assert_eq!(fa.iter().filter(|m| m.round == 2).count(), 16);
        // Na Coppa Italia os 8 primeiros só entram nas oitavas
        assert_eq!(g.year_matches(339, 2025).filter(|m| m.stage == 1 && m.round == 1).count(), 8);
        // Nenhum clube com dois jogos a menos de 3 dias, e houve jogos da liga adiados
        let clashes = g.fixture_clashes();
        assert!(clashes.is_empty(), "{clashes:#?}");
        let premier_days: std::collections::HashSet<u32> = g.year_matches(7, 2025).filter_map(|m| date::weekday(&m.date)).collect();
        assert!(premier_days.contains(&3) || premier_days.contains(&2), "jogos da Premier adiados para o meio da semana");
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

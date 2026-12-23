//! Competições vivas (marco 3.6): a partir dos regulamentos (`regulation.rs`), quem entra,
//! os sorteios (grupos e eliminatórias), os calendários de cada fase, o desempate por
//! penáltis, a passagem de fase em fase e os campeões. Tudo sorteado com a seed do jogo,
//! a época e a competição, então a mesma seed dá as mesmas competições.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

use rand_chacha::ChaCha8Rng;
use rand_core::{RngCore, SeedableRng};
use serde::Serialize;
use ts_rs::TS;

use super::{Game, NewsItem, cm_date};
use crate::engine::{self, uniform};
use crate::league::{self, Fixture, Match, StandingRow};
use crate::person::ClubRef;
use crate::regulation::{self, ContinentPick, GroupDraw, Pairing, Pick, Regulation, SeasonKind, SingleHome, StageKind};
use crate::{Error, Result, date};

/// Uma tabela de uma fase: a classificação toda ou um grupo.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct GroupTable {
    /// "" numa classificação única, "Grupo A"...
    pub name: String,
    pub rows: Vec<StandingRow>,
}

/// Uma eliminatória: os jogos (um ou dois) e quem passou.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct TieView {
    /// O clube da casa no primeiro jogo e o outro.
    pub first: ClubRef,
    pub second: ClubRef,
    pub games: Vec<Fixture>,
    /// Golos no total, do ponto de vista de `first`.
    pub aggregate: Option<(i32, i32)>,
    /// Penáltis, do ponto de vista de `first`.
    pub pens: Option<(i32, i32)>,
    pub winner: Option<i32>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct KoRoundView {
    pub name: String,
    pub ties: Vec<TieView>,
}

/// Uma fase de uma competição, como a tela Classificação a mostra.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct StageView {
    /// A fase no regulamento (para pedir as Vistas da Classificação).
    pub index: i32,
    pub name: String,
    /// "league", "groups" ou "knockout"
    pub kind: String,
    pub tables: Vec<GroupTable>,
    pub rounds: Vec<KoRoundView>,
}

/// Mando dos jogos de uma fase de liga: cada clube joga um número par de jogos, então
/// orientar cada jogo no sentido em que um circuito de Euler (Hierholzer) o percorre dá a
/// todos metade em casa e metade fora.
pub(super) fn orient_evenly(days: &mut [Vec<(i32, i32)>]) {
    let games: Vec<(usize, usize)> = days.iter().enumerate().flat_map(|(d, g)| (0..g.len()).map(move |i| (d, i))).collect();
    let mut adjacency: HashMap<i32, Vec<usize>> = HashMap::new();
    let mut clubs = Vec::new();
    for (e, &(d, i)) in games.iter().enumerate() {
        let (a, b) = days[d][i];
        for c in [a, b] {
            if !adjacency.contains_key(&c) {
                clubs.push(c);
            }
            adjacency.entry(c).or_default().push(e);
        }
    }
    let mut used = vec![false; games.len()];
    let mut next: HashMap<i32, usize> = HashMap::new();
    for start in clubs {
        let mut stack = vec![start];
        while let Some(&v) = stack.last() {
            let edges = &adjacency[&v];
            let k = next.entry(v).or_default();
            while *k < edges.len() && used[edges[*k]] {
                *k += 1;
            }
            if *k == edges.len() {
                stack.pop();
                continue;
            }
            let e = edges[*k];
            used[e] = true;
            let (d, i) = games[e];
            let (a, b) = days[d][i];
            let w = if a == v { b } else { a };
            days[d][i] = (v, w); // percorrido de v para w: v em casa
            stack.push(w);
        }
    }
}

/// Ordem das posições num quadro de `n` (potência de 2): 1, 8, 4, 5, 2, 7, 3, 6 para 8.
fn bracket_order(n: usize) -> Vec<usize> {
    let mut order = vec![1];
    while order.len() < n {
        let size = order.len() * 2;
        order = order.iter().flat_map(|&s| [s, size + 1 - s]).collect();
    }
    order
}

pub(super) fn shuffle<T>(v: &mut [T], rng: &mut impl RngCore) {
    for i in (1..v.len()).rev() {
        let j = (rng.next_u64() % (i as u64 + 1)) as usize;
        v.swap(i, j);
    }
}

fn group_name(g: u8) -> String {
    format!("Grupo {}", (b'A' + g) as char)
}

/// Divisão de um clube para "o mais fraco joga em casa": o escalão (A = 0, B = 1...), 9 sem divisão.
fn division_rank(division: Option<i32>) -> i32 {
    regulation::tier(division)
}

/// A maior potência de 2 que cabe em `n`.
fn power_below(n: usize) -> usize {
    if n == 0 { 0 } else { 1usize << (usize::BITS - 1 - n.leading_zeros()) }
}

/// Os pares da 1ª ronda de uma eliminatória (`entrants` do mais forte para o mais fraco).
fn pair_up(entrants: &[i32], pairing: Pairing, rng: &mut impl RngCore) -> Vec<(i32, i32)> {
    let n = entrants.len();
    match pairing {
        Pairing::Bracket => bracket_order(power_below(n)).chunks(2).map(|c| (entrants[c[0] - 1], entrants[c[1] - 1])).collect(),
        Pairing::Cross => {
            let (firsts, seconds) = entrants.split_at(n / 2);
            let g = firsts.len();
            // 1º A - 2º B, 1º C - 2º D... e depois 1º B - 2º A, 1º D - 2º C...: os dois de um grupo em metades diferentes do quadro
            let even = (0..g).step_by(2).filter(|&i| i + 1 < g).map(|i| (firsts[i], seconds[i + 1]));
            let odd = (1..g).step_by(2).map(|i| (firsts[i], seconds[i - 1]));
            even.chain(odd).collect()
        }
        Pairing::Pots => {
            let (top, bottom) = entrants.split_at(n / 2);
            let mut bottom = bottom.to_vec();
            shuffle(&mut bottom, rng);
            top.iter().copied().zip(bottom).collect()
        }
        Pairing::Open => {
            let mut all = entrants.to_vec();
            shuffle(&mut all, rng);
            all.chunks(2).filter(|c| c.len() == 2).map(|c| (c[0], c[1])).collect()
        }
    }
}

/// A preliminar de uma fase com `fill`: quantos entram direto na 2ª ronda (todos, se já for
/// uma potência de 2).
fn fill_byes(n: usize) -> usize {
    let p = power_below(n);
    if p == n { n } else { 2 * p - n }
}

impl Game {
    pub(super) fn comp_rng(&self, comp: i32, year: i32, tag: u64) -> ChaCha8Rng {
        let mix = (self.seed as u64)
            ^ ((year as u64) << 40)
            ^ (comp as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ tag.wrapping_mul(0xD1B5_4A32_D192_ED03);
        ChaCha8Rng::seed_from_u64(mix)
    }

    /// Jogos de uma competição numa época (o ano, ou o ano em que começa numa época europeia).
    pub(super) fn year_matches(&self, comp: i32, year: i32) -> impl Iterator<Item = &Match> {
        self.matches.iter().filter(move |m| m.competition_id == comp && regulation::season_of(comp, &m.date) == year)
    }

    /// A época em curso de uma competição.
    pub(super) fn current_season(&self, comp: i32) -> i32 {
        regulation::season_of(comp, &self.date)
    }

    pub(super) fn next_match_id(&self) -> i32 {
        self.matches.iter().map(|m| m.id).max().unwrap_or(0) + 1
    }

    /// Sorteia as competições de um tipo de época que começa em `year` (as do ano civil a 1
    /// de janeiro, as europeias a 1 de julho; na criação do jogo, as da transição e a época
    /// europeia). As fases seguintes saem à medida que as anteriores acabam.
    pub(super) fn schedule_season(&mut self, kind: SeasonKind, year: i32, fresh: &mut Vec<NewsItem>, next_id: &mut i32) -> Result<()> {
        for reg in regulation::all() {
            if reg.season != kind || (kind == SeasonKind::Calendar && year == self.first_year && reg.transition_dates.is_none()) {
                continue;
            }
            if self.comp_mode(reg.competition) == super::leagues::LeagueMode::Off {
                continue;
            }
            // Selecções: só nas épocas do ciclo; as fases finais sorteiam-se mais tarde
            if !reg.in_cycle(year) || reg.draw.is_some() {
                continue;
            }
            self.create_stage(reg, 0, year, fresh, next_id)?;
        }
        Ok(())
    }

    fn clubs_where(&self, sql_where: &str, arg: i32) -> Result<Vec<i32>> {
        let sql = format!("SELECT id FROM clubs WHERE {sql_where} ORDER BY reputation DESC, id");
        Ok(self.world.conn.prepare_cached(&sql)?.query_map([arg], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// Clubes numa competição numa época.
    fn clubs_in(&self, comp: i32, year: i32) -> HashSet<i32> {
        self.year_matches(comp, year).flat_map(|m| [m.home_id, m.away_id]).collect()
    }

    /// Quem entra numa fase, do mais forte (ou mais bem classificado) para o mais fraco.
    fn entrants(&self, reg: &Regulation, stage: usize, year: i32) -> Result<Vec<i32>> {
        let e = &reg.stages[stage].entrants;
        let mut out: Vec<i32> = Vec::new();
        let add = |out: &mut Vec<i32>, ids: Vec<i32>| {
            for id in ids {
                if !out.contains(&id) {
                    out.push(id);
                }
            }
        };
        for &d in &e.divisions {
            add(&mut out, self.clubs_where("division_id = ?", d)?);
        }
        if let Some(b) = &e.best_of {
            let best: Vec<i32> =
                self.clubs_where("division_id = ?", b.division)?.into_iter().filter(|c| !out.contains(c)).take(b.count).collect();
            add(&mut out, best);
        }
        if e.estadual {
            add(&mut out, self.clubs_where("reserve_division_id = ? AND is_national_team = 0", reg.competition)?);
        }
        // Copas regionais: os mais fortes dos estaduais da região que jogam uma divisão viva
        if let Some(p) = &e.estaduais {
            let mut pool: Vec<(i32, i32)> = Vec::new();
            for &c in &p.competitions {
                let rows: Vec<(i32, i32, Option<i32>)> = self
                    .world
                    .conn
                    .prepare_cached(
                        "SELECT id, COALESCE(reputation, 0), division_id FROM clubs
                         WHERE reserve_division_id = ? AND is_national_team = 0",
                    )?
                    .query_map([c], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect::<rusqlite::Result<_>>()?;
                pool.extend(rows.into_iter().filter(|r| r.2.is_some_and(|d| regulation::get(d).is_some())).map(|r| (r.0, r.1)));
            }
            pool.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            add(&mut out, pool.into_iter().map(|r| r.0).take(p.count).collect());
        }
        // Selecções: os anfitriões, os apurados de outras competições e as de mais reputação.
        // Cada anfitrião ocupa uma das vagas do seu continente.
        for name in &e.teams {
            add(&mut out, self.senior_team_of(name)?.into_iter().collect());
        }
        let hosts = if e.hosts { self.hosts_of(reg.competition, year)? } else { Vec::new() };
        add(&mut out, hosts.clone());
        for q in &e.qualified {
            let ids = self.pick(q.competition, &q.pick, 0, year)?;
            let continent = match ids.first() {
                Some(&t) => self.team_continent(t)?,
                None => None,
            };
            let slots = ids.len().saturating_sub(self.hosts_in(&hosts, continent)?);
            let ids: Vec<i32> = ids.into_iter().filter(|id| !out.contains(id)).take(slots).collect();
            add(&mut out, ids);
        }
        for n in &e.nations {
            let skip = match n.exclude_hosts {
                Some(c) => self.hosts_of(c, year)?,
                None => Vec::new(),
            };
            let slots = n.count.saturating_sub(self.hosts_in(&hosts, Some(n.continent))?);
            let teams = if n.under21 { self.u21_teams(n.continent)? } else { self.senior_teams(n.continent)? };
            let ids: Vec<i32> = teams
                .into_iter()
                .filter(|(id, nation)| !n.exclude.contains(nation) && !skip.contains(id) && !out.contains(id))
                .take(slots)
                .map(|(id, _)| id)
                .collect();
            add(&mut out, ids);
        }
        let mut excluded: HashSet<i32> = e.exclude.iter().flat_map(|&c| self.clubs_in(c, year)).collect();
        // As equipas B não jogam as copas nacionais
        let b_teams = if reg.is_cup() { self.b_teams()? } else { HashSet::new() };
        excluded.extend(&b_teams);
        out.retain(|c| !b_teams.contains(c));
        if let Some(l) = &e.league {
            let order = self.final_order(l.competition, year - 1)?;
            let mut pos = l.from.saturating_sub(1);
            let mut taken = 0;
            let free = |id: &i32, out: &Vec<i32>| !excluded.contains(id) && !out.contains(id);
            while taken < l.count && pos < order.len() {
                let id = order[pos];
                pos += 1;
                if free(&id, &out) {
                    out.push(id);
                    taken += 1;
                }
            }
            let cups = [e.cup_winner.map(|c| self.winner_of(c, year - 1)), e.cup_runner_up.map(|c| self.runner_up_of(c, year - 1))];
            for cand in cups.into_iter().flatten() {
                match cand {
                    Some(w) if free(&w, &out) => out.push(w),
                    // Campeão já dentro (ou sem Copa): entra o seguinte da tabela
                    _ => {
                        while pos < order.len() {
                            let id = order[pos];
                            pos += 1;
                            if free(&id, &out) {
                                out.push(id);
                                break;
                            }
                        }
                    }
                }
            }
        }
        // Vagas de várias ligas pela classificação da época anterior (Liga dos Campeões, Liga Europa)
        for l in &e.leagues {
            let order = self.final_order(l.competition, year - 1)?;
            let picked: Vec<i32> = order
                .into_iter()
                .skip(l.from.saturating_sub(1))
                .filter(|id| !excluded.contains(id) && !out.contains(id))
                .take(l.count)
                .collect();
            add(&mut out, picked);
        }
        // O campeão de cada copa; se já tiver vaga, o seguinte da liga dele
        for slot in &e.cup_winners {
            let free = |id: &i32, out: &Vec<i32>| !excluded.contains(id) && !out.contains(id);
            match self.winner_of(slot.cup, year - 1) {
                Some(w) if free(&w, &out) => out.push(w),
                _ => {
                    let order = self.final_order(slot.league, year - 1)?;
                    if let Some(id) = order.into_iter().skip(slot.from.saturating_sub(1)).find(|id| free(id, &out)) {
                        out.push(id);
                    }
                }
            }
        }
        for &c in &e.winners {
            if let Some(w) = self.winner_of(c, year - 1).filter(|w| !excluded.contains(w)) {
                add(&mut out, vec![w]);
            }
        }
        for c in &e.champions {
            let picked = self.champions_pick(c, year, &out, &excluded)?;
            add(&mut out, picked);
        }
        if let Some(p) = &e.previous {
            add(&mut out, self.pick(reg.competition, p, stage.saturating_sub(1), year)?);
        }
        for (k, q) in e.foreign.iter().enumerate() {
            let drawn = self.foreign_draw(reg.competition, year, k as u64, &q.nation, q.count, &out, &excluded)?;
            add(&mut out, drawn);
        }
        if let Some(c) = &e.continent {
            let drawn = self.continent_draw(reg.competition, year, c, &out, &excluded)?;
            add(&mut out, drawn);
        }
        // Os que entram mais tarde, noutra fase
        if let Some(x) = &e.except {
            let order = self.final_order(x.competition, year - 1)?;
            let skip: HashSet<i32> = order.into_iter().skip(x.from.saturating_sub(1)).take(x.count).collect();
            out.retain(|c| !skip.contains(c));
        }
        Ok(out)
    }

    /// As equipas B, II e Jong (pelo nome, como em `World::b_team`).
    fn b_teams(&self) -> Result<HashSet<i32>> {
        let rows: Vec<(i32, String)> = self
            .world
            .conn
            .prepare_cached(
                "SELECT c.id, c.short_name FROM clubs c
                 WHERE c.division_id IS NOT NULL AND c.is_national_team = 0
                   AND (c.short_name LIKE '% B' OR c.short_name LIKE 'Jong %'
                        OR (c.short_name LIKE '% II' AND EXISTS (SELECT 1 FROM clubs p
                            WHERE p.short_name = substr(c.short_name, 1, length(c.short_name) - 3) AND p.nation_id = c.nation_id)))",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows.into_iter().map(|r| r.0).collect())
    }

    /// O campeão de uma competição numa época: o do jogo ou, antes dele, o real do regulamento.
    pub(super) fn winner_of(&self, comp: i32, year: i32) -> Option<i32> {
        self.podium(comp, year).map(|p| p.0).or_else(|| regulation::get(comp)?.known_winner(year))
    }

    /// O vice de uma competição numa época (só as jogadas).
    fn runner_up_of(&self, comp: i32, year: i32) -> Option<i32> {
        self.podium(comp, year).and_then(|p| p.1)
    }

    /// Os campeões recentes de uma competição e os mais fortes de um continente (Mundial de Clubes).
    fn champions_pick(&self, c: &regulation::ChampionsPick, year: i32, taken: &[i32], excluded: &HashSet<i32>) -> Result<Vec<i32>> {
        let mut out: Vec<i32> = Vec::new();
        if let Some(comp) = c.competition {
            // As últimas `seasons` épocas com campeão (a da época em curso, se já acabou)
            let mut seasons = 0;
            for y in (year - c.seasons - 1..=year).rev() {
                if seasons == c.seasons || out.len() >= c.count {
                    break;
                }
                if let Some(w) = self.winner_of(comp, y) {
                    seasons += 1;
                    if !out.contains(&w) && !taken.contains(&w) && !excluded.contains(&w) {
                        out.push(w);
                    }
                }
            }
        }
        let rows: Vec<(i32, i32)> = self
            .world
            .conn
            .prepare_cached(
                "SELECT c.id, c.nation_id FROM clubs c JOIN nations n ON n.id = c.nation_id
                 WHERE n.continent_id = ? AND c.is_national_team = 0
                   AND (SELECT COUNT(*) FROM people p WHERE p.club_id = c.id AND p.is_player = 1) >= 11
                 ORDER BY c.reputation DESC, c.id",
            )?
            .query_map([c.continent], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let nation_of: HashMap<i32, i32> = rows.iter().copied().collect();
        let mut per_nation: HashMap<i32, usize> = HashMap::new();
        for id in &out {
            if let Some(&n) = nation_of.get(id) {
                *per_nation.entry(n).or_default() += 1;
            }
        }
        for (id, nation) in rows {
            if out.len() >= c.count {
                break;
            }
            let n = per_nation.entry(nation).or_default();
            if *n >= c.per_nation || out.contains(&id) || taken.contains(&id) || excluded.contains(&id) {
                continue;
            }
            *n += 1;
            out.push(id);
        }
        Ok(out)
    }

    /// As vagas das outras nações de um continente: sorteio pesado pela reputação (ao quadrado)
    /// entre os clubes mais fortes com plantel, no máximo `per_nation` por nação.
    fn continent_draw(&self, comp: i32, year: i32, c: &ContinentPick, taken: &[i32], excluded: &HashSet<i32>) -> Result<Vec<i32>> {
        let rows: Vec<(i32, i32, i32, String)> = self
            .world
            .conn
            .prepare_cached(
                "SELECT c.id, COALESCE(c.reputation, 1), n.id, n.name FROM clubs c JOIN nations n ON n.id = c.nation_id
                 WHERE n.continent_id = ? AND c.is_national_team = 0
                   AND (SELECT COUNT(*) FROM people p WHERE p.club_id = c.id AND p.is_player = 1) >= 11
                 ORDER BY c.reputation DESC, c.id",
            )?
            .query_map([c.continent], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?;
        // Os mais fortes de cada nação, e destes os 3 × `count` com mais reputação
        let mut per_nation: HashMap<i32, usize> = HashMap::new();
        let mut pool: Vec<(i32, i32, f64)> = Vec::new();
        for (id, rep, nation, name) in rows {
            // Os regulamentos usam os nomes do banco (em inglês); o save tem-nos em português
            let name = crate::nation_names::nation_en(&name).to_string();
            if c.exclude_nations.contains(&name) || taken.contains(&id) || excluded.contains(&id) {
                continue;
            }
            let n = per_nation.entry(nation).or_default();
            if *n < c.per_nation + 1 {
                *n += 1;
                pool.push((id, nation, (rep as f64).powi(2)));
            }
        }
        pool.truncate(3 * c.count);
        let mut rng = self.comp_rng(comp, year, 0xC0_4714);
        let mut chosen: HashMap<i32, usize> = HashMap::new();
        let mut out = Vec::new();
        while out.len() < c.count {
            pool.retain(|p| chosen.get(&p.1).copied().unwrap_or(0) < c.per_nation);
            if pool.is_empty() {
                break;
            }
            let total: f64 = pool.iter().map(|p| p.2).sum();
            let mut roll = uniform(&mut rng) * total;
            let mut i = 0;
            while i + 1 < pool.len() && roll >= pool[i].2 {
                roll -= pool[i].2;
                i += 1;
            }
            let (id, nation, _) = pool.remove(i);
            *chosen.entry(nation).or_default() += 1;
            out.push(id);
        }
        Ok(out)
    }

    /// Clubes de uma nação para uma continental: sorteio pesado pela reputação (ao quadrado)
    /// entre os 8 mais fortes com plantel, sem os que já entraram.
    #[allow(clippy::too_many_arguments)]
    fn foreign_draw(
        &self,
        comp: i32,
        year: i32,
        tag: u64,
        nation: &str,
        count: usize,
        taken: &[i32],
        excluded: &HashSet<i32>,
    ) -> Result<Vec<i32>> {
        let pool: Vec<(i32, i32)> = self
            .world
            .conn
            .prepare_cached(
                "SELECT c.id, COALESCE(c.reputation, 1) FROM clubs c JOIN nations n ON n.id = c.nation_id
                 WHERE n.name IN (?1, ?2) AND c.is_national_team = 0
                   AND (SELECT COUNT(*) FROM people p WHERE p.club_id = c.id AND p.is_player = 1) >= 11
                 ORDER BY c.reputation DESC, c.id",
            )?
            // Os regulamentos dizem a nação em inglês; o save tem os nomes em português (save 69)
            .query_map([nation, crate::nation_names::nation_pt(nation)], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut pool: Vec<(i32, f64)> = pool
            .into_iter()
            .filter(|(id, _)| !taken.contains(id) && !excluded.contains(id))
            .take(8)
            .map(|(id, rep)| (id, (rep as f64).powi(2)))
            .collect();
        let mut rng = self.comp_rng(comp, year, 0xF0_0000 + tag);
        let mut out = Vec::new();
        while out.len() < count && !pool.is_empty() {
            let total: f64 = pool.iter().map(|p| p.1).sum();
            let mut roll = uniform(&mut rng) * total;
            let mut i = 0;
            while i + 1 < pool.len() && roll >= pool[i].1 {
                roll -= pool[i].1;
                i += 1;
            }
            out.push(pool.remove(i).0);
        }
        Ok(out)
    }

    /// Clubes de uma competição pela ordem final de uma época: a classificação da 1ª fase,
    /// ou (sem jogos nessa época) quem esteve nela pela última posição do banco (a época de
    /// 2024/25 no patch), e na falta disso a divisão atual.
    fn final_order(&self, comp: i32, year: i32) -> Result<Vec<i32>> {
        let table = self.stage_table(comp, year, 0, None);
        if !table.is_empty() {
            return Ok(table.iter().map(|r| r.club.id).collect());
        }
        let last: Vec<i32> = self
            .world
            .conn
            .prepare_cached(
                "SELECT id FROM clubs WHERE last_division_id = ? ORDER BY last_position IS NULL, last_position, reputation DESC, id",
            )?
            .query_map([comp], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        if !last.is_empty() {
            return Ok(last);
        }
        Ok(self
            .world
            .conn
            .prepare_cached(
                "SELECT id FROM clubs WHERE division_id = ? ORDER BY last_position IS NULL, last_position, reputation DESC, id",
            )?
            .query_map([comp], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Clubes escolhidos pelos resultados de uma fase (a de `p.stage` ou `default_stage`).
    pub(super) fn pick(&self, comp: i32, p: &Pick, default_stage: usize, year: i32) -> Result<Vec<i32>> {
        let stage = p.stage.unwrap_or(default_stage);
        if let Some(n) = p.top {
            return Ok(self.stage_table(comp, year, stage, None).iter().take(n).skip(p.skip).map(|r| r.club.id).collect());
        }
        if let Some(n) = p.bottom {
            return Ok(self.stage_table(comp, year, stage, None).iter().rev().take(n).map(|r| r.club.id).collect());
        }
        if let Some(n) = p.group_top {
            // 1º A, 1º B, ... 2º A, 2º B, ...
            let groups = self.group_count(comp, year, stage);
            let tables: Vec<Vec<StandingRow>> = (0..groups).map(|g| self.stage_table(comp, year, stage, Some(g))).collect();
            let mut out = Vec::new();
            for rank in 0..n {
                for t in &tables {
                    if let Some(r) = t.get(rank) {
                        out.push(r.club.id);
                    }
                }
            }
            if let Some(b) = &p.best_place {
                out.extend(self.best_at_place(comp, year, stage, b.place, b.count));
            }
            return Ok(out);
        }
        if let Some(b) = &p.best_place {
            return Ok(self.best_at_place(comp, year, stage, b.place, b.count));
        }
        if let Some(r) = p.round_winners {
            return Ok(self.round_winners(comp, year, stage, r as i32 + 1).unwrap_or_default());
        }
        Err(Error::Invalid(format!("regulamento da competição {comp}: escolha de clubes vazia")))
    }

    /// Os `count` melhores no lugar `place` (a partir de 1) de todos os grupos de uma fase:
    /// pontos, saldo, golos marcados (os melhores 3ºs do Mundial).
    fn best_at_place(&self, comp: i32, year: i32, stage: usize, place: usize, count: usize) -> Vec<i32> {
        let mut rows: Vec<StandingRow> = (0..self.group_count(comp, year, stage))
            .filter_map(|g| self.stage_table(comp, year, stage, Some(g)).into_iter().nth(place.saturating_sub(1)))
            .collect();
        rows.sort_by(|a, b| {
            b.points
                .cmp(&a.points)
                .then((b.goals_for - b.goals_against).cmp(&(a.goals_for - a.goals_against)))
                .then(b.goals_for.cmp(&a.goals_for))
                .then(a.club.id.cmp(&b.club.id))
        });
        rows.into_iter().take(count).map(|r| r.club.id).collect()
    }

    fn group_count(&self, comp: i32, year: i32, stage: usize) -> u8 {
        self.year_matches(comp, year).filter(|m| m.stage as usize == stage).filter_map(|m| m.group).max().map_or(0, |g| g + 1)
    }

    /// Classificação de uma fase de pontos corridos (ou de um grupo dela).
    pub(super) fn stage_table(&self, comp: i32, year: i32, stage: usize, group: Option<u8>) -> Vec<StandingRow> {
        let (ms, clubs) = self.stage_games(comp, year, stage, group);
        if ms.is_empty() {
            return Vec::new();
        }
        league::standings(&ms, &clubs)
    }

    /// Os jogos de pontos corridos de uma fase (ou de um grupo) e os clubes que os jogam.
    fn stage_games(&self, comp: i32, year: i32, stage: usize, group: Option<u8>) -> (Vec<Match>, Vec<ClubRef>) {
        let ms: Vec<Match> =
            self.year_matches(comp, year).filter(|m| m.stage as usize == stage && m.group == group && m.tie.is_none()).cloned().collect();
        let mut ids: Vec<i32> = ms.iter().flat_map(|m| [m.home_id, m.away_id]).collect();
        ids.sort_unstable();
        ids.dedup();
        let clubs = ids.into_iter().map(|id| self.club(id)).collect();
        (ms, clubs)
    }

    /// Vistas da Classificação (5.0, item 6) de uma fase de liga na época em curso: "home" (só
    /// os jogos em casa), "away" (fora) ou "last5" (os 5 últimos jogos de cada clube); outra
    /// coisa dá a geral.
    pub fn stage_table_view(&self, comp: i32, stage: usize, view: &str) -> Vec<StandingRow> {
        let (ms, clubs) = self.stage_games(comp, self.current_season(comp), stage, None);
        if ms.is_empty() {
            return Vec::new();
        }
        match view {
            "home" => league::standings_by(&ms, &clubs, |m, team| m.home_id == team),
            "away" => league::standings_by(&ms, &clubs, |m, team| m.away_id == team),
            "last5" => {
                let mut played: Vec<&Match> = ms.iter().filter(|m| m.result.is_some()).collect();
                played.sort_by(|a, b| b.date.cmp(&a.date).then(b.id.cmp(&a.id)));
                let mut last: HashSet<(i32, i32)> = HashSet::new();
                let mut count: HashMap<i32, usize> = HashMap::new();
                for m in played {
                    for team in [m.home_id, m.away_id] {
                        let n = count.entry(team).or_default();
                        if *n < 5 {
                            *n += 1;
                            last.insert((m.id, team));
                        }
                    }
                }
                league::standings_by(&ms, &clubs, |m, team| last.contains(&(m.id, team)))
            }
            _ => league::standings(&ms, &clubs),
        }
    }

    /// Reputação e nação dos clubes (para os potes e para evitar a mesma nação num grupo). Nas
    /// selecções, o continente no lugar da nação (evita-se o mesmo continente num grupo).
    pub(super) fn club_facts(&self, ids: &[i32]) -> Result<HashMap<i32, (i32, Option<i32>, Option<i32>)>> {
        let mut out = HashMap::new();
        let mut stmt = self.world.conn.prepare_cached(
            "SELECT COALESCE(c.reputation, 0),
                    CASE WHEN c.is_national_team = 1 THEN 1000 + n.continent_id ELSE c.nation_id END, c.division_id
             FROM clubs c LEFT JOIN nations n ON n.id = c.nation_id WHERE c.id = ?",
        )?;
        for &id in ids {
            out.insert(id, stmt.query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?);
        }
        Ok(out)
    }

    /// Fase de liga: o sorteio por potes (`league_draw`). Se os números não dão (clubes a
    /// menos), `matchdays` jornadas tiradas de um calendário de todos contra todos, escolhido
    /// entre várias tentativas o que tem menos jogos entre clubes da mesma nação; depois o mando
    /// fica em metade em casa e metade fora.
    fn league_phase(&self, entrants: &[i32], matchdays: usize, rng: &mut impl RngCore) -> Result<Vec<Vec<(i32, i32)>>> {
        let facts = self.club_facts(entrants)?;
        let field: Vec<super::league_draw::Entrant> =
            entrants.iter().map(|&id| super::league_draw::Entrant { id, strength: facts[&id].0, nation: facts[&id].1 }).collect();
        if let Some(days) = super::league_draw::draw(&field, matchdays, rng) {
            return Ok(days);
        }
        let n = entrants.len() - entrants.len() % 2;
        let mut best: Option<(usize, Vec<Vec<(i32, i32)>>)> = None;
        for _ in 0..40 {
            let mut t = entrants[..n].to_vec();
            shuffle(&mut t, rng);
            let mut rounds: Vec<Vec<(i32, i32)>> = Vec::with_capacity(n - 1);
            for r in 0..n - 1 {
                rounds.push((0..n / 2).map(|i| if (r + i) % 2 == 0 { (t[i], t[n - 1 - i]) } else { (t[n - 1 - i], t[i]) }).collect());
                t[1..].rotate_right(1);
            }
            let mut idx: Vec<usize> = (0..n - 1).collect();
            shuffle(&mut idx, rng);
            let chosen: Vec<Vec<(i32, i32)>> = idx.iter().take(matchdays).map(|&r| rounds[r].clone()).collect();
            let clashes = chosen.iter().flatten().filter(|(a, b)| facts[a].1.is_some() && facts[a].1 == facts[b].1).count();
            if best.as_ref().is_none_or(|b| clashes < b.0) {
                best = Some((clashes, chosen));
                if clashes == 0 {
                    break;
                }
            }
        }
        let mut days = best.map(|b| b.1).unwrap_or_default();
        orient_evenly(&mut days);
        Ok(days)
    }

    fn draw_groups(&self, entrants: &[i32], size: usize, draw: GroupDraw, rng: &mut impl RngCore) -> Result<Vec<Vec<i32>>> {
        let n_groups = groups_for(entrants.len(), size);
        let mut groups: Vec<Vec<i32>> = vec![Vec::new(); n_groups];
        match draw {
            GroupDraw::Snake => {
                for (i, &c) in entrants.iter().enumerate() {
                    let (row, col) = (i / n_groups, i % n_groups);
                    groups[if row % 2 == 0 { col } else { n_groups - 1 - col }].push(c);
                }
            }
            GroupDraw::Pots => {
                let facts = self.club_facts(entrants)?;
                let mut sorted = entrants.to_vec();
                sorted.sort_by_key(|c| (Reverse(facts[c].0), *c));
                for (p, pot) in sorted.chunks(n_groups).enumerate() {
                    let mut pot = pot.to_vec();
                    shuffle(&mut pot, rng);
                    for c in pot {
                        let nation = facts[&c].1;
                        let open = |g: &Vec<i32>| g.len() <= p;
                        let pick = (0..n_groups)
                            .find(|&g| open(&groups[g]) && !groups[g].iter().any(|o| facts[o].1 == nation))
                            .or_else(|| (0..n_groups).find(|&g| open(&groups[g])))
                            .unwrap_or_else(|| (0..n_groups).min_by_key(|&g| groups[g].len()).unwrap_or(0));
                        groups[pick].push(c);
                    }
                }
            }
        }
        Ok(groups)
    }

    /// Cria os jogos de uma fase (numa eliminatória, a 1ª ronda).
    pub(super) fn create_stage(
        &mut self,
        reg: &Regulation,
        stage: usize,
        year: i32,
        fresh: &mut Vec<NewsItem>,
        next_id: &mut i32,
    ) -> Result<()> {
        let st = &reg.stages[stage];
        let comp = reg.competition;
        let entrants = self.entrants(reg, stage, year)?;
        if entrants.len() < 2 {
            return Ok(());
        }
        let start = self.matches.len();
        let mut rng = self.comp_rng(comp, year, stage as u64 + 1);
        let spec = match (&reg.transition_dates, &st.world_cup_dates) {
            (Some(t), _) if stage == 0 && year == self.first_year => t.as_str(),
            (_, Some(w)) if reg.season == SeasonKind::Calendar && regulation::world_cup_year(year) => w.as_str(),
            _ => st.dates.as_str(),
        };
        match st.kind {
            StageKind::League => {
                let dates = regulation::dates_in(year, spec, reg.season);
                let mut ms = league::round_robin(comp, &entrants, &dates, st.legs, self.next_match_id(), &mut rng)?;
                for m in &mut ms {
                    m.stage = stage as u8;
                    m.neutral = st.neutral;
                }
                self.matches.extend(ms);
            }
            StageKind::Groups => {
                let groups = self.draw_groups(&entrants, st.group_size, st.draw, &mut rng)?;
                let dates = regulation::dates_in(year, spec, reg.season);
                for (g, clubs) in groups.iter().enumerate() {
                    let mut ms = league::round_robin(comp, clubs, &dates, st.legs, self.next_match_id(), &mut rng)?;
                    for m in &mut ms {
                        m.stage = stage as u8;
                        m.group = Some(g as u8);
                        m.neutral = st.neutral;
                    }
                    self.matches.extend(ms);
                    if clubs.contains(&self.club_id) {
                        let others: Vec<String> = clubs.iter().filter(|&&c| c != self.club_id).map(|&c| self.club(c).short_name).collect();
                        let body = format!(
                            "{} {}: o {} fica no {} com {}.",
                            self.competition_name(comp),
                            regulation::season_label(comp, year),
                            self.club(self.club_id).short_name,
                            group_name(g as u8),
                            super::season::join_names(&others)
                        );
                        fresh.push(self.news_item(*next_id, "competition", format!("Sorteio {}", self.of_competition(comp)), body));
                        *next_id += 1;
                    }
                }
            }
            StageKind::LeaguePhase => {
                let dates = regulation::dates_in(year, spec, reg.season);
                let days = self.league_phase(&entrants, st.matchdays, &mut rng)?;
                let mut id = self.next_match_id();
                for (d, games) in days.iter().enumerate() {
                    for &(home_id, away_id) in games {
                        self.matches.push(Match {
                            id,
                            competition_id: comp,
                            stage: stage as u8,
                            round: d as i32 + 1,
                            date: dates[d].clone(),
                            home_id,
                            away_id,
                            ..Default::default()
                        });
                        id += 1;
                    }
                }
                if entrants.contains(&self.club_id) {
                    let mut rivals: Vec<String> = Vec::new();
                    for &(h, a) in days.iter().flatten() {
                        if h == self.club_id {
                            rivals.push(format!("{} (C)", self.club(a).short_name));
                        } else if a == self.club_id {
                            rivals.push(format!("{} (F)", self.club(h).short_name));
                        }
                    }
                    let body = format!(
                        "{} {}, {}: o {} joga com {}.",
                        self.competition_name(comp),
                        regulation::season_label(comp, year),
                        st.name,
                        self.club(self.club_id).short_name,
                        super::season::join_names(&rivals)
                    );
                    fresh.push(self.news_item(*next_id, "competition", format!("Sorteio {}", self.of_competition(comp)), body));
                    *next_id += 1;
                }
            }
            StageKind::Knockout => {
                if st.fill {
                    // Preliminar só com os últimos; já potência de 2, todos na 2ª ronda
                    let byes = fill_byes(entrants.len());
                    if byes == entrants.len() {
                        let pairs = pair_up(&entrants, st.pairing, &mut rng);
                        self.create_ko_round(reg, stage, 1, &pairs, year, fresh, next_id)?;
                    } else {
                        let pairs = pair_up(&entrants[byes..], Pairing::Open, &mut rng);
                        self.create_ko_round(reg, stage, 0, &pairs, year, fresh, next_id)?;
                    }
                } else {
                    // Os primeiros `byes` só entram na 2ª ronda
                    let pairs = pair_up(&entrants[st.byes.min(entrants.len())..], st.pairing, &mut rng);
                    self.create_ko_round(reg, stage, 0, &pairs, year, fresh, next_id)?;
                }
                return Ok(());
            }
        }
        self.settle_clashes(start, fresh, next_id)
    }

    /// O mais fraco de dois clubes: divisão mais baixa, senão menos reputação.
    fn weaker(&self, a: i32, b: i32) -> Result<i32> {
        let f = self.club_facts(&[a, b])?;
        let key = |c: i32| (division_rank(f[&c].2), Reverse(f[&c].0), c);
        Ok(if key(a) >= key(b) { a } else { b })
    }

    /// O de divisão mais baixa; da mesma divisão, `a` (o primeiro sorteado).
    fn lower(&self, a: i32, b: i32) -> Result<i32> {
        let f = self.club_facts(&[a, b])?;
        Ok(if division_rank(f[&b].2) > division_rank(f[&a].2) { b } else { a })
    }

    /// Cria uma ronda de eliminatórias. Em cada par `(a, b)`, `a` é o mais bem colocado:
    /// joga a 2ª mão em casa (ou o jogo único, se o regulamento não disser o contrário).
    #[allow(clippy::too_many_arguments)]
    fn create_ko_round(
        &mut self,
        reg: &Regulation,
        stage: usize,
        round: usize,
        pairs: &[(i32, i32)],
        year: i32,
        fresh: &mut Vec<NewsItem>,
        next_id: &mut i32,
    ) -> Result<()> {
        let st = &reg.stages[stage];
        let Some(r) = st.rounds.get(round) else { return Ok(()) };
        let spec = match &r.world_cup_dates {
            Some(w) if reg.season == SeasonKind::Calendar && regulation::world_cup_year(year) => w,
            _ => &r.dates,
        };
        let dates = regulation::dates_in(year, spec, reg.season);
        let comp = reg.competition;
        let start = self.matches.len();
        let mut id = self.next_match_id();
        for (t, &(a, b)) in pairs.iter().enumerate() {
            let base = Match {
                competition_id: comp,
                stage: stage as u8,
                round: round as i32 + 1,
                tie: Some(t as u16),
                neutral: r.neutral,
                ..Default::default()
            };
            let (home, away) = if r.legs >= 2 {
                self.matches.push(Match { id, leg: 1, date: dates[0].clone(), home_id: b, away_id: a, ..base.clone() });
                self.matches.push(Match { id: id + 1, leg: 2, date: dates[1].clone(), home_id: a, away_id: b, ..base });
                id += 2;
                (b, a)
            } else {
                let home = match st.single_home {
                    _ if r.neutral => a,
                    SingleHome::Weaker => self.weaker(a, b)?,
                    SingleHome::Lower => self.lower(a, b)?,
                    SingleHome::Better => a,
                };
                let away = if home == a { b } else { a };
                self.matches.push(Match { id, leg: 0, date: dates[0].clone(), home_id: home, away_id: away, ..base });
                id += 1;
                (home, away)
            };
            if a == self.club_id || b == self.club_id {
                let when = if r.legs >= 2 {
                    format!(
                        "O jogo de ida é em {} na casa do {}; o de volta, em {}.",
                        cm_date(&dates[0]),
                        self.club(home).short_name,
                        cm_date(&dates[1])
                    )
                } else if r.neutral {
                    format!("Será em {} em campo neutro.", cm_date(&dates[0]))
                } else {
                    format!("Será em {} na casa do {}.", cm_date(&dates[0]), self.club(home).short_name)
                };
                let body = format!(
                    "{} {}, {}: {} - {}.\n\n{when}",
                    self.competition_name(comp),
                    regulation::season_label(comp, year),
                    r.name,
                    self.club(home).short_name,
                    self.club(away).short_name
                );
                fresh.push(self.news_item(*next_id, "competition", format!("Sorteio {}", self.of_competition(comp)), body));
                *next_id += 1;
            }
        }
        self.settle_clashes(start, fresh, next_id)
    }

    /// Os jogos de uma eliminatória, por mão.
    pub(super) fn tie_games(&self, comp: i32, year: i32, stage: usize, round: i32, tie: u16) -> Vec<&Match> {
        let mut out: Vec<&Match> =
            self.year_matches(comp, year).filter(|m| m.stage as usize == stage && m.round == round && m.tie == Some(tie)).collect();
        out.sort_by_key(|m| m.leg);
        out
    }

    /// Golos no total dos clubes `x` e `y` numa eliminatória.
    fn aggregate(games: &[&Match], x: i32) -> Option<(i32, i32)> {
        let mut total = (0, 0);
        for m in games {
            let (h, a) = m.result?;
            let (gx, gy) = if m.home_id == x { (h, a) } else { (a, h) };
            total.0 += gx as i32;
            total.1 += gy as i32;
        }
        Some(total)
    }

    /// No jogo de volta: os gols da ida, pelo mandante e o visitante deste jogo.
    pub(super) fn first_leg(&self, m: &Match) -> Option<(i32, i32)> {
        let (Some(tie), 2) = (m.tie, m.leg) else { return None };
        let year = regulation::season_of(m.competition_id, &m.date);
        let games = self.tie_games(m.competition_id, year, m.stage as usize, m.round, tie);
        let ida = games.into_iter().find(|g| g.leg == 1)?;
        Self::aggregate(&[ida], m.home_id)
    }

    /// Quem passou numa eliminatória (golos no total e, empatado, penáltis).
    pub(super) fn tie_winner(games: &[&Match]) -> Option<i32> {
        let last = games.last()?;
        let (x, y) = (last.home_id, last.away_id);
        let (gx, gy) = Self::aggregate(games, x)?;
        if gx != gy {
            return Some(if gx > gy { x } else { y });
        }
        let (px, py) = last.pens?;
        Some(if px > py { x } else { y })
    }

    /// Vencedores de uma ronda, pela ordem do quadro; `None` se ainda falta decidir alguma.
    fn round_winners(&self, comp: i32, year: i32, stage: usize, round: i32) -> Option<Vec<i32>> {
        let ties = self.year_matches(comp, year).filter(|m| m.stage as usize == stage && m.round == round).filter_map(|m| m.tie).max()?;
        (0..=ties).map(|t| Self::tie_winner(&self.tie_games(comp, year, stage, round, t))).collect()
    }

    /// Depois de um jogo de eliminatória: se acabou a eliminatória empatada, penáltis.
    pub(super) fn settle_tie(&mut self, index: usize) {
        let m = &self.matches[index];
        // A partida jogada pelo motor por lances já trouxe os penáltis dela
        if m.pens.is_some() {
            return;
        }
        let (Some(tie), true) = (m.tie, m.leg != 1) else { return };
        let year = regulation::season_of(m.competition_id, &m.date);
        let games = self.tie_games(m.competition_id, year, m.stage as usize, m.round, tie);
        let Some((gx, gy)) = Self::aggregate(&games, m.home_id) else { return };
        if gx == gy {
            let pens = engine::shootout(&mut engine::match_rng(self.match_seed() ^ 0x9E7A_17E5, m.id));
            self.matches[index].pens = Some(pens);
        }
    }

    /// Depois de um dia de jogos: as competições que acabaram uma ronda ou uma fase passam
    /// à seguinte. Devolve as que acabaram de vez.
    pub(super) fn progress(&mut self, comps: &[i32], fresh: &mut Vec<NewsItem>, next_id: &mut i32) -> Result<Vec<i32>> {
        let mut finished = Vec::new();
        for &comp in comps {
            let Some(reg) = regulation::get(comp) else { continue };
            let year = self.current_season(comp);
            let playoff = reg.playoff_stage();
            let ms: Vec<&Match> = self.year_matches(comp, year).collect();
            if ms.is_empty() || ms.iter().any(|m| m.result.is_none()) {
                continue;
            }
            let stage = ms.iter().map(|m| m.stage).max().unwrap_or(0) as usize;
            let st = &reg.stages[stage];
            if st.kind == StageKind::Knockout {
                let round = ms.iter().filter(|m| m.stage as usize == stage).map(|m| m.round).max().unwrap_or(1);
                if (round as usize) < st.rounds.len() {
                    let winners = self.round_winners(comp, year, stage, round).unwrap_or_default();
                    let mut rng = self.comp_rng(comp, year, 0x5EED_0000 + ((stage as u64) << 8) + round as u64);
                    let pairs: Vec<(i32, i32)> = if round == 1 && st.byes > 0 {
                        self.bye_pairs(reg, stage, year, &winners)?
                    } else if round == 1 && st.fill {
                        // Depois da preliminar: os que entraram direto e os vencedores
                        let entrants = self.entrants(reg, stage, year)?;
                        let mut list: Vec<i32> = entrants[..fill_byes(entrants.len()).min(entrants.len())].to_vec();
                        let extra: Vec<i32> = winners.iter().copied().filter(|w| !list.contains(w)).collect();
                        list.extend(extra);
                        pair_up(&list, st.pairing, &mut rng)
                    } else if st.pairing == Pairing::Open {
                        pair_up(&winners, Pairing::Open, &mut rng)
                    } else {
                        winners.chunks(2).filter(|c| c.len() == 2).map(|c| (c[0], c[1])).collect()
                    };
                    self.create_ko_round(reg, stage, round as usize, &pairs, year, fresh, next_id)?;
                    continue;
                }
            }
            // O playoff de acesso vem depois do campeão: a liga acaba aqui
            if playoff == Some(stage) {
                self.playoff_news(reg, stage, year, fresh, next_id);
                continue;
            }
            if playoff == Some(stage + 1) {
                if self.playoff_fits(comp, year) {
                    self.create_stage(reg, stage + 1, year, fresh, next_id)?;
                }
                finished.push(comp);
                continue;
            }
            if stage + 1 < reg.stages.len() {
                self.create_stage(reg, stage + 1, year, fresh, next_id)?;
                continue;
            }
            finished.push(comp);
        }
        Ok(finished)
    }

    /// O playoff de acesso joga-se nesta época: a liga acaba antes da primeira data dele. Uma
    /// temporada sorteada antes de haver playoff ia até junho: nessa sobem os do alto da tabela.
    pub(super) fn playoff_fits(&self, comp: i32, year: i32) -> bool {
        let Some((reg, st)) = regulation::get(comp).and_then(|r| Some((r, r.stages.get(r.playoff_stage()?)?))) else { return false };
        let first = st.rounds.first().and_then(|r| regulation::dates_in(year, &r.dates, reg.season).into_iter().next());
        let last = self.year_matches(comp, year).filter(|m| m.stage == 0).map(|m| &m.date).max();
        first.is_some_and(|f| last.is_none_or(|l| *l < f))
    }

    /// Saves de antes do playoff de acesso: a liga ia até junho. As rodadas que ainda não
    /// começaram passam para as datas novas (e, se não chegam, para outras quartas) e acabam antes
    /// do playoff. Sem datas que cheguem fica tudo como estava. Devolve se mexeu em alguma liga.
    pub(super) fn make_room_for_playoffs(&mut self) -> Result<bool> {
        let (mut fresh, mut next_id) = (Vec::new(), self.news.iter().map(|n| n.id).max().unwrap_or(0) + 1);
        let today = date::parse(&self.date).unwrap_or(0);
        let mut moved_any = false;
        for reg in regulation::all().iter().filter(|r| r.managed) {
            let Some(st) = reg.playoff_stage().map(|s| &reg.stages[s]) else { continue };
            let comp = reg.competition;
            let year = self.current_season(comp);
            if self.year_matches(comp, year).next().is_none() || self.playoff_fits(comp, year) {
                continue;
            }
            let days =
                |spec: &str| -> Vec<i32> { regulation::dates_in(year, spec, reg.season).iter().filter_map(|d| date::parse(d)).collect() };
            let Some(&limit) = st.rounds.first().and_then(|r| days(&r.dates).first().copied()).as_ref() else { continue };
            // As rodadas por começar; uma a meio (o resto é amanhã) fica onde está
            let mut rounds: BTreeMap<i32, Vec<i32>> = BTreeMap::new();
            for m in self.year_matches(comp, year).filter(|m| m.stage == 0) {
                let day = date::parse(&m.date).unwrap_or(0);
                rounds.entry(m.round).or_default().push(if m.result.is_some() { day.min(today) } else { day });
            }
            let pending: Vec<i32> = rounds.iter().filter(|(_, d)| d.iter().all(|&x| x > today)).map(|(&r, _)| r).collect();
            let busy = rounds.iter().filter(|(r, _)| !pending.contains(r)).flat_map(|(_, d)| d).copied().max().unwrap_or(0).max(today);
            let open = |d: &i32| *d > busy + 2 && *d + 1 < limit;
            let mut dates: Vec<i32> = days(&reg.stages[0].dates).into_iter().filter(open).collect();
            let national = self.national_days();
            // Como no calendário real, a última semana não tem jogo a meio (salvo se não houver outra)
            let calm = |d: &i32| *d + 10 < limit;
            let mut spare: Vec<i32> = days("m2-m26")
                .into_iter()
                .filter(|d| open(d) && !dates.contains(d) && !(d - 1..=d + 1).any(|x| national.contains(&x)))
                .collect();
            let missing = pending.len().saturating_sub(dates.len());
            if spare.iter().filter(|d| calm(d)).count() >= missing {
                spare.retain(calm);
            }
            if pending.is_empty() || missing > spare.len() {
                continue;
            }
            // As quartas a mais, espalhadas pelo que falta da época
            dates.extend((0..missing).map(|i| spare[i * spare.len() / missing]));
            dates.sort_unstable();
            let new_day: HashMap<i32, i32> = pending.into_iter().zip(dates).collect();
            let (mut moved, kept): (Vec<Match>, Vec<Match>) = std::mem::take(&mut self.matches).into_iter().partition(|m| {
                m.competition_id == comp
                    && m.stage == 0
                    && m.result.is_none()
                    && regulation::season_of(comp, &m.date) == year
                    && new_day.contains_key(&m.round)
            });
            let mut sunday: HashMap<i32, usize> = HashMap::new();
            for m in &mut moved {
                let day = date::format(new_day[&m.round]);
                // Como no sorteio: metade de um fim de semana joga ao domingo
                let nth = sunday.entry(m.round).or_default();
                *nth += 1;
                let late = regulation::is_weekend(&day) && nth.is_multiple_of(2);
                m.date = date::format(new_day[&m.round] + i32::from(late));
            }
            self.matches = kept;
            let from = self.matches.len();
            self.matches.extend(moved);
            self.settle_clashes(from, &mut fresh, &mut next_id)?;
            moved_any = true;
            if self.year_matches(comp, year).any(|m| m.home_id == self.club_id || m.away_id == self.club_id) {
                let body = format!(
                    "As últimas rodadas {} foram adiantadas para dar lugar ao playoff de acesso, que começa em {}. Veja as datas novas no calendário.",
                    self.of_competition(comp),
                    cm_date(&date::format(limit))
                );
                self.push_news(&mut fresh, &mut next_id, "competition", "Calendário alterado".into(), body);
            }
        }
        self.news.splice(0..0, fresh.into_iter().rev());
        Ok(moved_any)
    }

    /// As faixas da classificação na época em curso (sem playoff, sobem todos pela tabela).
    pub(super) fn zones(&self, comp: i32) -> Vec<regulation::Zone> {
        let mut zones = regulation::zones(comp);
        if let Some(up) = regulation::get(comp).filter(|r| r.playoff_stage().is_some()).and_then(|r| r.promotion.as_ref())
            && !self.playoff_fits(comp, self.current_season(comp))
        {
            zones.retain(|z| z.kind != "playoff");
            for z in zones.iter_mut().filter(|z| z.kind == "promotion") {
                z.to = up.count.unwrap_or(z.to);
            }
        }
        zones
    }

    pub fn get_competition(&self, id: i32) -> Result<crate::CompetitionProfile> {
        self.world.competition_with(id, self.zones(id))
    }

    /// Quem sobe de uma liga acabada: os do alto da tabela e o vencedor do playoff (sem playoff
    /// jogado, os seguintes da tabela).
    pub(super) fn promoted(&self, comp: i32, mv: &regulation::Movement, year: i32) -> Result<Vec<i32>> {
        let mut up = self.pick(comp, &mv.pick, 0, year)?;
        if let Some(p) = &mv.playoff {
            up.extend(self.pick(comp, p, 1, year)?);
            let table = self.stage_table(comp, year, 0, None);
            for r in &table {
                if up.len() >= mv.count.unwrap_or(0) {
                    break;
                }
                if !up.contains(&r.club.id) {
                    up.push(r.club.id);
                }
            }
        }
        Ok(up)
    }

    /// A notícia de quem ganhou o playoff de acesso.
    fn playoff_news(&self, reg: &Regulation, stage: usize, year: i32, fresh: &mut Vec<NewsItem>, next_id: &mut i32) {
        let comp = reg.competition;
        let games = self.tie_games(comp, year, stage, reg.stages[stage].rounds.len() as i32, 0);
        let (Some(winner), Some(last), Some(up)) = (Self::tie_winner(&games), games.last(), &reg.promotion) else { return };
        let loser = if last.home_id == winner { last.away_id } else { last.home_id };
        let (winner, loser) = (self.club(winner).short_name, self.club(loser).short_name);
        let title = format!("{winner} vence o playoff {}", self.of_competition(comp));
        let body =
            format!("O {winner} bateu o {loser} na final do playoff e vai jogar {} na próxima temporada.", self.the_competition(up.to));
        self.push_news(fresh, next_id, "competition", title, body);
    }

    /// Os jogos que decidem o título: todos, menos os do playoff de acesso.
    pub(super) fn title_matches(&self, comp: i32, year: i32) -> impl Iterator<Item = &Match> {
        let playoff = regulation::get(comp).and_then(|r| r.playoff_stage());
        self.year_matches(comp, year).filter(move |m| Some(m.stage as usize) != playoff)
    }

    /// A 2ª ronda de uma eliminatória com isentos (Liga dos Campeões): o isento k (1º, 2º...)
    /// encontra o vencedor da eliminatória do play-off cujo cabeça de série é o 2·isentos − k
    /// (o 1º com o vencedor de 16º-17º, o 8º com o de 9º-24º), pela ordem do quadro dos isentos.
    fn bye_pairs(&self, reg: &Regulation, stage: usize, year: i32, winners: &[i32]) -> Result<Vec<(i32, i32)>> {
        let byes = reg.stages[stage].byes;
        let seeded = self.entrants(reg, stage, year)?;
        let comp = reg.competition;
        // O cabeça de série de cada eliminatória é quem jogou a 2ª mão em casa
        let top: Vec<Option<usize>> = (0..winners.len())
            .map(|t| {
                let games = self.tie_games(comp, year, stage, 1, t as u16);
                games.last().and_then(|g| seeded.iter().position(|&c| c == g.home_id))
            })
            .collect();
        let mut pairs = Vec::new();
        for k in bracket_order(byes) {
            let seed = k - 1;
            let target = 2 * byes - 1 - seed;
            if let (Some(&club), Some(t)) = (seeded.get(seed), top.iter().position(|&p| p == Some(target))) {
                pairs.push((club, winners[t]));
            }
        }
        Ok(pairs)
    }

    /// Campeão, vice e 3º de uma competição acabada numa época.
    pub(super) fn podium(&self, comp: i32, year: i32) -> Option<(i32, Option<i32>, Option<i32>)> {
        let reg = regulation::get(comp)?;
        let ms: Vec<&Match> = self.title_matches(comp, year).collect();
        if ms.is_empty() || ms.iter().any(|m| m.result.is_none()) {
            return None;
        }
        let stage = ms.iter().map(|m| m.stage).max()? as usize;
        match reg.stages.get(stage)?.kind {
            StageKind::Knockout => {
                let round = ms.iter().filter(|m| m.stage as usize == stage).map(|m| m.round).max()?;
                let games = self.tie_games(comp, year, stage, round, 0);
                let winner = Self::tie_winner(&games)?;
                let last = games.last()?;
                let loser = if last.home_id == winner { last.away_id } else { last.home_id };
                Some((winner, Some(loser), None))
            }
            // Só grupos (Primera Nacional): o vencedor de grupo com mais pontos é campeão
            StageKind::Groups => {
                let mut firsts: Vec<StandingRow> = (0..self.group_count(comp, year, stage))
                    .filter_map(|g| self.stage_table(comp, year, stage, Some(g)).into_iter().next())
                    .collect();
                firsts.sort_by(|a, b| {
                    b.points
                        .cmp(&a.points)
                        .then(b.won.cmp(&a.won))
                        .then((b.goals_for - b.goals_against).cmp(&(a.goals_for - a.goals_against)))
                });
                Some((firsts.first()?.club.id, firsts.get(1).map(|r| r.club.id), firsts.get(2).map(|r| r.club.id)))
            }
            _ => {
                let t = self.stage_table(comp, year, stage, None);
                Some((t.first()?.club.id, t.get(1).map(|r| r.club.id), t.get(2).map(|r| r.club.id)))
            }
        }
    }

    /// "12ª jornada", "1ª fase · 12ª jornada", "Grupo B · 3ª jornada", "Oitavas de final · 1ª mão".
    pub(super) fn match_label(&self, m: &Match) -> String {
        if m.competition_id == super::internationals::FRIENDLY || m.competition_id == super::friendlies::CLUB_FRIENDLY {
            return "Amistoso".into();
        }
        let Some(st) = regulation::get(m.competition_id).and_then(|r| r.stages.get(m.stage as usize).map(|s| (r, s))) else {
            return format!("{}ª rodada", m.round);
        };
        let (reg, st) = st;
        match st.kind {
            StageKind::Knockout => {
                let name = st.rounds.get(m.round as usize - 1).map_or("Eliminatória", |r| r.name.as_str());
                match m.leg {
                    1 => format!("{name} · 1ª mão"),
                    2 => format!("{name} · 2ª mão"),
                    _ => name.to_string(),
                }
            }
            StageKind::Groups => format!("{} · {}ª rodada", group_name(m.group.unwrap_or(0)), m.round),
            StageKind::LeaguePhase => format!("{} · {}ª rodada", st.name, m.round),
            StageKind::League if reg.stages.len() > 1 && !st.name.is_empty() => format!("{} · {}ª rodada", st.name, m.round),
            StageKind::League => format!("{}ª rodada", m.round),
        }
    }

    /// O que aconteceu a um clube numa competição acabada ("caiu nos Quartos de final").
    pub(super) fn club_fate(&self, comp: i32, year: i32, club: i32) -> Option<String> {
        let reg = regulation::get(comp)?;
        let mine: Vec<&Match> = self.title_matches(comp, year).filter(|m| m.home_id == club || m.away_id == club).collect();
        let last = mine.iter().max_by_key(|m| (m.stage, m.round, m.leg))?;
        let st = reg.stages.get(last.stage as usize)?;
        let us = self.club(club).short_name;
        match st.kind {
            StageKind::Knockout => {
                let games = self.tie_games(comp, year, last.stage as usize, last.round, last.tie?);
                let round = st.rounds.get(last.round as usize - 1)?;
                if Self::tie_winner(&games)? == club {
                    return None; // campeão
                }
                Some(if round.name == "Final" { format!("O {us} perdeu a final.") } else { format!("O {us} caiu nos {}.", round.name) })
            }
            StageKind::Groups => Some(format!("O {us} ficou pela {}.", if st.name.is_empty() { "fase de grupos" } else { &st.name })),
            StageKind::LeaguePhase => {
                let t = self.stage_table(comp, year, last.stage as usize, None);
                let r = t.iter().find(|r| r.club.id == club)?;
                Some(format!("O {us} ficou pela {} ({}º lugar).", st.name.to_lowercase(), r.position))
            }
            StageKind::League => {
                let t = self.stage_table(comp, year, last.stage as usize, None);
                let r = t.iter().find(|r| r.club.id == club)?;
                Some(format!("O {us} terminou em {}º lugar, com {} pontos.", r.position, r.points))
            }
        }
    }

    /// As fases de uma competição viva na época em curso, para a tela Classificação.
    pub fn competition_stages(&self, comp: i32) -> Vec<StageView> {
        let year = self.current_season(comp);
        let Some(reg) = regulation::get(comp) else { return Vec::new() };
        let mut out = Vec::new();
        for (i, st) in reg.stages.iter().enumerate() {
            let ms: Vec<&Match> = self.year_matches(comp, year).filter(|m| m.stage as usize == i).collect();
            if ms.is_empty() {
                continue;
            }
            let name = if st.name.is_empty() { self.competition_name(comp).to_string() } else { st.name.clone() };
            let view = match st.kind {
                StageKind::League | StageKind::LeaguePhase => StageView {
                    index: i as i32,
                    name,
                    kind: "league".into(),
                    tables: vec![GroupTable {
                        name: String::new(),
                        rows: {
                            let mut rows = self.stage_table(comp, year, i, None);
                            // Uma liga de fase única: o que já está garantido (campeão, vagas, rebaixamento)
                            if (reg.stages.len() == 1 || reg.playoff_stage().is_some()) && st.kind == StageKind::League {
                                self.mark_clinched(comp, &mut rows);
                            }
                            rows
                        },
                    }],
                    rounds: Vec::new(),
                },
                StageKind::Groups => StageView {
                    index: i as i32,
                    name,
                    kind: "groups".into(),
                    tables: (0..self.group_count(comp, year, i))
                        .map(|g| GroupTable { name: group_name(g), rows: self.stage_table(comp, year, i, Some(g)) })
                        .collect(),
                    rounds: Vec::new(),
                },
                StageKind::Knockout => {
                    let last_round = ms.iter().map(|m| m.round).max().unwrap_or(1);
                    let rounds = (1..=last_round)
                        .map(|r| {
                            let ties = ms.iter().filter(|m| m.round == r).filter_map(|m| m.tie).max().map_or(0, |t| t + 1);
                            KoRoundView {
                                name: st.rounds.get(r as usize - 1).map_or_else(String::new, |x| x.name.clone()),
                                ties: (0..ties)
                                    .map(|t| {
                                        let games = self.tie_games(comp, year, i, r, t);
                                        let first = games[0];
                                        let agg = Self::aggregate(&games, first.home_id);
                                        let last = games[games.len() - 1];
                                        let pens = last.pens.map(|(h, a)| {
                                            if last.home_id == first.home_id { (h as i32, a as i32) } else { (a as i32, h as i32) }
                                        });
                                        TieView {
                                            first: self.club(first.home_id),
                                            second: self.club(first.away_id),
                                            games: games.iter().map(|m| self.fixture(m)).collect(),
                                            aggregate: if games.len() > 1 { agg } else { None },
                                            pens,
                                            winner: Self::tie_winner(&games),
                                        }
                                    })
                                    .collect(),
                            }
                        })
                        // Sem a preliminar quando não foi precisa
                        .filter(|r| !r.ties.is_empty())
                        .collect();
                    StageView { index: i as i32, name, kind: "knockout".into(), tables: Vec::new(), rounds }
                }
            };
            out.push(view);
        }
        out
    }

    /// A posição dos dois clubes de uma partida ao fim de cada rodada da fase (ou do grupo). Uma
    /// rodada entra com metade dos jogos feitos; a última conta tudo o que já se jogou, por isso
    /// acaba na posição de hoje mesmo com jogos adiados ou antecipados.
    pub(super) fn league_progress(&self, m: &Match) -> Option<super::LeagueProgress> {
        if m.tie.is_some() || m.competition_id == super::friendlies::CLUB_FRIENDLY {
            return None;
        }
        let year = regulation::season_of(m.competition_id, &m.date);
        let (ms, clubs) = self.stage_games(m.competition_id, year, m.stage as usize, m.group);
        if ms.iter().all(|o| o.result.is_none()) {
            return None;
        }
        let rounds = ms.iter().map(|o| o.round).max().unwrap_or(0);
        let half_played = |r: i32| {
            let games = ms.iter().filter(|o| o.round == r);
            let (all, done) = games.fold((0, 0), |(a, d), o| (a + 1, d + o.result.is_some() as i32));
            done * 2 >= all && all > 0
        };
        let last = (1..=rounds).filter(|&r| half_played(r)).max().unwrap_or(1);
        let place = |table: &[StandingRow], club: i32| table.iter().find(|r| r.club.id == club).map_or(0, |r| r.position);
        let (mut home, mut away) = (Vec::new(), Vec::new());
        let mut table = Vec::new();
        for r in 1..=last {
            let until: Vec<Match> = ms.iter().filter(|o| r == last || o.round <= r).cloned().collect();
            table = league::standings(&until, &clubs);
            home.push(place(&table, m.home_id));
            away.push(place(&table, m.away_id));
        }
        Some(super::LeagueProgress { rounds, home, away, table })
    }

    /// A tabela onde o clube joga uma partida (pontos corridos ou o grupo dele), para as notícias.
    pub(super) fn table_for(&self, m: &Match) -> Vec<StandingRow> {
        if m.tie.is_some() {
            return Vec::new();
        }
        self.stage_table(m.competition_id, regulation::season_of(m.competition_id, &m.date), m.stage as usize, m.group)
    }
}

/// Grupos de um sorteio: arredonda para cima, para nenhum passar de `size` (um grupo maior tinha
/// mais rodadas do que as datas do regulamento).
fn groups_for(entrants: usize, size: usize) -> usize {
    entrants.div_ceil(size.max(2)).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_never_exceed_the_size() {
        assert_eq!(groups_for(48, 4), 12);
        assert_eq!(groups_for(47, 4), 12);
        assert_eq!(groups_for(49, 4), 13);
        assert_eq!(groups_for(3, 4), 1);
    }

    #[test]
    fn bracket_seeds() {
        assert_eq!(bracket_order(2), [1, 2]);
        assert_eq!(bracket_order(4), [1, 4, 2, 3]);
        assert_eq!(bracket_order(8), [1, 8, 4, 5, 2, 7, 3, 6]);
    }

    /// Joga o que falta de uma competição sem motor: o mandante ganha sempre por 1-0.
    fn home_wins(g: &mut Game, comp: i32) {
        let year = g.current_season(comp);
        for m in g.matches.iter_mut() {
            if m.competition_id == comp && regulation::season_of(comp, &m.date) == year && m.result.is_none() {
                m.result = Some((1, 0));
                // Uma eliminatória de duas mãos fica empatada: passa quem joga a volta em casa
                m.pens = (m.leg == 2).then_some((4, 3));
            }
        }
    }

    #[test]
    fn promotion_playoff() {
        const LEAGUE_ONE: i32 = 9;
        const LEAGUE_TWO: i32 = 10;
        let Some(path) = crate::World::locate(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = crate::TempDir::new(format!("nextcm-playoff-{}", std::process::id()));
        let new = crate::NewGame {
            save_name: "Playoff".into(),
            first_name: "Victor".into(),
            last_name: "Araujo".into(),
            birth_date: None,
            nation_id: None,
            club_id: 9783,
            leagues: Vec::new(),
            start: Default::default(),
            license: 0,
            real_players: true,
            masking: true,
            experience: 0,
            favourite_club: None,
        };
        let mut g = Game::create(&path, &dir, &new, 3).unwrap();
        let (mut fresh, mut next_id) = (Vec::new(), 1_000_000);
        let up = |g: &Game, comp: i32| g.promoted(comp, regulation::get(comp).unwrap().promotion.as_ref().unwrap(), 2025).unwrap();
        let kinds = |g: &Game, comp: i32| g.zones(comp).iter().map(|z| (z.kind, z.from, z.to)).collect::<Vec<_>>();
        assert!(g.year_matches(LEAGUE_ONE, 2025).all(|m| m.date.as_str() < "2026-05-06"), "a liga acaba antes do playoff");
        assert_eq!(kinds(&g, LEAGUE_ONE), [("promotion", 1, 2), ("playoff", 3, 6), ("relegation", 1, 4)]);

        // A liga acaba: há campeão, e o 3º-6º e o 4º-5º jogam as semifinais, com a volta na casa do melhor
        g.date = "2026-05-04".into();
        home_wins(&mut g, LEAGUE_ONE);
        assert_eq!(g.progress(&[LEAGUE_ONE], &mut fresh, &mut next_id).unwrap(), [LEAGUE_ONE]);
        let table: Vec<i32> = g.stage_table(LEAGUE_ONE, 2025, 0, None).iter().map(|r| r.club.id).collect();
        let seconds: Vec<(i32, i32)> =
            g.year_matches(LEAGUE_ONE, 2025).filter(|m| m.stage == 1 && m.leg == 2).map(|m| (m.home_id, m.away_id)).collect();
        assert_eq!(seconds, [(table[2], table[5]), (table[3], table[4])]);
        assert_eq!(g.podium(LEAGUE_ONE, 2025).unwrap().0, table[0], "campeão antes do playoff");

        // Semifinais e final: a liga não acaba outra vez, e sobe o vencedor com os dois primeiros
        g.date = "2026-05-13".into();
        home_wins(&mut g, LEAGUE_ONE);
        assert!(g.progress(&[LEAGUE_ONE], &mut fresh, &mut next_id).unwrap().is_empty());
        g.date = "2026-05-23".into();
        home_wins(&mut g, LEAGUE_ONE);
        assert!(g.progress(&[LEAGUE_ONE], &mut fresh, &mut next_id).unwrap().is_empty());
        let last = g.year_matches(LEAGUE_ONE, 2025).max_by_key(|m| m.id).unwrap();
        assert_eq!((last.round, last.neutral, last.home_id, last.away_id), (2, true, table[2], table[3]));
        assert_eq!(up(&g, LEAGUE_ONE), table[..3]);
        assert!(fresh.iter().any(|n| n.title.contains("vence o playoff")));
        assert_eq!(g.podium(LEAGUE_ONE, 2025).unwrap().0, table[0]);

        // Um save de antes do playoff, com a liga até junho: nessa temporada sobem os 4 primeiros
        home_wins(&mut g, LEAGUE_TWO);
        g.matches.iter_mut().rfind(|m| m.competition_id == LEAGUE_TWO).unwrap().date = "2026-06-05".into();
        g.date = "2026-06-05".into();
        assert_eq!(kinds(&g, LEAGUE_TWO), [("promotion", 1, 4), ("relegation", 1, 2)]);
        assert_eq!(g.progress(&[LEAGUE_TWO], &mut fresh, &mut next_id).unwrap(), [LEAGUE_TWO]);
        assert!(g.year_matches(LEAGUE_TWO, 2025).all(|m| m.stage == 0));
        let table: Vec<i32> = g.stage_table(LEAGUE_TWO, 2025, 0, None).iter().map(|r| r.club.id).collect();
        assert_eq!(up(&g, LEAGUE_TWO), table[..4]);

        // Um save antigo com rodadas por jogar: passam para antes do playoff
        const CHAMPIONSHIP: i32 = 8;
        g.date = "2026-03-14".into();
        let old = regulation::dates_in(2025, "w11 w13-w22 m16", SeasonKind::European);
        for m in g.matches.iter_mut().filter(|m| m.competition_id == CHAMPIONSHIP && m.stage == 0) {
            if m.round > 34 {
                m.date = old[m.round as usize - 35].clone();
            } else {
                m.result = Some((1, 0));
            }
        }
        assert!(!g.playoff_fits(CHAMPIONSHIP, 2025));
        assert!(g.make_room_for_playoffs().unwrap());
        assert!(g.playoff_fits(CHAMPIONSHIP, 2025));
        assert_eq!(kinds(&g, CHAMPIONSHIP)[1..3], [("playoff", 3, 4), ("playoff", 5, 8)]);
        let mut days: HashMap<i32, Vec<i32>> = HashMap::new();
        for m in g.year_matches(CHAMPIONSHIP, 2025).filter(|m| m.result.is_none()) {
            for c in [m.home_id, m.away_id] {
                days.entry(c).or_default().push(date::parse(&m.date).unwrap());
            }
        }
        for v in days.values_mut() {
            v.sort_unstable();
            assert_eq!(v.len(), 12);
            assert!(v.windows(2).all(|w| w[1] - w[0] >= 2), "{v:?}");
        }
        assert!(!g.make_room_for_playoffs().unwrap(), "só mexe uma vez");

        // O playoff da Championship: 5º-8º e 6º-7º num jogo só; o 3º e o 4º entram nas semifinais
        let mut play = |g: &mut Game, day: &str| {
            g.date = day.into();
            home_wins(g, CHAMPIONSHIP);
            g.progress(&[CHAMPIONSHIP], &mut fresh, &mut next_id).unwrap()
        };
        let ties = |g: &Game, round: i32| -> Vec<(i32, i32)> {
            g.year_matches(CHAMPIONSHIP, 2025)
                .filter(|m| m.stage == 1 && m.round == round && m.leg != 1)
                .map(|m| (m.home_id, m.away_id))
                .collect()
        };
        assert_eq!(play(&mut g, "2026-05-04"), [CHAMPIONSHIP]);
        let table: Vec<i32> = g.stage_table(CHAMPIONSHIP, 2025, 0, None).iter().map(|r| r.club.id).collect();
        assert_eq!(ties(&g, 1), [(table[4], table[7]), (table[5], table[6])]);
        assert!(play(&mut g, "2026-05-06").is_empty());
        assert_eq!(ties(&g, 2), [(table[2], table[5]), (table[3], table[4])]);
        assert!(play(&mut g, "2026-05-13").is_empty());
        assert_eq!(ties(&g, 3), [(table[2], table[3])]);
        assert!(play(&mut g, "2026-05-23").is_empty());
        assert_eq!(up(&g, CHAMPIONSHIP), table[..3]);
        assert_eq!(g.podium(CHAMPIONSHIP, 2025).unwrap().0, table[0]);
    }
}

//! Conhecimento e olheiros (marco 3.10, passo 1). O clube do treinador só vê os atributos dos
//! jogadores que conhece: os do plantel e os observados (durante um ano) por inteiro; os da
//! mesma nação do clube e os famosos em parte; os outros nada ("-"). Observar um jogador
//! manda um olheiro do staff; o relatório chega em dias, pela distância e pelo olheiro.
//! Sem conhecimento, a direção só autoriza parte do orçamento numa proposta.
//! Regras e números em docs/roadmap/3.10-olheiros-e-conhecimento.md.

use rand_chacha::ChaCha8Rng;
use rand_core::{RngCore, SeedableRng};
use rusqlite::{OptionalExtension, params};

use super::market::money_text;
use super::{Game, NewsItem, age_on, cm_date};
use crate::person::{Knowledge, PersonProfile};
use crate::{Error, Result, date};

/// Dias que dura o conhecimento de um jogador observado.
pub(super) const KNOWN_DAYS: i32 = 365;
/// Save 97: quem jogou pelo clube do treinador fica conhecido um ano desde o último jogo.
pub(super) const KNOW_LEAVERS: &str = "
INSERT INTO knowledge (person_id, until)
SELECT m.person_id, date(MAX(m.date), '+365 days') FROM player_matches m JOIN game g ON g.club_id = m.club
WHERE m.date >= date(g.date, '-365 days') GROUP BY m.person_id
ON CONFLICT (person_id) DO UPDATE SET until = MAX(until, excluded.until);";
/// Save 97: as saídas por fim de contrato do último ano, que não ficavam registadas (com a data do
/// último 30/6, ou do último jogo se foi depois).
pub(super) const LOG_EXPIRED: &str = "
INSERT INTO transfers (date, person_id, from_club, to_club, fee, kind)
SELECT MAX(l.day, (CAST(substr(l.today, 1, 4) AS INTEGER) - (substr(l.today, 6) < '06-30')) || '-06-30'), l.id, l.club, NULL, 0, 'expired'
FROM (SELECT p.id, g.club_id AS club, g.date AS today, MAX(m.date) AS day
      FROM game g JOIN player_matches m ON m.club = g.club_id AND m.date >= date(g.date, '-365 days')
      JOIN people p ON p.id = m.person_id AND p.club_id IS NULL AND p.is_player = 1 GROUP BY p.id) l
WHERE NOT EXISTS (SELECT 1 FROM retired r WHERE r.person_id = l.id)
  AND NOT EXISTS (SELECT 1 FROM transfers t WHERE t.person_id = l.id AND t.from_club = l.club AND t.date >= l.day);";
/// Reputação (mundial ou actual) a partir da qual um jogador é conhecido em parte em qualquer
/// lado, e a reputação actual que chega no mesmo continente (escala do banco: 0–200).
const FAMOUS_WORLD: i32 = 150;
const FAMOUS_CONTINENT: i32 = 100;
/// Parte dos atributos tapados no conhecimento parcial.
const PARTIAL_HIDDEN: u64 = 35;
/// Parte do orçamento de transferências que a direção autoriza sem conhecimento e em parte.
const UNKNOWN_BUDGET: f64 = 0.4;
const PARTIAL_BUDGET: f64 = 0.7;
/// Dias até ao relatório: mesma nação, mesmo continente, outro continente (olheiro médio).
const REPORT_DAYS: [f64; 3] = [5.0, 10.0, 18.0];
/// Job dos olheiros em `jobs`.
pub(super) const SCOUT_JOB: i32 = 9;

/// Onde está um jogador em relação ao clube do treinador.
struct Place {
    club: Option<i32>,
    same_nation: bool,
    same_continent: bool,
    world_rep: i32,
    current_rep: i32,
    /// Na mesma divisão do clube do treinador.
    same_division: bool,
    /// Reputação do clube (0–10 000) e da liga dele (0–20).
    club_rep: i32,
    league_rep: i32,
}

/// Toda a gente conhece os jogadores dos clubes grandes (Real Madrid, PSG, Man Utd, Benfica,
/// Flamengo...) e das grandes ligas (Inglaterra, Espanha, Alemanha, Itália, França).
const BIG_CLUB: i32 = 7000;
const BIG_LEAGUE: i32 = 16;

fn hash(seed: i64, person: i32, key: &str) -> u64 {
    let mut h = (seed as u64) ^ (person as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    for b in key.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100_0000_01B3);
    }
    h
}

impl Game {
    fn place(&self, person: i32) -> Result<Option<Place>> {
        let mine: (Option<i32>, Option<i32>, Option<i32>) = self.world.conn.query_row(
            "SELECT c.nation_id, n.continent_id, c.division_id FROM clubs c LEFT JOIN nations n ON n.id = c.nation_id WHERE c.id = ?",
            [self.club_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        // A nação do clube dele (sem clube: a dele)
        type Row = (Option<i32>, Option<i32>, Option<i32>, i32, i32, Option<i32>, i32, i32);
        let row: Option<Row> = self
            .world
            .conn
            .query_row(
                "SELECT p.club_id, COALESCE(c.nation_id, p.nation_id), n.continent_id,
                        COALESCE(pl.world_reputation, 0), COALESCE(pl.current_reputation, 0),
                        c.division_id, COALESCE(c.reputation, 0), COALESCE(k.reputation, 0)
                 FROM people p JOIN players pl ON pl.person_id = p.id LEFT JOIN clubs c ON c.id = p.club_id
                 LEFT JOIN nations n ON n.id = COALESCE(c.nation_id, p.nation_id)
                 LEFT JOIN competitions k ON k.id = c.division_id
                 WHERE p.id = ?",
                [person],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)),
            )
            .optional()?;
        Ok(row.map(|(club, nation, continent, world_rep, current_rep, division, club_rep, league_rep)| Place {
            club,
            same_nation: nation.is_some() && nation == mine.0,
            same_continent: continent.is_some() && continent == mine.1,
            world_rep,
            current_rep,
            same_division: division.is_some() && division == mine.2,
            club_rep,
            league_rep,
        }))
    }

    /// O que o clube do treinador sabe de um jogador (os que não são jogadores: tudo).
    pub fn knowledge(&self, person: i32) -> Result<Knowledge> {
        // "Definição Atributos: Não" no Novo Jogo: conhece-se toda a gente
        if !self.masking()? {
            return Ok(Knowledge::Known);
        }
        let Some(p) = self.place(person)? else { return Ok(Knowledge::Known) };
        let lent: bool = self
            .world
            .conn
            .query_row("SELECT 1 FROM loans WHERE person_id = ? AND parent_id = ?", params![person, self.club_id], |_| Ok(true))
            .optional()?
            .is_some();
        let observed: bool = self
            .world
            .conn
            .query_row("SELECT 1 FROM knowledge WHERE person_id = ? AND until >= ?", params![person, self.date], |_| Ok(true))
            .optional()?
            .is_some();
        let famous_place = p.same_division || p.club_rep >= BIG_CLUB || p.league_rep >= BIG_LEAGUE;
        Ok(if p.club == Some(self.club_id) || lent || observed || famous_place {
            Knowledge::Known
        } else if p.same_nation || p.world_rep.max(p.current_rep) >= FAMOUS_WORLD || (p.same_continent && p.current_rep >= FAMOUS_CONTINENT)
        {
            Knowledge::Partial
        } else {
            Knowledge::Unknown
        })
    }

    /// A "Definição Atributos" do jogo (tapar os atributos de quem o clube não conhece).
    pub(super) fn masking(&self) -> Result<bool> {
        Ok(self.world.conn.query_row("SELECT masking FROM game", [], |r| r.get(0))?)
    }

    /// Tapa no perfil o que o clube não sabe: os atributos (todos, ou parte fixa por jogador).
    pub fn mask_profile(&self, p: &mut PersonProfile) -> Result<()> {
        let k = self.knowledge(p.id)?;
        p.knowledge = Some(k);
        p.shortlisted = self.in_shortlist(p.id)?;
        p.ghost = self.is_ghost(p.id);
        p.retired = self.world.conn.query_row("SELECT date FROM retired WHERE person_id = ?", [p.id], |r| r.get(0)).optional()?;
        p.can_contract = p.player.is_some() && !p.ghost && p.retired.is_none() && !self.sacked() && self.contract_party(p.id).is_ok();
        p.squad_move = self.squad_move(p.id)?.map(|(key, label)| crate::person::SquadMove { key: key.into(), label: label.into() });
        p.scout_card = self.scout_card(p.id)?;
        (p.u21_apps, p.u21_goals) = self.u21_record(p.id)?;
        p.staff_reports = self.staff_reports_on(p.id)?;
        p.report_on = self.world.conn.query_row("SELECT ready_on FROM scouting WHERE person_id = ?", [p.id], |r| r.get(0)).optional()?;
        if let Some(pl) = &mut p.player {
            match k {
                Knowledge::Known => {}
                Knowledge::Unknown => pl.attributes.values_mut().for_each(|v| *v = None),
                Knowledge::Partial => {
                    for (key, v) in pl.attributes.iter_mut() {
                        if hash(self.seed, p.id, key) % 100 < PARTIAL_HIDDEN {
                            *v = None;
                        }
                    }
                }
            }
            if k != Knowledge::Known {
                pl.raw_attributes.values_mut().for_each(|v| *v = None);
            }
        }
        Ok(())
    }

    /// O orçamento que a direção autoriza numa proposta por este jogador, e a frase do CM
    /// quando ela não o conhece bem.
    pub(super) fn budget_for(&self, person: i32) -> Result<(i64, Option<String>)> {
        let budget = self.transfer_budget()?;
        if let Some(text) = self.no_funds_text()? {
            return Ok((0, Some(text)));
        }
        let (share, why) = match self.knowledge(person)? {
            Knowledge::Known => return Ok((budget, None)),
            Knowledge::Partial => (PARTIAL_BUDGET, "sabe pouco"),
            Knowledge::Unknown => (UNKNOWN_BUDGET, "não sabe nada"),
        };
        let limit = crate::finance::round_money(budget as f64 * share);
        let text = format!("A sua diretoria só autorizará transferências até {} porque ela {why} sobre este jogador.", money_text(limit));
        Ok((limit, Some(text)))
    }

    /// O melhor olheiro do clube (Avaliar Jogadores + Avaliar Potencial): id, nome e as duas notas.
    fn best_scout(&self) -> Result<Option<(i32, String, i32, i32)>> {
        Ok(self
            .world
            .conn
            .query_row(
                "SELECT p.id, p.display_name, COALESCE(np.judgement, 10), COALESCE(np.judging_potential, 10)
                 FROM people p LEFT JOIN non_players np ON np.person_id = p.id
                 WHERE p.club_id = ? AND p.club_job = ?
                 ORDER BY COALESCE(np.judgement, 10) + COALESCE(np.judging_potential, 10) DESC, p.id LIMIT 1",
                params![self.club_id, SCOUT_JOB],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?)
    }

    /// "Observar Jogador": o melhor olheiro vai vê-lo; devolve a frase com a data do relatório.
    pub fn scout_player(&mut self, person: i32) -> Result<String> {
        let place = self.place(person)?.ok_or_else(|| Error::Invalid("Só é possível observar jogadores.".into()))?;
        if place.club == Some(self.club_id) {
            return Err(Error::Invalid("Você já conhece os jogadores do seu elenco.".into()));
        }
        if let Some(on) = self
            .world
            .conn
            .query_row("SELECT ready_on FROM scouting WHERE person_id = ?", [person], |r| r.get::<_, String>(0))
            .optional()?
        {
            return Err(Error::Invalid(format!("Já está sendo observado: o relatório chega em {}.", cm_date(&on))));
        }
        let Some((scout, scout_name, judgement, _)) = self.best_scout()? else {
            return Err(Error::Invalid("O clube não tem olheiros.".into()));
        };
        let base = if place.same_nation {
            REPORT_DAYS[0]
        } else if place.same_continent {
            REPORT_DAYS[1]
        } else {
            REPORT_DAYS[2]
        };
        // Um olheiro com Avaliar Jogadores 20 leva 70% do tempo; com 1, 130%
        let days = (base * (1.3 - 0.6 * (judgement.clamp(1, 20) - 1) as f64 / 19.0)).round().max(2.0) as i32;
        let ready = date::add_days(&self.date, days).unwrap_or_default();
        self.world.conn.execute("INSERT INTO scouting (person_id, ready_on, scout_id) VALUES (?, ?, ?)", params![person, ready, scout])?;
        self.unsaved = true;
        let name = self.person_name(person)?;
        Ok(format!("{scout_name} vai observar {name}. O relatório chega em {}.", cm_date(&ready)))
    }

    /// Os relatórios que chegam hoje: o jogador passa a conhecido e chega a mensagem.
    pub(super) fn scouting_day(&mut self, fresh: &mut Vec<NewsItem>, next_id: &mut i32) -> Result<()> {
        let due: Vec<(i32, Option<i32>)> = self
            .world
            .conn
            .prepare_cached("SELECT person_id, scout_id FROM scouting WHERE ready_on <= ? ORDER BY person_id")?
            .query_map([&self.date], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let until = date::add_days(&self.date, KNOWN_DAYS).unwrap_or_default();
        // O elenco de hoje: quem sair, por qualquer caminho, continua conhecido durante um ano
        self.world
            .conn
            .prepare_cached(
                "INSERT INTO knowledge (person_id, until) SELECT id, ?1 FROM people WHERE club_id = ?2 AND is_player = 1
                 ON CONFLICT (person_id) DO UPDATE SET until = MAX(until, ?1)",
            )?
            .execute(params![until, self.club_id])?;
        for (person, scout) in due {
            self.world.conn.execute("DELETE FROM scouting WHERE person_id = ?", [person])?;
            self.world.conn.execute("INSERT OR REPLACE INTO knowledge (person_id, until) VALUES (?, ?)", params![person, until])?;
            let (title, body) = self.scout_report(person, scout)?;
            let mut item = self.news_item(*next_id, "message", title, body);
            item.link = Some(format!("scout:{person}"));
            fresh.push(item);
            *next_id += 1;
        }
        Ok(())
    }

    /// O nível do plantel do treinador: a média dos 11 melhores (CA).
    pub(super) fn squad_level(&self) -> Result<f64> {
        Ok(self.world.conn.query_row(
            "SELECT COALESCE(AVG(ca), 1) FROM (SELECT pl.current_ability AS ca FROM people p JOIN players pl ON pl.person_id = p.id
             WHERE p.club_id = ? AND p.is_player = 1 ORDER BY pl.current_ability DESC LIMIT 11)",
            [self.club_id],
            |r| r.get(0),
        )?)
    }

    /// O que um olheiro vê num jogador: estrelas (1–5) pelo nível contra `level`, a idade e
    /// quanto ainda pode crescer. O erro vai de ±15 de CA (Avaliar Jogadores 1) a ±2 (20), e o
    /// mesmo no potencial, fixo por jogador.
    pub(super) fn judge(&self, person: i32, judgement: i32, potential: i32, level: f64) -> Result<(usize, i32, f64)> {
        self.judge_seen(person, judgement, potential, level).map(|(stars, age, room, _)| (stars, age, room))
    }

    /// O mesmo, com o CA que o olheiro vê.
    pub(super) fn judge_seen(&self, person: i32, judgement: i32, potential: i32, level: f64) -> Result<(usize, i32, f64, f64)> {
        let (ca, pa, birth, birth_year): (i32, i32, Option<String>, Option<i32>) = self.world.conn.query_row(
            "SELECT COALESCE(pl.current_ability, 1), COALESCE(pl.potential_ability, 0), p.birth_date, p.birth_year
             FROM people p JOIN players pl ON pl.person_id = p.id WHERE p.id = ?",
            [person],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        let age = age_on(birth.as_deref(), birth_year, &self.date);
        let mut rng = ChaCha8Rng::seed_from_u64(hash(self.seed, person, "relatorio"));
        let mut miss = |skill: i32| {
            let spread = 2.0 + 13.0 * (20 - skill.clamp(1, 20)) as f64 / 19.0;
            ((rng.next_u64() % 2001) as f64 / 1000.0 - 1.0) * spread
        };
        let seen = ca as f64 + miss(judgement);
        let pa = if pa > 0 { pa } else { ca + 10 };
        let room = pa as f64 + miss(potential) - seen;
        let stars = match seen - level {
            d if d >= 10.0 => 5,
            d if d >= 0.0 => 4,
            d if d >= -10.0 => 3,
            d if d >= -20.0 => 2,
            _ => 1,
        };
        Ok((stars, age, room, seen))
    }

    /// O relatório: o cartão completo (aba Relatórios do perfil) e a mensagem com o resumo.
    fn scout_report(&self, person: i32, scout: Option<i32>) -> Result<(String, String)> {
        let (judgement, potential, scout_name): (i32, i32, String) = match scout {
            Some(s) => self.world.conn.query_row(
                "SELECT COALESCE(np.judgement, 10), COALESCE(np.judging_potential, 10), p.display_name
                 FROM people p LEFT JOIN non_players np ON np.person_id = p.id WHERE p.id = ?",
                [s],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?,
            None => (10, 10, "O seu olheiro".into()),
        };
        let card = self.write_scout_card(person, &scout_name, judgement, potential)?;
        self.keep_scout_card(person, &card)?;
        let name = self.person_name(person)?;
        let stars = |title: &str| {
            card.sections.iter().find(|s| s.title == title).and_then(|s| s.stars).map(|n| {
                let n = n as usize;
                format!("{title}: {}{}", "★".repeat(n), "☆".repeat(5 - n))
            })
        };
        let summary: Vec<String> = ["Habilidade", "Potencial", "Recomendação"].iter().filter_map(|t| stars(t)).collect();
        let advice = card.sections.iter().find(|s| s.title == "Recomendação").and_then(|s| s.lines.first().cloned()).unwrap_or_default();
        let short = scout_name.split_whitespace().last().unwrap_or(&scout_name).to_string();
        Ok((
            format!("{short} conclui relatório sobre {name}"),
            format!(
                "O seu olheiro {scout_name} conseguiu fazer um relatório completo sobre {name}, como você pediu.

{}

{advice}",
                summary.join(
                    "
"
                )
            ),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PALMEIRAS: i32 = 7568;
    const FLAMENGO: i32 = 3675;

    #[test]
    fn scouts_reveal_unknown_players() {
        let Some(path) = crate::World::locate(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = crate::TempDir::new(format!("nextcm-olheiros-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let new = crate::NewGame {
            save_name: "Olheiros".into(),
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
        let mut g = Game::create(&path, &dir, &new, 9).unwrap();
        let first = |sql: &str| g.world.conn.query_row(sql, [], |r| r.get::<_, i32>(0)).unwrap();
        let mine = first("SELECT id FROM people WHERE club_id = 7568 AND is_player = 1 LIMIT 1");
        let rival = first(&format!("SELECT id FROM people WHERE club_id = {FLAMENGO} AND is_player = 1 LIMIT 1"));
        // Um jogador modesto de um clube brasileiro pequeno de outra divisão
        let nation = first(
            "SELECT p.id FROM people p JOIN players pl ON pl.person_id = p.id JOIN clubs c ON c.id = p.club_id
             WHERE c.nation_id = (SELECT nation_id FROM clubs WHERE id = 7568)
               AND c.division_id <> (SELECT division_id FROM clubs WHERE id = 7568) AND COALESCE(c.reputation, 0) < 5000
               AND COALESCE(pl.world_reputation, 0) < 50 AND COALESCE(pl.current_reputation, 0) < 50 ORDER BY p.id LIMIT 1",
        );
        // Um jogador de um clube grande europeu
        let big = first(
            "SELECT p.id FROM people p JOIN clubs c ON c.id = p.club_id WHERE c.reputation >= 9000 AND p.is_player = 1 ORDER BY p.id LIMIT 1",
        );
        // Um jogador modesto de um clube da Ásia
        let far = first(
            "SELECT p.id FROM people p JOIN players pl ON pl.person_id = p.id JOIN clubs c ON c.id = p.club_id
             JOIN nations n ON n.id = c.nation_id WHERE n.continent_id = 1 AND COALESCE(pl.world_reputation, 0) < 50 AND COALESCE(pl.current_reputation, 0) < 50 ORDER BY p.id LIMIT 1",
        );
        assert_eq!(g.knowledge(mine).unwrap(), Knowledge::Known);
        assert_eq!(g.knowledge(rival).unwrap(), Knowledge::Known, "mesma divisão");
        assert_eq!(g.knowledge(big).unwrap(), Knowledge::Known, "clube grande");
        assert_eq!(g.knowledge(nation).unwrap(), Knowledge::Partial, "mesma nação");
        assert_eq!(g.knowledge(far).unwrap(), Knowledge::Unknown);

        // O perfil chega tapado: tudo "-" no desconhecido, parte no parcial
        let masked = |g: &Game, id: i32| {
            let mut p = g.world.get_person(id).unwrap();
            g.mask_profile(&mut p).unwrap();
            let attrs = &p.player.as_ref().unwrap().attributes;
            (attrs.values().filter(|v| v.is_none()).count(), attrs.len())
        };
        let (hidden, total) = masked(&g, far);
        assert_eq!(hidden, total);
        let (hidden, total) = masked(&g, nation);
        let some = g.world.get_person(nation).unwrap().player.unwrap().attributes.values().filter(|v| v.is_none()).count();
        assert!(hidden > some && hidden < total, "{hidden} de {total}");

        // A direção limita a proposta
        let (limit, note) = g.budget_for(far).unwrap();
        assert!(limit < g.transfer_budget().unwrap() || g.transfer_budget().unwrap() == 0);
        assert!(note.unwrap().contains("não sabe nada"));

        // Observar: o relatório chega e ele passa a conhecido
        let text = g.scout_player(far).unwrap();
        assert!(text.contains("relatório chega"), "{text}");
        assert!(g.scout_player(far).is_err(), "já está sendo observado");
        assert!(g.scout_player(mine).is_err());
        let ready: String = g.world.conn.query_row("SELECT ready_on FROM scouting WHERE person_id = ?", [far], |r| r.get(0)).unwrap();
        g.date = ready;
        let (mut fresh, mut id) = (Vec::new(), 1000);
        g.scouting_day(&mut fresh, &mut id).unwrap();
        assert_eq!(g.knowledge(far).unwrap(), Knowledge::Known);
        // Quem sai do elenco continua conhecido durante um ano
        g.world.conn.execute("UPDATE people SET club_id = NULL, contract_expires = NULL WHERE id = ?", [mine]).unwrap();
        assert_eq!(g.knowledge(mine).unwrap(), Knowledge::Known, "acabou de sair");
        let today = std::mem::take(&mut g.date);
        g.date = date::add_days(&today, KNOWN_DAYS + 1).unwrap();
        assert_ne!(g.knowledge(mine).unwrap(), Knowledge::Known, "um ano depois, já esqueceu");
        g.date = today;
        // Save antigo: vale quem jogou pelo clube no último ano
        g.world.conn.execute("DELETE FROM knowledge WHERE person_id = ?", [mine]).unwrap();
        let sql = "INSERT INTO player_matches (person_id, fixture, date, competition, club, rating, goals, assists)
                   SELECT ?, 1, date, 65, club_id, 7, 0, 0 FROM game";
        g.world.conn.execute(sql, [mine]).unwrap();
        g.world.conn.execute_batch(KNOW_LEAVERS).unwrap();
        assert_eq!(g.knowledge(mine).unwrap(), Knowledge::Known, "migração");
        let news = fresh.iter().find(|n| n.link.as_deref() == Some(&format!("scout:{far}"))).expect("a mensagem do relatório");
        assert!(news.title.contains("conclui relatório") && news.body.contains('★'), "{}", news.body);
        // O cartão completo fica no perfil, com as partes do FM08
        let mut p = g.world.get_person(far).unwrap();
        g.mask_profile(&mut p).unwrap();
        let card = p.scout_card.expect("o cartão");
        let titles: Vec<&str> = card.sections.iter().map(|s| s.title.as_str()).collect();
        for t in ["Melhor Posição", "Habilidade", "Potencial", "Caráter", "Pontos Fortes", "Pontos Fracos", "Transferência", "Recomendação"]
        {
            assert!(titles.contains(&t), "{t}: {titles:?}");
        }
        assert!(card.sections.iter().all(|s| !s.lines.is_empty()), "{card:?}");
        // A venda: quanto o clube aceitaria ou que não vende
        let sale = card.sections.iter().find(|s| s.title == "Transferência").unwrap();
        assert!(sale.lines.iter().any(|l| l.contains("uns €") || l.contains("sem contrato")), "{:?}", sale.lines);
        // Um titular do Flamengo: o preço e a situação no clube
        let star: i32 = g
            .world
            .conn
            .query_row(
                "SELECT p.id FROM people p JOIN players pl ON pl.person_id = p.id WHERE p.club_id = ? AND p.is_player = 1
                 ORDER BY pl.current_ability DESC LIMIT 1",
                [FLAMENGO],
                |r| r.get(0),
            )
            .unwrap();
        let card = g.write_scout_card(star, "Olheiro Teste", 15, 15).unwrap();
        let sale = card.sections.iter().find(|s| s.title == "Transferência").unwrap();
        assert!(sale.lines.iter().any(|l| l.contains("a partir de uns") || l.contains("pelo menos uns")), "{:?}", sale.lines);
        assert!(sale.lines.iter().any(|l| l.contains("Flamengo")), "{:?}", sale.lines);
        assert!(card.sections.iter().filter_map(|s| s.stars).all(|n| (1..=5).contains(&n)));
        // A Habilidade compara com o do elenco na mesma posição (função e lado) da Melhor Posição
        let best = card.sections.iter().find(|s| s.title == "Melhor Posição").and_then(|s| s.value.clone()).unwrap().to_lowercase();
        let skill = &card.sections.iter().find(|s| s.title == "Habilidade").unwrap().lines[0];
        assert!(skill.contains(&format!(" {best}")), "{best}: {skill}");
        assert_eq!(g.budget_for(far).unwrap().1, None);
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

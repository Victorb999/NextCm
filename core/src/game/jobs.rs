//! Empregos (marco 3.12, passo 3). Os clubes geridos da IA têm uma confiança no treinador,
//! revista no dia 1 de cada mês pela posição contra a esperada; a zero, despedem-no e o lugar
//! fica vago até contratarem outro (14 dias depois). A tela "Informação de Empregos" mostra,
//! por país, os lugares vagos e os treinadores inseguros; o treinador concorre a um lugar
//! vago, o clube responde em 3 dias pela reputação dele e, se o quiser, faz uma proposta
//! (`offers.kind = 'job'`). Despedido, o treinador fica sem clube e continua a jogar até
//! encontrar outro. No fim de cada temporada, o técnico grande demais para o clube que o contratou
//! sai, e o clube grande troca o que não tem nome para ele. Regras e números em docs/roadmap/3.12-empregos-e-gestao-do-plantel.md.

use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use ts_rs::TS;

use super::board::expectation;
use super::deals::Offer;
use super::manager_contract::BIG_CLUB;
use super::{Game, NewsItem, cm_date};
use crate::person::ClubRef;
use crate::personality::step_down;
use crate::regulation::{self, SeasonKind};
use crate::{Error, Result, date};

/// Confiança de um treinador da IA ao chegar, e as fronteiras da situação dele.
const AI_START: i32 = 60;
/// Dias até um clube contratar um treinador para o lugar vago.
const VACANCY_DAYS: i32 = 14;
/// Dias até o clube responder a uma candidatura, e para o treinador aceitar a proposta.
const APPLY_DAYS: i32 = 3;
const OFFER_DAYS: i32 = 7;
/// Reputação de clube a mais do que a do treinador que um clube ainda aceita (o dobro para
/// quem está sem clube), e o que a reputação dele ganha ou perde.
const REP_REACH: i32 = 1000;
pub(super) const REP_SACKED: i32 = -500;
pub(super) const REP_SEASON: i32 = 300;
/// As qualificações do treinador (Novo Jogo), e quanto cada nível alarga os clubes que o
/// aceitam (reputação de clube a mais do que a dele).
pub const LICENSES: [&str; 5] = ["Nenhuma", "Licença C", "Licença B", "Licença A", "Licença Pro"];
const LICENSE_REACH: i32 = 250;

/// Confiança abaixo da qual um clube troca o treinador por um candidato (lugar ocupado), e
/// abaixo da qual também o convida por iniciativa própria.
const SHAKY: i32 = 40;
const DESPERATE: i32 = 20;
/// Probabilidade por mês de um clube fazer uma proposta ao treinador (a dobrar sem clube).
const MONTHLY_OFFER: f64 = 0.2;
/// Reputação a partir da qual um despedimento é notícia em qualquer liga.
const NEWS_REP: i32 = 7000;

/// Uma linha da Informação de Empregos.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct JobRow {
    pub club: ClubRef,
    /// O treinador ("Sem Treinador" quando o lugar está vago).
    pub coach: Option<String>,
    pub nation: String,
    /// Reputação do clube em letra (A a E).
    pub letter: String,
    /// "Disponível", "Ligeiramente Inseguro", "Inseguro", "Muito Inseguro".
    pub situation: String,
    pub vacant: bool,
    /// O treinador já concorreu a este lugar.
    pub applied: bool,
}

/// Um país com clubes geridos (o "Vêr" da tela).
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct JobNation {
    pub id: i32,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct JobsView {
    pub nations: Vec<JobNation>,
    pub nation: Option<JobNation>,
    pub rows: Vec<JobRow>,
    /// Sem clube (despedido).
    pub unemployed: bool,
}

/// Reputação além do que ele aceita descer (`step_down`) a partir da qual um técnico é grande
/// demais para o clube e sai no fim da temporada.
const TOO_BIG: i32 = 1000;
/// Dias no clube antes de um maior o poder ir buscar.
const SETTLED_DAYS: i32 = 180;

/// Um treinador que os clubes da IA podem contratar.
struct FreeCoach {
    id: i32,
    /// O clube de onde um clube grande o pode tirar (nenhum se está livre).
    club: Option<i32>,
    name: String,
    ability: i32,
    /// A reputação dele na escala dos clubes (0–10 000).
    rep: i32,
    ambition: i32,
}

/// O treinador livre para um clube de reputação `club_rep`: só quem aceita descer até ele (a
/// margem da ambição, como a dos jogadores) e, desses, os com nome para o lugar (a distância que
/// os clubes perdoam ao treinador do jogo sem clube): o de mais habilidade e reputação somadas.
/// Sem nenhum com nome, o de mais reputação.
fn pick_coach(pool: &[FreeCoach], club_rep: i32, barred: &[i32]) -> Option<usize> {
    let willing = || pool.iter().enumerate().filter(|(_, c)| c.rep <= club_rep + step_down(c.ambition as f64) && !barred.contains(&c.id));
    willing()
        .filter(|(_, c)| has_name(c.rep, club_rep))
        .max_by_key(|(_, c)| (c.ability + c.rep / 50, -c.id))
        .or_else(|| willing().max_by_key(|(_, c)| (c.rep, c.ability, -c.id)))
        .map(|(i, _)| i)
}

fn letter(rep: i32) -> &'static str {
    match rep {
        7000.. => "A",
        5500.. => "B",
        4000.. => "C",
        2500.. => "D",
        _ => "E",
    }
}

fn situation(confidence: i32) -> &'static str {
    match confidence {
        60.. => "Seguro",
        40..=59 => "Ligeiramente Inseguro",
        20..=39 => "Inseguro",
        _ => "Muito Inseguro",
    }
}

/// Um técnico desta reputação tem nome para o clube.
fn has_name(rep: i32, club_rep: i32) -> bool {
    rep + 2 * REP_REACH >= club_rep
}

impl Game {
    /// Reputação do treinador (começa na do clube onde começou o jogo).
    pub(super) fn manager_rep(&self) -> Result<i32> {
        let rep: Option<i32> =
            self.world.conn.query_row("SELECT reputation FROM manager_info WHERE id = 1", [], |r| r.get(0)).optional()?;
        match rep {
            Some(r) => Ok(r),
            None => {
                let r = self.club_rep_of(self.club_id)?;
                self.world.conn.execute("INSERT INTO manager_info (id, reputation) VALUES (1, ?)", [r])?;
                Ok(r)
            }
        }
    }

    /// As qualificações (0 Nenhuma a 4 Licença Pro).
    pub(super) fn license(&self) -> Result<i32> {
        self.manager_rep()?;
        Ok(self.world.conn.query_row("SELECT license FROM manager_info WHERE id = 1", [], |r| r.get(0))?)
    }

    pub(super) fn set_license(&self, level: i32) -> Result<()> {
        self.manager_rep()?;
        self.world.conn.execute("UPDATE manager_info SET license = ? WHERE id = 1", [level.clamp(0, LICENSES.len() as i32 - 1)])?;
        Ok(())
    }

    /// Reputação de clube a mais do que a dele que um clube ainda aceita: o dobro sem clube,
    /// mais o que as qualificações dão.
    fn reach(&self) -> Result<i32> {
        let base = if self.sacked() { 2 * REP_REACH } else { REP_REACH };
        Ok(base + LICENSE_REACH * self.license()?)
    }

    pub(super) fn change_manager_rep(&self, delta: i32) -> Result<()> {
        let r = self.manager_rep()?;
        self.world.conn.execute("UPDATE manager_info SET reputation = ? WHERE id = 1", [(r + delta).clamp(0, 10_000)])?;
        Ok(())
    }

    pub(super) fn club_rep_of(&self, club: i32) -> Result<i32> {
        Ok(self.world.conn.query_row("SELECT COALESCE(reputation, 0) FROM clubs WHERE id = ?", [club], |r| r.get(0))?)
    }

    /// O treinador de um clube (cargo 5).
    pub(super) fn coach_of(&self, club: i32) -> Result<Option<(i32, String)>> {
        let coach: Option<(i32, String)> = self
            .world
            .conn
            .query_row(
                "SELECT id, display_name FROM people WHERE club_id = ? AND club_job = 5 AND id <> ? LIMIT 1",
                params![club, self.manager_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((id, name)) = &coach {
            self.cite(*id, name);
        }
        Ok(coach)
    }

    pub(super) fn ai_confidence(&self, club: i32) -> Result<i32> {
        Ok(self
            .world
            .conn
            .query_row("SELECT confidence FROM ai_boards WHERE club_id = ?", [club], |r| r.get(0))
            .optional()?
            .unwrap_or(AI_START))
    }

    /// A Informação de Empregos de um país (sem país: o do clube do treinador).
    pub fn jobs_view(&self, nation: Option<i32>) -> Result<JobsView> {
        let clubs = self.managed_clubs()?;
        let mut by_nation: Vec<(i32, String)> = Vec::new();
        for &c in &clubs {
            let row: Option<(i32, String)> = self
                .world
                .conn
                .query_row("SELECT n.id, n.name FROM clubs c JOIN nations n ON n.id = c.nation_id WHERE c.id = ?", [c], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .optional()?;
            if let Some(n) = row
                && !by_nation.contains(&n)
            {
                by_nation.push(n);
            }
        }
        by_nation.sort_by(|a, b| a.1.cmp(&b.1));
        let own: Option<i32> = self.world.conn.query_row("SELECT nation_id FROM clubs WHERE id = ?", [self.club_id], |r| r.get(0))?;
        let chosen = nation.or(own).and_then(|n| by_nation.iter().find(|x| x.0 == n).cloned()).or_else(|| by_nation.first().cloned());
        let mut rows = Vec::new();
        if let Some((nid, nname)) = &chosen {
            for &c in &clubs {
                let club_nation: Option<i32> = self.world.conn.query_row("SELECT nation_id FROM clubs WHERE id = ?", [c], |r| r.get(0))?;
                if club_nation != Some(*nid) || (c == self.club_id && !self.sacked()) {
                    continue;
                }
                let coach = self.coach_of(c)?;
                let confidence = self.ai_confidence(c)?;
                if coach.is_some() && confidence >= 40 {
                    continue;
                }
                let applied: bool = self
                    .world
                    .conn
                    .query_row("SELECT 1 FROM offers WHERE kind = 'job' AND buyer = ? AND status IN ('applied', 'pending')", [c], |_| {
                        Ok(true)
                    })
                    .optional()?
                    .is_some();
                rows.push(JobRow {
                    club: self.club(c),
                    vacant: coach.is_none(),
                    situation: if coach.is_none() { "Disponível".into() } else { situation(confidence).into() },
                    coach: coach.map(|x| x.1),
                    nation: nname.clone(),
                    letter: letter(self.club_rep_of(c)?).into(),
                    applied,
                });
            }
            rows.sort_by(|a, b| b.vacant.cmp(&a.vacant).then(a.club.name.cmp(&b.club.name)));
        }
        Ok(JobsView {
            nations: by_nation.iter().map(|(id, name)| JobNation { id: *id, name: name.clone() }).collect(),
            nation: chosen.map(|(id, name)| JobNation { id, name }),
            rows,
            unemployed: self.sacked(),
        })
    }

    /// "Concorrer ao Lugar" de um clube sem treinador; devolve a frase para a tela.
    pub fn apply_job(&mut self, club: i32) -> Result<String> {
        if !self.managed_clubs()?.contains(&club) {
            return Err(Error::Invalid("Só é possível se candidatar a clubes das ligas do jogo.".into()));
        }
        if club == self.club_id && !self.sacked() {
            return Err(Error::Invalid("Você já é o treinador deste clube.".into()));
        }
        if self.coach_of(club)?.is_some() && self.ai_confidence(club)? >= SHAKY {
            return Err(Error::Invalid("O treinador deste clube está firme no cargo.".into()));
        }
        let open: bool = self
            .world
            .conn
            .query_row("SELECT 1 FROM offers WHERE kind = 'job' AND buyer = ? AND status IN ('applied', 'pending')", [club], |_| Ok(true))
            .optional()?
            .is_some();
        if open {
            return Err(Error::Invalid("Você já se candidatou a esta vaga.".into()));
        }
        let answer = date::add_days(&self.date, APPLY_DAYS).unwrap_or_default();
        self.world.conn.execute(
            "INSERT INTO offers (kind, person_id, buyer, seller, fee, status, answer_on, created) VALUES ('job', ?, ?, NULL, 0, 'applied', ?, ?)",
            params![self.manager_id, club, answer, self.date],
        )?;
        self.unsaved = true;
        let name = self.club(club).name;
        Ok(format!("Você se candidatou à vaga de treinador do {name}. A resposta chega em {}.", cm_date(&answer)))
    }

    /// Botões de uma proposta de emprego.
    pub(super) fn answer_job(&mut self, o: &Offer, key: &str) -> Result<()> {
        match (o.status.as_str(), key) {
            ("pending", "accept") => {
                self.set_status(o.id, "done", None)?;
                self.take_job(o.buyer)?;
            }
            ("pending", "reject") => self.set_status(o.id, "rejected", None)?,
            _ => return Err(Error::Invalid("Essa proposta não aceita mais essa resposta.".into())),
        }
        self.unsaved = true;
        Ok(())
    }

    /// O treinador muda-se para outro clube: o anterior fica com o lugar vago, a direção e
    /// as listas do clube novo começam do zero.
    pub(super) fn take_job(&mut self, club: i32) -> Result<()> {
        let old = self.club_id;
        // Um lugar ocupado: o treinador que lá estava sai
        if let Some((coach, _)) = self.coach_of(club)? {
            self.world.conn.execute("UPDATE people SET club_id = NULL, club_job = NULL WHERE id = ?", [coach])?;
            self.log_staff_move(coach, Some(club), None)?;
        }
        if !self.sacked() {
            self.world.conn.execute("INSERT OR REPLACE INTO vacancies (club_id, since) VALUES (?, ?)", params![old, self.date])?;
        }
        self.world.conn.execute(
            "UPDATE offers SET status = 'collapsed' WHERE kind <> 'job' AND (buyer = ?1 OR seller = ?1)
             AND status IN ('pending', 'countered', 'agreed', 'raised', 'applied', 'signed')",
            [old],
        )?;
        self.world.conn.execute(
            "UPDATE offers SET status = 'withdrawn' WHERE kind = 'job' AND buyer <> ? AND status IN ('applied', 'pending')",
            [club],
        )?;
        // Os motivos do elenco antigo eram com este treinador; os do novo ficam
        self.world.conn.execute("DELETE FROM unhappy WHERE person_id IN (SELECT id FROM people WHERE club_id = ?)", [old])?;
        self.world.conn.execute_batch(
            "DELETE FROM contract_talks; DELETE FROM scout_tasks; DELETE FROM scout_finds; DELETE FROM scouting;
             DELETE FROM talks; DELETE FROM squad_roles; DELETE FROM training_players;",
        )?;
        self.world.conn.execute("DELETE FROM vacancies WHERE club_id = ?", [club])?;
        self.world.conn.execute("DELETE FROM ai_boards WHERE club_id = ?", [club])?;
        // Contrato novo: duas temporadas, com o salário de treinador do clube
        let year: i32 = self.date[..4].parse().unwrap_or(0);
        self.world.conn.execute(
            "UPDATE people SET club_id = ?, club_job = 5, club_joined = ?, contract_expires = ?, wage = ? WHERE id = ?",
            params![club, self.date, format!("{}-06-30", year + 2), self.coach_wage(club)?, self.manager_id],
        )?;
        self.log_staff_move(self.manager_id, (!self.sacked()).then_some(old), Some(club))?;
        for s in self.squads.states.values_mut() {
            s.reserve = false;
        }
        self.career_leave()?;
        self.club_id = club;
        self.selection = None;
        self.board_setup()?;
        self.career_join(club)?;
        self.refresh_live()?;
        self.start_reserves()?;
        let next_id = self.news.iter().map(|n| n.id).max().unwrap_or(0) + 1;
        let (mut fresh, mut id) = (Vec::new(), next_id);
        self.numbers_news(&mut fresh, &mut id)?;
        self.fresh_ids(&mut fresh);
        self.news.splice(0..0, fresh);
        let name = self.club(club).name;
        self.post_news_as(
            "jobs",
            format!("Novo treinador do {name}"),
            format!("Você é o novo treinador do {name}. A Diretoria espera ver resultados."),
        );
        self.unsaved = true;
        Ok(())
    }

    /// O dia dos empregos: respostas às candidaturas, propostas que expiram, lugares vagos
    /// que os clubes preenchem e, no dia 1 de cada mês, a confiança dos treinadores da IA.
    pub(super) fn jobs_day(&mut self, fresh: &mut Vec<NewsItem>, next_id: &mut i32) -> Result<()> {
        // Respostas às candidaturas
        let due = self.offers_where("kind = 'job' AND status = 'applied' AND answer_on <= ?1", params![self.date])?;
        let reach = self.reach()?;
        for o in due {
            let name = self.club(o.buyer).name;
            let club_rep = self.club_rep_of(o.buyer)?;
            let within = club_rep <= self.manager_rep()? + reach;
            // Um lugar ocupado: o clube só troca um treinador inseguro, e por um com nome
            let occupied = self.coach_of(o.buyer)?.is_some();
            let confidence = self.ai_confidence(o.buyer)?;
            let wants = within && (!occupied || confidence < DESPERATE || (confidence < SHAKY && self.manager_rep()? >= club_rep));
            if wants {
                let until = date::add_days(&self.date, OFFER_DAYS).unwrap_or_default();
                self.set_status(o.id, "pending", Some(&until))?;
                let body = format!("O {name} quer contratar você como treinador. Responda até {}.", cm_date(&until));
                self.offer_news(fresh, next_id, format!("Proposta do {name}"), body, o.id);
            } else {
                self.set_status(o.id, "rejected", None)?;
                let body = if occupied && within {
                    format!("O {name} agradece o interesse, mas mantém a confiança no treinador atual.")
                } else {
                    format!("O {name} agradece o interesse, mas procura um treinador com outro perfil.")
                };
                self.offer_news(fresh, next_id, format!("Resposta do {name}"), body, o.id);
            }
        }
        for o in self.offers_where("kind = 'job' AND status = 'pending' AND answer_on < ?1", params![self.date])? {
            self.set_status(o.id, "withdrawn", None)?;
        }
        self.coach_season_end(fresh, next_id)?;
        // Lugares vagos: ao fim de 14 dias o clube contrata um treinador (`pick_coach`), livre ou, se é
        // grande, também de um clube menor; os de mais reputação escolhem primeiro
        let since = date::add_days(&self.date, -VACANCY_DAYS).unwrap_or_default();
        let ready: Vec<(i32, String, i32)> = self
            .world
            .conn
            .prepare_cached(
                "SELECT v.club_id, v.since, COALESCE(c.reputation, 0) FROM vacancies v JOIN clubs c ON c.id = v.club_id WHERE v.since <= ?
                 AND v.club_id NOT IN (SELECT buyer FROM offers WHERE kind = 'job' AND status IN ('applied', 'pending'))
                 ORDER BY c.reputation DESC, v.club_id",
            )?
            .query_map([&since], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut pool = if ready.is_empty() { Vec::new() } else { self.free_coaches()? };
        for (club, vacant_since, club_rep) in ready {
            if club == self.club_id && !self.sacked() {
                self.world.conn.execute("DELETE FROM vacancies WHERE club_id = ?", [club])?;
                continue;
            }
            // Quem acabou de sair do clube não volta
            let left: Vec<i32> = self
                .world
                .conn
                .prepare_cached("SELECT person_id FROM staff_moves WHERE from_club = ? AND date >= ?")?
                .query_map(params![club, vacant_since], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            pool.extend(self.employed_coaches(club_rep)?);
            let hired = pick_coach(&pool, club_rep, &left).map(|i| pool.swap_remove(i));
            pool.retain(|c| c.club.is_none());
            let Some(FreeCoach { id, name: coach_name, club: from, .. }) = hired else { continue };
            if let Some(from) = from {
                self.coach_leaves(id, from)?;
            }
            // Contrato de duas temporadas, com o salário de treinador do clube
            let year: i32 = self.date[..4].parse().unwrap_or(0);
            self.world.conn.execute(
                "UPDATE people SET club_id = ?, club_job = 5, club_joined = ?, contract_expires = ?, wage = ? WHERE id = ?",
                params![club, self.date, format!("{}-06-30", year + 2), self.coach_wage(club)?, id],
            )?;
            self.log_staff_move(id, None, Some(club))?;
            self.world.conn.execute("DELETE FROM vacancies WHERE club_id = ?", [club])?;
            self.world.conn.execute("INSERT OR REPLACE INTO ai_boards (club_id, confidence) VALUES (?, ?)", params![club, AI_START])?;
            if self.newsworthy(club)? {
                let name = self.club(club).name;
                self.cite(id, &coach_name);
                self.push_news(
                    fresh,
                    next_id,
                    "jobs",
                    format!("{coach_name} no {name}"),
                    match from {
                        Some(from) => format!("O {name} tirou o treinador {coach_name} do {}.", self.club(from).name),
                        None => format!("{coach_name} é o novo treinador do {name}."),
                    },
                );
            }
        }
        if self.date.ends_with("-01") {
            self.ai_boards_month(fresh, next_id)?;
            self.unsolicited_offer(fresh, next_id)?;
        }
        Ok(())
    }

    /// Os treinadores sem clube nem seleção (os que saem de um clube ficam sem função; quem tem
    /// outra, como os olheiros e os fisioterapeutas, não é treinador).
    fn free_coaches(&self) -> Result<Vec<FreeCoach>> {
        Ok(self
            .world
            .conn
            .prepare_cached(
                "SELECT p.id, p.display_name, COALESCE(np.current_ability, 0), COALESCE(np.current_reputation, 0) * 50, COALESCE(p.ambition, 10)
                 FROM people p JOIN non_players np ON np.person_id = p.id
                 WHERE p.club_id IS NULL AND p.is_non_player = 1 AND COALESCE(p.club_job, 5) IN (5, 15)
                   AND (p.national_team_id IS NULL OR COALESCE(p.national_team_job, 0) <> 5)
                   AND p.id <> ? AND p.id NOT IN (SELECT person_id FROM retired)",
            )?
            .query_map([self.manager_id], |r| {
                Ok(FreeCoach { id: r.get(0)?, club: None, name: r.get(1)?, ability: r.get(2)?, rep: r.get(3)?, ambition: r.get(4)? })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Os técnicos que um clube grande pode ir buscar: há meses num clube menor das ligas do jogo.
    fn employed_coaches(&self, club_rep: i32) -> Result<Vec<FreeCoach>> {
        if club_rep < BIG_CLUB {
            return Ok(Vec::new());
        }
        let settled = date::add_days(&self.date, -SETTLED_DAYS).unwrap_or_default();
        Ok(self
            .world
            .conn
            .prepare_cached(&format!(
                "SELECT p.id, p.display_name, COALESCE(np.current_ability, 0), COALESCE(np.current_reputation, 0) * 50,
                        COALESCE(p.ambition, 10), c.id
                 FROM people p JOIN non_players np ON np.person_id = p.id JOIN clubs c ON c.id = p.club_id
                 WHERE p.club_job = 5 AND p.id <> ?1 AND c.division_id IN ({}) AND c.reputation <= ?2 AND COALESCE(p.club_joined, '') <= ?3
                   AND (p.national_team_id IS NULL OR COALESCE(p.national_team_job, 0) <> 5)",
                self.managed_sql(None)
            ))?
            .query_map(params![self.manager_id, club_rep - REP_REACH, settled], |r| {
                Ok(FreeCoach { id: r.get(0)?, name: r.get(1)?, ability: r.get(2)?, rep: r.get(3)?, ambition: r.get(4)?, club: r.get(5)? })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Um técnico da IA deixa o clube, que fica com o lugar vago.
    pub(super) fn coach_leaves(&self, coach: i32, club: i32) -> Result<()> {
        let conn = &self.world.conn;
        conn.execute("UPDATE people SET club_id = NULL, club_job = NULL, wage = 0, contract_expires = NULL WHERE id = ?", [coach])?;
        self.log_staff_move(coach, Some(club), None)?;
        conn.execute("DELETE FROM ai_boards WHERE club_id = ?", [club])?;
        conn.execute("INSERT OR REPLACE INTO vacancies (club_id, since) VALUES (?, ?)", params![club, self.date])?;
        Ok(())
    }

    /// A reputação e a ambição de um técnico que o clube contratou durante o jogo; os que já lá
    /// estavam no início não contam (são os do mundo real).
    fn hired_coach(&self, coach: i32, club: i32) -> Result<Option<(i32, i32)>> {
        Ok(self
            .world
            .conn
            .prepare_cached(
                "SELECT COALESCE(np.current_reputation, 0) * 50, COALESCE(p.ambition, 10)
                 FROM people p JOIN non_players np ON np.person_id = p.id
                 WHERE p.id = ?1 AND EXISTS (SELECT 1 FROM staff_moves WHERE person_id = ?1 AND to_club = ?2)",
            )?
            .query_row([coach, club], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?)
    }

    /// O técnico está muito acima do clube que o contratou: não fica.
    pub(super) fn too_big_for(&self, coach: i32, club: i32) -> Result<bool> {
        let club_rep = self.club_rep_of(club)?;
        Ok(self.hired_coach(coach, club)?.is_some_and(|(rep, ambition)| rep > club_rep + step_down(ambition as f64) + TOO_BIG))
    }

    /// O fim da temporada (15/6 na Europa, 15/12 nos de ano civil): os técnicos grandes demais para
    /// o clube saem, mesmo com contrato; e o clube grande sem título troca o que não tem nome
    /// para ele, se há quem o tenha.
    fn coach_season_end(&mut self, fresh: &mut Vec<NewsItem>, next_id: &mut i32) -> Result<()> {
        let kind = match &self.date[5..] {
            "06-15" => SeasonKind::European,
            "12-15" => SeasonKind::Calendar,
            _ => return Ok(()),
        };
        let clubs: Vec<i32> = self
            .world
            .conn
            .prepare(&format!("SELECT id FROM clubs WHERE division_id IN ({}) ORDER BY reputation DESC, id", self.managed_sql(Some(kind))))?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for &club in &clubs {
            let Some((coach, name)) = self.coach_of(club)? else { continue };
            if self.too_big_for(coach, club)? {
                self.coach_leaves(coach, club)?;
                if self.newsworthy(club)? {
                    let club = self.club(club).name;
                    let body = format!("{name} deixou o {club} no fim da temporada e procura um clube maior.");
                    self.push_news(fresh, next_id, "jobs", format!("{name} deixa o {club}"), body);
                }
            }
        }
        let since = date::add_days(&self.date, -330).unwrap_or_default();
        for &club in &clubs {
            let club_rep = self.club_rep_of(club)?;
            if club_rep < BIG_CLUB {
                break;
            }
            let Some((coach, name)) = self.coach_of(club)? else { continue };
            let Some((rep, _)) = self.hired_coach(coach, club)? else { continue };
            // As supercopas (um ou dois jogos) não salvam ninguém
            let titles: Vec<(i32, String)> = self
                .world
                .conn
                .prepare_cached(
                    "SELECT DISTINCT competition, date FROM player_honours WHERE club = ? AND kind IN ('champion', 'winner') AND date >= ?",
                )?
                .query_map(params![club, since], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            let champion = titles.iter().any(|(c, d)| self.year_matches(*c, regulation::season_of(*c, d)).count() > 2);
            if champion || has_name(rep, club_rep) {
                continue;
            }
            let mut pool = self.free_coaches()?;
            pool.extend(self.employed_coaches(club_rep)?);
            if pick_coach(&pool, club_rep, &[coach]).is_some_and(|i| has_name(pool[i].rep, club_rep)) {
                self.coach_leaves(coach, club)?;
                if self.newsworthy(club)? {
                    let club = self.club(club).name;
                    let body = format!("O {club} decidiu trocar o treinador {name} por um nome maior depois de uma temporada sem títulos.");
                    self.push_news(fresh, next_id, "jobs", format!("{name} deixa o {club}"), body);
                }
            }
        }
        Ok(())
    }

    /// No dia 1 de cada mês, às vezes um clube convida o treinador por iniciativa própria: um
    /// lugar vago ou um treinador à beira do despedimento, num clube ao alcance da reputação
    /// dele e não muito abaixo (sem clube, qualquer um abaixo serve). No máximo uma por mês.
    fn unsolicited_offer(&mut self, fresh: &mut Vec<NewsItem>, next_id: &mut i32) -> Result<()> {
        let mut rng = self.season_rng(0x10B5);
        let chance = if self.sacked() { 2.0 * MONTHLY_OFFER } else { MONTHLY_OFFER };
        if crate::engine::uniform(&mut rng) >= chance {
            return Ok(());
        }
        let rep = self.manager_rep()?;
        let mut options = Vec::new();
        for club in self.managed_clubs()? {
            // Nem o clube dele, nem o que o despediu
            if club == self.club_id {
                continue;
            }
            let club_rep = self.club_rep_of(club)?;
            let fits = club_rep <= rep + self.reach()? / 2 && (self.sacked() || club_rep >= rep - REP_REACH);
            // Um lugar vago há pelo menos uns dias, ou um treinador à beira do despedimento
            let settled = date::add_days(&self.date, -APPLY_DAYS).unwrap_or_default();
            let vacant_since: Option<String> =
                self.world.conn.query_row("SELECT since FROM vacancies WHERE club_id = ?", [club], |r| r.get(0)).optional()?;
            let open = match self.coach_of(club)? {
                None => vacant_since.is_none_or(|s| s <= settled),
                Some(_) => self.ai_confidence(club)? < DESPERATE,
            };
            let busy: bool = self
                .world
                .conn
                .query_row("SELECT 1 FROM offers WHERE kind = 'job' AND buyer = ? AND status IN ('applied', 'pending')", [club], |_| {
                    Ok(true)
                })
                .optional()?
                .is_some();
            if fits && open && !busy {
                options.push((club_rep, club));
            }
        }
        // O clube de maior nome entre os que servem
        let Some(&(_, club)) = options.iter().max() else { return Ok(()) };
        let until = date::add_days(&self.date, OFFER_DAYS).unwrap_or_default();
        self.world.conn.execute(
            "INSERT INTO offers (kind, person_id, buyer, seller, fee, status, answer_on, created) VALUES ('job', ?, ?, NULL, 0, 'pending', ?, ?)",
            params![self.manager_id, club, until, self.date],
        )?;
        let id = self.world.conn.last_insert_rowid() as i32;
        let name = self.club(club).name;
        let body = format!("O {name} quer ter você como treinador e fez uma proposta. Responda até {}.", cm_date(&until));
        self.offer_news(fresh, next_id, format!("Proposta do {name}"), body, id);
        Ok(())
    }

    /// Um despedimento ou uma contratação neste clube interessa ao treinador?
    pub(super) fn newsworthy(&self, club: i32) -> Result<bool> {
        let same: bool = self.world.conn.query_row(
            "SELECT COALESCE((SELECT division_id FROM clubs WHERE id = ?) = (SELECT division_id FROM clubs WHERE id = ?), 0)",
            params![club, self.club_id],
            |r| r.get(0),
        )?;
        Ok(same || self.club_rep_of(club)? >= NEWS_REP)
    }

    /// No dia 1 de cada mês: a confiança de cada clube da IA no treinador, pela posição contra
    /// a esperada (−6 a +4, como a do treinador); a zero, despede-o.
    fn ai_boards_month(&mut self, fresh: &mut Vec<NewsItem>, next_id: &mut i32) -> Result<()> {
        for club in self.managed_clubs()? {
            if club == self.club_id {
                continue;
            }
            let Some((coach, coach_name)) = self.coach_of(club)? else { continue };
            let division: Option<i32> = self.world.conn.query_row("SELECT division_id FROM clubs WHERE id = ?", [club], |r| r.get(0))?;
            let Some(div) = division else { continue };
            let Some(row) = self.table(div).into_iter().find(|r| r.club.id == club && r.played >= 4) else { continue };
            let (target, _, _) = expectation(&self.world, club)?;
            let confidence = (self.ai_confidence(club)? + (target - row.position).clamp(-6, 4)).min(100);
            if confidence > 0 {
                self.world
                    .conn
                    .execute("INSERT OR REPLACE INTO ai_boards (club_id, confidence) VALUES (?, ?)", params![club, confidence])?;
                continue;
            }
            self.coach_leaves(coach, club)?;
            if self.newsworthy(club)? {
                let name = self.club(club).name;
                self.push_news(
                    fresh,
                    next_id,
                    "jobs",
                    format!("Treinador {coach_name} demitido"),
                    format!("O {name} demitiu o treinador {coach_name}."),
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PALMEIRAS: i32 = 7568;

    impl Game {
        /// Clubes das ligas europeias com técnico.
        fn ids_of_european_clubs(&self) -> Vec<i32> {
            let sql = format!(
                "SELECT c.id FROM clubs c WHERE division_id IN ({}) AND EXISTS (SELECT 1 FROM people WHERE club_id = c.id AND club_job = 5) ORDER BY id",
                self.managed_sql(Some(SeasonKind::European))
            );
            self.world.conn.prepare(&sql).unwrap().query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap()
        }
    }

    #[test]
    fn clubs_hire_coaches_of_their_size() {
        let coach = |id, ability, rep| FreeCoach { id, club: None, name: String::new(), ability, rep, ambition: 12 };
        // Um craque de nome, um médio, um pequeno muito bom, um desconhecido e um ex-jogador bom sem carreira
        let pool = [coach(1, 160, 8250), coach(2, 125, 5000), coach(3, 150, 2500), coach(4, 90, 500), coach(5, 150, 2700)];
        let hired = |rep, barred: &[i32]| pick_coach(&pool, rep, barred).map(|i| pool[i].id);
        assert_eq!(hired(8000, &[]), Some(1));
        assert_eq!(hired(4590, &[]), Some(2), "o de nome não desce à segunda divisão e o pequeno não tem nome");
        assert_eq!(hired(2400, &[5]), Some(3));
        assert_eq!(hired(8000, &[1]), Some(2), "quem saiu não volta: fica o de mais reputação");
        assert_eq!(pick_coach(&pool[..1], 2400, &[]), None);
    }

    #[test]
    fn sacked_coaches_and_new_jobs() {
        let Some(path) = crate::World::locate(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = crate::TempDir::new(format!("nextcm-empregos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let new = crate::NewGame {
            save_name: "Empregos".into(),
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
        let mut g = Game::create(&path, &dir, &new, 37).unwrap();
        // Um clube da Série A com o treinador a zero de confiança: despedido no dia 1
        let div: i32 = g.world.conn.query_row("SELECT division_id FROM clubs WHERE id = ?", [PALMEIRAS], |r| r.get(0)).unwrap();
        let target = g.managed_clubs().unwrap().into_iter().find(|&c| {
            c != PALMEIRAS
                && g.coach_of(c).unwrap().is_some()
                && g.world.conn.query_row("SELECT division_id FROM clubs WHERE id = ?", [c], |r| r.get::<_, i32>(0)).unwrap() == div
        });
        let target = target.unwrap();
        // No fim da temporada, o craque contratado por um clube pequeno sai; o que já lá estava fica.
        // O grande troca o que não tem nome para ele e vai buscar o melhor, mesmo empregado
        {
            let clubs: Vec<i32> = g.ids_of_european_clubs();
            let (small, same, big, mid) = (clubs[0], clubs[1], clubs[2], clubs[3]);
            let set = |club: i32, rep: i32, coach_rep: i32, ability: i32| -> i32 {
                let coach = g.coach_of(club).unwrap().unwrap().0;
                g.world.conn.execute("UPDATE clubs SET reputation = ? WHERE id = ?", [rep, club]).unwrap();
                let sql = "UPDATE non_players SET current_reputation = ?, current_ability = ? WHERE person_id = ?";
                g.world.conn.execute(sql, [coach_rep, ability, coach]).unwrap();
                g.world
                    .conn
                    .execute("UPDATE people SET ambition = 12, club_joined = '2024-06-01', national_team_id = NULL WHERE id = ?", [coach])
                    .unwrap();
                coach
            };
            let (star, stays, weak, best) =
                (set(small, 2500, 190, 150), set(same, 2500, 190, 150), set(big, 9900, 120, 150), set(mid, 8500, 200, 200));
            g.log_staff_move(star, None, Some(small)).unwrap();
            g.log_staff_move(weak, None, Some(big)).unwrap();
            let today = std::mem::replace(&mut g.date, "2026-06-15".into());
            let (mut fresh, mut id) = (Vec::new(), 9000);
            g.jobs_day(&mut fresh, &mut id).unwrap();
            assert_eq!((g.coach_of(small).unwrap(), g.coach_of(big).unwrap()), (None, None));
            assert_eq!(g.coach_of(same).unwrap().unwrap().0, stays);
            g.date = "2026-06-29".into();
            g.jobs_day(&mut fresh, &mut id).unwrap();
            assert_eq!(g.coach_of(big).unwrap().unwrap().0, best, "tirado do clube menor");
            assert!(g.coach_of(mid).unwrap().is_none());
            assert_ne!(g.coach_of(small).unwrap().map(|c| c.0), Some(star));
            g.date = today;
        }
        g.world.conn.execute("INSERT OR REPLACE INTO ai_boards (club_id, confidence) VALUES (?, -100)", [target]).unwrap();
        // Jogos suficientes na tabela: força o mês com 4 jornadas jogadas
        while g.table(div).iter().find(|r| r.club.id == target).is_none_or(|r| r.played < 4) {
            g.advance_day().unwrap();
        }
        let first = date::add_days(&format!("{}-01", &g.date[0..7]), 40).unwrap();
        g.date = format!("{}-01", &first[0..7]);
        let (mut fresh, mut id) = (Vec::new(), 9000);
        g.jobs_day(&mut fresh, &mut id).unwrap();
        assert!(g.coach_of(target).unwrap().is_none(), "demitido");
        assert!(fresh.iter().any(|n| n.title.contains("demitido")));
        let view = g.jobs_view(None).unwrap();
        assert!(view.rows.iter().any(|r| r.club.id == target && r.vacant && r.situation == "Disponível"));

        // O treinador concorre; com reputação, o clube faz proposta e ele muda de clube
        g.world.conn.execute("INSERT OR REPLACE INTO manager_info (id, reputation) VALUES (1, 9000)", []).unwrap();
        assert!(g.apply_job(target).unwrap().contains("se candidatou"));
        assert!(g.apply_job(target).is_err());
        g.date = date::add_days(&g.date, APPLY_DAYS).unwrap();
        let (mut fresh, mut id) = (Vec::new(), 9000);
        g.jobs_day(&mut fresh, &mut id).unwrap();
        let offer = fresh.iter().find(|n| n.title.starts_with("Proposta do")).and_then(|n| n.offer_id).expect("proposta");
        g.answer_offer(offer, "accept", None).unwrap();
        assert_eq!(g.club_id, target);
        assert!(!g.sacked());
        assert_eq!(g.board_view().unwrap().confidence, 60);
        // O Palmeiras fica com o lugar vago e contrata outro ao fim de 14 dias
        assert!(g.coach_of(PALMEIRAS).unwrap().is_none());
        g.date = date::add_days(&g.date, VACANCY_DAYS).unwrap();
        let (mut fresh, mut id) = (Vec::new(), 9000);
        g.jobs_day(&mut fresh, &mut id).unwrap();
        assert!(g.coach_of(PALMEIRAS).unwrap().is_some());

        // Despedido: o jogo continua sem clube
        let (mut fresh, mut id) = (Vec::new(), 9000);
        g.change_confidence(-100, &mut fresh, &mut id).unwrap();
        assert!(g.sacked());
        g.advance_day().unwrap();
        assert!(g.jobs_view(None).unwrap().unemployed);

        // Lugar ocupado: um treinador seguro não sai; um à beira do despedimento sim
        let other =
            g.managed_clubs().unwrap().into_iter().find(|&c| c != target && c != PALMEIRAS && g.coach_of(c).unwrap().is_some()).unwrap();
        let old_coach = g.coach_of(other).unwrap().unwrap().0;
        g.world.conn.execute("INSERT OR REPLACE INTO ai_boards (club_id, confidence) VALUES (?, 80)", [other]).unwrap();
        assert!(g.apply_job(other).is_err(), "treinador seguro");
        g.world.conn.execute("INSERT OR REPLACE INTO ai_boards (club_id, confidence) VALUES (?, 10)", [other]).unwrap();
        assert!(g.apply_job(other).is_ok());
        g.date = date::add_days(&g.date, APPLY_DAYS).unwrap();
        let (mut fresh, mut id) = (Vec::new(), 9000);
        g.jobs_day(&mut fresh, &mut id).unwrap();
        let offer = fresh.iter().find(|n| n.title.starts_with("Proposta do")).and_then(|n| n.offer_id).expect("proposta do lugar ocupado");
        g.answer_offer(offer, "accept", None).unwrap();
        assert_eq!(g.club_id, other);
        let still: Option<i32> = g.world.conn.query_row("SELECT club_id FROM people WHERE id = ?", [old_coach], |r| r.get(0)).unwrap();
        assert_eq!(still, None, "o treinador antigo sai");
        assert_eq!(g.coach_of(other).unwrap(), None);

        // Propostas por iniciativa própria: sem clube, ao fim de uns meses aparece uma
        let (mut fresh, mut id) = (Vec::new(), 9000);
        g.change_confidence(-100, &mut fresh, &mut id).unwrap();
        assert!(g.sacked());
        let mut got = false;
        for _ in 0..36 {
            let next = date::add_days(&format!("{}-01", &g.date[0..7]), 40).unwrap();
            g.date = format!("{}-01", &next[0..7]);
            let (mut fresh, mut id) = (Vec::new(), 9000);
            g.unsolicited_offer(&mut fresh, &mut id).unwrap();
            if fresh.iter().any(|n| n.title.starts_with("Proposta do") && n.offer_id.is_some()) {
                got = true;
                break;
            }
        }
        assert!(got, "nenhum clube fez proposta em 3 anos");
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

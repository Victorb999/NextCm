//! Contratos como no CM (ajuste do mercado do treinador): o treinador propõe o contrato e o
//! jogador responde no dia seguinte (aceita, faz uma contraproposta ou rompe); quando aceita,
//! falta a confirmação do treinador, que fecha o negócio. Um jogador com 6 meses ou menos de
//! contrato pode assinar um pré-contrato e chega livre quando o contrato acabar. A proposta é
//! uma linha de `offers` com `kind = 'contract'` (os botões nas mensagens) e os termos ficam
//! em `contract_talks`. Regras em docs/roadmap/3.09c-contratacao-como-no-cm.md.

use rand_chacha::ChaCha8Rng;
use rand_core::{RngCore, SeedableRng};
use rusqlite::{OptionalExtension, params};

use super::contract_extras::ContractExtras;
use super::deals::Facts;
use super::deals::{COOLDOWN_DAYS, ContractReply, Offer, Party, SQUAD_ROLES, TRIES, round_wage};
use super::market::money_text;
use super::{Game, NewsItem, cm_date};
use crate::engine::uniform;
use crate::{Error, Result, date, finance, personality};

/// Contratação sonante: o valor sobre as receitas de uma época do clube, e os adeptos que ganha.
const BIG_SIGNING: f64 = 0.1;
const BIG_SIGNING_FANS: i32 = 3;
/// Dias para o treinador confirmar (ou responder a uma contraproposta) depois da resposta.
const CONFIRM_DAYS: i32 = 7;
/// Contrato que falta para poder assinar um pré-contrato.
pub(super) const PRECONTRACT_DAYS: i64 = 183;
/// Propostas de outros clubes a um livre ou a um jogador em fim de contrato: a probabilidade
/// sobe com o CA (de 0 a 60%), o rival tem reputação até isto acima ou abaixo, e o jogador
/// demora até 5 dias a decidir. Na escolha, cada 1000 de reputação vale 8% do contrato (mais
/// para os ambiciosos).
const RIVAL_CA: (f64, f64) = (90.0, 80.0);
const RIVAL_MAX: f64 = 0.6;
const RIVAL_REP: i32 = 2000;
const REP_WEIGHT: f64 = 0.08;
/// Numa compra, a rival só aparece para quem tem esta reputação mundial ou mais: de 20% das
/// vezes até `RIVAL_MAX` com fama 200.
const STAR_RIVAL: (i32, f64) = (170, 0.2);

/// O salário pode descer até isto do pedido, se o prémio e os extras compensarem.
const WAGE_FLOOR: f64 = 0.75;
/// Além da margem dele, até esta parte abaixo do que pede a proposta conta como "perto": a
/// contraproposta fica a meio caminho e a recusa não conta para ele romper as negociações.
const CLOSE_GAP: f64 = 0.1;
/// Anos de contrato: cada ano longe do que pede custa 4% de salário; ao veterano (30+), cada
/// ano a mais dá segurança e vale 5% a menos (até 15%).
const YEAR_COST: f64 = 0.04;
const VETERAN_YEAR: f64 = 0.05;
const VETERAN_AGE: i32 = 30;

/// O salário pedido × isto pelos anos oferecidos.
fn years_factor(offered: i32, wanted: i32, age: i32) -> f64 {
    if age >= VETERAN_AGE && offered > wanted {
        1.0 - (VETERAN_YEAR * (offered - wanted) as f64).min(0.15)
    } else {
        1.0 + YEAR_COST * (offered - wanted).abs() as f64
    }
}

/// O salário mais baixo que ele pode aceitar, com os anos que mais lhe agradam.
pub(super) fn lowest_wage(wage: i64, wanted: i32, age: i32) -> f64 {
    let years = (1..=5).map(|y| years_factor(y, wanted, age)).fold(f64::MAX, f64::min);
    WAGE_FLOOR * wage as f64 * years
}

/// A função, como o jogador a diz ("espera ser importante").
fn role_label(role: usize) -> &'static str {
    match SQUAD_ROLES.get(role).map(|r| r.0) {
        Some("key") => "indispensável",
        Some("important") => "importante para o time",
        Some("rotation") => "da rotação do elenco",
        Some("backup") => "uma opção para o time principal",
        Some("prospect") => "uma jovem promessa",
        _ => "um jovem com valor",
    }
}

/// Os termos de uma proposta de contrato.
pub(super) struct Talk {
    pub deal: Option<i32>,
    /// A proposta de outro clube que ele está a ponderar: o clube e o salário.
    pub rival: Option<(i32, i64)>,
    pub role: String,
    pub wage: i64,
    pub bonus: i64,
    pub years: i32,
}

impl Game {
    pub(super) fn talk(&self, person: i32) -> Result<Option<Talk>> {
        Ok(self
            .world
            .conn
            .query_row(
                "SELECT deal_id, role, wage, bonus, years, rival, rival_wage FROM contract_talks WHERE person_id = ?",
                [person],
                |r| {
                    let rival: Option<i32> = r.get(5)?;
                    let rival_wage: Option<i64> = r.get(6)?;
                    Ok(Talk {
                        deal: r.get(0)?,
                        rival: rival.zip(rival_wage),
                        role: r.get(1)?,
                        wage: r.get(2)?,
                        bonus: r.get(3)?,
                        years: r.get(4)?,
                    })
                },
            )
            .optional()?)
    }

    /// A proposta de contrato em curso de um jogador (à espera de resposta, aceite ou com
    /// contraproposta).
    pub(super) fn open_contract(&self, person: i32) -> Result<Option<Offer>> {
        Ok(self
            .offers_where(
                "person_id = ?1 AND buyer = ?2 AND kind = 'contract' AND status IN ('pending', 'agreed', 'countered', 'waiting')",
                params![person, self.club_id],
            )?
            .pop())
    }

    /// Os limites da direção para um contrato (salário máximo, folha e orçamento).
    fn check_contract(&self, party: &Party, role: usize, old_wage: i64, wage: i64, bonus: i64) -> Result<()> {
        let board = self.board_view()?;
        let max = self.role_max_wage(role)?;
        if wage > max {
            return Err(Error::Invalid(format!("A sua diretoria autoriza salários até {} por semana nesta função.", money_text(max))));
        }
        let old = if matches!(party, Party::Renewal) { old_wage } else { 0 };
        if board.wage_bill - old + wage > board.wage_budget {
            return Err(Error::Invalid(format!(
                "A folha salarial passaria o limite da diretoria: ficaria em {} por semana, com {} autorizados (hoje {}).",
                money_text(board.wage_bill - old + wage),
                money_text(board.wage_budget),
                money_text(board.wage_bill)
            )));
        }
        let fee = if let Party::Transfer(o) = party { o.deal_terms().budget_cost() } else { 0 };
        self.check_budget(fee + bonus)
    }

    /// Porque o jogador recusa, por princípio, trocar o clube `from` (`None`: livre ou
    /// pré-contrato) pelo do treinador, com a proposta de salário `wage`.
    pub(super) fn move_refusal(&self, person: i32, f: &Facts, from: Option<i32>, wage: i64) -> Result<Option<String>> {
        let name = self.person_name(person)?;
        // As Preferências do CM: nunca vai para um clube que detesta; para um favorito vai mesmo
        // descendo ou saindo da Europa
        match self.world.club_preference(person, self.club_id)? {
            Some(false) => return Ok(Some(format!("{name} não quer jogar no {}.", self.club(self.club_id).name))),
            Some(true) => return Ok(None),
            None => {}
        }
        let Some(club) = from else { return Ok(None) };
        let m = self.transfer_move(person, f, club, self.club_id, wage)?;
        Ok(if personality::move_steps_down(&m) {
            Some(format!("{name} não tem interesse em ir para um clube menor."))
        } else if self.stays_in_europe(person, f, club)? {
            Some(format!("{name} não quer deixar o futebol europeu."))
        } else if self.are_rivals(club, self.club_id)? && !self.joins_rival(person, f)? {
            Some(format!("{name} não quer se transferir para um rival do {}.", self.club(club).short_name))
        } else {
            None
        })
    }

    /// Recusa a proposta mas viria por mais dinheiro: o salário mínimo, até ao dobro do que ganha.
    pub(super) fn lure_wage(&self, person: i32, f: &Facts, from: Option<i32>) -> Result<Option<i64>> {
        for tenths in 11..=20 {
            let wage = (f.wage * tenths + 9) / 10;
            if f.wage > 0 && self.move_refusal(person, f, from, wage)?.is_none() {
                return Ok(Some(wage));
            }
        }
        Ok(None)
    }

    /// Proposta de contrato: função, salário semanal, prémio de assinatura e anos. Os limites
    /// da direção e as recusas de princípio (descer de clube, sair da Europa) são já; a
    /// resposta do jogador chega amanhã.
    pub fn negotiate(
        &mut self,
        person: i32,
        role: &str,
        wage: i64,
        bonus: i64,
        years: i32,
        extras: &ContractExtras,
    ) -> Result<ContractReply> {
        if !(1..=5).contains(&years) {
            return Err(Error::Invalid("Contratos de 1 a 5 anos.".into()));
        }
        let (f, name, party) = self.contract_party(person)?;
        let role_i = Self::role_index(role)?;
        let free = matches!(party, Party::Free(_) | Party::Precontract);
        if let Some(veto) = self.role_veto(person, &f, role_i, matches!(party, Party::Renewal), free)? {
            return Err(Error::Invalid(format!("{veto}.")));
        }
        // A função que lhe oferecem, comparada com a que ele espera ter no plantel (4.0, item 21)
        if let Some(text) = self.role_refusal(person, &f, role_i, &party, wage, &name)? {
            return Err(Error::Invalid(text));
        }
        // Quem quer sair (clube maior, novo desafio), se for ambicioso e pouco leal, nem conversa
        if matches!(party, Party::Renewal) && self.wants_out(person)? && personality::wants_out_refuses(f.ambition, f.loyalty) {
            return Err(Error::Invalid(format!("{name} não quer renovar: quer sair do clube.")));
        }
        if self.open_contract(person)?.is_some_and(|o| o.status == "pending") {
            return Err(Error::Invalid(format!("Você já fez uma proposta a {name}: a resposta chega amanhã.")));
        }
        let (wage, bonus) = (wage.max(0), bonus.max(0));
        self.check_contract(&party, role_i, f.wage, wage, bonus)?;
        let deal = if let Party::Transfer(o) | Party::Free(Some(o)) = &party { Some(o) } else { None };
        // Não desce para um clube muito menor (quanto mais ambicioso, menos aceita descer)
        let refuse = |text: String| ContractReply { accepted: false, over: true, pending: false, wage: 0, bonus: 0, years, text };
        // Emprestado ao treinador: compara com o clube dono, não com aquele onde já joga
        let from = if matches!(party, Party::Transfer(_)) { self.loaned_in_from(person, &f)?.or(f.club) } else { None };
        let why = if matches!(party, Party::Renewal) { None } else { self.move_refusal(person, &f, from, wage)? };
        // Por mais dinheiro viria: diz quanto e o negócio continua de pé
        if why.is_some()
            && let Some(ask) = self.lure_wage(person, &f, from)?
        {
            let text = format!("{name} só aceita ir para um clube menor com um salário bem maior do que ganha hoje.");
            return Ok(ContractReply { accepted: false, over: false, pending: false, wage: ask, bonus, years, text });
        }
        // A recusa desfaz o negócio com o clube dele: fica uma notícia com o motivo
        if let Some(text) = why {
            let deal = if let Party::Transfer(o) | Party::Free(Some(o)) = &party { Some(o.id) } else { None };
            if let Some(id) = deal {
                self.set_status(id, "collapsed", None)?;
            }
            self.post_news(format!("{name} recusa o contrato"), format!("{text} O negócio caiu."), deal);
            self.unsaved = true;
            return Ok(refuse(text));
        }
        // A proposta: uma nova (a anterior, se houver, fica substituída)
        if let Some(old) = self.open_contract(person)? {
            self.set_status(old.id, "withdrawn", None)?;
        }
        // Um livre ou um jogador em fim de contrato pode ter outras propostas: demora mais a decidir
        // Uma estrela que o treinador quer comprar pode ter a proposta de um clube maior (pedido de 8/12)
        let rival = match &party {
            Party::Free(_) | Party::Precontract => self.rival_bid(person, &f, role_i, false)?,
            Party::Transfer(_) => self.rival_bid(person, &f, role_i, true)?,
            Party::Renewal => None,
        };
        let days = match rival {
            Some(_) => 2 + (person.unsigned_abs() + date::parse(&self.date).unwrap_or(0) as u32) % 4,
            None => 1,
        };
        let answer_on = date::add_days(&self.date, days as i32).unwrap_or_default();
        self.world.conn.execute(
            "INSERT INTO offers (kind, person_id, buyer, seller, fee, status, answer_on, created) VALUES ('contract', ?, ?, ?, ?, 'pending', ?, ?)",
            params![person, self.club_id, f.club, deal.map_or(0, |o| o.fee), answer_on, self.date],
        )?;
        let offer = self.world.conn.last_insert_rowid() as i32;
        self.world.conn.execute(
            "INSERT OR REPLACE INTO contract_talks (person_id, offer_id, deal_id, role, wage, bonus, years, precontract, rival, rival_wage)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                person,
                offer,
                deal.map(|o| o.id),
                role,
                wage,
                bonus,
                years,
                matches!(party, Party::Precontract) as i32,
                rival.map(|r| r.0),
                rival.map(|r| r.1)
            ],
        )?;
        self.set_talk_extras(person, extras)?;
        if let Some(o) = deal {
            self.note_action(o.id, "fez uma proposta de contrato");
        }
        self.unsaved = true;
        let text = match rival {
            Some(_) => format!(
                "A proposta foi enviada a {name}, que tem outras propostas e vai pensar: a resposta chega em {}.",
                cm_date(&answer_on)
            ),
            None => format!("A proposta foi enviada a {name}. A resposta chega amanhã nas mensagens."),
        };
        Ok(ContractReply { accepted: false, over: false, pending: true, wage, bonus, years, text })
    }

    /// Recusa a função oferecida? Dois degraus abaixo da que espera (o titular a quem oferecem
    /// "apoio") só com um clube bem maior (a Ambição pesa) ou um salário 50% acima do que ganha.
    pub(super) fn role_refusal(&self, person: i32, f: &Facts, role: usize, party: &Party, wage: i64, name: &str) -> Result<Option<String>> {
        // Queixa-se do papel: só renova com uma função de titular (importante ou indispensável)
        if matches!(party, Party::Renewal)
            && super::squad_moods::lesser_role(SQUAD_ROLES[role].0)
            && self.unhappy_reasons(person)?.iter().any(|r| r == super::unhappy::reason_text("role"))
        {
            return Ok(Some(format!(
                "{name} não aceita a função proposta ({}): acha que merece um papel mais importante no time.",
                role_label(role)
            )));
        }
        let expected = self.expected_role(person, f)?;
        let steps = SQUAD_ROLES[role].2 - SQUAD_ROLES[expected].2;
        let gain = match (party, f.club) {
            (Party::Renewal, _) | (_, None) => 0,
            (_, Some(club)) => self.move_pull(person, self.club_id)? - self.club_pull(club)?,
        };
        let wage_gain = (f.wage > 0 && !f.non_contract()).then(|| wage as f64 / f.wage as f64);
        if personality::accepts_role(steps, f.ambition, gain, wage_gain) {
            return Ok(None);
        }
        Ok(Some(format!("{name} não aceita a função proposta ({}): espera ser {} no elenco.", role_label(role), role_label(expected))))
    }

    /// A proposta de outro clube a um livre ou a um jogador em fim de contrato (fixa pela seed,
    /// pelo jogador e pelo dia): um clube gerido de reputação parecida, com um salário perto do
    /// que ele pede. Numa compra (`transfer`), só para as estrelas e só de um clube maior.
    fn rival_bid(&self, person: i32, f: &Facts, role: usize, transfer: bool) -> Result<Option<(i32, i64)>> {
        let day = date::parse(&self.date).unwrap_or(0) as u64;
        let mut rng = ChaCha8Rng::seed_from_u64((self.seed as u64) ^ (person as u64).wrapping_mul(0x9E37_79B9) ^ (day << 32) ^ 0x0417_A001);
        let chance = if transfer {
            let fame: i32 = self
                .world
                .conn
                .query_row("SELECT COALESCE(world_reputation, 0) FROM players WHERE person_id = ?", [person], |r| r.get(0))
                .unwrap_or(0);
            if fame < STAR_RIVAL.0 {
                0.0
            } else {
                STAR_RIVAL.1 + (RIVAL_MAX - STAR_RIVAL.1) * (fame - STAR_RIVAL.0) as f64 / (200 - STAR_RIVAL.0) as f64
            }
        } else {
            ((f.ca as f64 - RIVAL_CA.0) / RIVAL_CA.1).clamp(0.0, RIVAL_MAX)
        };
        if uniform(&mut rng) >= chance {
            return Ok(None);
        }
        let my_rep = self.club_rep(self.club_id)?;
        // Na compra, a rival tem de ser maior que nós. Sem compra, a faixa é em volta do clube atual
        // do jogador (o Real, no contrato que acaba), e não da nossa reputação; quem não tem clube
        // usa a nossa.
        let centre = match (transfer, f.club) {
            (false, Some(c)) => self.club_rep(c)?,
            _ => my_rep,
        };
        let (lo, hi) = if transfer { (my_rep + 1, my_rep + RIVAL_REP) } else { (centre - RIVAL_REP, centre + RIVAL_REP) };
        let mut clubs = self.rival_clubs(lo, hi)?;
        // Sem nenhum clube nessa faixa, um pouco menor, mas só se o papel do contrato não é titular
        // (quem é titular não desce de clube por causa do salário)
        if clubs.is_empty() && !transfer && f.club.is_some() && role > 1 {
            clubs = self.rival_clubs(centre - RIVAL_REP, centre - 1)?;
        }
        if clubs.is_empty() || f.club.is_some_and(|c| clubs.len() == 1 && clubs[0] == c) {
            return Ok(None);
        }
        let club = clubs[(rng.next_u64() % clubs.len() as u64) as usize];
        if Some(club) == f.club || (transfer && !self.window_open_for(club)?) {
            return Ok(None);
        }
        let d = self.demand(person, f, role, false, !transfer)?;
        Ok(Some((club, round_wage(d.wage as f64 * (0.95 + 0.3 * uniform(&mut rng))))))
    }

    /// Os clubes das divisões geridas com reputação entre `lo` e `hi` (menos o nosso).
    fn rival_clubs(&self, lo: i32, hi: i32) -> Result<Vec<i32>> {
        Ok(self
            .world
            .conn
            .prepare_cached(&format!(
                "SELECT id FROM clubs WHERE division_id IN ({}) AND id <> ? AND COALESCE(reputation, 0) BETWEEN ? AND ? ORDER BY id",
                self.managed_ids()
            ))?
            .query_map(params![self.club_id, lo, hi], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// As respostas dos jogadores às propostas de ontem.
    pub(super) fn contract_replies(&mut self, fresh: &mut Vec<NewsItem>, next_id: &mut i32) -> Result<()> {
        let due = self.offers_where(
            "kind = 'contract' AND buyer = ?1 AND status = 'pending' AND answer_on <= ?2",
            params![self.club_id, self.date],
        )?;
        for o in due {
            let Some(t) = self.talk(o.person)? else {
                self.set_status(o.id, "collapsed", None)?;
                continue;
            };
            let name = self.person_name(o.person)?;
            // Já não dá (o clube vendeu-o a outro, o negócio caiu...): acaba aqui
            let Ok((f, _, party)) = self.contract_party(o.person) else {
                self.set_status(o.id, "collapsed", None)?;
                self.offer_news(
                    fresh,
                    next_id,
                    format!("Negociações com {name}"),
                    format!("As negociações com {name} acabaram: o negócio não é mais possível."),
                    o.id,
                );
                continue;
            };
            // Anunciou a reforma: a renovação faz-o mudar de ideias ou não (4.5)
            if matches!(party, Party::Renewal) && self.retiring(o.person)?.is_some() && !self.stays_on(o.person)? {
                self.set_status(o.id, "collapsed", None)?;
                let body = format!("{name} agradece a proposta, mas está decidido: vai mesmo encerrar a carreira no fim da temporada.");
                self.offer_news(fresh, next_id, format!("{name} mantém a aposentadoria"), body, o.id);
                continue;
            }
            let role_i = Self::role_index(&t.role)?;
            let free = matches!(party, Party::Free(_) | Party::Precontract);
            let renewal = matches!(party, Party::Renewal);
            let d = self.demand(o.person, &f, role_i, renewal, free)?;
            let wanted = d.wage as f64 * years_factor(t.years, d.years, f.age);
            let weeks = 52.0 * t.years as f64;
            // Os prémios e as cláusulas que ele pediu: o que falta, um salário maior compensa (menos
            // a cláusula de venda de um muito ambicioso, que ele não larga)
            let offered = self.talk_extras(o.person)?;
            let (asks, _) = self.extras_demand(o.person, &f, d.wage)?;
            let missing = offered.missing(&asks);
            let hard = offered.hard_missing(&asks, f.ambition);
            // O contrato todo: o salário pode ficar abaixo do pedido (até WAGE_FLOOR) se o prémio de
            // assinatura e o que a proposta dá a mais compensarem (4.0, item 22)
            let extras = offered.worth_above(&asks, f.role, wanted) - offered.missing_cost(&asks, f.role, wanted);
            let ours_total = t.wage as f64 * weeks + t.bonus as f64 + extras * t.years as f64;
            let theirs_total = wanted * weeks + d.bonus as f64;
            // A margem dele (fixa por jogador e temporada): aceita um pouco abaixo do que pede
            let year: u64 = self.date[0..4].parse().unwrap_or(0);
            let roll = uniform(&mut self.deal_rng(o.person, 0x61FE ^ year));
            let give = personality::contract_give(f.ambition, f.loyalty, renewal, t.rival.is_some(), roll);
            let package = t.wage as f64 >= WAGE_FLOOR * wanted && ours_total >= theirs_total * (1.0 - give);
            let enough = package && hard.is_empty();
            let close = ours_total >= theirs_total * (1.0 - give - CLOSE_GAP);
            let deadline = date::add_days(&self.date, CONFIRM_DAYS).unwrap_or_default();
            // Com outra proposta na mão, escolhe a melhor (o contrato todo, pesado pela reputação)
            if let Some((rival, rival_wage)) = t.rival {
                let ours = t.wage as f64 * weeks + t.bonus as f64;
                let theirs = rival_wage as f64 * weeks + d.bonus as f64;
                let diff = (self.club_rep(self.club_id)? - self.club_rep(rival)?) as f64 / 1000.0;
                let weight = REP_WEIGHT * (1.0 + (f.ambition - 10.0).max(0.0) / 10.0);
                if theirs > ours * (1.0 + weight * diff) {
                    self.lost_to_rival(&o, &t, &party, &f, rival, rival_wage, fresh, next_id)?;
                    continue;
                }
            }
            if enough {
                self.set_status(o.id, "agreed", Some(&deadline))?;
                let terms = format!("{} por semana, prêmio de {}, {}", money_text(t.wage), money_text(t.bonus), years_text(t.years));
                if matches!(party, Party::Renewal) {
                    let body =
                        format!("{name} aceitou a sua proposta: {terms}.\n\nConfirme até {} para fechar o negócio.", cm_date(&deadline));
                    self.offer_news(fresh, next_id, format!("{name} aceita o contrato"), body, o.id);
                    continue;
                }
                let club = self.club(self.club_id).short_name;
                let body = format!("{name} está muito satisfeito por ter assinado com o {club} ({terms}).");
                self.push_news(fresh, next_id, "contract", format!("{name} aceita proposta {club}"), body);
                // Já com a proposta: o Confirmar da contratação aparece nesta mensagem também
                if let Some(n) = fresh.last_mut() {
                    n.offer_id = Some(o.id);
                }
                let body = match &party {
                    Party::Transfer(d) => format!(
                        "O negócio de {} pela transferência de {name} {} para {club} já pode ser concluído.\n\nConfirme até {}.",
                        self.terms_text(&d.deal_terms())?,
                        d.seller.map(|s| self.club(s).short_name).unwrap_or_default(),
                        cm_date(&deadline)
                    ),
                    _ => {
                        format!("A contratação de {name} a custo zero já pode ser concluída.\n\nConfirme até {}.", cm_date(&deadline))
                    }
                };
                self.offer_news(fresh, next_id, format!("{club} se prepara para contratar {name}"), body, o.id);
                continue;
            }
            // Uma proposta perto do que ele pede não o irrita
            let tries: i32 =
                self.world.conn.query_row("SELECT tries FROM talks WHERE person_id = ?", [o.person], |r| r.get(0)).optional()?.unwrap_or(0)
                    + i32::from(!close);
            let over = tries >= TRIES;
            let blocked = over.then(|| date::add_days(&self.date, COOLDOWN_DAYS).unwrap_or_default());
            self.world.conn.execute(
                "INSERT OR REPLACE INTO talks (person_id, tries, blocked_until) VALUES (?, ?, ?)",
                params![o.person, if over { 0 } else { tries }, blocked],
            )?;
            if over {
                self.set_status(o.id, "collapsed", None)?;
                if let Some(deal) = t.deal {
                    self.set_status(deal, "collapsed", None)?;
                }
                let body = format!("{name} rompeu as negociações e não volta a falar de contrato nos próximos {COOLDOWN_DAYS} dias.");
                self.offer_news(fresh, next_id, format!("{name} rompe negociações"), body, o.id);
            } else {
                // A contraproposta: quem só não larga a cláusula fica com o dinheiro oferecido; perto
                // do que pede, fica a meio caminho; longe, pede tudo
                let (w, b, y) = if package {
                    (t.wage, t.bonus, t.years)
                } else if close {
                    let bonus = finance::round_money((t.bonus + d.bonus) as f64 / 2.0).max(t.bonus);
                    (round_wage((t.wage as f64 + wanted) / 2.0).max(t.wage), bonus, t.years)
                } else {
                    (round_wage(wanted), d.bonus, d.years)
                };
                self.world
                    .conn
                    .execute("UPDATE contract_talks SET wage = ?, bonus = ?, years = ? WHERE person_id = ?", params![w, b, y, o.person])?;
                self.set_talk_extras(o.person, &offered.with_asks(&asks))?;
                self.set_status(o.id, "countered", Some(&deadline))?;
                let demands = if package && !hard.is_empty() {
                    format!(" O dinheiro está bom, mas ele não abre mão de: {}.", hard.join(", "))
                } else if missing.is_empty() {
                    String::new()
                } else {
                    format!(" Pede também: {}.", missing.join(", "))
                };
                let lead = if package {
                    "está perto de um acordo:"
                } else if close {
                    "está perto de um acordo e propõe um meio-termo:"
                } else {
                    "recusou a proposta e pede"
                };
                let body = format!(
                    "{name} {lead} {} por semana, um prêmio de {} e {} de contrato.{demands}\n\nResponda até {}.",
                    money_text(w),
                    money_text(b),
                    years_text(y),
                    cm_date(&deadline)
                );
                self.offer_news(fresh, next_id, format!("Contraproposta de {name}"), body, o.id);
            }
        }
        Ok(())
    }

    /// O jogador escolheu a proposta do outro clube: um livre assina já por ele; um jogador em
    /// fim de contrato não volta a falar connosco até lá.
    #[allow(clippy::too_many_arguments)]
    fn lost_to_rival(
        &mut self,
        o: &Offer,
        t: &Talk,
        party: &Party,
        f: &Facts,
        rival: i32,
        rival_wage: i64,
        fresh: &mut Vec<NewsItem>,
        next_id: &mut i32,
    ) -> Result<()> {
        let name = self.person_name(o.person)?;
        let club = self.club(rival).short_name;
        self.set_status(o.id, "collapsed", None)?;
        if let Some(deal) = t.deal {
            self.set_status(deal, "collapsed", None)?;
        }
        self.world.conn.execute("DELETE FROM contract_talks WHERE person_id = ?", [o.person])?;
        let body = if matches!(party, Party::Precontract) {
            let until = f.expires.clone().unwrap_or_else(|| self.date.clone());
            self.world
                .conn
                .execute("INSERT OR REPLACE INTO talks (person_id, tries, blocked_until) VALUES (?, 0, ?)", params![o.person, until])?;
            format!("{name} preferiu a proposta do {club} e não vai assinar conosco.")
        } else if let Party::Transfer(deal) = party {
            // O clube dele vende-o à rival pelo mesmo valor
            let kind = self.kind_of(rival)?;
            self.execute_move(o.person, deal.seller, Some(rival), deal.fee, rival_wage, t.years, "transfer", kind)?;
            let seller = deal.seller.map(|s| self.club(s).short_name).unwrap_or_default();
            format!(
                "{name} preferiu a proposta do {club} ({} por semana). O {seller} o vendeu para eles por {}.",
                money_text(rival_wage),
                money_text(deal.fee)
            )
        } else {
            let kind = self.kind_of(rival)?;
            self.execute_move(o.person, None, Some(rival), 0, rival_wage, t.years, "free", kind)?;
            format!("{name} preferiu a proposta do {club} ({} por semana) e assinou com eles.", money_text(rival_wage))
        };
        self.offer_news(fresh, next_id, format!("{name} escolhe o {club}"), body, o.id);
        Ok(())
    }

    /// Botões de uma proposta de contrato: confirmar, aceitar a contraproposta ou desistir.
    pub(super) fn answer_contract(&mut self, o: &Offer, key: &str) -> Result<()> {
        match (o.status.as_str(), key) {
            ("agreed" | "countered", "confirm" | "accept") => {
                // O que o treinador confirmou, pelo tipo de contrato (antes de o fechar)
                let what = match self.contract_party(o.person).map(|p| p.2) {
                    Ok(Party::Renewal) => "confirmou a renovação",
                    Ok(Party::Precontract) => "confirmou o pré-contrato",
                    Ok(Party::Free(_)) => "confirmou a contratação",
                    _ => "confirmou a transferência",
                };
                self.finalize_contract(o)?;
                // À espera da janela, a notícia do acordo já diz tudo
                if self.offer(o.id)?.status != "waiting" {
                    self.note_action(o.id, if key == "confirm" { what } else { "aceitou a contraproposta" });
                }
            }
            ("pending" | "agreed" | "countered", "withdraw") => {
                self.set_status(o.id, "withdrawn", None)?;
                self.world.conn.execute("DELETE FROM contract_talks WHERE person_id = ?", [o.person])?;
                self.note_action(o.id, "desistiu do negócio");
            }
            _ => return Err(Error::Invalid("Essa proposta não aceita mais essa resposta.".into())),
        }
        self.unsaved = true;
        Ok(())
    }

    /// Fecha o contrato com os termos acordados: renovação, transferência, livre ou pré-contrato.
    fn finalize_contract(&mut self, o: &Offer) -> Result<()> {
        let t = self.talk(o.person)?.ok_or_else(|| Error::Invalid("Não há contrato para fechar.".into()))?;
        let (f, name, party) = self.contract_party(o.person)?;
        // Os termos que o jogador aceitou já passaram pela diretoria quando foram propostos: até
        // ao prazo valem, mesmo que a temporada nova tenha baixado a folha ou o salário máximo
        // (só o dinheiro da transferência e do prémio volta a contar). A contraproposta dele é nova.
        if o.status == "agreed" {
            let fee = if let Party::Transfer(d) = &party { d.deal_terms().budget_cost() } else { 0 };
            self.check_budget(fee + t.bonus)?;
        } else {
            self.check_contract(&party, Self::role_index(&t.role)?, f.wage, t.wage, t.bonus)?;
        }
        let fee = if let Party::Transfer(d) = &party { d.deal_terms().budget_cost() } else { 0 };
        let kind = self.kind_of(self.club_id)?;
        // A renovação conta os anos a partir de hoje (somar ao contrato atual empilhava anos)
        let from_expiry = matches!(party, Party::Precontract);
        let until = self.contract_end(&f, from_expiry, t.years)?;
        match &party {
            Party::Renewal => {
                self.world
                    .conn
                    .execute("UPDATE people SET contract_expires = ?, wage = ? WHERE id = ?", params![until, t.wage, o.person])?;
                // A data da renovação (o salário acabado de acertar não é motivo de queixa)
                self.world
                    .conn
                    .execute("INSERT INTO player_log (person_id, kind, date) VALUES (?, 'renewed', ?)", params![o.person, self.date])?;
                // Assinou: as queixas do contrato e do salário acabam já, não na segunda-feira
                self.remove_unhappy(o.person, "contract")?;
                self.remove_unhappy(o.person, "paid")?;
                let postponed = self.retiring(o.person)?.is_some();
                self.cancel_retirement(o.person)?;
                self.post_news(
                    format!("{name} renovou"),
                    format!(
                        "{name} renovou até {} por {} por semana.{}",
                        cm_date(&until),
                        money_text(t.wage),
                        if postponed { " Adiou a aposentadoria: continua jogando." } else { "" }
                    ),
                    None,
                );
                self.set_status(o.id, "done", None)?;
            }
            Party::Precontract => {
                // Fica assinado: chega livre no dia a seguir ao fim do contrato atual
                let starts = f.expires.as_deref().and_then(|e| date::add_days(e, 1)).unwrap_or_else(|| self.date.clone());
                self.world.conn.execute("UPDATE offers SET status = 'signed', answer_on = ? WHERE id = ?", params![starts, o.id])?;
                self.world.conn.execute("UPDATE contract_talks SET ends = ? WHERE person_id = ?", params![until, o.person])?;
                let body = format!(
                    "{name} assinou um pré-contrato até {} ({} por semana). Chega a custo zero a {}, quando acabar o contrato atual.",
                    cm_date(&until),
                    money_text(t.wage),
                    cm_date(&starts)
                );
                self.post_news(format!("Pré-contrato com {name}"), body, Some(o.id));
            }
            Party::Transfer(deal) | Party::Free(Some(deal)) => {
                // Janela fechada: o contrato fica assinado e a mudança espera pela janela
                if deal.seller.is_some() && !self.window_open_for(self.club_id)? {
                    let opens = super::market::next_window(kind, &self.date);
                    let keep = date::add_days(&opens, 30).unwrap_or_default();
                    self.world.conn.execute("UPDATE offers SET status = 'waiting', answer_on = ? WHERE id = ?", params![opens, o.id])?;
                    self.world.conn.execute("UPDATE offers SET answer_on = ? WHERE id = ?", params![keep, deal.id])?;
                    let club = self.club(self.club_id).short_name;
                    let seller = deal.seller.map(|s| self.club(s).short_name).unwrap_or_default();
                    let terms = self.terms_text(&deal.deal_terms())?;
                    self.post_news(
                        format!("{name} acerta com o {club}"),
                        format!(
                            "{club} e {seller} fecharam a transferência de {name} ({terms}), e o jogador já assinou contrato até {} ({} por semana).

                             Como a janela de transferências está fechada, {name} continua no {seller} e só se apresenta ao {club} em {}, quando ela abrir.",
                            cm_date(&until),
                            money_text(t.wage),
                            cm_date(&opens)
                        ),
                        Some(o.id),
                    );
                    self.unsaved = true;
                    return Ok(());
                }
                let move_kind = if deal.seller.is_some() { "transfer" } else { "free" };
                self.execute_move(o.person, deal.seller, Some(self.club_id), deal.fee, t.wage, t.years, move_kind, kind)?;
                if let Some(seller) = deal.seller {
                    self.settle_terms(o.person, self.club_id, seller, &deal.deal_terms())?;
                    // O jogador da troca vai para o outro clube com o contrato que tem
                    if let Some(x) = deal.exchange
                        && let Some(xf) = self.facts(x)?.filter(|xf| xf.club == Some(self.club_id))
                    {
                        let years = super::market::contract_years(xf.age, &mut self.deal_rng(x, 0x7E0C));
                        if let Some(upset) = self.idol_sold(x, Some(seller))? {
                            let left = self.person_name(x)?;
                            let body = format!("{left} foi para o {} na troca. {upset}", self.club(seller).short_name);
                            self.post_news(format!("{left} sai na troca"), body, None);
                        }
                        self.execute_move(x, Some(self.club_id), Some(seller), 0, xf.wage, years, "transfer", kind)?;
                    }
                }
                // Um emprestado comprado (opção de compra) deixa de ser emprestado
                self.world.conn.execute("DELETE FROM loans WHERE person_id = ?", [o.person])?;
                self.set_status(deal.id, "done", None)?;
                self.set_status(o.id, "done", None)?;
                self.signing_news(o.person, &name, deal.seller, deal.fee, &self.terms_text(&deal.deal_terms())?, &until, t.wage)?;
                self.squad_changed()?;
            }
            Party::Free(None) => {
                // Sem contrato num clube: sai dele a custo zero
                self.execute_move(o.person, f.club, Some(self.club_id), 0, t.wage, t.years, "free", kind)?;
                self.set_status(o.id, "done", None)?;
                self.signing_news(o.person, &name, None, 0, "", &until, t.wage)?;
                self.squad_changed()?;
            }
        }
        self.book(self.club_id, "bonuses", t.bonus)?;
        self.spend_budget(fee + t.bonus)?;
        self.world.conn.execute("DELETE FROM talks WHERE person_id = ?", [o.person])?;
        self.world.conn.execute("INSERT OR REPLACE INTO squad_roles (person_id, role) VALUES (?, ?)", params![o.person, t.role])?;
        // Com função de titular, a queixa do papel acaba já (como no Definir Função)
        if !super::squad_moods::lesser_role(&t.role) {
            self.remove_unhappy(o.person, "role")?;
        }
        if !matches!(party, Party::Precontract) {
            self.sign_extras(o.person)?;
            self.world.conn.execute("DELETE FROM contract_talks WHERE person_id = ?", [o.person])?;
        }
        // Assinou: a vontade de sair fica para trás
        for reason in ["contract", "bigger", "challenge", "blocked", "future"] {
            self.remove_unhappy(o.person, reason)?;
        }
        Ok(())
    }

    /// "<clube> firma acordo com X" e, numa contratação sonante (o valor passa uma décima das
    /// receitas de uma época), "Adeptos festejam contratação de X" e os adeptos mais contentes.
    #[allow(clippy::too_many_arguments)]
    fn signing_news(&mut self, person: i32, name: &str, seller: Option<i32>, fee: i64, terms: &str, until: &str, wage: i64) -> Result<()> {
        let club = self.club(self.club_id).short_name;
        let position: String =
            self.world.get_person(person).ok().and_then(|p| p.player.map(|pl| pl.position_long)).unwrap_or_default().to_lowercase();
        let what = if position.is_empty() { name.to_string() } else { format!("{name}, {position}") };
        let body = match seller {
            Some(s) => format!(
                "{club} acertou a contratação de {what} {}, numa operação de {terms}.\n\nAssinou até {} ({} por semana).",
                self.club(s).short_name,
                cm_date(until),
                money_text(wage)
            ),
            None => format!(
                "{club} acertou a contratação de {what} a custo zero.\n\nAssinou até {} ({} por semana).",
                cm_date(until),
                money_text(wage)
            ),
        };
        self.post_news(format!("{club} firma acordo com {name}"), body, None);
        // A contratação mais cara da história do clube (no jogo)
        if let Some(before) = self.beats_club_record(person, fee, true)? {
            let body = format!(
                "A contratação de {name} por {} é a mais cara da história do {club}{}.",
                money_text(fee),
                super::deals::record_before(before)
            );
            self.post_news_as("press", format!("{club}: novo recorde do clube"), body);
        }
        let big = fee > 0 && fee as f64 >= BIG_SIGNING * self.club_base(self.club_id)?;
        self.fans_on_signing(person, if big { BIG_SIGNING_FANS } else { 0 })?;
        if big {
            let manager: String = self.world.conn.query_row(
                "SELECT COALESCE(second_name, display_name) FROM people WHERE id = ?",
                [self.manager_id],
                |r| r.get(0),
            )?;
            let body = format!(
                "Os torcedores do {club} se reuniram em frente ao estádio depois que o treinador {manager} confirmou a contratação de {name}.\n\nUm representante da torcida destacou a importância de contratações de peso, vistas como um sinal da ambição do clube."
            );
            self.post_news_as("press", format!("Torcedores festejam contratação de {name}"), body);
        }
        Ok(())
    }

    /// Os negócios fechados com a janela fechada cujo dia chegou: a transferência consuma-se.
    pub(super) fn waiting_deals_due(&mut self, fresh: &mut Vec<NewsItem>, next_id: &mut i32) -> Result<()> {
        let due = self.offers_where(
            "kind = 'contract' AND buyer = ?1 AND status = 'waiting' AND answer_on <= ?2",
            params![self.club_id, self.date],
        )?;
        for o in due {
            self.set_status(o.id, "agreed", None)?;
            let name = self.person_name(o.person)?;
            if let Err(e) = self.finalize_contract(&o) {
                self.set_status(o.id, "collapsed", None)?;
                let body = format!("A transferência de {name} não foi concluída: {e}");
                self.offer_news(fresh, next_id, format!("Negócio por {name} caiu"), body, o.id);
            } else if self.offer(o.id)?.status == "done" {
                let body =
                    format!("A janela de transferências abriu e a transferência de {name} foi concluída: ele já está no seu elenco.");
                self.offer_news(fresh, next_id, format!("{name} chega ao clube"), body, o.id);
            }
        }
        Ok(())
    }

    /// Os pré-contratos cujo dia chegou: o jogador muda-se, livre, para o clube do treinador.
    pub(super) fn precontracts_due(&mut self, fresh: &mut Vec<NewsItem>, next_id: &mut i32) -> Result<()> {
        let due = self
            .offers_where("kind = 'contract' AND buyer = ?1 AND status = 'signed' AND answer_on <= ?2", params![self.club_id, self.date])?;
        for o in due {
            let Some(t) = self.talk(o.person)? else { continue };
            let from: Option<i32> = self.world.conn.query_row("SELECT club_id FROM people WHERE id = ?", [o.person], |r| r.get(0))?;
            let kind = self.kind_of(self.club_id)?;
            self.execute_move(o.person, from, Some(self.club_id), 0, t.wage, t.years, "free", kind)?;
            self.sign_extras(o.person)?;
            // O fim do contrato combinado no pré-contrato
            let until: Option<String> =
                self.world.conn.query_row("SELECT ends FROM contract_talks WHERE person_id = ?", [o.person], |r| r.get(0))?;
            if let Some(u) = until {
                self.world.conn.execute("UPDATE people SET contract_expires = ? WHERE id = ?", params![u, o.person])?;
            }
            self.set_status(o.id, "done", None)?;
            self.world.conn.execute("DELETE FROM contract_talks WHERE person_id = ?", [o.person])?;
            self.fans_on_signing(o.person, 0)?;
            let name = self.person_name(o.person)?;
            let body = format!("{name} chegou ao clube: o pré-contrato assinado entrou em vigor.");
            self.offer_news(fresh, next_id, format!("{name} chega ao clube"), body, o.id);
            self.squad_changed()?;
        }
        Ok(())
    }

    /// Jogadores com pré-contrato assinado com o treinador (o clube dele não os renova).
    pub(super) fn precontracted(&self) -> Result<Vec<i32>> {
        Ok(self
            .world
            .conn
            .prepare_cached("SELECT person_id FROM offers WHERE kind = 'contract' AND status = 'signed'")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// O clube do treinador com quem o jogador assinou um pré-contrato (ainda por chegar).
    pub(super) fn signed_precontract(&self, person: i32) -> Result<Option<i32>> {
        Ok(self
            .world
            .conn
            .query_row("SELECT buyer FROM offers WHERE kind = 'contract' AND status = 'signed' AND person_id = ?", [person], |r| r.get(0))
            .optional()?)
    }
}

/// "1 ano", "5 anos".
fn years_text(y: i32) -> String {
    if y == 1 { "1 ano".into() } else { format!("{y} anos") }
}

#[cfg(test)]
mod tests {
    use super::super::Game;

    /// Sem compra, o rival sai em volta da reputação do clube do jogador (não da nossa): um clube
    /// da nossa reputação, mas longe da dele, nunca aparece.
    #[test]
    fn rival_clubs_follow_the_players_club() {
        let Some(path) = crate::World::locate(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = crate::TempDir::new(format!("nextcm-rival-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let new = crate::NewGame {
            save_name: "Rival".into(),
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
        // Três clubes das nossas divisões: o do jogador (9000), um perto dele (9500) e um longe (1000)
        let ids: Vec<i32> = g
            .world
            .conn
            .prepare("SELECT id FROM clubs WHERE division_id = (SELECT division_id FROM clubs WHERE id = 7568) AND id <> 7568 ORDER BY id LIMIT 3")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let (own, near, far) = (ids[0], ids[1], ids[2]);
        g.world.conn.execute("UPDATE clubs SET reputation = 9000 WHERE id = ?", [own]).unwrap();
        g.world.conn.execute("UPDATE clubs SET reputation = 9500 WHERE id = ?", [near]).unwrap();
        g.world.conn.execute("UPDATE clubs SET reputation = 1000 WHERE id = ?", [far]).unwrap();
        g.world.conn.execute("UPDATE clubs SET reputation = 1000 WHERE id = ?", [7568]).unwrap();
        // Craque (CA 200: a chance de rival é a máxima), no clube `own`
        let person: i32 =
            g.world.conn.query_row("SELECT id FROM people WHERE club_id = ? AND is_player = 1 LIMIT 1", [own], |r| r.get(0)).unwrap();
        g.world.conn.execute("UPDATE players SET current_ability = 200 WHERE person_id = ?", [person]).unwrap();
        let f = g.facts(person).unwrap().unwrap();
        let start = g.date.clone();
        let mut seen = 0;
        for d in 0..80 {
            g.date = crate::date::add_days(&start, d).unwrap_or_default();
            if let Some((club, _)) = g.rival_bid(person, &f, 2, false).unwrap() {
                seen += 1;
                let rep = g.club_rep(club).unwrap();
                assert!((9000 - 2000..=9000 + 2000).contains(&rep), "rival {club} com reputação {rep}, fora da faixa do clube do jogador");
                assert_ne!(club, far, "o clube longe não entra");
            }
        }
        assert!(seen > 0, "nenhum rival em 80 dias: o teste não exercitou nada");
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// O contrato que o jogador aceitou vale até ao prazo, mesmo que a direção baixe a folha e o
    /// salário máximo (a temporada nova); a contraproposta dele volta a passar pelos limites.
    #[test]
    fn agreed_contract_survives_a_lower_wage_cap() {
        let Some(path) = crate::World::locate(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = crate::TempDir::new(format!("nextcm-acordado-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let new = crate::NewGame {
            save_name: "Acordado".into(),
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
        let squad: Vec<i32> = g
            .world
            .conn
            .prepare(
                "SELECT id FROM people WHERE club_id = 7568 AND is_player = 1 AND contract_expires IS NOT NULL
                 AND id NOT IN (SELECT person_id FROM loans) ORDER BY wage DESC",
            )
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let mut proposed = Vec::new();
        for &id in &squad {
            let t = g.contract_terms(id, None).unwrap();
            if g.negotiate(id, &t.role, t.wage, 0, 2, &Default::default()).is_ok() && g.open_contract(id).unwrap().is_some() {
                proposed.push((id, t.wage));
            }
            if proposed.len() == 2 {
                break;
            }
        }
        assert_eq!(proposed.len(), 2, "duas renovações propostas");
        let deadline = crate::date::add_days(&g.date, 7).unwrap();
        let (agreed, countered) = (proposed[0], proposed[1]);
        let o = g.open_contract(agreed.0).unwrap().unwrap();
        g.set_status(o.id, "agreed", Some(&deadline)).unwrap();
        let o2 = g.open_contract(countered.0).unwrap().unwrap();
        g.set_status(o2.id, "countered", Some(&deadline)).unwrap();
        // A temporada vira: a direção baixa tudo
        g.world.conn.execute("UPDATE board SET wage_budget = 0, max_wage = 1000 WHERE id = 1", []).unwrap();
        let o = g.open_contract(agreed.0).unwrap().unwrap();
        g.answer_contract(&o, "confirm").expect("o acordo vale");
        let wage: i64 = g.world.conn.query_row("SELECT wage FROM people WHERE id = ?", [agreed.0], |r| r.get(0)).unwrap();
        assert_eq!(wage, agreed.1);
        let o2 = g.open_contract(countered.0).unwrap().unwrap();
        let err = g.answer_contract(&o2, "accept").unwrap_err().to_string();
        assert!(err.contains("diretoria"), "{err}");
        // Pelos valores, a direção só veta as funções de jovem; nas outras o treinador oferece o teto
        g.world.conn.execute("UPDATE board SET wage_budget = 1000000000, max_wage = 1000 WHERE id = 1", []).unwrap();
        let young = squad
            .iter()
            .copied()
            .find(|&id| {
                id != agreed.0 && id != countered.0 && g.facts(id).unwrap().unwrap().age <= 21 && g.contract_terms(id, None).is_ok()
            })
            .expect("um jovem no elenco");
        let t = g.contract_terms(young, Some("key")).unwrap();
        assert!(t.wage > t.max_wage, "pede mais do que o teto: {} {}", t.wage, t.max_wage);
        for r in &t.roles {
            assert_eq!(r.allowed, !r.youth, "{}: {:?}", r.key, r.veto);
        }
        assert!(g.negotiate(young, "key", t.max_wage + 1, 0, 2, &Default::default()).is_err(), "acima do teto não passa");
        assert!(g.negotiate(young, "key", t.max_wage, 0, 2, &Default::default()).unwrap().pending, "o teto segue para o jogador");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

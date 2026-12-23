//! Motivos de insatisfação ligados à imprensa e aos rumores (marco 4.9), dos prints do editor
//! do CM: o rumor de um substituto (com a mensagem para desmentir ou confirmar, uma proposta
//! `kind = 'worry'`), a contratação de outro para a posição, a confiança perdida no treinador,
//! a falta de apoio, o que um colega disse, a saída impedida, a venda de um colega e a de um
//! jovem promissor; e o jogador que diz que a imprensa interpretou mal o desabafo dele. As
//! marcas (desmentiu, "não está à venda", atacado pela imprensa, defendido) ficam em
//! `player_log`. Regras em docs/roadmap/4.9-imprensa-e-reputacao.md.

use rusqlite::{OptionalExtension, params};

use super::deals::{Offer, OfferAction, OfferView, action};
use super::season::age_on;
use super::{Game, NewsItem, cm_date};
use crate::engine::{match_rng, uniform};
use crate::{Error, Result, date};

/// Dias para responder ao jogador preocupado com o rumor.
const WORRY_DAYS: i32 = 7;
/// Desmentiu o substituto e contratou alguém da posição dentro de tantos dias: perde a confiança.
const DENIED_DAYS: i32 = 90;
/// Disse "não está à venda" e pôs na lista dentro de tantos dias: perde a confiança.
const NOT_FOR_SALE_DAYS: i32 = 60;
/// Atacado pela imprensa: sem coletiva até lá, esquece-se.
const ATTACKED_DAYS: i32 = 21;
/// Reputação acima do titular de um substituto inventado pelos jornais.
const RUMOUR_REP_GAP: i32 = 25;
/// Lealdade de quem sente a venda de um dos 3 de mais reputação do elenco.
const LOYAL: i32 = 14;
/// Ambição dos titulares que se desiludem com a venda do jovem de maior potencial.
const AMBITIOUS: i32 = 14;
/// Idade máxima do jovem promissor vendido.
const YOUNGSTER_AGE: i32 = 21;
/// Os desabafos que acabam em "a imprensa interpretou mal", uma semana depois.
const MISREAD_CHANCE: f64 = 1.0 / 3.0;
const MISREAD_AFTER: i32 = 7;

/// A linha (0 goleiro, 1 defesa, 2 meio, 3 ataque), como `market::role_of`, sobre `players pl`.
pub(super) fn role_sql() -> String {
    let def = "MAX(COALESCE(pl.pos_sweeper, 1), COALESCE(pl.pos_defender, 1), COALESCE(pl.pos_wing_back, 1))";
    let mid = "MAX(COALESCE(pl.pos_defensive_midfielder, 1), COALESCE(pl.pos_midfielder, 1), COALESCE(pl.pos_attacking_midfielder, 1))";
    let att = "COALESCE(pl.pos_attacker, 1)";
    format!(
        "CASE WHEN COALESCE(pl.pos_goalkeeper, 1) >= 15 THEN 0 WHEN {att} > {mid} AND {att} > {def} THEN 3 WHEN {def} > {mid} THEN 1 ELSE 2 END"
    )
}

/// Um jogador para as contas: id, linha, CA, reputação.
#[derive(Clone, Copy)]
pub(super) struct Starter {
    pub(super) id: i32,
    pub(super) role: i32,
    ca: i32,
    pub(super) rep: i32,
}

/// "A, B e C".
fn names_text(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        list => format!("{} e {}", list[..list.len() - 1].join(", "), list[list.len() - 1]),
    }
}

/// Contrataram alguém melhor para a posição: 40%, metade com profissionalismo ou calma (15+),
/// 1,5 vezes com pouco (8 ou menos), 0,7 com determinação ou adaptabilidade (15+); no máximo 90%.
pub(super) fn signed_chance(professionalism: i32, temperament: i32, determination: i32, adaptability: i32) -> f64 {
    let f = |v: i32, low: f64, high: f64| {
        if v >= 15 {
            high
        } else if v <= 8 {
            low
        } else {
            1.0
        }
    };
    (0.4 * f(professionalism, 1.5, 0.5) * f(temperament, 1.5, 0.5) * f(determination, 1.0, 0.7) * f(adaptability, 1.0, 0.7)).min(0.9)
}

impl Game {
    /// Linha, CA e reputação de um jogador.
    fn starter_of(&self, person: i32) -> Result<Option<Starter>> {
        Ok(self
            .world
            .conn
            .query_row(
                &format!(
                    "SELECT pl.person_id, {}, COALESCE(pl.current_ability, 1), COALESCE(pl.current_reputation, 0) FROM players pl
                     WHERE pl.person_id = ?",
                    role_sql()
                ),
                [person],
                |r| Ok(Starter { id: r.get(0)?, role: r.get(1)?, ca: r.get(2)?, rep: r.get(3)? }),
            )
            .optional()?)
    }

    /// As posições (com lado) em que um jogador joga bem: "DC", "MAE", "GR"...
    fn spots_of(&self, person: i32) -> Result<Vec<String>> {
        let pos: [Option<i32>; 12] = self
            .world
            .conn
            .prepare_cached(
                "SELECT pos_goalkeeper, pos_sweeper, pos_defender, pos_defensive_midfielder, pos_midfielder, pos_attacking_midfielder,
                    pos_attacker, pos_wing_back, pos_right_side, pos_left_side, pos_central, pos_free_role
             FROM players WHERE person_id = ?",
            )?
            .query_row([person], |r| {
                let mut pos = [None; 12];
                for (i, slot) in pos.iter_mut().enumerate() {
                    *slot = r.get(i)?;
                }
                Ok(pos)
            })
            .optional()?
            .unwrap_or([None; 12]);
        Ok(crate::search::position_tags(&pos).into_iter().map(|t| t.code).collect())
    }

    /// A chance de o titular ficar chateado com um contratado da posição dele (`signed_chance`).
    fn signed_chance_of(&self, person: i32) -> Result<f64> {
        let (pro, tem, det, ada): (i32, i32, i32, i32) = self.world.conn.query_row(
            "SELECT COALESCE(professionalism, 10), COALESCE(temperament, 10), COALESCE(determination, 10), COALESCE(adaptability, 10)
             FROM people WHERE id = ?",
            [person],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        Ok(signed_chance(pro, tem, det, ada))
    }

    /// O onze do elenco do treinador.
    pub(super) fn starters(&self) -> Result<Vec<Starter>> {
        self.starters_of(self.club_id)
    }

    /// O onze de um clube: o melhor goleiro e os 10 melhores da linha, pelo CA.
    pub(super) fn starters_of(&self, club: i32) -> Result<Vec<Starter>> {
        let all: Vec<Starter> = self
            .world
            .conn
            .prepare_cached(&format!(
                "SELECT p.id, {}, COALESCE(pl.current_ability, 1), COALESCE(pl.current_reputation, 0)
                 FROM people p JOIN players pl ON pl.person_id = p.id
                 WHERE p.club_id = ? AND p.is_player = 1 AND p.id NOT IN (SELECT person_id FROM ghosts)
                 ORDER BY pl.current_ability DESC, p.id",
                role_sql()
            ))?
            .query_map([club], |r| Ok(Starter { id: r.get(0)?, role: r.get(1)?, ca: r.get(2)?, rep: r.get(3)? }))?
            .collect::<rusqlite::Result<_>>()?;
        let keeper = all.iter().find(|s| s.role == 0).copied();
        Ok(keeper.into_iter().chain(all.into_iter().filter(|s| s.role != 0).take(10)).collect())
    }

    /// O titular que a chegada de `target` ameaça: o melhor da linha dele com menos CA ou
    /// reputação.
    pub(super) fn threatened_starter(&self, target: i32) -> Result<Option<i32>> {
        let Some(t) = self.starter_of(target)? else { return Ok(None) };
        Ok(self.starters()?.into_iter().find(|s| s.id != target && s.role == t.role && (s.ca < t.ca || s.rep < t.rep)).map(|s| s.id))
    }

    /// Um substituto inventado pelos jornais para o titular `s`: da mesma linha, de um clube
    /// gerido, com um pouco mais de reputação.
    pub(super) fn rumoured_replacement(&self, s: &Starter, pick: u32) -> Result<Option<i32>> {
        let ids: Vec<i32> = self
            .world
            .conn
            .prepare_cached(&format!(
                "SELECT p.id FROM people p JOIN players pl ON pl.person_id = p.id JOIN clubs c ON c.id = p.club_id
                 WHERE c.division_id IN ({}) AND p.club_id <> ? AND p.is_player = 1
                   AND COALESCE(pl.current_reputation, 0) BETWEEN ? AND ? AND {} = ?
                   AND p.id NOT IN (SELECT person_id FROM ghosts) ORDER BY p.id LIMIT 200",
                self.managed_ids(),
                role_sql()
            ))?
            .query_map(params![self.club_id, s.rep + 1, s.rep + RUMOUR_REP_GAP, s.role], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok((!ids.is_empty()).then(|| ids[pick as usize % ids.len()]))
    }

    /// Saiu nos jornais que o clube vai contratar `target`: o titular fica preocupado e manda
    /// a mensagem para o treinador desmentir ou confirmar.
    pub(super) fn replacement_worry(&self, target: i32, starter: i32, fresh: &mut Vec<NewsItem>, next_id: &mut i32) -> Result<()> {
        let open: bool = self
            .world
            .conn
            .query_row("SELECT 1 FROM offers WHERE kind = 'worry' AND person_id = ? AND status = 'asked'", [starter], |_| Ok(()))
            .optional()?
            .is_some();
        let (target_name, name) = (self.person_name(target)?, self.person_name(starter)?);
        if open || !self.add_unhappy_with(starter, "replacement", Some(&target_name))? {
            return Ok(());
        }
        let until = date::add_days(&self.date, WORRY_DAYS).unwrap_or_default();
        // asked = o jogador do rumor
        self.world.conn.execute(
            "INSERT INTO offers (kind, person_id, buyer, seller, fee, asked, status, answer_on, created) VALUES ('worry', ?, ?, ?, 0, ?, 'asked', ?, ?)",
            params![starter, self.club_id, self.club_id, target, until, self.date],
        )?;
        let offer = self.world.conn.last_insert_rowid() as i32;
        let team = self.club(self.club_id).short_name;
        let mut n = self.news_item(
            *next_id,
            "deal",
            format!("{name} preocupado com os rumores"),
            format!(
                "Os jornais dizem que o {team} vai contratar {target_name}, e {name} tem medo de perder o lugar. Ele quer saber \
                 se é verdade: desminta ou confirme até {}.",
                cm_date(&until)
            ),
        );
        n.offer_id = Some(offer);
        fresh.push(n);
        *next_id += 1;
        Ok(())
    }

    /// O texto e os botões da mensagem do preocupado.
    pub(super) fn worry_view(&self, o: &Offer, name: &str, until: &str) -> Result<(String, Vec<OfferAction>)> {
        let target = match o.asked {
            Some(t) => self.person_name(t as i32)?,
            None => String::new(),
        };
        Ok(match o.status.as_str() {
            "asked" => (
                format!(
                    "Os jornais dizem que o clube vai contratar {target}. {name} quer saber se vai perder o lugar. Responda até {until}."
                ),
                vec![action("nocomment", "Sem Comentários"), action("deny", "Desmentir"), action("confirm", "Confirmar")],
            ),
            "denied" => (format!("Desmentiu o interesse em {target}: {name} ficou mais tranquilo."), Vec::new()),
            "confirmed" => (format!("Confirmou o interesse em {target}: {name} continua preocupado."), Vec::new()),
            "nocomment" => (format!("Não comentou o interesse em {target}: {name} continua preocupado."), Vec::new()),
            _ => (format!("Não respondeu a {name} sobre os rumores de {target}."), Vec::new()),
        })
    }

    /// Desmentir tira a preocupação (e fica a palavra dada); confirmar ou não comentar mantém-na.
    pub(super) fn answer_worry(&mut self, o: &Offer, key: &str) -> Result<OfferView> {
        let here: bool = self
            .world
            .conn
            .query_row("SELECT club_id = ? FROM people WHERE id = ?", params![self.club_id, o.person], |r| r.get::<_, Option<bool>>(0))?
            .unwrap_or(false);
        match (o.status.as_str(), key) {
            ("asked", _) if !here => {
                self.set_status(o.id, "lapsed", None)?;
                return Err(Error::Invalid("O jogador já não está no clube.".into()));
            }
            ("asked", "deny") => {
                self.remove_unhappy(o.person, "replacement")?;
                self.world
                    .conn
                    .execute("INSERT INTO player_log (person_id, kind, date) VALUES (?, 'denied', ?)", params![o.person, self.date])?;
                self.set_status(o.id, "denied", None)?;
            }
            ("asked", "confirm") => self.set_status(o.id, "confirmed", None)?,
            ("asked", "nocomment") => self.set_status(o.id, "nocomment", None)?,
            _ => return Err(Error::Invalid("Essa mensagem não aceita mais essa resposta.".into())),
        }
        self.unsaved = true;
        self.offer_view(o.id)
    }

    /// Sem resposta no prazo: a preocupação fica; o rumor de venda fica sem comentário.
    pub(super) fn worries_lapse(&self) -> Result<()> {
        self.world.conn.execute(
            "UPDATE offers SET status = 'lapsed' WHERE kind IN ('worry', 'rumour', 'young') AND status = 'asked' AND answer_on < ?",
            [&self.date],
        )?;
        Ok(())
    }

    /// Na coletiva, "X não está à venda": fica a palavra dada, e quem quer sair sente que o
    /// treinador o impede.
    pub(super) fn said_not_for_sale(&self, person: i32) -> Result<()> {
        self.world
            .conn
            .execute("INSERT INTO player_log (person_id, kind, date) VALUES (?, 'not_for_sale', ?)", params![person, self.date])?;
        let wants: bool = self
            .world
            .conn
            .query_row("SELECT 1 FROM unhappy WHERE person_id = ? AND reason IN ('blocked', 'bigger') LIMIT 1", [person], |_| Ok(()))
            .optional()?
            .is_some();
        if wants {
            self.add_unhappy(person, "obstruct")?;
        }
        Ok(())
    }

    /// Quem desabafa contra um colega com quem não se dá: o colega fica chateado.
    pub(super) fn vent_remarks(&self, club: i32, person: i32, name: &str) -> Result<()> {
        let mate: Option<i32> = self
            .world
            .conn
            .query_row(
                "SELECT q.id FROM unhappy u JOIN people q ON q.display_name = u.detail AND q.club_id = ?
                 WHERE u.person_id = ? AND u.reason = 'teammate' AND q.id <> u.person_id LIMIT 1",
                params![club, person],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(mate) = mate {
            self.add_unhappy_with(mate, "remarks", Some(name))?;
        }
        Ok(())
    }

    fn log_since(&self, person: i32, kind: &str, since: &str) -> Result<bool> {
        Ok(self
            .world
            .conn
            .query_row(
                "SELECT 1 FROM player_log WHERE person_id = ? AND kind = ? AND date >= ? LIMIT 1",
                params![person, kind, since],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    fn drop_log(&self, person: i32, kind: &str) -> Result<()> {
        self.world.conn.execute("DELETE FROM player_log WHERE person_id = ? AND kind = ?", params![person, kind])?;
        Ok(())
    }

    /// Às segundas (antes dos outros motivos), em cada clube onde corre a insatisfação: as
    /// chegadas e as vendas da semana, a palavra do treinador, os ataques da imprensa e os
    /// desabafos mal interpretados. As notícias só no clube do treinador (`mine`).
    pub(super) fn press_moods_day(&mut self, club: i32, mine: bool, fresh: &mut Vec<NewsItem>, next_id: &mut i32) -> Result<()> {
        let week = date::add_days(&self.date, -7).unwrap_or_default();
        let starters = self.starters_of(club)?;
        let mut news: Vec<(String, String)> = Vec::new();
        // As chegadas: os titulares da linha que ficam atrás, e a palavra dada no desmentido
        let arrivals: Vec<(i32, String)> = self
            .world
            .conn
            .prepare_cached(
                "SELECT person_id, date FROM transfers WHERE to_club = ? AND kind IN ('transfer', 'free', 'loan') AND date >= ? AND date < ?
                 ORDER BY date, id",
            )?
            .query_map(params![club, week, self.date], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (a, day) in arrivals {
            let Some(t) = self.starter_of(a)? else { continue };
            let name = self.person_name(a)?;
            let spots = self.spots_of(a)?;
            // O titular mais ameaçado: o do rumor, senão o de menos CA que joga na posição do novo
            let mut threatened: Option<(bool, Starter)> = None;
            for s in starters.iter().filter(|s| s.id != a) {
                let rumoured: bool = self
                    .world
                    .conn
                    .query_row(
                        "SELECT 1 FROM unhappy WHERE person_id = ? AND reason = 'replacement' AND detail = ?",
                        params![s.id, name],
                        |_| Ok(()),
                    )
                    .optional()?
                    .is_some();
                if rumoured {
                    self.remove_unhappy(s.id, "replacement")?;
                }
                if (rumoured || (s.ca < t.ca && self.spots_of(s.id)?.iter().any(|x| spots.contains(x))))
                    && threatened.is_none_or(|(r, c)| !r && (rumoured || s.ca < c.ca))
                {
                    threatened = Some((rumoured, *s));
                }
                if s.role != t.role {
                    continue;
                }
                let denied_since = date::add_days(&day, -DENIED_DAYS).unwrap_or_default();
                if self.log_since(s.id, "denied", &denied_since)? {
                    self.drop_log(s.id, "denied")?;
                    if self.add_unhappy(s.id, "trust")? {
                        let who = self.person_name(s.id)?;
                        news.push((
                            format!("{who} já não confia no treinador"),
                            format!("O treinador desmentiu que ia contratar alguém para o lugar de {who}, e agora chegou {name}."),
                        ));
                    }
                }
            }
            if let Some((_, s)) = threatened {
                let chance = self.signed_chance_of(s.id)?;
                if uniform(&mut self.deal_rng(s.id, 0x5349_474E ^ a as u64)) < chance
                    && self.add_unhappy_with(s.id, "signed", Some(&name))?
                {
                    let who = self.person_name(s.id)?;
                    news.push((format!("Chegada de {name} cai mal"), format!("{who}: infeliz com a contratação de {name}.")));
                }
            }
        }
        // As saídas da semana abrem espaço: o contratado foi embora, ou saiu alguém da posição
        // com pelo menos o CA de quem se queixava
        let gone: Vec<i32> = self
            .world
            .conn
            .prepare_cached("SELECT person_id FROM transfers WHERE from_club = ? AND date >= ? AND date < ? ORDER BY date, id")?
            .query_map(params![club, week, self.date], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        if !gone.is_empty() {
            let upset: Vec<(i32, String)> = self
                .world
                .conn
                .prepare_cached(
                    "SELECT u.person_id, COALESCE(u.detail, '') FROM unhappy u JOIN people p ON p.id = u.person_id
                     WHERE u.reason = 'signed' AND p.club_id = ? ORDER BY u.person_id",
                )?
                .query_map([club], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            for (p, newcomer) in upset {
                let Some(me) = self.starter_of(p)? else { continue };
                let mine = self.spots_of(p)?;
                let mut freed = false;
                for &g in &gone {
                    let Some(o) = self.starter_of(g)? else { continue };
                    if self.person_name(g)? == newcomer || (o.ca >= me.ca && self.spots_of(g)?.iter().any(|x| mine.contains(x))) {
                        freed = true;
                        break;
                    }
                }
                if freed {
                    self.remove_unhappy(p, "signed")?;
                }
            }
        }
        // "Não está à venda" e depois na lista
        let promised: Vec<i32> = self
            .world
            .conn
            .prepare_cached(
                "SELECT DISTINCT l.person_id FROM player_log l JOIN transfer_list t ON t.person_id = l.person_id
                 JOIN people p ON p.id = l.person_id
                 WHERE l.kind = 'not_for_sale' AND l.date >= ? AND t.transfer = 1 AND COALESCE(t.requested, 0) = 0 AND p.club_id = ?",
            )?
            .query_map(params![date::add_days(&self.date, -NOT_FOR_SALE_DAYS).unwrap_or_default(), club], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for p in promised {
            self.drop_log(p, "not_for_sale")?;
            if self.add_unhappy(p, "trust")? {
                let who = self.person_name(p)?;
                news.push((
                    format!("{who} já não confia no treinador"),
                    format!("O treinador garantiu na imprensa que {who} não estava à venda, e agora pôs o jogador na lista."),
                ));
            }
        }
        // Quem já não quer sair não se sente impedido
        self.world.conn.execute(
            "DELETE FROM unhappy WHERE reason = 'obstruct' AND person_id NOT IN (SELECT person_id FROM unhappy WHERE reason IN ('blocked', 'bigger'))",
            [],
        )?;
        // As vendas: os amigos, os leais (se era um líder) e os ambiciosos (se era o jovem de
        // mais potencial)
        let sales: Vec<(i32, String)> = self
            .world
            .conn
            .prepare_cached("SELECT person_id, date FROM transfers WHERE from_club = ? AND kind = 'transfer' AND date >= ? AND date < ? ORDER BY date, id")?
            .query_map(params![club, week, self.date], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        if !sales.is_empty() {
            type Mate = (i32, i32, i32, i32, Option<String>, Option<i32>, i32);
            let squad: Vec<Mate> = self
                .world
                .conn
                .prepare_cached(
                    "SELECT p.id, COALESCE(pl.current_reputation, 0), COALESCE(pl.potential_ability, 0), COALESCE(p.loyalty, 10),
                            p.birth_date, p.birth_year, COALESCE(p.ambition, 10)
                     FROM people p JOIN players pl ON pl.person_id = p.id
                     WHERE p.club_id = ? AND p.is_player = 1 AND p.id NOT IN (SELECT person_id FROM ghosts) ORDER BY p.id",
                )?
                .query_map([club], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))?
                .collect::<rusqlite::Result<_>>()?;
            let mut reps: Vec<i32> = squad.iter().map(|m| m.1).collect();
            reps.sort_unstable_by(|a, b| b.cmp(a));
            let third = reps.get(2).copied().unwrap_or(0);
            let best_youth =
                squad.iter().filter(|m| age_on(m.4.as_deref(), m.5, &self.date) <= YOUNGSTER_AGE).map(|m| m.2).max().unwrap_or(0);
            for (sold, day) in sales {
                let (rep, pa, birth, year): (i32, i32, Option<String>, Option<i32>) = self.world.conn.query_row(
                    "SELECT COALESCE(pl.current_reputation, 0), COALESCE(pl.potential_ability, 0), p.birth_date, p.birth_year
                     FROM people p JOIN players pl ON pl.person_id = p.id WHERE p.id = ?",
                    [sold],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )?;
                let name = self.person_name(sold)?;
                let friends: Vec<i32> = self
                    .world
                    .conn
                    .prepare_cached("SELECT person_id FROM preferences WHERE kind = 'person' AND liked = 1 AND target_id = ?")?
                    .query_map([sold], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                let leader = rep >= third && rep > 0;
                let mut upset = Vec::new();
                for m in &squad {
                    if (friends.contains(&m.0) || (leader && m.3 >= LOYAL)) && self.add_unhappy_with(m.0, "teammate_sold", Some(&name))? {
                        upset.push(self.person_name(m.0)?);
                    }
                }
                if !upset.is_empty() {
                    news.push((
                        format!("Venda de {name} cai mal no elenco"),
                        format!("{}: chateado com a venda de {name}.", names_text(&upset)),
                    ));
                }
                if age_on(birth.as_deref(), year, &day) <= YOUNGSTER_AGE && pa > 0 && pa >= best_youth {
                    let mut sad = Vec::new();
                    for s in &starters {
                        let ambition = squad.iter().find(|m| m.0 == s.id).map_or(0, |m| m.6);
                        if ambition >= AMBITIOUS && self.add_unhappy_with(s.id, "youngster_sold", Some(&name))? {
                            sad.push(self.person_name(s.id)?);
                        }
                    }
                    if !sad.is_empty() {
                        news.push((
                            format!("Venda de {name} desilude o elenco"),
                            format!("{}: desiludido por o clube vender um dos jovens mais promissores.", names_text(&sad)),
                        ));
                    }
                }
            }
        }
        // Atacado pela imprensa: na coletiva seguinte, o treinador defendeu-o?
        let attacked: Vec<(i32, String)> = self
            .world
            .conn
            .prepare_cached(
                "SELECT l.person_id, MIN(l.date) FROM player_log l JOIN people p ON p.id = l.person_id
                 WHERE l.kind = 'attacked' AND p.club_id = ? GROUP BY l.person_id ORDER BY l.person_id",
            )?
            .query_map([club], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (p, day) in attacked {
            let press: bool = self
                .world
                .conn
                .query_row("SELECT 1 FROM press WHERE date >= ? AND status <> 'pending' LIMIT 1", [&day], |_| Ok(()))
                .optional()?
                .is_some();
            let old = date::add_days(&self.date, -ATTACKED_DAYS).unwrap_or_default();
            if self.log_since(p, "defended", &day)? {
                self.drop_log(p, "attacked")?;
            } else if press {
                self.drop_log(p, "attacked")?;
                if self.add_unhappy(p, "support")? {
                    let who = self.person_name(p)?;
                    news.push((
                        format!("{who} sem o apoio do treinador"),
                        format!("{who} esperava que o treinador o defendesse das críticas da imprensa, e isso não aconteceu."),
                    ));
                }
            } else if day < old {
                self.drop_log(p, "attacked")?;
            }
        }
        // O desabafo de há uma semana: um terço diz que a imprensa interpretou mal
        let since = date::add_days(&self.date, -MISREAD_AFTER).unwrap_or_default();
        let vented: Vec<(i32, String)> = self
            .world
            .conn
            .prepare_cached(
                "SELECT u.person_id, u.since FROM unhappy u JOIN people p ON p.id = u.person_id
                 WHERE u.reason = 'vented' AND u.since <= ? AND p.club_id = ? ORDER BY u.person_id",
            )?
            .query_map(params![since, club], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (p, day) in vented {
            // Decidido uma vez por desabafo (a mesma sorte todas as segundas)
            let mut rng = match_rng(self.seed ^ 0xA_403, p ^ date::parse(&day).unwrap_or(0));
            if uniform(&mut rng) >= MISREAD_CHANCE {
                continue;
            }
            self.remove_unhappy(p, "vented")?;
            self.world.conn.execute("INSERT INTO player_log (person_id, kind, date) VALUES (?, 'misread', ?)", params![p, self.date])?;
            let who = self.person_name(p)?;
            news.push((
                format!("{who}: \"A imprensa interpretou mal\""),
                format!("{who} garante que as palavras dele foram distorcidas pelos jornais: está tranquilo e concentrado no trabalho."),
            ));
        }
        for (title, body) in news.into_iter().filter(|_| mine) {
            fresh.push(self.news_item(*next_id, "press", title, body));
            *next_id += 1;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PALMEIRAS: i32 = 7568;

    #[test]
    fn signed_chance_by_personality() {
        assert!((signed_chance(10, 10, 10, 10) - 0.4).abs() < 1e-9);
        assert!((signed_chance(15, 15, 10, 10) - 0.1).abs() < 1e-9, "profissional e calmo");
        assert!((signed_chance(5, 5, 10, 10) - 0.9).abs() < 1e-9, "esquentado e pouco profissional");
        assert!((signed_chance(10, 10, 15, 15) - 0.196).abs() < 1e-9);
    }

    #[test]
    fn press_moods_from_rumours_and_sales() {
        let Some(path) = crate::World::locate(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = crate::TempDir::new(format!("nextcm-imprensa-motivos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let new = crate::NewGame {
            save_name: "Motivos".into(),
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
        let mut g = Game::create(&path, &dir, &new, 5).unwrap();
        let has = |g: &Game, p: i32, reason: &str| -> bool {
            g.world
                .conn
                .query_row("SELECT COUNT(*) FROM unhappy WHERE person_id = ? AND reason = ?", params![p, reason], |r| r.get::<_, i32>(0))
                .unwrap()
                > 0
        };
        let sql = |g: &Game, q: &str, args: &[&dyn rusqlite::ToSql]| {
            g.world.conn.execute(q, args).unwrap();
        };
        let starters = g.starters().unwrap();
        assert_eq!(starters.len(), 11);
        assert_eq!(starters.iter().filter(|s| s.role == 0).count(), 1, "um goleiro no onze");

        // O rumor de um substituto: a mensagem, e desmentir tira a preocupação
        let s = *starters.iter().find(|s| s.role == 2).unwrap();
        let target = g.rumoured_replacement(&s, 0).unwrap().expect("um substituto da mesma linha");
        let (mut fresh, mut next_id) = (Vec::new(), 1000);
        g.replacement_worry(target, s.id, &mut fresh, &mut next_id).unwrap();
        assert!(has(&g, s.id, "replacement"));
        let offer = fresh.iter().find_map(|n| n.offer_id).expect("mensagem com os botões");
        let view = g.offer_view(offer).unwrap();
        assert_eq!(view.actions.iter().map(|a| a.key.as_str()).collect::<Vec<_>>(), ["nocomment", "deny", "confirm"]);
        // Sem comentários: a preocupação fica, sem a palavra dada, e a mensagem fecha
        g.answer_offer(offer, "nocomment", None).unwrap();
        assert!(has(&g, s.id, "replacement") && g.offer_view(offer).unwrap().actions.is_empty());
        sql(&g, "UPDATE offers SET status = 'asked' WHERE id = ?", &[&offer]);
        g.answer_offer(offer, "deny", None).unwrap();
        assert!(!has(&g, s.id, "replacement"));

        // E depois o clube contrata-o: já não confia no treinador (e fica atrás dele)
        let last_week = date::add_days(&g.date, -3).unwrap();
        sql(&g, "UPDATE people SET club_id = ? WHERE id = ?", &[&PALMEIRAS, &target]);
        sql(
            &g,
            "INSERT INTO transfers (date, person_id, from_club, to_club, fee, kind) VALUES (?, ?, 1, ?, 0, 'transfer')",
            &[&last_week, &target, &PALMEIRAS],
        );

        // A venda de um dos líderes: os leais ficam chateados
        let leader = starters.iter().filter(|x| x.id != s.id).max_by_key(|x| x.rep).unwrap().id;
        let loyal = starters.iter().find(|x| x.id != s.id && x.id != leader).unwrap().id;
        sql(&g, "UPDATE people SET loyalty = 18 WHERE id = ?", &[&loyal]);
        sql(&g, "UPDATE people SET club_id = 1 WHERE id = ?", &[&leader]);
        sql(
            &g,
            "INSERT INTO transfers (date, person_id, from_club, to_club, fee, kind) VALUES (?, ?, ?, 1, 0, 'transfer')",
            &[&last_week, &leader, &PALMEIRAS],
        );

        // Atacado pela imprensa e uma coletiva sem o defender: sem apoio
        let attacked = starters.iter().find(|x| ![s.id, leader, loyal].contains(&x.id)).unwrap().id;
        sql(&g, "INSERT INTO player_log (person_id, kind, date) VALUES (?, 'attacked', ?)", &[&attacked, &last_week]);
        sql(
            &g,
            "INSERT INTO press (kind, fixture, date, deadline, questions, status) VALUES ('pre', 0, ?, ?, '[]', 'done')",
            &[&g.date, &g.date],
        );

        // "Não está à venda" a quem quer sair: impede a saída; e depois na lista, sem confiança
        let wants = starters.iter().find(|x| ![s.id, leader, loyal, attacked].contains(&x.id)).unwrap().id;
        g.add_unhappy(wants, "bigger").unwrap();
        g.said_not_for_sale(wants).unwrap();
        assert!(has(&g, wants, "obstruct"));
        sql(&g, "INSERT INTO transfer_list (person_id, transfer, loan, asking, requested) VALUES (?, 1, 0, NULL, 0)", &[&wants]);

        // Desabafos de há uma semana: um terço diz que a imprensa interpretou mal
        let old = date::add_days(&g.date, -10).unwrap();
        let squad: Vec<i32> = g
            .world
            .conn
            .prepare("SELECT id FROM people WHERE club_id = ? AND is_player = 1 ORDER BY id LIMIT 12")
            .unwrap()
            .query_map([PALMEIRAS], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        for &p in &squad {
            sql(&g, "INSERT OR IGNORE INTO unhappy (person_id, reason, since) VALUES (?, 'vented', ?)", &[&p, &old]);
        }

        let (mut fresh, mut next_id) = (Vec::new(), 2000);
        g.press_moods_day(PALMEIRAS, true, &mut fresh, &mut next_id).unwrap();
        let titles: Vec<&str> = fresh.iter().map(|n| n.title.as_str()).collect();
        assert!(has(&g, s.id, "trust"), "{titles:?}");
        assert!(has(&g, loyal, "teammate_sold"), "{titles:?}");
        assert!(has(&g, attacked, "support"), "{titles:?}");
        assert!(has(&g, wants, "trust"), "{titles:?}");
        let misread = squad.iter().filter(|&&p| !has(&g, p, "vented")).count();
        assert!(misread > 0 && misread < squad.len(), "um terço: {misread} de {}", squad.len());
        assert!(titles.iter().any(|t| t.contains("interpretou mal")));
        // Já não quer sair: deixa de se sentir impedido
        g.remove_unhappy(wants, "bigger").unwrap();
        g.press_moods_day(PALMEIRAS, true, &mut fresh, &mut next_id).unwrap();
        assert!(!has(&g, wants, "obstruct"));
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

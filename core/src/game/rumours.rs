//! Especulações da imprensa (marco 4.9), como no CM 01/02: notícias de jornal sobre o clube
//! do treinador e os grandes das ligas assinadas (transferências). Cada uma sai de um facto do
//! jogo (uma proposta, um acordo da IA, um lugar vago, um técnico em risco, as notas dos últimos
//! jogos, um insatisfeito, a lista de transferências), mas nem todas se confirmam: os rumores
//! sem fundamento podem ser desmentidos dias depois. Só notícia, não mexem na moral. Menos de
//! uma por semana em média; também a opinião de uma antiga estrela antes das fases finais e as
//! renovações das estrelas (`season.rs`). Regras em docs/roadmap/4.9-imprensa-e-reputacao.md.

use std::collections::HashSet;

use rand_chacha::ChaCha8Rng;
use rand_core::RngCore;
use rusqlite::{OptionalExtension, params};

use super::blocked_move::blocked_chance;
use super::deals::{Offer, OfferAction, OfferView, action};
use super::market::money_text;
use super::news_subs::TRANSFERS;
use super::press_topics::pick;
use super::season::age_on;
use super::{Game, NewsItem};
use crate::engine::uniform;
use crate::{Error, Result, date};

/// O kind das notícias (aba Imprensa).
pub(super) const RUMOUR: &str = "rumour";
/// Probabilidade por dia de uma especulação sobre o clube do treinador (uma a cada 2–3 semanas)...
const CLUB_CHANCE: f64 = 1.0 / 18.0;
/// ... e sobre os grandes das ligas assinadas (uma por mês).
const WORLD_CHANCE: f64 = 1.0 / 30.0;
/// Dias até um rumor sem fundamento ser desmentido, e a chance de o ser.
const DENIAL_DAYS: i32 = 5;
const DENIAL_CHANCE: f64 = 0.5;
/// Reputação (1–200) de um jogador que é notícia no mundo (também nas renovações).
pub(super) const STAR_REP: i32 = 140;
/// Reputação de um jogador listado a pedido que é notícia.
const LISTED_REP: i32 = 110;
/// Reputação de clube dos grandes (lugares vagos e técnicos em risco que são notícia).
const BIG_CLUB: i32 = 6000;
/// Confiança da Diretoria abaixo da qual o técnico está à beira do despedimento.
const SHAKY: i32 = 25;
/// As fases finais com a opinião de uma antiga estrela, e quantos dias antes do primeiro jogo.
const FINALS: [i32; 3] = [crate::regulation::WORLD_CUP, 450, 451];
const FINALS_AHEAD: i32 = 7;
/// Dias para responder à imprensa sobre o rumor de venda de um jogador do treinador.
const REPLY_DAYS: i32 = 7;
/// Dias em que o mesmo título não se repete, e em que contam as notas dos jogos.
const RECENT_DAYS: i32 = 30;

struct Story {
    /// O tipo ("transfer", "young"...): sorteia-se o tipo e depois o caso, para os tipos com
    /// muitos casos (os listados) não tomarem conta dos jornais.
    topic: &'static str,
    title: String,
    body: String,
    /// "rumour:<jogador>:<comprador>" nos rumores sem fundamento (para o desmentido).
    link: Option<String>,
    /// A venda de um jogador do treinador (jogador, comprador, valor): a notícia leva os botões.
    sale: Option<(i32, i32, i64)>,
    /// O jovem do treinador que promete: a notícia leva os botões Elogiar / Pedir calma.
    young: Option<i32>,
    /// As pessoas citadas, tiradas já aqui: entre os casos sorteados há nomes repetidos.
    people: Vec<(String, i32)>,
}

/// "7,4", como nas notas.
fn rating_text(r: f64) -> String {
    format!("{r:.1}").replace('.', ",")
}

impl Game {
    fn story(&self, topic: &'static str, title: String, body: String) -> Story {
        let people = self.cited_in(&title, &body);
        Story { topic, title, body, link: None, sale: None, young: None, people }
    }

    /// À noite: os desmentidos, a antiga estrela e, de vez em quando, uma especulação sobre o
    /// clube do treinador e outra do mundo.
    pub(super) fn rumours_day(&self, unemployed: bool, fresh: &mut Vec<NewsItem>, next_id: &mut i32) -> Result<()> {
        let mut rng = self.season_rng(0x7275_6D6F);
        let mut out: Vec<(Story, bool)> = Vec::new();
        for s in self.denials(&mut rng)? {
            out.push((s, true));
        }
        if let Some(s) = self.legend_opinion(&mut rng)? {
            out.push((s, true));
        }
        if !unemployed && uniform(&mut rng) < CLUB_CHANCE {
            let options = self.club_stories(&mut rng)?;
            out.extend(self.pick_story(options, &mut rng).map(|s| (s, false)));
        }
        if uniform(&mut rng) < WORLD_CHANCE {
            let options = self.world_stories(&mut rng)?;
            out.extend(self.pick_story(options, &mut rng).map(|s| (s, true)));
        }
        for (s, quiet) in out {
            let mut n = self.news_item(*next_id, RUMOUR, s.title, s.body);
            n.people = s.people;
            // As marcas para os motivos de insatisfação (`press_moods`) não ficam na notícia
            let mut link = s.link;
            if let Some(ids) = link.as_deref().and_then(|l| l.strip_prefix("signing:")) {
                let ids: Vec<i32> = ids.split(':').filter_map(|x| x.parse().ok()).collect();
                if let [target, starter] = ids[..] {
                    fresh.push(n);
                    *next_id += 1;
                    self.replacement_worry(target, starter, fresh, next_id)?;
                    continue;
                }
            }
            if let Some(p) = link.as_deref().and_then(|l| l.strip_prefix("attacked:")).and_then(|x| x.parse::<i32>().ok()) {
                self.world
                    .conn
                    .execute("INSERT INTO player_log (person_id, kind, date) VALUES (?, 'attacked', ?)", params![p, self.date])?;
                link = None;
            }
            n.link = link;
            n.quiet = quiet;
            if let Some((person, buyer, fee)) = s.sale {
                n.offer_id = Some(self.rumour_reply(person, buyer, fee)?);
            }
            if let Some(person) = s.young {
                n.offer_id = Some(self.rumour_reply_kind("young", person, self.club_id, 0)?);
            }
            fresh.push(n);
            *next_id += 1;
        }
        // Os casos citam centenas de jogadores: não ficam para as notícias seguintes
        self.cited.borrow_mut().clear();
        Ok(())
    }

    /// Uma das histórias (primeiro o tipo, depois o caso), sem repetir um título do último mês.
    fn pick_story(&self, options: Vec<Story>, rng: &mut ChaCha8Rng) -> Option<Story> {
        let since = date::add_days(&self.date, -RECENT_DAYS).unwrap_or_default();
        let mut fresh: Vec<Story> =
            options.into_iter().filter(|s| !self.news.iter().any(|n| n.kind == RUMOUR && n.title == s.title && n.date >= since)).collect();
        let mut topics: Vec<&str> = fresh.iter().map(|s| s.topic).collect();
        topics.sort_unstable();
        topics.dedup();
        if topics.is_empty() {
            return None;
        }
        let topic = topics[rng.next_u32() as usize % topics.len()];
        fresh.retain(|s| s.topic == topic);
        let i = rng.next_u32() as usize % fresh.len();
        Some(fresh.swap_remove(i))
    }

    /// Os jogadores de um clube (sem os de enchimento): id, idade e reputação.
    fn rumour_squad(&self, club: i32) -> Result<Vec<(i32, i32, i32)>> {
        let rows: Vec<(i32, Option<String>, Option<i32>, i32)> = self
            .world
            .conn
            .prepare_cached(
                "SELECT p.id, p.birth_date, p.birth_year, COALESCE(pl.current_reputation, 0) FROM people p
                 JOIN players pl ON pl.person_id = p.id WHERE p.club_id = ? AND p.is_player = 1 ORDER BY p.id",
            )?
            .query_map([club], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows
            .into_iter()
            .filter(|r| !self.is_ghost(r.0))
            .map(|(id, birth, year, rep)| (id, age_on(birth.as_deref(), year, &self.date), rep))
            .collect())
    }

    /// As notas dos últimos 4 jogos do mês, da mais recente para a mais antiga.
    fn recent_ratings(&self, person: i32) -> Result<Vec<f64>> {
        let since = date::add_days(&self.date, -RECENT_DAYS).unwrap_or_default();
        Ok(self
            .world
            .conn
            .prepare_cached("SELECT rating FROM player_matches WHERE person_id = ? AND date >= ? ORDER BY date DESC LIMIT 4")?
            .query_map(params![person, since], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    fn rumour_club(&self, person: i32) -> Result<Option<i32>> {
        Ok(self.world.conn.query_row("SELECT club_id FROM people WHERE id = ?", [person], |r| r.get(0)).optional()?.flatten())
    }

    /// Os clubes geridos (id, reputação), do maior para o menor.
    fn rumour_clubs(&self) -> Result<Vec<(i32, i32, Option<i32>)>> {
        let sql = format!(
            "SELECT id, COALESCE(reputation, 0), division_id FROM clubs WHERE division_id IN ({}) ORDER BY reputation DESC, id",
            self.managed_ids()
        );
        Ok(self.world.conn.prepare(&sql)?.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?)
    }

    /// Um clube maior do que `rep` (um dos 3 seguintes acima), sem ser `not`.
    fn bigger_club(&self, clubs: &[(i32, i32, Option<i32>)], rep: i32, not: &[i32], rng: &mut ChaCha8Rng) -> Option<i32> {
        let above: Vec<i32> = clubs.iter().filter(|c| c.1 > rep && !not.contains(&c.0)).map(|c| c.0).collect();
        let near = &above[above.len().saturating_sub(3)..];
        (!near.is_empty()).then(|| near[rng.next_u32() as usize % near.len()])
    }

    /// "Rumor sobre X": um clube estaria à beira de o contratar.
    fn transfer_rumour(&self, person: i32, seller: i32, buyer: i32, fee: i64, rng: &mut ChaCha8Rng) -> Result<Story> {
        let name = self.person_name(person)?;
        let source = pick(rng, &["A imprensa", "Um jornal esportivo", "Uma rádio local", "Um site de notícias"]);
        let mut s = self.story(
            "transfer",
            format!("Rumor sobre {name}"),
            format!(
                "{source} sugere que o {} poderá estar à beira de contratar {name}, atleta do {}, numa transferência avaliada em {}.",
                self.club(buyer).short_name,
                self.club(seller).short_name,
                money_text(fee)
            ),
        );
        s.sale = (seller == self.club_id).then_some((person, buyer, fee));
        Ok(s)
    }

    /// As notas dos últimos jogos: o jovem que promete, o elogio e a imprensa impiedosa.
    fn form_stories(&self, club: i32, young_only: bool, out: &mut Vec<Story>) -> Result<()> {
        let team = self.club(club).short_name;
        for (id, age, _) in self.rumour_squad(club)? {
            let r = self.recent_ratings(id)?;
            if r.len() < 3 {
                continue;
            }
            let avg = r.iter().sum::<f64>() / r.len() as f64;
            let name = self.person_name(id)?;
            if age <= 21 && avg >= 7.2 {
                // No clube do treinador, a resposta é dele (os botões); nos outros, o clube pede calma
                let mine = club == self.club_id;
                let calm = if mine { String::new() } else { format!("\n\nNo {team}, a palavra é calma: ele ainda tem muito a aprender.") };
                let mut s = self.story(
                    "young",
                    format!("{name} promete"),
                    format!(
                        "As exibições de {name}, jovem de {age} anos do {team}, foram elogiadas por um jornal nacional, que o descreve como \
                         um jogador promissor que deverá ter um futuro radioso.{calm}"
                    ),
                );
                s.young = mine.then_some(id);
                out.push(s);
            }
            if young_only {
                continue;
            }
            if r[..3].iter().all(|&x| x >= 7.5) {
                out.push(self.story(
                    "praise",
                    format!("{name} elogiado"),
                    format!(
                        "Os jornais só falam da grande fase de {name}, do {team}: nota média de {} nos últimos jogos.",
                        rating_text(r[..3].iter().sum::<f64>() / 3.0)
                    ),
                ));
            } else if avg <= 5.9 {
                let body = if id % 2 == 0 {
                    format!(
                        "Um apresentador de um programa de rádio disse que, se fosse ele a dirigir o {team}, {name} seria o primeiro jogador a sair do clube."
                    )
                } else {
                    format!("Um colunista de um jornal esportivo escreveu que {name} não tem nível para jogar no {team}.")
                };
                let mut s = self.story("ruthless", format!("Imprensa impiedosa com {name}"), body);
                // Só no clube do treinador: espera que ele o defenda na coletiva
                if club == self.club_id {
                    s.link = Some(format!("attacked:{id}"));
                }
                out.push(s);
            }
        }
        Ok(())
    }

    /// As histórias possíveis sobre o clube do treinador.
    fn club_stories(&self, rng: &mut ChaCha8Rng) -> Result<Vec<Story>> {
        let club = self.club_id;
        let team = self.club(club).short_name;
        let mut out = Vec::new();
        // As propostas por jogadores do treinador (rumores com fundamento)
        let offers: Vec<(i32, i32, i64)> = self
            .world
            .conn
            .prepare_cached(
                "SELECT person_id, buyer, fee FROM offers WHERE seller = ? AND kind = 'transfer' AND status IN ('pending', 'raised', 'countered')
                 ORDER BY fee DESC, id LIMIT 3",
            )?
            .query_map([club], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (person, buyer, fee) in offers {
            out.push(self.transfer_rumour(person, club, buyer, fee, rng)?);
        }
        // Sem fundamento: um clube maior e um dos três de mais reputação do elenco
        let clubs = self.rumour_clubs()?;
        let mut squad = self.rumour_squad(club)?;
        squad.sort_by_key(|s| (std::cmp::Reverse(s.2), s.0));
        let own_rep = self.club_rep_of(club)?;
        if let Some(&(person, _, _)) = squad.get(rng.next_u32() as usize % squad.len().clamp(1, 3))
            && let Some(buyer) = self.bigger_club(&clubs, own_rep, &[club], rng)
        {
            let fee = self.world.market_value_of(person, &self.date)?.unwrap_or(0).max(100_000);
            let mut s = self.transfer_rumour(person, club, buyer, fee, rng)?;
            s.link = Some(format!("rumour:{person}:{buyer}"));
            out.push(s);
        }
        // O clube de olho num jogador: as propostas do treinador e, sem fundamento, um de um
        // pouco mais de reputação do que um titular; o titular da posição fica preocupado
        let bids: Vec<(i32, Option<i32>, i64)> = self
            .world
            .conn
            .prepare_cached(
                "SELECT person_id, seller, fee FROM offers WHERE buyer = ? AND kind IN ('transfer', 'loan')
                 AND status IN ('pending', 'countered', 'agreed') ORDER BY fee DESC, id LIMIT 3",
            )?
            .query_map([club], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut targets: Vec<(i32, i32, i64, i32)> = Vec::new();
        for (target, seller, fee) in bids {
            if let (Some(seller), Some(starter)) = (seller, self.threatened_starter(target)?) {
                targets.push((target, seller, fee, starter));
            }
        }
        let starters = self.starters()?;
        if !starters.is_empty() {
            let s = starters[rng.next_u32() as usize % starters.len()];
            if let Some(target) = self.rumoured_replacement(&s, rng.next_u32())?
                && let Some(seller) = self.rumour_club(target)?
            {
                let fee = self.world.market_value_of(target, &self.date)?.unwrap_or(0).max(100_000);
                targets.push((target, seller, fee, s.id));
            }
        }
        for (target, seller, fee, starter) in targets {
            let name = self.person_name(target)?;
            let source = pick(rng, &["A imprensa", "Um jornal esportivo", "Uma rádio local", "Um site de notícias"]);
            let mut s = self.story(
                "signing",
                format!("{team} de olho em {name}"),
                format!(
                    "{source} diz que o {team} quer contratar {name}, do {}, avaliado em {}.",
                    self.club(seller).short_name,
                    money_text(fee)
                ),
            );
            s.link = Some(format!("signing:{target}:{starter}"));
            out.push(s);
        }
        // O técnico: conotado com um lugar vago maior, ou à beira do despedimento
        let manager = self.person_name(self.manager_id)?;
        let vacant: Option<i32> = self
            .world
            .conn
            .query_row(
                "SELECT c.id FROM vacancies v JOIN clubs c ON c.id = v.club_id WHERE c.id <> ? AND COALESCE(c.reputation, 0) > ?
                 ORDER BY c.reputation, c.id LIMIT 1",
                params![club, own_rep],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(v) = vacant {
            let v = self.club(v).short_name;
            out.push(self.story(
                "job",
                format!("{manager} conotado com lugar no {v}"),
                format!("Correm rumores que {manager}, técnico do {team}, foi abordado pelo {v}, que procura um novo treinador."),
            ));
        }
        let confidence: i32 = self.world.conn.query_row("SELECT confidence FROM board WHERE id = 1", [], |r| r.get(0)).unwrap_or(50);
        if confidence < SHAKY {
            out.push(self.story(
                "job",
                format!("Futuro de {manager} em dúvida"),
                format!("A imprensa garante que a Diretoria do {team} já sonda substitutos para {manager}, depois dos maus resultados."),
            ));
        }
        // Os insatisfeitos que desabafam com uma revista
        let unhappy: Vec<(i32, String)> = self
            .world
            .conn
            .prepare_cached(
                "SELECT u.person_id, u.reason FROM unhappy u JOIN people p ON p.id = u.person_id WHERE p.club_id = ?
                 ORDER BY u.since DESC, u.person_id LIMIT 3",
            )?
            .query_map([club], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (person, reason) in unhappy {
            let name = self.person_name(person)?;
            let body = if reason.starts_with("club_") {
                format!(
                    "{name} disse a uma revista que o {team} deveria investir em melhores jogadores o mais depressa possível. \
                     No clube, há quem ache que o jogador poderá ter alguma razão."
                )
            } else {
                format!("{name} disse a uma revista que não está feliz no {team} e que quer conversar com o técnico sobre o futuro.")
            };
            out.push(self.story("unhappy", format!("{name} desanimado"), body));
        }
        self.form_stories(club, false, &mut out)?;
        Ok(out)
    }

    /// As histórias possíveis dos grandes das ligas assinadas.
    fn world_stories(&self, rng: &mut ChaCha8Rng) -> Result<Vec<Story>> {
        let leagues = self.subscribed(TRANSFERS)?;
        let clubs = self.rumour_clubs()?;
        let watched: HashSet<i32> =
            clubs.iter().filter(|c| c.0 != self.club_id && c.2.is_some_and(|d| leagues.contains(&d))).map(|c| c.0).collect();
        let rep_of = |id: i32| clubs.iter().find(|c| c.0 == id).map_or(0, |c| c.1);
        let mut out = Vec::new();
        // Os acordos da IA à espera da assinatura (com fundamento)
        let agreements: Vec<(i32, i32, i32, i64, i32)> = self
            .world
            .conn
            .prepare_cached(
                "SELECT a.person_id, a.from_club, a.to_club, a.fee, COALESCE(pl.current_reputation, 0) FROM ai_agreements a
                 LEFT JOIN players pl ON pl.person_id = a.person_id ORDER BY a.person_id",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (person, from, to, fee, rep) in agreements {
            if (watched.contains(&from) || watched.contains(&to)) && (rep >= LISTED_REP || rep_of(to) >= BIG_CLUB) {
                out.push(self.transfer_rumour(person, from, to, fee, rng)?);
            }
        }
        // Sem fundamento: uma estrela e um clube maior
        let stars: Vec<(i32, i32)> = self
            .world
            .conn
            .prepare_cached(
                "SELECT p.id, p.club_id FROM people p JOIN players pl ON pl.person_id = p.id
                 WHERE pl.current_reputation >= ? AND p.club_id IS NOT NULL AND p.is_player = 1 ORDER BY p.id",
            )?
            .query_map([STAR_REP], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let stars: Vec<(i32, i32)> = stars.into_iter().filter(|s| watched.contains(&s.1)).collect();
        if !stars.is_empty() {
            let (person, seller) = stars[rng.next_u32() as usize % stars.len()];
            if let Some(buyer) = self.bigger_club(&clubs, rep_of(seller), &[seller, self.club_id], rng) {
                let fee = self.world.market_value_of(person, &self.date)?.unwrap_or(0).max(100_000);
                let mut s = self.transfer_rumour(person, seller, buyer, fee, rng)?;
                s.link = Some(format!("rumour:{person}:{buyer}"));
                out.push(s);
            }
        }
        // Os lugares vagos dos grandes: um técnico de um clube menor foi abordado
        let vacancies: Vec<i32> = self
            .world
            .conn
            .prepare_cached("SELECT club_id FROM vacancies ORDER BY club_id")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for v in vacancies.into_iter().filter(|&v| watched.contains(&v) && rep_of(v) >= BIG_CLUB) {
            let from: Vec<i32> =
                clubs.iter().filter(|c| c.1 < rep_of(v) && c.1 >= rep_of(v) - 2000 && c.0 != self.club_id).map(|c| c.0).collect();
            if from.is_empty() {
                continue;
            }
            let from = from[rng.next_u32() as usize % from.len()];
            if let Some((_, coach)) = self.coach_of(from)? {
                let (v, from) = (self.club(v).short_name, self.club(from).short_name);
                out.push(self.story(
                    "job",
                    format!("{coach} conotado com lugar no {v}"),
                    format!("Correm rumores que {coach}, técnico do {from}, foi abordado pelo {v}."),
                ));
            }
        }
        // Os técnicos dos grandes à beira do despedimento
        for &c in watched.iter().filter(|&&c| rep_of(c) >= BIG_CLUB) {
            if self.ai_confidence(c)? < SHAKY
                && let Some((_, coach)) = self.coach_of(c)?
            {
                let team = self.club(c).short_name;
                out.push(self.story("job", 
                    format!("{coach} à beira do despedimento"),
                    format!("A imprensa garante que {coach} tem os dias contados no {team}: a Diretoria estaria perdendo a paciência com os resultados."),
                ));
            }
        }
        // De saída: os listados a pedido deles
        let listed: Vec<(i32, i32, Option<i64>)> = self
            .world
            .conn
            .prepare_cached(
                "SELECT t.person_id, p.club_id, t.asking FROM transfer_list t JOIN people p ON p.id = t.person_id
                 JOIN players pl ON pl.person_id = p.id WHERE t.requested = 1 AND t.transfer = 1 AND pl.current_reputation >= ? ORDER BY t.person_id",
            )?
            .query_map([LISTED_REP], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (person, club, asking) in listed.into_iter().filter(|l| watched.contains(&l.1)) {
            let name = self.person_name(person)?;
            let team = self.club(club).short_name;
            let asking = asking.map_or_else(String::new, |a| format!(" O clube aceita propostas à volta de {}.", money_text(a)));
            // A notícia poderá interessar o treinador, se o clube dele não for menor
            let interested = if !self.sacked() && self.club_rep_of(self.club_id)? >= rep_of(club) {
                Some(self.club_id)
            } else {
                self.bigger_club(&clubs, rep_of(club), &[club], rng)
            };
            let tail = interested.map_or_else(String::new, |i| format!("\n\nA notícia poderá interessar o {}.", self.club(i).short_name));
            out.push(self.story("listed", 
                format!("{name} de saída do {team}"),
                format!(
                    "O técnico do {team} aceitou pôr {name} na lista de transferências, a pedido do jogador.{asking} {name} exige jogar como titular no novo clube.{tail}"
                ),
            ));
        }
        // Os jovens que prometem na liga do treinador
        if !self.sacked()
            && let Some(d) = self.division_of(self.club_id)?
        {
            for &(c, _, _) in clubs.iter().filter(|c| c.2 == Some(d) && c.0 != self.club_id) {
                self.form_stories(c, true, &mut out)?;
            }
        }
        Ok(out)
    }

    /// O desmentido de um rumor sem fundamento (`link` = "rumour:<jogador>:<comprador>"), se o
    /// jogador não foi para o comprador.
    fn denial(&self, link: &str) -> Result<Option<Story>> {
        let Some((person, buyer)) = link.strip_prefix("rumour:").and_then(|l| l.split_once(':')) else { return Ok(None) };
        let (Ok(person), Ok(buyer)) = (person.parse::<i32>(), buyer.parse::<i32>()) else { return Ok(None) };
        let Some(club) = self.rumour_club(person)? else { return Ok(None) };
        if club == buyer {
            return Ok(None);
        }
        let name = self.person_name(person)?;
        let (team, buyer) = (self.club(club).short_name, self.club(buyer).short_name);
        Ok(Some(if club == self.club_id {
            self.story(
                "denial",
                format!("{buyer} desmente interesse em {name}"),
                format!(
                    "O {buyer} desmentiu ter interesse em {name}, do {team}: \"Não há nenhuma negociação\", garantiu um diretor do clube."
                ),
            )
        } else {
            self.story(
                "denial",
                format!("{team} desmente transferência de {name}"),
                format!("O {team} desmentiu os rumores de que {name} estaria de saída para o {buyer}: \"Ele não está à venda.\""),
            )
        }))
    }

    /// Os desmentidos dos rumores sem fundamento de há [`DENIAL_DAYS`] dias (metade).
    fn denials(&self, rng: &mut ChaCha8Rng) -> Result<Vec<Story>> {
        let day = date::add_days(&self.date, -DENIAL_DAYS).unwrap_or_default();
        let mut out = Vec::new();
        for n in self.news.iter().filter(|n| n.kind == RUMOUR && n.date == day) {
            if let Some(link) = &n.link
                && uniform(rng) < DENIAL_CHANCE
                && let Some(s) = self.denial(link)?
            {
                out.push(s);
            }
        }
        Ok(out)
    }

    /// A opinião de uma antiga estrela uma semana antes de uma fase final (Copa do Mundo,
    /// Eurocopa, Copa América): sobre a seleção do país do treinador, senão uma das fortes.
    fn legend_opinion(&self, rng: &mut ChaCha8Rng) -> Result<Option<Story>> {
        let start = date::add_days(&self.date, FINALS_AHEAD).unwrap_or_default();
        let before = date::add_days(&self.date, -120).unwrap_or_default();
        for comp in FINALS {
            let games: Vec<&crate::league::Match> = self.matches.iter().filter(|m| m.competition_id == comp && m.date >= before).collect();
            if games.iter().map(|m| &m.date).min() != Some(&start) {
                continue;
            }
            let mut teams: Vec<(i32, i32)> = Vec::new();
            for m in &games {
                for t in [m.home_id, m.away_id] {
                    if !teams.iter().any(|x| x.0 == t) {
                        teams.push((t, self.club_rep_of(t)?));
                    }
                }
            }
            teams.sort_by_key(|t| (std::cmp::Reverse(t.1), t.0));
            let nation_of = |club: i32| -> Option<i32> {
                self.world.conn.query_row("SELECT nation_id FROM clubs WHERE id = ?", [club], |r| r.get(0)).ok().flatten()
            };
            let home = nation_of(self.club_id);
            let rank = teams.iter().position(|t| nation_of(t.0) == home).unwrap_or(rng.next_u32() as usize % teams.len().clamp(1, 8));
            let Some(&(team, _)) = teams.get(rank) else { continue };
            let legends: Vec<(i32, String)> = self
                .world
                .conn
                .prepare_cached(
                    "SELECT id, display_name FROM people WHERE nation_id = ? AND international_apps >= 30
                     AND (is_player = 0 OR id IN (SELECT person_id FROM retired)) ORDER BY international_apps DESC, id LIMIT 5",
                )?
                .query_map([nation_of(team)], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            if legends.is_empty() {
                continue;
            }
            let (id, legend) = &legends[rng.next_u32() as usize % legends.len()];
            self.cite(*id, legend);
            let opinion = match rank {
                0..=3 => "é uma das favoritas ao título",
                4..=7 => "pode surpreender, mas não é favorita",
                _ => "tem poucas hipóteses de lutar pelo título",
            };
            let (nation, cup) = (self.club(team).short_name, self.competition_name(comp));
            return Ok(Some(self.story(
                "legend",
                format!("A opinião de {legend}"),
                format!("A antiga estrela {legend} afirmou que a seleção de {nation} {opinion} na {cup}."),
            )));
        }
        Ok(None)
    }
}

impl Game {
    /// O rumor de venda de um jogador do treinador: a mensagem para responder (uma proposta
    /// `kind = 'rumour'`, sem efeito no mercado).
    fn rumour_reply(&self, person: i32, buyer: i32, fee: i64) -> Result<i32> {
        self.rumour_reply_kind("rumour", person, buyer, fee)
    }

    /// A mensagem para responder à imprensa: 'rumour' (venda) ou 'young' (o jovem que promete).
    fn rumour_reply_kind(&self, kind: &str, person: i32, buyer: i32, fee: i64) -> Result<i32> {
        let until = date::add_days(&self.date, REPLY_DAYS).unwrap_or_default();
        self.world.conn.execute(
            "INSERT INTO offers (kind, person_id, buyer, seller, fee, status, answer_on, created) VALUES (?, ?, ?, ?, ?, 'asked', ?, ?)",
            params![kind, person, buyer, self.club_id, fee, until, self.date],
        )?;
        Ok(self.world.conn.last_insert_rowid() as i32)
    }

    /// O texto e os botões da resposta sobre o jovem que promete.
    pub(super) fn young_view(&self, o: &Offer, name: &str, until: &str) -> (String, Vec<OfferAction>) {
        match o.status.as_str() {
            "asked" => (
                format!("Um jornal nacional elogiou as exibições de {name}. Responda à imprensa até {until}."),
                vec![action("praise", "Elogiar"), action("calm", "Pedir calma")],
            ),
            "praised" => (format!("Elogiou {name} na imprensa."), Vec::new()),
            "calmed" => (format!("Pediu calma com {name}: ainda tem muito a aprender."), Vec::new()),
            _ => (format!("Não comentou as exibições de {name}."), Vec::new()),
        }
    }

    /// Elogiar tem o efeito do elogio público (Disciplinar, `press_reaction`); pedir calma só
    /// dá notícia.
    pub(super) fn answer_young(&mut self, o: &Offer, key: &str) -> Result<OfferView> {
        if o.status != "asked" || !matches!(key, "praise" | "calm") {
            return Err(Error::Invalid("Essa mensagem não aceita mais essa resposta.".into()));
        }
        let club: Option<i32> = self.world.conn.query_row("SELECT club_id FROM people WHERE id = ?", [o.person], |r| r.get(0))?;
        if club != Some(self.club_id) {
            self.set_status(o.id, "lapsed", None)?;
            return Err(Error::Invalid("O jogador já não está no clube.".into()));
        }
        if key == "praise" {
            self.set_status(o.id, "praised", None)?;
            let (title, reaction) = self.press_reaction(o.person, true)?;
            self.world
                .conn
                .execute("INSERT INTO player_log (person_id, kind, date) VALUES (?, 'praise', ?)", params![o.person, self.date])?;
            self.post_news_as("press", title, reaction);
        } else {
            self.set_status(o.id, "calmed", None)?;
            let (name, team) = (self.person_name(o.person)?, self.club(self.club_id).short_name);
            self.post_news_as(
                RUMOUR,
                format!("{team} pede calma com {name}"),
                format!("O técnico do {team} pediu calma com {name}: \"Ele ainda tem muito a aprender.\""),
            );
        }
        self.unsaved = true;
        self.offer_view(o.id)
    }

    /// O texto e os botões da resposta ao rumor.
    pub(super) fn rumour_view(&self, o: &Offer, name: &str, until: &str) -> (String, Vec<OfferAction>) {
        let buyer = self.club(o.buyer).short_name;
        match o.status.as_str() {
            "asked" => (
                format!("Os jornais dizem que o {buyer} quer contratar {name}. Responda à imprensa até {until}."),
                vec![action("nocomment", "Sem Comentários"), action("deny", "Negar"), action("confirm", "Confirmar")],
            ),
            "denied" => (format!("O clube negou a saída de {name} para o {buyer}."), Vec::new()),
            "confirmed" => (format!("O clube confirmou o interesse do {buyer} em {name}."), Vec::new()),
            _ => (format!("O clube não comentou os rumores sobre {name}."), Vec::new()),
        }
    }

    /// Negar e Sem Comentários só dão notícia; confirmar com um comprador maior pode deixar o
    /// jogador a querer ir (a chance do jogador impedido de sair, `blocked_chance`).
    pub(super) fn answer_rumour(&mut self, o: &Offer, key: &str) -> Result<OfferView> {
        if o.status != "asked" || !matches!(key, "nocomment" | "deny" | "confirm") {
            return Err(Error::Invalid("Essa mensagem não aceita mais essa resposta.".into()));
        }
        let (club, ambition, loyalty): (Option<i32>, f64, f64) = self.world.conn.query_row(
            "SELECT club_id, COALESCE(ambition, 10), COALESCE(loyalty, 10) FROM people WHERE id = ?",
            [o.person],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        if club != Some(self.club_id) {
            self.set_status(o.id, "lapsed", None)?;
            return Err(Error::Invalid("O jogador já não está no clube.".into()));
        }
        let (name, team, buyer) = (self.person_name(o.person)?, self.club(self.club_id).short_name, self.club(o.buyer).short_name);
        match key {
            "deny" => {
                self.set_status(o.id, "denied", None)?;
                self.post_news_as(
                    RUMOUR,
                    format!("{team} nega saída de {name}"),
                    format!("O {team} negou os rumores sobre {name}: \"Ele não está à venda, e o {buyer} não nos procurou.\""),
                );
            }
            "confirm" => {
                self.set_status(o.id, "confirmed", None)?;
                self.post_news_as(
                    RUMOUR,
                    format!("{team} admite saída de {name}"),
                    format!("O {team} confirmou o interesse do {buyer} em {name} e não fecha a porta a uma venda."),
                );
                let bigger = self.club_rep(o.buyer)? > self.club_rep(self.club_id)?;
                if bigger
                    && !self.wants_out(o.person)?
                    && uniform(&mut self.deal_rng(o.person, 0x5255_4D52 ^ o.id as u64)) < blocked_chance(true, ambition, loyalty)
                    && self.add_unhappy(o.person, "bigger")?
                {
                    self.post_news_as(
                        "press",
                        format!("{name} quer ir para o {buyer}"),
                        format!("{name} gostou de saber do interesse do {buyer} e agora quer jogar num clube maior."),
                    );
                }
            }
            _ => self.set_status(o.id, "nocomment", None)?,
        }
        self.unsaved = true;
        self.offer_view(o.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::World;
    use crate::game::leagues::{LeagueChoice, LeagueMode};

    #[test]
    fn press_rumours_and_denials() {
        let Some(path) = World::locate(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = crate::TempDir::new(format!("nextcm-rumores-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let choice = |nation_id, mode| LeagueChoice { nation_id, mode };
        let new = crate::NewGame {
            save_name: "Rumores".into(),
            first_name: "Victor".into(),
            last_name: "Araujo".into(),
            birth_date: None,
            nation_id: None,
            club_id: 7568,
            leagues: vec![choice(27, LeagueMode::Play), choice(61, LeagueMode::Play)],
            start: Default::default(),
            license: 0,
            real_players: true,
            masking: true,
            experience: 0,
            favourite_club: None,
        };
        let mut g = Game::create(&path, &dir, &new, 9).unwrap();
        let mut rng = g.season_rng(1);
        // Um clube maior que o Palmeiras (os ingleses): há um rumor sem fundamento
        let club = g.club_stories(&mut rng).unwrap();
        let fake = club.iter().find(|s| s.link.is_some()).expect("rumor sem fundamento");
        // A venda de um jogador do treinador leva os botões; negar e confirmar dão notícia
        let (p, b, fee) = fake.sale.expect("venda de um jogador do treinador");
        let id = g.rumour_reply(p, b, fee).unwrap();
        let keys = |g: &Game, id| g.offer_view(id).unwrap().actions.iter().map(|a| a.key.clone()).collect::<Vec<_>>();
        assert_eq!(keys(&g, id), ["nocomment", "deny", "confirm"]);
        g.answer_offer(id, "deny", None).unwrap();
        assert!(g.news[0].title.contains("nega"), "{}", g.news[0].title);
        assert!(keys(&g, id).is_empty());
        assert!(g.answer_offer(id, "confirm", None).is_err(), "já respondeu");
        let id = g.rumour_reply(p, b, fee).unwrap();
        g.answer_offer(id, "confirm", None).unwrap();
        assert!(g.news.iter().take(2).any(|n| n.title.contains("admite")));
        // O jovem que promete: o treinador elogia (o efeito do elogio público) ou pede calma
        let id = g.rumour_reply_kind("young", p, g.club_id, 0).unwrap();
        assert_eq!(keys(&g, id), ["praise", "calm"]);
        g.answer_offer(id, "praise", None).unwrap();
        assert!(g.news[0].title.contains("elogiado"));
        assert!(g.answer_offer(id, "calm", None).is_err(), "já respondeu");
        let id = g.rumour_reply_kind("young", p, g.club_id, 0).unwrap();
        g.answer_offer(id, "calm", None).unwrap();
        assert!(g.news[0].title.contains("pede calma"));
        let world = g.world_stories(&mut rng).unwrap();
        assert!(world.iter().any(|s| s.link.is_some()), "as estrelas das ligas assinadas");
        // O desmentido: o jogador não saiu; se tivesse ido para o comprador, nada
        let link = fake.link.clone().unwrap();
        let deny = g.denial(&link).unwrap().expect("desmentido");
        assert!(deny.title.contains("desmente"), "{}", deny.title);
        let (person, buyer) = link[7..].split_once(':').unwrap();
        g.world.conn.execute("UPDATE people SET club_id = ? WHERE id = ?", params![buyer, person]).unwrap();
        assert!(g.denial(&link).unwrap().is_none());
        // O mesmo título não se repete no mês
        let mut n = g.news_item(99_999, RUMOUR, fake.title.clone(), String::new());
        n.date = g.date.clone();
        g.news.insert(0, n);
        let again = g.story("transfer", fake.title.clone(), String::new());
        assert!(g.pick_story(vec![again], &mut rng).is_none());
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

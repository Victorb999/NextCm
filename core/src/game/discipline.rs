//! Gestão do plantel (marco 3.12, passo 1): "Disciplinar Jogador" e elogiar ou criticar um
//! jogador na imprensa, pelo menu Acção do perfil. Todas as razões se podem escolher (decisão
//! de 30/10), mas só são justas quando aconteceram (expulsões e más exibições ficam guardadas
//! em `player_log` no fim de cada jogo); a reação depende da justiça do castigo e da
//! personalidade. Regras no detalhe do 3.12.

use rusqlite::params;
use serde::Serialize;
use ts_rs::TS;

use super::Game;
use super::board_meeting::BoardRequest;
use super::market::money_text;
use crate::{Error, Result, date};

/// Castigos, do mais leve ao mais pesado: texto e semanas de salário de multa.
pub const ACTIONS: [(&str, i64); 3] =
    [("Aviso Oficial", 0), ("Multa de uma semana de salário", 1), ("Multa de duas semanas de salário", 2)];

/// As razões do CM ("Sem Razões" é sempre injusta).
const REASONS: [(&str, &str); 5] = [
    ("none", "Sem Motivo"),
    ("unprofessional", "Comportamento Pouco Profissional"),
    ("sent_off", "Expulsão em jogo anterior"),
    ("violent", "Comportamento Violento"),
    ("poor", "Atuação Fraca"),
];

/// Dias em que uma expulsão ou uma má exibição ainda justificam um castigo.
const RECENT_DAYS: i32 = 14;
/// Nota (1–10) abaixo da qual uma exibição é fraca.
const POOR_RATING: f64 = 5.5;
/// Agressividade + Maldade a partir da qual uma expulsão é comportamento violento.
const VIOLENT_TEMPER: i32 = 28;
/// Dias entre dois castigos e entre dois comentários na imprensa sobre o mesmo jogador.
const DISCIPLINE_DAYS: i32 = 7;
const PRESS_DAYS: i32 = 21;
/// Profissionalismo até ao qual o elogio, com a moral no máximo, o deixa acomodado.
const COMPLACENT_PROFESSIONALISM: i32 = 10;

/// O diálogo "Disciplinar Jogador".
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct DisciplineOptions {
    pub actions: Vec<String>,
    pub reasons: Vec<BoardRequest>,
}

/// O que interessa da personalidade para as reações.
struct Mind {
    professionalism: i32,
    temperament: i32,
    determination: i32,
    pressure: i32,
}

impl Game {
    /// No fim de um jogo do treinador: expulsões e más exibições, que podem justificar castigos.
    pub(super) fn log_match(&self, sent_off: &[i32], ratings: &[(i32, f64)]) -> Result<()> {
        let mut insert = self.world.conn.prepare_cached("INSERT INTO player_log (person_id, kind, date) VALUES (?, ?, ?)")?;
        for &id in sent_off {
            let temper: i32 = self.world.conn.query_row(
                "SELECT COALESCE(aggression, 10) + COALESCE(dirtiness, 10) FROM players WHERE person_id = ?",
                [id],
                |r| r.get(0),
            )?;
            insert.execute(params![id, if temper >= VIOLENT_TEMPER { "violent" } else { "sent_off" }, self.date])?;
        }
        for &(id, rating) in ratings {
            if rating < POOR_RATING {
                insert.execute(params![id, "poor", self.date])?;
            }
        }
        Ok(())
    }

    fn logged_since(&self, person: i32, kinds: &[&str], days: i32) -> Result<bool> {
        let since = date::add_days(&self.date, -days).unwrap_or_default();
        let list = kinds.iter().map(|k| format!("'{k}'")).collect::<Vec<_>>().join(", ");
        Ok(self.world.conn.query_row(
            &format!("SELECT COUNT(*) FROM player_log WHERE person_id = ? AND kind IN ({list}) AND date > ?"),
            params![person, since],
            |r| r.get::<_, i64>(0),
        )? > 0)
    }

    fn mind(&self, person: i32) -> Result<Mind> {
        Ok(self.world.conn.query_row(
            "SELECT COALESCE(professionalism, 10), COALESCE(temperament, 10), COALESCE(determination, 10), COALESCE(pressure, 10)
             FROM people WHERE id = ?",
            [person],
            |r| Ok(Mind { professionalism: r.get(0)?, temperament: r.get(1)?, determination: r.get(2)?, pressure: r.get(3)? }),
        )?)
    }

    fn own_player(&self, person: i32) -> Result<()> {
        let club: Option<i32> =
            self.world.conn.query_row("SELECT club_id FROM people WHERE id = ? AND is_player = 1", [person], |r| r.get(0))?;
        if club != Some(self.club_id) {
            return Err(Error::Invalid("Só para os jogadores do seu elenco.".into()));
        }
        Ok(())
    }

    /// Se a razão de um castigo aconteceu mesmo (senão o castigo é injusto).
    fn reason_happened(&self, person: i32, key: &str) -> Result<bool> {
        Ok(match key {
            "none" => false,
            "unprofessional" => {
                self.world.conn.query_row("SELECT COUNT(*) FROM unhappy WHERE person_id = ?", [person], |r| r.get::<_, i64>(0))? > 0
            }
            "sent_off" => self.logged_since(person, &["sent_off", "violent"], RECENT_DAYS)?,
            "violent" => self.logged_since(person, &["violent"], RECENT_DAYS)?,
            _ => self.logged_since(person, &["poor"], RECENT_DAYS)?,
        })
    }

    /// Os castigos e as razões de "Disciplinar Jogador": todas se escolhem; as que não
    /// aconteceram levam o aviso de que o jogador vai achar o castigo injusto.
    pub fn discipline_options(&self, person: i32) -> Result<DisciplineOptions> {
        self.own_player(person)?;
        let mut reasons = Vec::new();
        for (key, label) in REASONS {
            let fair = self.reason_happened(person, key)?;
            reasons.push(BoardRequest {
                key: key.into(),
                label: label.into(),
                available: true,
                reason: (!fair).then(|| "Não aconteceu: vai achar a punição injusta.".to_string()),
            });
        }
        Ok(DisciplineOptions { actions: ACTIONS.iter().map(|a| a.0.to_string()).collect(), reasons })
    }

    /// Aplica um castigo; devolve a reação do jogador (que chega também como mensagem).
    pub fn discipline(&mut self, person: i32, action: usize, reason: &str) -> Result<String> {
        self.own_player(person)?;
        let (label, weeks) = *ACTIONS.get(action).ok_or_else(|| Error::Invalid("Punição desconhecida.".into()))?;
        if !REASONS.iter().any(|r| r.0 == reason) {
            return Err(Error::Invalid("Motivo desconhecido.".into()));
        }
        if self.logged_since(person, &["discipline"], DISCIPLINE_DAYS)? {
            return Err(Error::Invalid("Você já puniu esse jogador há poucos dias.".into()));
        }
        let name = self.person_name(person)?;
        let m = self.mind(person)?;
        // A multa entra nas receitas do clube
        let wage: i64 = self.world.conn.query_row("SELECT COALESCE(wage, 0) FROM people WHERE id = ?", [person], |r| r.get(0))?;
        let fine = wage * weeks;
        if fine > 0 {
            self.book(self.club_id, "other", fine)?;
        }
        let fair = self.reason_happened(person, reason)?;
        let (delta, reaction) = if !fair {
            self.add_unhappy(person, "unfair")?;
            (-4 - weeks as i32, format!("{name} não entendeu a punição e se sentiu injustiçado."))
        } else if m.professionalism >= 15 {
            (1, format!("{name} aceitou a punição e promete dar a volta por cima."))
        } else if m.temperament <= 7 {
            self.add_unhappy(person, "unfair")?;
            (-3 - weeks as i32, format!("{name} reagiu mal à punição e discutiu com o treinador."))
        } else {
            (-1, format!("{name} aceitou a punição sem comentários."))
        };
        self.change_morale(person, delta);
        self.world
            .conn
            .execute("INSERT INTO player_log (person_id, kind, date) VALUES (?, 'discipline', ?)", params![person, self.date])?;
        let fined = if fine > 0 { format!(" A multa de {} entra nas contas do clube.", money_text(fine)) } else { String::new() };
        let body = format!("{label} a {name} ({}).{fined}\n\n{reaction}", REASONS.iter().find(|r| r.0 == reason).map_or("", |r| r.1));
        self.post_news_as("press", format!("{name} punido"), body);
        self.unsaved = true;
        Ok(reaction)
    }

    /// Elogiar ("praise") ou criticar ("criticise") um jogador na imprensa; devolve a reação.
    pub fn press_comment(&mut self, person: i32, kind: &str) -> Result<String> {
        self.own_player(person)?;
        if kind != "praise" && kind != "criticise" {
            return Err(Error::Invalid("Comentário desconhecido.".into()));
        }
        if self.logged_since(person, &["praise", "criticise"], PRESS_DAYS)? {
            return Err(Error::Invalid("Você já falou dele para a imprensa há pouco tempo.".into()));
        }
        let (title, reaction) = self.press_reaction(person, kind == "praise")?;
        self.world.conn.execute("INSERT INTO player_log (person_id, kind, date) VALUES (?, ?, ?)", params![person, kind, self.date])?;
        self.post_news_as("press", title, reaction.clone());
        self.unsaved = true;
        Ok(reaction)
    }

    /// O efeito de um elogio (ou de uma crítica) em público, pela personalidade: muda a moral
    /// e devolve o título e a reação para a mensagem. Também nas conferências de imprensa.
    pub(super) fn press_reaction(&mut self, person: i32, praise: bool) -> Result<(String, String)> {
        let name = self.person_name(person)?;
        let m = self.mind(person)?;
        let st = self.squads.state(person);
        let (delta, title, reaction) = if praise {
            // Só o pouco profissional, já no máximo, se acomoda
            if st.morale >= 20 && m.professionalism <= COMPLACENT_PROFESSIONALISM {
                (
                    0,
                    format!("{name} elogiado"),
                    format!("{name} agradeceu o elogio, mas já está se achando demais e pode acabar relaxando."),
                )
            } else {
                // Vale mais para quem está em baixo ou joga pouco
                let boost = if st.morale <= 8 || st.missed >= 3 { 4 } else { 2 };
                self.remove_unhappy(person, "support")?;
                (boost, format!("{name} elogiado"), format!("{name} ficou contente com os elogios do treinador na imprensa."))
            }
        } else if m.determination + m.professionalism >= 30 {
            (1, format!("{name} criticado"), format!("{name} respondeu bem às críticas do treinador e promete trabalhar mais."))
        } else if m.temperament <= 7 || m.pressure <= 7 {
            self.add_unhappy(person, "manager")?;
            (-4, format!("{name} criticado"), format!("{name} não gostou das críticas públicas do treinador e perdeu a confiança nele."))
        } else {
            self.add_unhappy(person, "support")?;
            (
                -2,
                format!("{name} criticado"),
                format!("{name} ficou abalado com as críticas do treinador e sente que não tem o apoio dele."),
            )
        };
        self.change_morale(person, delta);
        Ok((title, reaction))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PALMEIRAS: i32 = 7568;

    #[test]
    fn discipline_and_the_press() {
        let Some(path) = crate::World::locate(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = crate::TempDir::new(format!("nextcm-disciplina-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let new = crate::NewGame {
            save_name: "Disciplina".into(),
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
        let mut g = Game::create(&path, &dir, &new, 23).unwrap();
        let ids: Vec<i32> = g
            .world
            .conn
            .prepare("SELECT id FROM people WHERE club_id = ? AND is_player = 1 ORDER BY id LIMIT 4")
            .unwrap()
            .query_map([PALMEIRAS], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let (calm, hot, pro, other) = (ids[0], ids[1], ids[2], ids[3]);
        let set = |g: &Game, id: i32, sql: &str| g.world.conn.execute(&format!("UPDATE people SET {sql} WHERE id = ?"), [id]).unwrap();
        set(&g, hot, "professionalism = 5, temperament = 4, determination = 5, pressure = 5");
        set(&g, pro, "professionalism = 18, temperament = 15, determination = 18, pressure = 15");
        set(&g, calm, "professionalism = 10, temperament = 12, determination = 10, pressure = 12");

        // Todas as razões se escolhem; sem nada para castigar, todas avisam que é injusto
        let opts = g.discipline_options(hot).unwrap();
        assert_eq!(opts.actions.len(), 3);
        assert!(opts.reasons.iter().all(|r| r.available && r.reason.is_some()));
        assert!(g.discipline(hot, 0, "inventada").is_err());

        // Uma expulsão e uma má exibição no último jogo: essas razões ficam justas
        g.log_match(&[hot, pro], &[(calm, 4.8)]).unwrap();
        assert!(g.discipline_options(pro).unwrap().reasons.iter().find(|r| r.key == "sent_off").unwrap().reason.is_none());
        assert!(g.discipline_options(calm).unwrap().reasons.iter().find(|r| r.key == "poor").unwrap().reason.is_none());

        // O profissional aceita e até motiva; o de cabeça quente revolta-se; a multa entra nas contas
        let morale = |g: &Game, id: i32| g.squads.state(id).morale;
        let (p0, h0) = (morale(&g, pro), morale(&g, hot));
        let cash_of = |g: &Game| {
            g.world.conn.query_row("SELECT COALESCE(cash, 0) FROM clubs WHERE id = ?", [PALMEIRAS], |r| r.get::<_, i64>(0)).unwrap()
        };
        let cash = cash_of(&g);
        assert!(g.discipline(pro, 1, "sent_off").unwrap().contains("aceitou"));
        assert!(morale(&g, pro) > p0);
        assert!(cash_of(&g) >= cash);
        g.discipline(hot, 0, "sent_off").unwrap();
        assert!(morale(&g, hot) < h0);
        assert!(g.unhappy_reasons(hot).unwrap().iter().any(|r| r.contains("injustamente")));
        assert!(g.discipline(hot, 0, "none").is_err(), "uma suspensão de cada vez");

        // Castigar sem razão, ou por uma que não aconteceu, revolta sempre
        let c0 = morale(&g, calm);
        g.discipline(calm, 0, "none").unwrap();
        assert!(morale(&g, calm) <= c0 - 4);
        let o0 = morale(&g, other);
        assert!(g.discipline(other, 0, "violent").unwrap().contains("injustiçado"));
        assert!(morale(&g, other) <= o0 - 4);
        g.date = date::add_days(&g.date, PRESS_DAYS + 1).unwrap();

        // Imprensa: elogio sobe a moral; crítica ao determinado motiva, ao frágil abala
        let o0 = morale(&g, other);
        g.press_comment(other, "praise").unwrap();
        assert!(morale(&g, other) > o0);
        assert!(g.press_comment(other, "criticise").is_err(), "um comentário de cada vez");
        g.date = date::add_days(&g.date, PRESS_DAYS + 1).unwrap();
        let p1 = morale(&g, pro);
        assert!(g.press_comment(pro, "criticise").unwrap().contains("respondeu bem"));
        assert!(morale(&g, pro) > p1);
        g.press_comment(hot, "criticise").unwrap();
        assert!(g.unhappy_reasons(hot).unwrap().iter().any(|r| r.contains("confiança no treinador")));
        assert!(g.news().iter().any(|n| n.title.ends_with("criticado")));
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

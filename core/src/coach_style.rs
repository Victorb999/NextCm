//! O estilo de um treinador, como o perfil do CM o descreve: a tática preferida, o estilo de jogo
//! e os gostos (pressão, linha de impedimento, marcação), pelos atributos de estilo do banco. É
//! também o que o time dele faz em campo quando a IA o dirige.

use serde::Serialize;
use ts_rs::TS;

use crate::tactics::{FORMATIONS, Instructions, Mentality, Passing};

/// A partir daqui (ou até aqui) um atributo de estilo é uma preferência. Conferido com os perfis
/// do CM: Maresca (ataque 15, direto 5), Chivu (18, 11) e Guardiola (15, 17), todos com pressão
/// 15+ e impedimento 18.
const HIGH: i32 = 15;
const LOW: i32 = 5;

/// Os atributos de estilo de um treinador (1–20; vazio = sem preferência).
#[derive(Debug, Clone, Copy, Default)]
pub struct CoachStyle {
    pub formation: Option<i32>,
    pub attacking: Option<i32>,
    pub directness: Option<i32>,
    pub pressing: Option<i32>,
    pub offside: Option<i32>,
    pub marking: Option<i32>,
    pub technique: Option<i32>,
}

/// O estilo por palavras, para o perfil.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct StyleView {
    pub formation: String,
    pub style: String,
    pub habits: Vec<String>,
    pub training: String,
    /// Os jogadores-modelo ("Rodri (Volante)") e as pessoas de que gosta, só num jogo.
    pub models: Vec<String>,
    pub favourites: Vec<String>,
}

fn high(v: Option<i32>) -> bool {
    v.is_some_and(|v| v >= HIGH)
}

fn low(v: Option<i32>) -> bool {
    v.is_some_and(|v| (1..=LOW).contains(&v))
}

impl CoachStyle {
    /// Lê as colunas de `non_players`.
    pub(crate) fn from_row(r: &rusqlite::Row) -> rusqlite::Result<CoachStyle> {
        Ok(CoachStyle {
            formation: r.get("preferred_formation")?,
            attacking: r.get("attacking")?,
            directness: r.get("directness")?,
            pressing: r.get("pressing")?,
            offside: r.get("offside")?,
            marking: r.get("marking")?,
            technique: r.get("coaching_technique")?,
        })
    }

    /// A formação preferida, como índice em [`FORMATIONS`] (sem ela, o 4-4-2).
    pub fn formation_index(&self) -> usize {
        self.formation.filter(|f| (1..FORMATIONS.len() as i32).contains(f)).unwrap_or(3) as usize
    }

    /// As Instruções à Equipa que ele dá.
    pub fn instructions(&self) -> Instructions {
        Instructions {
            mentality: match self.attacking {
                a if high(a) => Mentality::Attacking,
                a if low(a) => Mentality::Defensive,
                _ => Mentality::Normal,
            },
            passing: match self.directness {
                d if high(d) => Passing::Direct,
                d if low(d) => Passing::Short,
                _ => Passing::Mixed,
            },
            pressing: high(self.pressing),
            offside_trap: high(self.offside),
            tight_marking: high(self.marking),
            ..Default::default()
        }
    }

    pub fn view(&self) -> StyleView {
        let i = self.instructions();
        let style = match (i.mentality, i.passing) {
            (Mentality::Attacking, Passing::Short) => "Prefere um estilo de ataque atrativo",
            (Mentality::Attacking, Passing::Direct) => "Prefere um estilo de ataque direto",
            (Mentality::Attacking, _) => "Prefere um estilo atacante",
            (Mentality::Defensive, Passing::Direct) => "Prefere um estilo defensivo e direto",
            (Mentality::Defensive, _) => "Prefere um estilo defensivo",
            (_, Passing::Short) => "Prefere um estilo paciente",
            (_, Passing::Direct) => "Prefere um jogo direto",
            _ => "Prefere um estilo equilibrado",
        };
        let habits = [
            (i.pressing, "Gosta que os seus jogadores pressionem o adversário"),
            (i.offside_trap, "Gosta de jogar com defesa em linha"),
            (i.tight_marking, "Gosta de marcação cerrada"),
        ];
        StyleView {
            formation: FORMATIONS[self.formation_index()].into(),
            style: style.into(),
            habits: habits.into_iter().filter(|h| h.0).map(|h| h.1.into()).collect(),
            training: if high(self.technique) { "Baseado na Técnica" } else { "Geral" }.into(),
            models: Vec::new(),
            favourites: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_match_the_cm_profiles() {
        let coach = |formation, attacking, directness, pressing, offside, marking, technique| CoachStyle {
            formation: Some(formation),
            attacking: Some(attacking),
            directness: Some(directness),
            pressing: Some(pressing),
            offside: Some(offside),
            marking: Some(marking),
            technique: Some(technique),
        };
        let habits = ["Gosta que os seus jogadores pressionem o adversário", "Gosta de jogar com defesa em linha"];
        // Maresca, Chivu e Guardiola no banco, contra os prints do CM
        for (c, formation, style, training) in [
            (coach(4, 15, 5, 15, 18, 11, 10), "4-3-3", "Prefere um estilo de ataque atrativo", "Geral"),
            (coach(2, 18, 11, 15, 18, 5, 15), "5-3-2", "Prefere um estilo atacante", "Baseado na Técnica"),
            (coach(4, 15, 17, 20, 18, 3, 12), "4-3-3", "Prefere um estilo de ataque direto", "Geral"),
        ] {
            let v = c.view();
            assert_eq!((v.formation.as_str(), v.style.as_str(), v.training.as_str()), (formation, style, training));
            assert_eq!(v.habits, habits);
        }
        assert_eq!(CoachStyle::default().instructions(), Instructions::default(), "sem atributos, joga normal");
    }
}

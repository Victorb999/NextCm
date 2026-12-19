//! A aba Regras da competição (5.0, item 7): o texto montado a partir do regulamento
//! (`core/regulations/*.json`), dos jogos da época em curso e das regras fixas do jogo
//! (pontos, desempate, súmula, cartões, janelas).

use serde::Serialize;
use ts_rs::TS;

use super::{Game, cm_date};
use crate::regulation::{self, SeasonKind, StageKind};

/// Uma secção da aba Regras: o título e as linhas.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct RuleSection {
    pub title: String,
    pub lines: Vec<String>,
}

fn section(title: &str, lines: Vec<String>) -> RuleSection {
    RuleSection { title: title.into(), lines }
}

fn turns(legs: u8) -> &'static str {
    if legs >= 2 { "em turno e returno" } else { "em turno único" }
}

impl Game {
    /// As regras de uma competição viva (vazio numa sem regulamento).
    pub fn competition_rules(&self, comp: i32) -> Vec<RuleSection> {
        let Some(reg) = regulation::get(comp) else { return Vec::new() };
        let year = self.current_season(comp);
        let mut out = Vec::new();

        let mut dates: Vec<&str> = self.year_matches(comp, year).map(|m| m.date.as_str()).collect();
        dates.sort_unstable();
        if let (Some(first), Some(last)) = (dates.first(), dates.last()) {
            out.push(section(
                "Temporada",
                vec![format!("Temporada {year}: o primeiro jogo é a {} e o último a {}.", cm_date(first), cm_date(last))],
            ));
        }

        let mut format = Vec::new();
        let mut tables = false;
        for (i, st) in reg.stages.iter().enumerate() {
            if reg.playoff_stage() == Some(i) && !self.playoff_fits(comp, year) {
                continue;
            }
            let clubs = {
                let mut ids: Vec<i32> =
                    self.year_matches(comp, year).filter(|m| m.stage as usize == i).flat_map(|m| [m.home_id, m.away_id]).collect();
                ids.sort_unstable();
                ids.dedup();
                ids.len()
            };
            let who = if clubs > 0 { format!("{clubs} clubes") } else { "Os clubes".into() };
            let head = if st.name.is_empty() { String::new() } else { format!("{}: ", st.name) };
            let line = match st.kind {
                StageKind::League => {
                    tables = true;
                    let games = clubs.saturating_sub(1) * st.legs as usize;
                    if clubs > 1 {
                        format!("{head}{who}, {games} jogos cada, todos contra todos {}.", turns(st.legs))
                    } else {
                        format!("{head}pontos corridos, todos contra todos {}.", turns(st.legs))
                    }
                }
                StageKind::LeaguePhase => {
                    tables = true;
                    format!("{head}{who} numa tabela só, {} jogos cada contra adversários sorteados por potes.", st.matchdays)
                }
                StageKind::Groups => {
                    tables = true;
                    format!("{head}grupos de {}, todos contra todos {}.", st.group_size, turns(st.legs))
                }
                StageKind::Knockout => {
                    let rounds: Vec<String> = st
                        .rounds
                        .iter()
                        .map(|r| format!("{} ({})", r.name, if r.legs >= 2 { "ida e volta" } else { "jogo único" }))
                        .collect();
                    let extra = if (1..=st.rounds.len() as i32).all(|r| regulation::extra_time(comp, i, r)) {
                        "empatado no total, prorrogação e pênaltis"
                    } else if (1..=st.rounds.len() as i32).any(|r| regulation::extra_time(comp, i, r)) {
                        "empatado no total, pênaltis (com prorrogação só em algumas fases)"
                    } else {
                        "empatado no total, direto aos pênaltis"
                    };
                    format!("{head}eliminatórias: {}; {extra}.", rounds.join(", "))
                }
            };
            format.push(line);
            if st.neutral {
                format.push("Os jogos são em campo neutro.".into());
            }
        }
        out.push(section("Formato", format));

        if tables {
            out.push(section("Pontos", vec!["Vitória: 3 pontos. Empate: 1 ponto. Derrota: nenhum.".into()]));
            out.push(section(
                "Critérios de desempate",
                vec![if reg.goal_difference_first {
                    "Pontos, depois saldo de gols, gols marcados e vitórias; por fim, o nome do clube.".into()
                } else {
                    "Pontos, depois vitórias, saldo de gols e gols marcados; por fim, o nome do clube.".into()
                }],
            ));
        }

        if let Ok(profile) = self.get_competition(comp) {
            let lines: Vec<String> = profile
                .zones
                .iter()
                .map(|z| {
                    let places = match (z.from_bottom, z.from == z.to) {
                        (false, true) => format!("{}º", z.from),
                        (false, false) => format!("{}º ao {}º", z.from, z.to),
                        (true, _) if z.to == 1 => "O último".into(),
                        (true, _) => format!("Os {} últimos", z.to),
                    };
                    format!("{places}: {}.", z.label)
                })
                .collect();
            if !lines.is_empty() {
                out.push(section("Classificação final", lines));
            }
        }

        out.push(section(
            "Súmula",
            vec![format!("11 titulares e até {} suplentes; até {} substituições por jogo.", crate::tactics::BENCH, crate::live::MAX_SUBS)],
        ));
        out.push(section(
            "Disciplina",
            vec![
                format!(
                    "{} cartões amarelos nesta competição dão 1 jogo de suspensão (a conta volta a zero).",
                    crate::squad::YELLOWS_FOR_BAN
                ),
                "Cartão vermelho: 1 jogo de suspensão nesta competição.".into(),
            ],
        ));

        // As janelas de `market::window_open`
        let windows = match reg.season {
            SeasonKind::Calendar => Some("de 1/1 a 15/3 e de 1/7 a 15/8; os empréstimos vão até 31/12"),
            SeasonKind::European => Some("de 1/7 a 31/8 e de 1/1 a 31/1; os empréstimos vão até 30/6"),
            SeasonKind::International => None,
        };
        if let Some(w) = windows {
            out.push(section("Transferências", vec![format!("Janelas de transferências e de empréstimos {w}.")]));
        }
        out
    }
}

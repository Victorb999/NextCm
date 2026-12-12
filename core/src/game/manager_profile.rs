//! O lado de cima do Currículo (5.0, item 5): os dados do treinador, o contrato e o
//! conhecimento de cada nação, como no perfil do treinador do FM08.

use rusqlite::OptionalExtension;
use serde::Serialize;
use ts_rs::TS;

use super::Game;
use super::leagues::{LeagueMode, league_nations};
use super::new_game::EXPERIENCES;
use crate::Result;
use crate::person::Knowledge;

/// O que o clube do treinador conhece dos jogadores da 1ª divisão de uma nação.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct NationKnowledge {
    pub nation_id: i32,
    pub nation: String,
    /// 0–100: conhecidos contam inteiros, os conhecidos em parte contam metade.
    pub percent: i32,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ManagerProfile {
    pub nation_id: Option<i32>,
    pub nation: Option<String>,
    pub birth_date: Option<String>,
    pub age: Option<i32>,
    pub experience: String,
    pub license: String,
    /// O clube de agora (`None` sem clube), quando entrou, o salário por semana e o fim do contrato.
    pub club: Option<crate::person::ClubRef>,
    pub joined: Option<String>,
    #[ts(type = "number")]
    pub wage: i64,
    pub expires: Option<String>,
    pub knowledge: Vec<NationKnowledge>,
}

impl Game {
    pub fn manager_profile(&self) -> Result<ManagerProfile> {
        let (nation_id, birth_date, wage, expires): (Option<i32>, Option<String>, i64, Option<String>) = self.world.conn.query_row(
            "SELECT nation_id, birth_date, COALESCE(wage, 0), contract_expires FROM people WHERE id = ?",
            [self.manager_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        let nation: Option<String> = match nation_id {
            Some(n) => self.world.conn.query_row("SELECT name FROM nations WHERE id = ?", [n], |r| r.get(0)).optional()?,
            None => None,
        };
        let experience: i32 = self.world.conn.query_row("SELECT experience FROM manager_info WHERE id = 1", [], |r| r.get(0))?;
        let sacked = self.sacked();
        let joined = if sacked { None } else { self.manager_career()?.into_iter().rev().find(|c| c.left.is_none()).map(|c| c.joined) };
        Ok(ManagerProfile {
            nation_id,
            nation,
            age: birth_date.as_deref().and_then(|b| crate::date::age(b, &self.date)),
            birth_date,
            experience: EXPERIENCES[experience.clamp(0, 4) as usize].0.into(),
            license: super::jobs::LICENSES[self.license()?.clamp(0, 4) as usize].into(),
            club: if sacked { None } else { Some(self.club(self.club_id)) },
            joined,
            wage: if sacked { 0 } else { wage },
            expires: if sacked { None } else { expires },
            knowledge: self.nation_knowledge()?,
        })
    }

    /// O conhecimento de cada nação das ligas do jogo (as que não estão fora), pelos jogadores da
    /// 1ª divisão dela (a de mais reputação), com a mesma conta dos atributos tapados
    /// ([`Game::knowledge`]); da que se conhece mais para a que se conhece menos.
    fn nation_knowledge(&self) -> Result<Vec<NationKnowledge>> {
        let mut out = Vec::new();
        let ids: Vec<String> = crate::regulation::all().iter().map(|r| r.competition.to_string()).collect();
        for n in league_nations(&self.world)? {
            if self.league_modes.get(&n.nation_id).copied().unwrap_or_default() == LeagueMode::Off {
                continue;
            }
            let players: Vec<i32> = self
                .world
                .conn
                .prepare(&format!(
                    "SELECT p.id FROM people p JOIN players pl ON pl.person_id = p.id JOIN clubs c ON c.id = p.club_id
                     WHERE c.division_id = (SELECT id FROM competitions WHERE nation_id = ?1 AND id IN ({})
                                            ORDER BY reputation DESC LIMIT 1)",
                    ids.join(",")
                ))?
                .query_map([n.nation_id], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            if players.is_empty() {
                continue;
            }
            let mut points = 0;
            for &p in &players {
                points += match self.knowledge(p)? {
                    Knowledge::Known => 2,
                    Knowledge::Partial => 1,
                    Knowledge::Unknown => 0,
                };
            }
            out.push(NationKnowledge { nation_id: n.nation_id, nation: n.name, percent: points * 50 / players.len() as i32 });
        }
        out.sort_by(|a, b| b.percent.cmp(&a.percent).then(a.nation.cmp(&b.nation)));
        Ok(out)
    }
}

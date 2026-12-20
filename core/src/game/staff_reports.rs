//! Relatórios do staff sobre um jogador do plantel (marco 3.10, passo 3): menu Acção do perfil,
//! "Pedir Relatório Médico" (fisioterapeutas) e "Pedir Relatório Preparador Físico"
//! (preparadores e o adjunto). Cada um escolhido manda a sua mensagem na hora; a opinião é mais
//! certa quanto melhor for quem a escreve. O preparador escreve um cartão como o do olheiro (o
//! "Report Card" do FM08): o último de cada um fica guardado (`staff_reports`) e aparece na aba
//! Relatórios do perfil; a mensagem traz só o resumo. Regras em docs/roadmap/3.10-olheiros-e-conhecimento.md.

use rand_chacha::ChaCha8Rng;
use rand_core::{RngCore, SeedableRng};
use rusqlite::params;
use serde::Serialize;
use ts_rs::TS;

use super::{Game, ScoutCard, cm_date};
use crate::{Error, Result};

/// Jobs em `jobs`: adjunto, preparador, fisioterapeuta e os jogadores que também o são.
const ASSISTANT: i32 = 6;
const COACH: [i32; 3] = [8, 12, 13];
const PHYSIO: [i32; 2] = [10, 14];

/// Save 84: o último cartão de cada preparador (ou adjunto) sobre cada jogador do elenco.
pub(super) const STAFF_REPORTS_SCHEMA: &str = "CREATE TABLE staff_reports (person_id INTEGER NOT NULL, staff_id INTEGER NOT NULL,
    date TEXT NOT NULL, card TEXT NOT NULL, PRIMARY KEY (person_id, staff_id));";

/// Quem do staff pode fazer um relatório.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ReportStaff {
    pub id: i32,
    pub name: String,
    pub job: String,
}

/// "Sobrenome, Nome" → "Sobrenome" (o nome comum fica como está).
fn surname(list_name: &str) -> &str {
    list_name.split(',').next().unwrap_or(list_name).trim()
}

impl Game {
    /// O staff que pode fazer o relatório: "medical" (fisioterapeutas) ou "fitness" (adjunto e
    /// preparadores), o melhor no ofício primeiro.
    pub fn report_staff(&self, kind: &str) -> Result<Vec<ReportStaff>> {
        let (jobs, skill) = match kind {
            "medical" => (PHYSIO.to_vec(), "np.physiotherapy"),
            "fitness" => ([vec![ASSISTANT], COACH.to_vec()].concat(), "np.coaching"),
            _ => return Err(Error::Invalid("Relatório desconhecido.".into())),
        };
        let list = jobs.iter().map(|j| j.to_string()).collect::<Vec<_>>().join(", ");
        Ok(self
            .world
            .conn
            .prepare(&format!(
                "SELECT p.id, p.display_name, j.name FROM people p JOIN jobs j ON j.id = p.club_job
                 LEFT JOIN non_players np ON np.person_id = p.id
                 WHERE p.club_id = ? AND p.club_job IN ({list}) ORDER BY p.club_job = {ASSISTANT} DESC, COALESCE({skill}, 10) DESC, p.id"
            ))?
            .query_map([self.club_id], |r| Ok(ReportStaff { id: r.get(0)?, name: r.get(1)?, job: r.get(2)? }))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Pede os relatórios sobre um jogador do plantel a quem foi escolhido; as mensagens chegam
    /// já. Devolve quantas chegaram.
    pub fn staff_report(&mut self, person: i32, kind: &str, staff: &[i32]) -> Result<usize> {
        let club: Option<i32> = self.world.conn.query_row("SELECT club_id FROM people WHERE id = ?", [person], |r| r.get(0))?;
        if club != Some(self.club_id) {
            return Err(Error::Invalid("Só é possível pedir relatórios sobre os jogadores do elenco.".into()));
        }
        let allowed: Vec<i32> = self.report_staff(kind)?.iter().map(|s| s.id).collect();
        let chosen: Vec<i32> = staff.iter().copied().filter(|s| allowed.contains(s)).collect();
        if chosen.is_empty() {
            return Err(Error::Invalid("Escolha quem faz o relatório.".into()));
        }
        let p = self.world.get_person(person)?;
        p.player.as_ref().ok_or_else(|| Error::Invalid("Só jogadores.".into()))?;
        let short = surname(&p.list_name).to_string();
        for &s in &chosen {
            type Row = (String, String, String, Option<i32>, Option<i32>, Option<i32>, Option<i32>);
            let (name, list_name, job, physio, judgement, potential, ca): Row = self.world.conn.query_row(
                "SELECT p.display_name, p.list_name, COALESCE(j.name, ''), np.physiotherapy, np.judgement, np.judging_potential,
                        np.current_ability
                 FROM people p LEFT JOIN jobs j ON j.id = p.club_job LEFT JOIN non_players np ON np.person_id = p.id WHERE p.id = ?",
                [s],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
            )?;
            // Os três são relativos no banco: contam como o perfil os mostra (10 sem dados)
            let shown = |v: Option<i32>| match (v, ca.filter(|c| (1..=200).contains(c))) {
                (Some(v), Some(ca)) => crate::attributes::displayed(crate::attributes::initial_intrinsic(v, ca), ca, false),
                (Some(v), None) => v,
                (None, _) => 10,
            };
            let (physio, judgement, potential) = (shown(physio), shown(judgement), shown(potential));
            let who = surname(&list_name).to_string();
            // Um sorteio fixo por quem escreve, jogador e dia
            let day = crate::date::parse(&self.date).unwrap_or(0) as u64;
            let mut rng = ChaCha8Rng::seed_from_u64((self.seed as u64) ^ (s as u64) << 20 ^ (person as u64) << 40 ^ day);
            let (title, body) = if kind == "medical" {
                (format!("{who} atualiza a situação de {short}"), self.medical_text(person, &name, &p.name, physio, &mut rng)?)
            } else {
                let mut card = self.write_scout_card(person, &name, judgement, potential)?;
                card.scout = format!("{name} ({job})");
                let json = serde_json::to_string(&card).map_err(|e| Error::Invalid(e.to_string()))?;
                self.world.conn.execute(
                    "INSERT OR REPLACE INTO staff_reports (person_id, staff_id, date, card) VALUES (?, ?, ?, ?)",
                    params![person, s, self.date, json],
                )?;
                (format!("{who} apresenta relatório sobre {short}"), fitness_summary(&card, &name, &p.name))
            };
            self.post_news(title, body, None);
        }
        self.unsaved = true;
        Ok(chosen.len())
    }

    /// Os cartões dos preparadores sobre um jogador, o mais novo primeiro.
    pub(super) fn staff_reports_on(&self, person: i32) -> Result<Vec<ScoutCard>> {
        let cards: Vec<String> = self
            .world
            .conn
            .prepare_cached("SELECT card FROM staff_reports WHERE person_id = ? ORDER BY date DESC, staff_id")?
            .query_map([person], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(cards.iter().filter_map(|c| serde_json::from_str(c).ok()).collect())
    }

    /// O médico: a lesão, o cansaço e a Propensão a Lesões (vista com o erro do médico).
    fn medical_text(&self, person: i32, physio: &str, name: &str, skill: i32, rng: &mut ChaCha8Rng) -> Result<String> {
        let st = self.squads.state(person);
        if let (Some(injury), Some(until)) = (&st.injury, &st.injury_until) {
            return Ok(format!(
                "{physio} informa que {name} está lesionado ({}) e só deve voltar em {}.",
                injury.to_lowercase(),
                cm_date(until)
            ));
        }
        let prone: i32 =
            self.world.conn.query_row("SELECT COALESCE(injury_proneness, 10) FROM players WHERE person_id = ?", [person], |r| r.get(0))?;
        // Erro de ±6 (Fisioterapia 1) a ±0 (20)
        let spread = (20 - skill.clamp(1, 20)) as f64 * 6.0 / 19.0;
        let seen = prone as f64 + ((rng.next_u64() % 2001) as f64 / 1000.0 - 1.0) * spread;
        let mut text = if seen >= 15.0 {
            format!("{physio} alerta no relatório que {name} tem tendência a se lesionar e recomenda poupar o jogador em jogos seguidos.")
        } else if seen >= 11.0 {
            format!("{physio} diz no relatório que {name} está bem fisicamente, mas é bom ficar de olho.")
        } else {
            format!("{physio} diz no relatório que não tem nenhuma preocupação com a parte física de {name}.")
        };
        if st.condition < 80 {
            text.push_str(&format!("\n\nAcrescenta que {name} está cansado ({}% de condição) e precisa de descanso.", st.condition));
        }
        Ok(text)
    }
}

/// A mensagem do preparador: as estrelas e a recomendação do cartão.
fn fitness_summary(card: &ScoutCard, coach: &str, name: &str) -> String {
    let stars = |title: &str| {
        card.sections.iter().find(|s| s.title == title).and_then(|s| s.stars).map(|n| {
            let n = n as usize;
            format!("{title}: {}{}", "★".repeat(n), "☆".repeat(5 - n))
        })
    };
    let summary: Vec<String> = ["Habilidade", "Potencial", "Recomendação"].iter().filter_map(|t| stars(t)).collect();
    let advice = card.sections.iter().find(|s| s.title == "Recomendação").and_then(|s| s.lines.first().cloned()).unwrap_or_default();
    format!(
        "{coach} fez o relatório sobre {name}. O cartão completo está na aba Relatórios do perfil.

{}

{advice}",
        summary.join(
            "
"
        )
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const PALMEIRAS: i32 = 7568;
    const BAHIA: i32 = 1193;

    #[test]
    fn staff_write_reports_on_the_squad() {
        let Some(path) = crate::World::locate(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = crate::TempDir::new(format!("nextcm-relatorios-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let new = crate::NewGame {
            save_name: "Relatórios".into(),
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
        let mut g = Game::create(&path, &dir, &new, 13).unwrap();
        let star: i32 = g
            .world
            .conn
            .query_row(
                "SELECT p.id FROM people p JOIN players pl ON pl.person_id = p.id WHERE p.club_id = ? AND p.is_player = 1
                 ORDER BY pl.current_ability DESC LIMIT 1",
                [PALMEIRAS],
                |r| r.get(0),
            )
            .unwrap();
        let physios = g.report_staff("medical").unwrap();
        let coaches = g.report_staff("fitness").unwrap();
        assert!(!physios.is_empty() && coaches.len() >= 2, "{physios:?} {coaches:?}");
        assert!(g.staff_report(star, "medical", &[]).is_err());
        let other: i32 = g
            .world
            .conn
            .query_row("SELECT id FROM people WHERE club_id <> ? AND is_player = 1 LIMIT 1", [PALMEIRAS], |r| r.get(0))
            .unwrap();
        assert!(g.staff_report(other, "medical", &[physios[0].id]).is_err(), "só do elenco");

        let before = g.news().len();
        assert_eq!(g.staff_report(star, "medical", &[physios[0].id]).unwrap(), 1);
        let ids: Vec<i32> = coaches.iter().map(|c| c.id).collect();
        assert_eq!(g.staff_report(star, "fitness", &ids).unwrap(), coaches.len());
        assert_eq!(g.news().len(), before + 1 + coaches.len());
        // Os cartões dos preparadores ficam para a aba Relatórios, um por quem escreveu
        let kept = g.staff_reports_on(star).unwrap();
        assert_eq!(kept.len(), coaches.len());
        assert!(kept[0].scout.contains('('), "{}", kept[0].scout);
        let titles: Vec<&str> = kept[0].sections.iter().map(|s| s.title.as_str()).collect();
        assert!(titles.contains(&"Treino") && !titles.contains(&"Transferência"), "{titles:?}");
        g.staff_report(star, "fitness", &ids).unwrap();
        assert_eq!(g.staff_reports_on(star).unwrap().len(), coaches.len(), "substitui o anterior");
        // Emprestado ao clube: avalia a contratação em definitivo, com o preço do clube dono
        g.world
            .conn
            .execute("INSERT INTO loans (person_id, parent_id, until, option_fee) VALUES (?, ?, '2027-06-30', 5000000)", [star, BAHIA])
            .unwrap();
        g.staff_report(star, "fitness", &ids[..1]).unwrap();
        let loaned = g.staff_reports_on(star).unwrap().into_iter().find(|c| c.scout.starts_with(&coaches[0].name)).unwrap();
        let lines = |t: &str| loaned.sections.iter().find(|s| s.title == t).expect(t).lines.join(" ");
        let deal = lines("Transferência");
        assert!(deal.contains("em definitivo") && deal.contains("vale cerca de") && deal.contains("opção de compra por €5M"), "{deal}");
        assert!(lines("Recomendação").contains("em definitivo") && !lines("Treino").is_empty());
        // Com um clube dono muito maior, ele não fica: no relatório e no contrato
        assert!(deal.contains("aceitaria ficar"), "{deal}");
        g.world.conn.execute("UPDATE clubs SET reputation = 1 WHERE id = ?", [PALMEIRAS]).unwrap();
        g.world.conn.execute("UPDATE clubs SET reputation = 10000 WHERE id = ?", [BAHIA]).unwrap();
        g.world.conn.execute("UPDATE people SET ambition = 20 WHERE id = ?", [star]).unwrap();
        g.staff_report(star, "fitness", &ids[..1]).unwrap();
        let loaned = g.staff_reports_on(star).unwrap().into_iter().find(|c| c.scout.starts_with(&coaches[0].name)).unwrap();
        let deal = loaned.sections.iter().find(|s| s.title == "Transferência").unwrap();
        assert_eq!(deal.value.as_deref(), Some("Não ficaria"), "{deal:?}");
        g.world
            .conn
            .execute(
                "INSERT INTO offers (kind, person_id, buyer, seller, fee, status, answer_on, created)
                 SELECT 'transfer', ?1, ?2, parent_id, 0, 'agreed', '2099-01-01', ?3 FROM loans WHERE person_id = ?1",
                params![star, PALMEIRAS, g.date],
            )
            .unwrap();
        let terms = g.contract_terms(star, None).unwrap();
        let reply = g.negotiate(star, &terms.role, 1, 0, 1, &Default::default()).unwrap();
        assert!(reply.over && reply.text.contains("clube menor"), "{reply:?}");
        let medical = g.news().iter().find(|n| n.title.contains("atualiza a situação")).unwrap();
        assert!(medical.body.contains("relatório"), "{}", medical.body);
        let fitness = g.news().iter().find(|n| n.title.contains("apresenta relatório")).unwrap();
        assert!(fitness.body.contains("Habilidade: ★"), "{}", fitness.body);
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

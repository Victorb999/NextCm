//! Notícias dos olheiros (3.19.1, itens 34 e 35): o resumo semanal do que as tarefas encontraram
//! (à segunda-feira) e o relatório do próximo adversário, 3 dias antes de cada jogo oficial.

use rusqlite::params;

use super::season::join_names;
use super::{Game, NewsItem};
use crate::Result;
use crate::date;
use crate::regulation::{CLUB_FRIENDLY, FRIENDLY};
use crate::tactics::{Instructions, Mentality, Passing};

/// Estrelas a partir das quais um jogador entra no resumo semanal.
const DIGEST_STARS: i32 = 4;
/// Jogadores no resumo, no máximo.
const DIGEST_MAX: usize = 15;
/// Dias antes do jogo em que chega o relatório do adversário.
const REPORT_AHEAD: i32 = 3;
/// Diferença na média dos 11 melhores CA para dizer que uma equipa é mais forte.
const STRONGER_BY: i32 = 6;

impl Game {
    /// Segunda-feira: os jogadores que as tarefas dos olheiros recomendaram nos últimos 7 dias
    /// (4 estrelas ou mais; sem o espiar o adversário). Semana sem recomendações, sem notícia.
    pub(super) fn scout_digest(&self, fresh: &mut Vec<NewsItem>, next_id: &mut i32) -> Result<()> {
        if date::weekday(&self.date) != Some(1) {
            return Ok(());
        }
        let since = date::add_days(&self.date, -7).unwrap_or_default();
        let seen: i64 = self.world.conn.query_row(
            "SELECT COUNT(DISTINCT f.person_id) FROM scout_finds f JOIN scout_tasks t ON t.slot = f.slot
             WHERE t.kind <> 'opponent' AND f.found >= ?1 AND f.found < ?2",
            params![since, self.date],
            |r| r.get(0),
        )?;
        // A posição sai das notas de cada posição (`people.positions` é a máscara, um número)
        let rows: Vec<(i32, String, i32, Option<String>, Option<i32>)> = self
            .world
            .conn
            .prepare_cached(
                "SELECT p.id, p.display_name, MAX(f.stars), p.club_id,
                        pl.pos_goalkeeper, pl.pos_sweeper, pl.pos_defender, pl.pos_defensive_midfielder,
                        pl.pos_midfielder, pl.pos_attacking_midfielder, pl.pos_attacker, pl.pos_wing_back,
                        pl.pos_right_side, pl.pos_left_side, pl.pos_central, pl.pos_free_role
                 FROM scout_finds f JOIN scout_tasks t ON t.slot = f.slot
                 JOIN people p ON p.id = f.person_id JOIN players pl ON pl.person_id = p.id
                 WHERE t.kind <> 'opponent' AND f.found >= ?1 AND f.found < ?2 AND f.stars >= ?3
                 GROUP BY p.id ORDER BY MAX(f.stars) DESC, pl.current_ability DESC, p.id",
            )?
            .query_map(params![since, self.date, DIGEST_STARS], |r| {
                let mut pos = [None; 12];
                for (i, slot) in pos.iter_mut().enumerate() {
                    *slot = r.get(4 + i)?;
                }
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, Some(crate::search::position_label(&pos)), r.get(3)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        if rows.is_empty() {
            return Ok(());
        }
        let lines: Vec<String> = rows
            .iter()
            .take(DIGEST_MAX)
            .map(|(id, name, stars, pos, club)| {
                self.cite(*id, name);
                let club = club.map_or_else(|| "sem clube".to_string(), |c| self.club(c).short_name);
                let pos = pos.as_deref().filter(|p| !p.is_empty()).map_or(String::new(), |p| format!("{p}, "));
                format!("{name} ({pos}{club}): {stars} estrelas")
            })
            .collect();
        let more = rows.len().saturating_sub(DIGEST_MAX);
        let mut body = format!("Os olheiros observaram {seen} jogadores esta semana. Recomendam:\n\n{}", lines.join("\n"));
        if more > 0 {
            body += &format!("\n\nE mais {more} nas listas dos olheiros (Pesquisa Jogador & Staff).");
        }
        fresh.push(self.news_item(*next_id, "message", "Relatório semanal dos olheiros".into(), body));
        *next_id += 1;
        Ok(())
    }

    /// O relatório do próximo adversário, 3 dias antes de cada jogo oficial do clube do
    /// treinador: a força comparada, a formação, os últimos resultados e os jogadores-chave.
    /// Assina o olheiro que espia o adversário ou, sem ele, o adjunto.
    pub(super) fn opponent_report(&self, fresh: &mut Vec<NewsItem>, next_id: &mut i32) -> Result<()> {
        let Some(day) = date::add_days(&self.date, REPORT_AHEAD) else { return Ok(()) };
        let Some(m) = self
            .matches
            .iter()
            .filter(|m| m.date == day && m.result.is_none() && m.competition_id != FRIENDLY && m.competition_id != CLUB_FRIENDLY)
            .find(|m| m.home_id == self.club_id || m.away_id == self.club_id)
        else {
            return Ok(());
        };
        let home = m.home_id == self.club_id;
        let opp = if home { m.away_id } else { m.home_id };
        let name = self.club(opp).short_name;
        let level = |club: i32| -> Result<i32> {
            Ok(self
                .world
                .conn
                .prepare_cached(
                    "SELECT COALESCE(AVG(ca), 0) FROM (SELECT pl.current_ability AS ca FROM people p JOIN players pl ON pl.person_id = p.id
                     WHERE p.club_id = ? AND p.is_player = 1 ORDER BY pl.current_ability DESC LIMIT 11)",
                )?
                .query_row([club], |r| r.get::<_, f64>(0))? as i32)
        };
        let diff = level(opp)? - level(self.club_id)?;
        let strength = match diff {
            d if d >= STRONGER_BY * 2 => "bem mais forte do que nós",
            d if d >= STRONGER_BY => "um pouco mais forte do que nós",
            d if d <= -STRONGER_BY * 2 => "bem mais fraco do que nós",
            d if d <= -STRONGER_BY => "um pouco mais fraco do que nós",
            _ => "do nosso nível",
        };
        let mut body = format!(
            "{name} ({}, {}, {}).\n\nNo papel, é um time {strength}.",
            if home { "em casa" } else { "fora" },
            self.competition_name(m.competition_id),
            super::cm_date(&m.date)
        );
        // O lugar no campeonato, se for de pontos
        if let Some(r) = self.table(m.competition_id).into_iter().find(|r| r.club.id == opp && r.played > 0) {
            body += &format!(" Está em {}.º lugar, com {} pontos em {} jogos.", r.position, r.points, r.played);
        }
        // Os últimos 5 jogos dele
        let mut played: Vec<&crate::league::Match> =
            self.matches.iter().filter(|x| x.result.is_some() && (x.home_id == opp || x.away_id == opp)).collect();
        played.sort_by(|a, b| b.date.cmp(&a.date).then(b.id.cmp(&a.id)));
        let form: Vec<String> = played
            .iter()
            .take(5)
            .rev()
            .map(|x| {
                let (h, a) = x.result.unwrap_or_default();
                let (gf, ga) = if x.home_id == opp { (h, a) } else { (a, h) };
                let other = self.club(if x.home_id == opp { x.away_id } else { x.home_id }).short_name;
                let mark = match gf.cmp(&ga) {
                    std::cmp::Ordering::Greater => "V",
                    std::cmp::Ordering::Equal => "E",
                    std::cmp::Ordering::Less => "D",
                };
                format!("{mark} {gf}-{ga} {other}")
            })
            .collect();
        if !form.is_empty() {
            body += &format!("\n\nÚltimos jogos: {}.", form.join(", "));
        }
        // A equipa que o treinador deles deve escolher
        let state = self.club_state(opp, Some(m.competition_id));
        let mut t = self.world.auto_tactics(opp, Some(&state), None)?;
        self.mark_key_players(&mut t)?;
        body += &format!("\n\nCostuma jogar no {}.", t.formation);
        let mut keys: Vec<&crate::tactics::TacticPlayer> = t.starters.iter().filter_map(|s| s.player.as_ref()).collect();
        keys.sort_by_key(|p| (!p.key, std::cmp::Reverse(p.current_ability.unwrap_or(0)), p.id));
        let keys: Vec<String> = keys
            .iter()
            .take(3)
            .map(|p| {
                let name = self.person_name(p.id).unwrap_or_else(|_| p.list_name.clone());
                match p.goals {
                    0 => format!("{name} ({})", p.position),
                    1 => format!("{name} ({}, 1 gol)", p.position),
                    g => format!("{name} ({}, {g} gols)", p.position),
                }
            })
            .collect();
        if !keys.is_empty() {
            body += &format!(" Os jogadores para ficar de olho: {}.", join_names(&keys));
        }
        let out: Vec<String> = t
            .reserves
            .iter()
            .filter(|p| p.injured || p.suspended)
            .filter(|p| p.key)
            .map(|p| self.person_name(p.id).unwrap_or_else(|_| p.list_name.clone()))
            .collect();
        if !out.is_empty() {
            body += &format!("\n\nDesfalques importantes: {}.", join_names(&out));
        }
        // O estilo: só o que as instruções e a formação mostram (o motor usa as mesmas coisas)
        let roles: Vec<&str> = t.starters.iter().map(|s| s.role.as_str()).collect();
        let style = style_sentences(&t.instructions, &roles);
        if !style.is_empty() {
            body += &format!("\n\n{}", style.join(" "));
        }
        // Quem assina: o olheiro que espia o adversário, senão o adjunto
        let scout: Option<String> = self
            .world
            .conn
            .prepare_cached(
                "SELECT p.display_name FROM scout_tasks t JOIN people p ON p.id = t.scout_id
                 WHERE t.kind = 'opponent' AND p.club_id = ? ORDER BY t.slot LIMIT 1",
            )?
            .query_row([self.club_id], |r| r.get(0))
            .ok();
        if let Some(s) = scout {
            body += &format!("\n\n{s}, olheiro");
        }
        fresh.push(self.news_item(*next_id, "message", format!("Relatório: {name}"), body));
        *next_id += 1;
        Ok(())
    }
}

/// As frases de estilo do relatório: cada instrução ligada, e "pelas pontas" com duas ou mais
/// funções de ala na escalação ("AL E", "M D"...). Sem instrução ligada, nada.
fn style_sentences(ins: &Instructions, roles: &[&str]) -> Vec<&'static str> {
    let wide = roles
        .iter()
        .filter(|r| {
            let mut it = r.split(' ');
            let (pos, side) = (it.next(), it.next());
            pos == Some("AL") || (pos == Some("M") && matches!(side, Some("E" | "D")))
        })
        .count();
    let mut out = Vec::new();
    match ins.mentality {
        Mentality::Attacking => out.push("Joga com mentalidade ofensiva."),
        Mentality::Defensive => out.push("Joga com mentalidade defensiva."),
        Mentality::Normal => {}
    }
    match ins.passing {
        Passing::Direct | Passing::Long => out.push("Prefere o jogo direto."),
        Passing::Short => out.push("Prefere o passe curto."),
        Passing::Mixed => {}
    }
    if ins.pressing {
        out.push("Pressiona alto o adversário.");
    }
    if ins.tight_marking {
        out.push("Marca de perto.");
    }
    if ins.counter_attack {
        out.push("Sai em contra-ataque.");
    }
    if ins.offside_trap {
        out.push("Usa a linha de impedimento.");
    }
    if wide >= 2 {
        out.push("Ataca pelas pontas.");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_sentences_follow_instructions_and_wingers() {
        let ins = Instructions { mentality: Mentality::Defensive, passing: Passing::Short, counter_attack: true, ..Default::default() };
        assert_eq!(
            style_sentences(&ins, &["GR", "D D", "M C", "AL E", "AL D"]),
            ["Joga com mentalidade defensiva.", "Prefere o passe curto.", "Sai em contra-ataque.", "Ataca pelas pontas."]
        );
        // Nada ligado e sem pontas: nenhuma frase
        assert!(style_sentences(&Instructions::default(), &["GR", "D C", "M C", "A C"]).is_empty());
        // Um só ala não conta como ataque pelas pontas
        assert!(!style_sentences(&Instructions::default(), &["M E", "D E"]).contains(&"Ataca pelas pontas."));
    }

    #[test]
    fn weekly_digest_names_the_position() {
        let Some(path) = crate::World::locate(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = crate::TempDir::new(format!("nextcm-digest-olheiros-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let new = crate::NewGame {
            save_name: "Relatório dos olheiros".into(),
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
        // Uma segunda-feira, com um jogador de 5 estrelas encontrado na semana
        while date::weekday(&g.date) != Some(1) {
            g.date = date::add_days(&g.date, 1).unwrap();
        }
        let player: i32 =
            g.world.conn.query_row("SELECT person_id FROM players ORDER BY current_ability DESC LIMIT 1", [], |r| r.get(0)).unwrap();
        let found = date::add_days(&g.date, -2).unwrap();
        g.world
            .conn
            .execute("INSERT OR REPLACE INTO scout_tasks (slot, scout_id, kind, started) VALUES (1, 0, 'search', ?)", [&found])
            .unwrap();
        g.world
            .conn
            .execute("INSERT INTO scout_finds (slot, person_id, found, stars) VALUES (1, ?, ?, 5)", rusqlite::params![player, found])
            .unwrap();
        let (mut fresh, mut id) = (Vec::new(), 9000);
        g.scout_digest(&mut fresh, &mut id).unwrap();
        let body = &fresh.last().expect("o relatório da semana").body;
        assert!(body.contains("5 estrelas"), "{body}");
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

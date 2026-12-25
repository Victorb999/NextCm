//! Ligações das notícias: os nomes de jogadores, staff e clubes que uma notícia cita, para a
//! tela de Notícias os mostrar como ligações (um clique abre o perfil ou o clube). Calculado
//! na hora: cada sequência de palavras do texto que comece por maiúscula é procurada nos
//! nomes da base de dados. Num nome repetido ganha a pessoa da proposta da notícia, depois a que
//! a notícia gravou ao ser escrita (`news.people`). Sem isso (as antigas): quem está perto do
//! treinador (o plantel, as transferências do dia, as outras propostas), depois o clube e, por
//! fim, quem joga num clube citado ou o mais capaz.

use std::collections::{HashMap, HashSet};

use rusqlite::OptionalExtension;
use serde::Serialize;
use ts_rs::TS;

use super::Game;
use crate::Result;

/// Save 96: as pessoas citadas por cada notícia, em JSON (`[["Marcelo", 39804]]`).
pub(super) const NEWS_PEOPLE_SCHEMA: &str = "ALTER TABLE news ADD COLUMN people TEXT NOT NULL DEFAULT '[]';";

/// Um nome numa notícia: o texto tal como aparece e o que abre.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct NewsLink {
    pub text: String,
    /// "person", "club" ou "competition"
    pub kind: String,
    pub id: i32,
}

/// O quadro ao lado do texto da notícia (como no CM): a pessoa ou o clube de que ela fala.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct NewsCard {
    /// "player", "staff" ou "club"
    pub kind: String,
    pub id: i32,
    pub name: String,
    /// O clube da pessoa (ou o próprio clube): as cores da faixa.
    pub club: Option<crate::ClubRef>,
    pub nation: Option<String>,
    pub age: Option<i32>,
    /// As siglas da posição ("MA/A DEC") ou a função do staff.
    pub role: Option<String>,
    #[ts(type = "number | null")]
    pub value: Option<i64>,
    /// Jogos, gols e nota média na temporada (jogador).
    pub apps: Option<i32>,
    pub goals: Option<i32>,
    pub rating: Option<f64>,
    /// Clube: a divisão, o lugar na classificação, gols pró e contra e a média de público.
    pub division: Option<String>,
    pub division_id: Option<i32>,
    pub position: Option<i32>,
    pub goals_for: Option<i32>,
    pub goals_against: Option<i32>,
    pub attendance: Option<i32>,
}

impl NewsCard {
    pub(crate) fn empty(kind: &str, id: i32, name: String) -> NewsCard {
        NewsCard {
            kind: kind.into(),
            id,
            name,
            club: None,
            nation: None,
            age: None,
            role: None,
            value: None,
            apps: None,
            goals: None,
            rating: None,
            division: None,
            division_id: None,
            position: None,
            goals_for: None,
            goals_against: None,
            attendance: None,
        }
    }
}

impl Game {
    /// Anota de quem é um nome que vai para um texto. O `person_name` já o faz: só é preciso
    /// para os nomes lidos direto do banco.
    pub(super) fn cite(&self, id: i32, name: &str) {
        self.cited.borrow_mut().insert(name.to_string(), id);
    }

    /// As pessoas anotadas (`cite`) que uma notícia cita.
    pub(super) fn cited_in(&self, title: &str, body: &str) -> Vec<(String, i32)> {
        let cited = self.cited.borrow();
        let mut people: Vec<(String, i32)> =
            candidates(&format!("{title}\n{body}")).into_iter().filter_map(|n| cited.get(&n).map(|&id| (n, id))).collect();
        people.sort_unstable();
        people
    }

    /// De quem fala a notícia: a primeira pessoa ou clube citado no título (senão no texto).
    pub fn news_subject(&self, news_id: i32) -> Result<Option<NewsLink>> {
        let Some(n) = self.news.iter().find(|n| n.id == news_id) else { return Ok(None) };
        let links: Vec<NewsLink> =
            self.news_links(news_id)?.into_iter().filter(|l| l.kind != "competition" && l.id != self.manager_id).collect();
        for text in [&n.title, &n.body] {
            // Num empate de posição ganha o nome mais comprido (vêm ordenados assim)
            let first = links.iter().filter_map(|l| text.find(&l.text).map(|at| (at, l))).min_by_key(|&(at, _)| at);
            if let Some((_, l)) = first {
                return Ok(Some(l.clone()));
            }
        }
        Ok(None)
    }

    /// A linha do clube no quadro: divisão, lugar e gols na liga em curso.
    pub fn club_card(&self, id: i32) -> Result<NewsCard> {
        let club = self.club(id);
        let mut card = NewsCard::empty("club", id, club.name.clone());
        let (division, nation, attendance): (Option<i32>, Option<String>, Option<i32>) = self.world.conn.query_row(
            "SELECT c.division_id, n.name, c.avg_attendance FROM clubs c LEFT JOIN nations n ON n.id = c.nation_id WHERE c.id = ?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        card.nation = nation;
        card.attendance = attendance.filter(|&a| a > 0);
        if let Some(d) = division {
            card.division = Some(self.competition_name(d).to_string());
            card.division_id = Some(d);
            if let Some(row) = self.table(d).into_iter().find(|r| r.club.id == id) {
                card.position = Some(row.position);
                card.goals_for = Some(row.goals_for);
                card.goals_against = Some(row.goals_against);
            }
        }
        card.club = Some(club);
        Ok(card)
    }

    /// As ligações de uma notícia (as mais compridas primeiro, para "Real Madrid" ganhar a "Real").
    pub fn news_links(&self, news_id: i32) -> Result<Vec<NewsLink>> {
        let Some(n) = self.news.iter().find(|n| n.id == news_id) else { return Ok(Vec::new()) };
        let names = candidates(&format!("{}\n{}", n.title, n.body));
        let conn = &self.world.conn;
        // As pessoas perto do treinador: o plantel e o staff, as das propostas, as das
        // transferências desse dia, as das listas dos olheiros e as do jogo das reservas da notícia
        let reserve_fixture = n.link.as_deref().and_then(|l| l.strip_prefix("sheet:-")).and_then(|f| f.parse::<i32>().ok()).unwrap_or(0);
        // Da menos para a mais provável: num nome repetido fica a última
        let mut near: HashMap<String, i32> = conn
            .prepare_cached(
                "SELECT p.id, p.display_name, 0 AS rank FROM people p JOIN scout_finds f ON f.person_id = p.id
                 UNION SELECT p.id, p.display_name, 1 FROM people p JOIN offers o ON o.person_id = p.id
                 UNION SELECT p.id, p.display_name, 2 FROM people p JOIN transfers t ON t.person_id = p.id WHERE t.date = ?2
                 UNION SELECT p.id, p.display_name, 3 FROM people p JOIN reserve_apps a ON a.person_id = p.id WHERE a.fixture = ?3
                 UNION SELECT id, display_name, 4 FROM people WHERE club_id = ?1
                 ORDER BY rank, 1",
            )?
            .query_map(rusqlite::params![self.club_id, n.date, reserve_fixture], |r| Ok((r.get::<_, String>(1)?, r.get(0)?)))?
            .collect::<rusqlite::Result<_>>()?;
        near.extend(n.people.iter().cloned());
        let offered = conn
            .prepare_cached("SELECT p.display_name, p.id FROM people p JOIN offers o ON o.person_id = p.id WHERE o.id = ?")?
            .query_row([n.offer_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        near.extend(offered);
        // Os clubes pelo nome e pelo nome curto (num nome repetido, o de mais reputação)
        let mut clubs: HashMap<String, (i32, i32)> = HashMap::new();
        let mut stmt = conn.prepare_cached("SELECT id, name, short_name, COALESCE(reputation, 0) FROM clubs")?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, i32>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, i32>(3)?))
        })?;
        for row in rows {
            let (id, name, short, rep) = row?;
            for name in [name, short].into_iter().flatten() {
                if names.contains(&name) {
                    let e = clubs.entry(name).or_insert((id, rep));
                    if rep > e.1 {
                        *e = (id, rep);
                    }
                }
            }
        }
        // As competições pelo nome que o jogo escreve (do regulamento ou o curto: "Serie A") e pelo do banco
        let mut comps: HashMap<String, i32> = HashMap::new();
        for (&id, name) in &self.competitions {
            if names.contains(name) {
                comps.entry(name.clone()).or_insert(id);
            }
        }
        let mut stmt = conn.prepare_cached("SELECT id, name FROM competitions")?;
        for row in stmt.query_map([], |r| Ok((r.get::<_, i32>(0)?, r.get::<_, Option<String>>(1)?)))? {
            if let (id, Some(name)) = row?
                && names.contains(&name)
            {
                comps.entry(name).or_insert(id);
            }
        }
        // O resto: qualquer pessoa com esse nome (o índice é sem maiúsculas; o 2.º "=" exige-as)
        let mut anyone = conn.prepare_cached(
            "SELECT id, club_id FROM people WHERE display_name = ?1 COLLATE NOCASE AND display_name = ?1 ORDER BY ability DESC",
        )?;
        let mut links: Vec<NewsLink> = Vec::new();
        let mut loose: Vec<usize> = Vec::new();
        for name in names {
            let link = if let Some(&id) = near.get(&name) {
                Some(("person", id))
            } else if let Some(&(id, _)) = clubs.get(&name) {
                Some(("club", id))
            } else if let Some(&id) = comps.get(&name) {
                Some(("competition", id))
            } else {
                let same: Vec<(i32, Option<i32>)> =
                    anyone.query_map([&name], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
                let cited_club = |p: &&(i32, Option<i32>)| p.1.is_some_and(|c| clubs.values().any(|v| v.0 == c));
                let found = same.iter().find(cited_club).or(same.first()).map(|p| ("person", p.0));
                if found.is_some() {
                    loose.push(links.len());
                }
                found
            };
            if let Some((kind, id)) = link {
                links.push(NewsLink { text: name, kind: kind.into(), id });
            }
        }
        // Um pedaço do nome de quem a notícia cita ("Williams" de "David Williams") é essa pessoa,
        // não outra qualquer com esse nome
        for i in loose {
            let short = &links[i].text;
            let full = links.iter().find(|l| {
                l.kind == "person"
                    && l.text.len() > short.len()
                    && l.text.split(' ').collect::<Vec<_>>().windows(short.split(' ').count()).any(|w| w.join(" ") == *short)
            });
            if let Some(id) = full.map(|l| l.id) {
                links[i].id = id;
            }
        }
        links.sort_by(|a, b| b.text.chars().count().cmp(&a.text.chars().count()).then(a.text.cmp(&b.text)));
        Ok(links)
    }
}

/// Os nomes que o texto pode citar: de uma a cinco palavras seguidas, a primeira com
/// maiúscula e com pelo menos 3 letras ao todo. Pontuação corta o nome; o ponto final
/// também, menos nas abreviaturas curtas ("Jr."). Os parênteses também, mas um curto no fim
/// fica no nome ("Central Córdoba (SdE)").
fn candidates(text: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    for part in text.split(['\n', ',', ';', ':', '"', '!', '?', '«', '»']) {
        let words: Vec<&str> = part.split_whitespace().collect();
        for start in 0..words.len() {
            let first = words[start].trim_start_matches('(');
            if !first.chars().next().is_some_and(char::is_uppercase) {
                continue;
            }
            let mut name = String::new();
            for (k, &raw) in words.iter().skip(start).take(5).enumerate() {
                if k > 0 && raw.starts_with('(') {
                    if raw.ends_with(')') && raw.chars().count() <= 8 {
                        out.insert(format!("{name} {raw}"));
                    }
                    break;
                }
                let raw = if k == 0 { first } else { raw };
                let (word, dot) = match raw.strip_suffix('.') {
                    Some(w) if w.chars().count() > 2 => (w, true),
                    _ => (raw, false),
                };
                let (word, stop) = match word.strip_suffix(')') {
                    Some(w) => (w, true),
                    None => (word, dot),
                };
                if !name.is_empty() {
                    name.push(' ');
                }
                name.push_str(word);
                if name.chars().filter(|c| c.is_alphabetic()).count() >= 3 {
                    out.insert(name.clone());
                }
                if stop {
                    break;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::candidates;
    use crate::World;
    use crate::game::Game;

    #[test]
    fn homonimos_abrem_a_pessoa_citada() {
        let Some(path) = World::locate(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = std::env::temp_dir().join(format!("nextcm-news-links-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let new = crate::NewGame {
            save_name: "Arquivo".into(),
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
        let mut g = Game::create(&path, &dir, &new, 9).unwrap();
        // Dois jogadores de fora com o mesmo nome, no Flamengo (o menos capaz) e noutro clube
        const FLAMENGO: i32 = 3675;
        let of = |g: &Game, club: i32, order: &str| -> i32 {
            let sql = format!("SELECT id FROM people WHERE club_id = ? AND is_player = 1 ORDER BY ability {order}, id LIMIT 1");
            g.world.conn.query_row(&sql, [club], |r| r.get(0)).unwrap()
        };
        let other: i32 = g
            .world
            .conn
            .query_row(
                "SELECT club_id FROM people WHERE is_player = 1 AND club_id NOT IN (7568, ?) ORDER BY ability DESC LIMIT 1",
                [FLAMENGO],
                |r| r.get(0),
            )
            .unwrap();
        let (weak, strong) = (of(&g, FLAMENGO, "ASC"), of(&g, other, "DESC"));
        g.world.conn.execute("UPDATE people SET display_name = 'Xará Teste' WHERE id IN (?, ?)", [weak, strong]).unwrap();
        let mut news = Vec::new();
        for id in [weak, strong] {
            let name = g.person_name(id).unwrap();
            g.post_news_as("press", format!("Imprensa de olho em {name}"), String::new());
            news.push(g.news[0].id);
        }
        let link = |g: &Game, n: i32| g.news_links(n).unwrap().into_iter().find(|l| l.text == "Xará Teste").unwrap().id;
        assert_eq!([link(&g, news[0]), link(&g, news[1])], [weak, strong]);
        // Também depois de gravar e abrir o jogo
        g.save().unwrap();
        let save = g.path.clone();
        drop(g);
        let g = Game::load(&save).unwrap();
        assert_eq!([link(&g, news[0]), link(&g, news[1])], [weak, strong]);
        // Um save 95, sem os códigos: ganha quem joga no clube citado
        drop(g);
        let old = "ALTER TABLE news DROP COLUMN people; UPDATE game SET version = 95";
        rusqlite::Connection::open(&save).unwrap().execute_batch(old).unwrap();
        let mut g = Game::load(&save).unwrap();
        assert_eq!(link(&g, news[0]), strong);
        let club = g.club(FLAMENGO).short_name;
        g.news.iter_mut().find(|n| n.id == news[0]).unwrap().body = format!("Xará Teste, do {club}, avaliado em €700K.");
        assert_eq!(link(&g, news[0]), weak);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn nomes_candidatos() {
        let c = candidates("O Real Madrid contratou Kevin De Bruyne. Acordo com o Benfica, diz Silva Jr.");
        for name in ["Real Madrid", "Real", "Kevin De Bruyne", "De Bruyne", "Benfica", "Silva Jr.", "Acordo com o Benfica"] {
            assert!(c.contains(name), "{name}");
        }
        // Não passa do ponto final nem começa em minúscula
        assert!(!c.contains("Kevin De Bruyne Acordo"));
        assert!(!c.contains("contratou Kevin"));
        // Parênteses: o clube entre eles sem os parênteses, e o "(SdE)" curto no fim do nome
        let c = candidates("Wallace Yan (Bragantino) emprestado ao Central Córdoba (SdE)\nIván Román (Atlético Mineiro) sai");
        for name in ["Wallace Yan", "Bragantino", "Central Córdoba (SdE)", "Atlético Mineiro"] {
            assert!(c.contains(name), "{name}");
        }
        assert!(!c.contains("Wallace Yan (Bragantino)") && !c.contains("Atlético Mineiro) sai"));
    }
}

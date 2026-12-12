//! Informações do Jogo (5.0, item 4): o save, a data, o tempo de jogo, as ligas escolhidas e o
//! treinador, numa tela das Opções Jogo.

use serde::Serialize;
use ts_rs::TS;

use super::leagues::{LeagueMode, league_nations};
use super::{Game, SAVE_VERSION};
use crate::Result;

/// Uma linha rótulo–valor ("Brasil" – "Série A, Série B (jogável)").
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct DetailLine {
    pub label: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct GameDetails {
    pub name: String,
    /// O arquivo do save (só o nome).
    pub file: String,
    /// Segundos desde 1970 da última gravação (data do arquivo); `None` se ainda não há arquivo.
    #[ts(type = "number | null")]
    pub saved_at: Option<i64>,
    pub save_version: i32,
    pub date: String,
    /// Segundos com o jogo aberto, desde a criação.
    #[ts(type = "number")]
    pub play_seconds: i64,
    #[ts(type = "number")]
    pub size_bytes: i64,
    /// A nação e as divisões, "Série A, Série B (jogável)", das que não estão fora.
    pub leagues: Vec<DetailLine>,
    /// O treinador e o clube (um por treinador do save).
    pub managers: Vec<DetailLine>,
}

impl Game {
    pub fn game_details(&self) -> Result<GameDetails> {
        let meta = std::fs::metadata(&self.path).ok();
        let saved_at = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64);
        let mut leagues = Vec::new();
        for n in league_nations(&self.world)? {
            let mode = self.league_modes.get(&n.nation_id).copied().unwrap_or_default();
            let how = match mode {
                LeagueMode::Play => "jogável",
                LeagueMode::Background => "de fundo",
                LeagueMode::Off => continue,
            };
            // Só as divisões (sem copas nem estaduais), com o nome curto do jogo ("Série A")
            let divisions: Vec<&str> = crate::regulation::all()
                .iter()
                .filter(|r| r.managed && self.comp_nations.get(&r.competition) == Some(&n.nation_id))
                .map(|r| self.competition_name(r.competition))
                .collect();
            if divisions.is_empty() {
                continue;
            }
            leagues.push(DetailLine { label: n.name, value: format!("{} ({how})", divisions.join(", ")) });
        }
        let info = self.info()?;
        let manager = DetailLine {
            label: info.manager_name.clone(),
            value: if info.sacked { "Sem clube".into() } else { info.club.short_name.clone() },
        };
        Ok(GameDetails {
            name: self.name.clone(),
            file: self.path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(),
            saved_at,
            save_version: SAVE_VERSION,
            date: self.date.clone(),
            play_seconds: self.play_time(),
            size_bytes: meta.map_or(0, |m| m.len() as i64),
            leagues,
            managers: vec![manager],
        })
    }
}

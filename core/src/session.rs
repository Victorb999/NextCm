//! O que o app tem aberto: o mundo base (enciclopédia) e, se houver, um jogo em curso.
//! Usado igual pelo Tauri e pela ponte de dev, para os dois nunca divergirem.

use std::path::{Path, PathBuf};

use crate::{
    BoardConfidence, BoardRequest, BoardView, ClubFinances, ClubListItem, ClubProfile, ClubTactics, ContractReply, ContractTerms,
    DisciplineOptions, Error, Fixture, Game, GameInfo, Instructions, JobsView, LiveView, MatchPreview, NewGame, NewsItem, NumberAssign,
    OfferView, PersonProfile, ReportStaff, Result, SaveSummary, ScoutList, SearchQuery, SearchResult, Selection, SquadNumbers, StageView,
    StandingRow, TransferItem, TransferView, World, list_saves,
};

use crate::CareerClub;
use crate::ClubPreview;
use crate::CompetitionStats;
use crate::ContractExtras;
use crate::FindResult;
use crate::LeagueNation;
use crate::LineupCheck;
use crate::MatchAnalysis;
use crate::MatchSheet;
use crate::PressView;
use crate::SquadRoleView;
use crate::StaffHireView;
use crate::StatusBar;
use crate::WorldTransfers;
use crate::tactic_file::{self, SavedFile};
use crate::{AreaStrength, AwardLine, CoachAreas, ReserveLineup, TrainingPlan, TrainingView};
use crate::{DealTerms, LoanTerms};
use crate::{FriendlyClub, FriendlyDay, FriendlyGame, FriendlyInvite, TourNation};
use crate::{NewsCard, NewsLink, NewsSubs};
use crate::{TalkLine, TalkReaction, TalkView};

/// Um dia do Continuar Jogo (comando `continue_step`).
#[derive(Debug, Clone, serde::Serialize, ts_rs::TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ContinueStep {
    pub info: GameInfo,
    /// O Continuar Jogo pára aqui (notícias, o jogo do treinador ou muitos dias sem nada).
    pub stop: bool,
    /// Os resultados do dia, com os autores dos golos.
    pub results: Vec<crate::DayResult>,
}

pub struct Session {
    world_path: PathBuf,
    saves_dir: PathBuf,
    world: World,
    game: Option<Game>,
}

impl Session {
    pub fn open(world_path: &Path, saves_dir: &Path) -> Result<Session> {
        Ok(Session {
            world_path: world_path.to_path_buf(),
            saves_dir: saves_dir.to_path_buf(),
            world: World::open(world_path)?,
            game: None,
        })
    }

    /// A sessão partilhada pelos comandos. Se um comando entrou em pânico com ela na mão, o jogo pode ter
    /// ficado a meio: fecha-o (o SQLite desfaz o que não foi salvo) e o app volta a funcionar.
    pub fn lock(m: &std::sync::Mutex<Session>) -> std::result::Result<std::sync::MutexGuard<'_, Session>, String> {
        match m.lock() {
            Ok(s) => Ok(s),
            Err(poisoned) => {
                poisoned.into_inner().close_game();
                m.clear_poison();
                Err("O jogo encontrou um erro: carregue o último save.".into())
            }
        }
    }

    /// Banco para as consultas: o do jogo aberto (vê o treinador no clube) ou o mundo base.
    pub fn db(&self) -> &World {
        self.game.as_ref().map_or(&self.world, |g| g.world())
    }

    fn game(&self) -> Result<&Game> {
        self.game.as_ref().ok_or_else(|| Error::Invalid("Nenhum jogo aberto.".into()))
    }

    fn game_mut(&mut self) -> Result<&mut Game> {
        self.game.as_mut().ok_or_else(|| Error::Invalid("Nenhum jogo aberto.".into()))
    }

    /// Pesquisa Jogador & Staff, com os valores na data do jogo.
    pub fn search_people(&self, q: &SearchQuery) -> Result<SearchResult> {
        match &self.game {
            Some(g) => {
                let mut q = q.clone();
                if q.injured.is_some() {
                    q.injured_ids = g.injured_ids();
                }
                if q.interested == Some(true) {
                    q.unwilling = g.unwilling_sql()?;
                }
                let mut r = g.world().search_people_on(&q, g.date())?;
                g.tag_people(&mut r.items)?;
                Ok(r)
            }
            None => self.world.search_people(q),
        }
    }

    /// O Procurar: clubes, nações, competições, jogadores e staff com o nome escrito.
    pub fn find(&self, text: String) -> Result<FindResult> {
        let mut out = self.db().find_places(&text)?;
        if text.trim().chars().count() < crate::search::FIND_MIN {
            return Ok(out);
        }
        let people = |kind| -> Result<Vec<_>> {
            let q = SearchQuery { text: Some(text.trim().to_string()), kind: Some(kind), limit: Some(15), ..Default::default() };
            Ok(self.search_people(&q)?.items)
        };
        out.players = people(crate::PersonKind::Players)?;
        out.staff = people(crate::PersonKind::Staff)?;
        Ok(out)
    }

    /// Perfil com o estado do jogador no jogo em curso (condição, moral, lesão...).
    pub fn get_person(&self, id: i32) -> Result<PersonProfile> {
        let mut p = self.db().get_person(id)?;
        p.status = self.game.as_ref().and_then(|g| g.player_status(id));
        // O valor muda com a idade e o contrato: na data do jogo
        if let (Some(g), Some(player)) = (&self.game, &mut p.player) {
            player.value = g.world().market_value_of(id, g.date())?;
        }
        // Os atributos que o clube do treinador não conhece
        if let Some(g) = &self.game {
            g.mask_profile(&mut p)?;
            g.fill_record(&mut p)?;
        }
        Ok(p)
    }

    /// Clube com o estado do plantel no jogo em curso (condição, contrato, forma, Inf...).
    pub fn get_club(&self, id: i32) -> Result<ClubProfile> {
        let mut c = self.db().get_club(id)?;
        if let Some(g) = &self.game {
            g.fill_squad(&mut c)?;
        }
        Ok(c)
    }

    /// Tácticas de um clube; no jogo em curso, a do treinador é editável.
    pub fn get_club_tactics(&self, id: i32) -> Result<ClubTactics> {
        match &self.game {
            Some(g) => g.club_tactics(id),
            None => self.world.get_club_tactics(id),
        }
    }

    /// Como fica a equipa do treinador com esta escolha (sem gravar).
    pub fn preview_tactics(&self, selection: &Selection) -> Result<ClubTactics> {
        self.game()?.preview_selection(selection)
    }

    /// Põe ou tira um jogador da escolha (sem gravar).
    pub fn toggle_player(&self, selection: &Selection, player: i32) -> Result<ClubTactics> {
        self.game()?.toggle_player(selection, player)
    }

    /// As tácticas gravadas na pasta `tactics`.
    pub fn list_tactics(&self) -> Vec<SavedFile> {
        tactic_file::list_files(&tactic_file::tactics_dir(&self.saves_dir))
    }

    /// As listas de jogadores gravadas na pasta `lists`.
    pub fn list_lists(&self) -> Vec<SavedFile> {
        tactic_file::list_files(&tactic_file::lists_dir(&self.saves_dir))
    }

    /// Gravar Lista: a Lista Preferencial (`slot` 0) ou a de um olheiro (1–7), com um nome.
    pub fn save_list(&self, slot: i32, name: &str) -> Result<SavedFile> {
        let players = self.game()?.list_players(slot)?;
        tactic_file::write_list(&tactic_file::lists_dir(&self.saves_dir), &tactic_file::SavedList { name: name.into(), players })
    }

    /// Carregar Lista: junta à Lista Preferencial ou troca a lista de um olheiro.
    pub fn load_list(&mut self, slot: i32, file: &str) -> Result<()> {
        let l = tactic_file::read_list(&tactic_file::lists_dir(&self.saves_dir), file)?;
        self.game_mut()?.load_list_players(slot, &l.players)
    }

    /// Gravar Táctica: as posições, setas e instruções da escolha, com um nome.
    pub fn save_tactic(&self, selection: &Selection, name: &str) -> Result<SavedFile> {
        let t = self.game()?.preview_selection(selection)?;
        tactic_file::write_tactic(&tactic_file::tactics_dir(&self.saves_dir), &tactic_file::from_view(name, &t))
    }

    /// Carregar Táctica: a escolha com a táctica do ficheiro (sem gravar; a tela aplica-a).
    pub fn load_tactic(&self, selection: &Selection, file: &str) -> Result<Selection> {
        let t = tactic_file::read_tactic(&tactic_file::tactics_dir(&self.saves_dir), file)?;
        self.game()?.load_tactic(selection, &t)
    }

    /// Grava a escolha do treinador.
    pub fn set_tactics(&mut self, selection: Selection) -> Result<ClubTactics> {
        self.game_mut()?.set_selection(selection)
    }

    pub fn game_info(&self) -> Result<Option<GameInfo>> {
        self.game.as_ref().map(Game::info).transpose()
    }

    /// Apaga um jogo gravado (não o que está aberto).
    pub fn delete_save(&mut self, file: &str) -> Result<()> {
        if let Some(g) = &self.game
            && g.path().file_name().and_then(|n| n.to_str()) == Some(file)
        {
            return Err(Error::Invalid("Não é possível apagar o jogo que está aberto.".into()));
        }
        crate::delete_save(&self.saves_dir, file)
    }

    /// O editor não mexe no jogo que está aberto.
    fn editor_file<'a>(&self, file: &'a str) -> Result<&'a str> {
        if self.game.as_ref().is_some_and(|g| g.path().file_name().and_then(|n| n.to_str()) == Some(file)) {
            return Err(Error::Invalid("Feche o jogo antes de o editar.".into()));
        }
        Ok(file)
    }

    /// Editor de jogos salvos: procura jogadores num save fechado.
    /// O "Custom Command" do editor: os comandos e aplicá-los a uma lista de jogadores.
    pub fn editor_commands(&self) -> Result<Vec<crate::EditorCommand>> {
        Ok(crate::editor_commands())
    }

    pub fn editor_command(&self, file: String, ids: Vec<i32>, commands: Vec<String>, first_team: bool) -> Result<usize> {
        crate::editor_command(&self.saves_dir, self.editor_file(&file)?, &ids, &commands, first_team)
    }

    pub fn editor_search(&self, file: String, filter: crate::EditorFilter) -> Result<Vec<crate::EditorHit>> {
        crate::editor_search(&self.saves_dir, self.editor_file(&file)?, &filter)
    }

    /// As listas dos filtros da procura (nações, divisões, posições).
    pub fn editor_options(&self, file: String) -> Result<crate::EditorOptions> {
        crate::editor_options(&self.saves_dir, self.editor_file(&file)?)
    }

    /// Grava de uma vez tudo o que o editor acumulou (tudo ou nada).
    pub fn editor_save(&self, file: String, changes: crate::EditorChanges) -> Result<usize> {
        crate::editor_save(&self.saves_dir, self.editor_file(&file)?, &changes)
    }

    /// Exporta para CSV os jogadores da lista do editor; devolve o caminho do ficheiro.
    pub fn editor_export_csv(&self, file: String, ids: Vec<i32>) -> Result<String> {
        crate::editor_export_csv(&self.saves_dir, self.editor_file(&file)?, &ids)
    }

    pub fn editor_player(&self, file: String, id: i32) -> Result<crate::EditorPlayer> {
        crate::editor_player(&self.saves_dir, self.editor_file(&file)?, id)
    }

    /// Editor: procurar, abrir e gravar staff (não jogadores).
    pub fn editor_search_staff(&self, file: String, query: String) -> Result<Vec<crate::EditorHit>> {
        crate::editor_search_staff(&self.saves_dir, self.editor_file(&file)?, &query)
    }

    pub fn editor_staff(&self, file: String, id: i32) -> Result<crate::EditorStaff> {
        crate::editor_staff(&self.saves_dir, self.editor_file(&file)?, id)
    }

    pub fn editor_profile(&self, file: String, id: i32) -> Result<crate::EditorProfileView> {
        crate::editor_profile(&self.saves_dir, self.editor_file(&file)?, id)
    }

    pub fn editor_search_clubs(&self, file: String, query: String) -> Result<Vec<crate::EditorHit>> {
        crate::editor_search_clubs(&self.saves_dir, self.editor_file(&file)?, &query)
    }

    pub fn editor_squad(&self, file: String, club_id: i32) -> Result<Vec<crate::EditorHit>> {
        crate::editor_squad(&self.saves_dir, self.editor_file(&file)?, club_id)
    }

    pub fn editor_club(&self, file: String, id: i32) -> Result<crate::EditorClub> {
        crate::editor_club(&self.saves_dir, self.editor_file(&file)?, id)
    }

    pub fn list_saves(&self) -> Result<Vec<SaveSummary>> {
        list_saves(&self.saves_dir)
    }

    pub fn new_game(&mut self, new: &NewGame) -> Result<GameInfo> {
        // A seed só precisa variar entre jogos; a partir dela tudo é reproduzível
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as i64 & i64::MAX);
        let mut game = Game::create(&self.world_path, &self.saves_dir, new, seed)?;
        game.set_watch(true);
        game.set_fresh_draws(true);
        let info = game.info()?;
        self.game = Some(game);
        Ok(info)
    }

    /// Abre um save da pasta de saves pelo nome do arquivo (nunca um caminho qualquer).
    pub fn load_game(&mut self, file: &str) -> Result<GameInfo> {
        let name = Path::new(file).file_name().ok_or_else(|| Error::Invalid("Arquivo inválido.".into()))?;
        let mut game = Game::load(&self.saves_dir.join(name))?;
        game.set_watch(true);
        game.set_fresh_draws(true);
        game.resume_match_day()?;
        let info = game.info()?;
        self.game = Some(game);
        Ok(info)
    }

    pub fn save_game(&mut self) -> Result<GameInfo> {
        let game = self.game_mut()?;
        game.save()?;
        game.info()
    }

    /// Fecha o jogo sem gravar (as mudanças desde a última gravação perdem-se).
    pub fn close_game(&mut self) {
        self.game = None;
    }

    /// Faz o dia andar. Um erro depois de o dia já ter mexido no jogo deixa-o a meio (resultados, salários,
    /// negócios por metade): fecha o jogo, e o SQLite desfaz o que não foi salvo, em vez de deixar gravar isso.
    fn advancing<T>(&mut self, step: impl FnOnce(&mut Game) -> Result<T>) -> Result<T> {
        let game = self.game_mut()?;
        let before = game.day_mark();
        let result = step(game);
        if let Err(e) = &result
            && game.day_mark() != before
        {
            let msg = format!("{e} O dia ficou a meio: carregue o último save.");
            self.game = None;
            return Err(Error::Invalid(msg));
        }
        result
    }

    pub fn advance_day(&mut self) -> Result<GameInfo> {
        self.advancing(|game| {
            game.advance_day()?;
            game.info()
        })
    }

    pub fn set_nickname(&mut self, id: i32, nickname: String) -> Result<()> {
        self.game_mut()?.set_nickname(id, &nickname)
    }

    pub fn set_note(&mut self, id: i32, text: String) -> Result<()> {
        self.game_mut()?.set_note(id, &text)
    }

    /// A pergunta antes de dispensar (com a indemnização).
    pub fn release_question(&self, id: i32) -> Result<String> {
        self.game()?.release_question(id)
    }

    pub fn release_player(&mut self, id: i32) -> Result<String> {
        self.game_mut()?.release_player(id)
    }

    /// A ficha de um clube no Novo Jogo (antes de criar o jogo).
    pub fn club_preview(&self, id: i32) -> Result<ClubPreview> {
        crate::club_preview(&self.world, id)
    }

    /// As nações do ecrã "Escolher Campeonato(s)" (antes de criar o jogo).
    pub fn league_nations(&self) -> Result<Vec<LeagueNation>> {
        crate::league_nations(&self.world)
    }

    /// O painel "Palestra" do jogo do treinador agora.
    pub fn talk_view(&self) -> Result<TalkView> {
        self.game()?.talk_view()
    }

    /// Dá a palestra; devolve a reação de cada jogador.
    pub fn give_talk(&mut self, key: String, tone: String, person: Option<i32>) -> Result<Vec<TalkReaction>> {
        self.game_mut()?.give_talk(&key, &tone, person)
    }

    /// A palestra de uma vez: uma frase para cada jogador.
    pub fn give_talks(&mut self, tone: String, lines: Vec<TalkLine>) -> Result<Vec<TalkReaction>> {
        self.game_mut()?.give_talks(&tone, &lines)
    }

    /// "Rescindir com Clube".
    pub fn resign(&mut self) -> Result<String> {
        self.game_mut()?.resign()
    }

    /// "Retirar-se": grava e fecha o jogo.
    pub fn retire_manager(&mut self) -> Result<String> {
        let game = self.game_mut()?;
        let text = game.retire_manager()?;
        game.save()?;
        self.game = None;
        Ok(text)
    }

    /// "Ir de Férias" com as opções do diálogo.
    pub fn start_holiday(&mut self, plan: &crate::HolidayPlan) -> Result<crate::HolidayView> {
        self.game_mut()?.start_holiday(plan)
    }

    /// Um dia de férias.
    pub fn holiday_day(&mut self) -> Result<crate::HolidayView> {
        self.game_mut()?.holiday_day()
    }

    /// As férias em curso (o app reaberto a meio).
    pub fn holiday_view(&self) -> Result<crate::HolidayView> {
        self.game()?.holiday_view()
    }

    /// "Voltar das Férias".
    pub fn end_holiday(&mut self) -> Result<GameInfo> {
        self.game_mut()?.end_holiday()
    }

    /// O Currículo do treinador.
    pub fn manager_career(&self) -> Result<Vec<CareerClub>> {
        self.game()?.manager_career()
    }

    /// O Vêr Mais Dados do plantel (`kind`: "" = jogos oficiais, ou "Liga", "Taça", "Continentais").
    pub fn squad_more(&self, id: i32, kind: &str) -> Result<Vec<crate::SquadMore>> {
        self.game()?.squad_more(id, kind)
    }

    /// O Vêr Atributos do plantel e dos Treinos.
    pub fn squad_attributes(&self, id: i32) -> Result<Vec<crate::SquadAttributes>> {
        self.game()?.squad_attributes(id)
    }

    /// O Último Jogo das Tácticas de um clube.
    pub fn last_lineup(&self, id: i32) -> Result<Option<crate::LastLineup>> {
        self.game()?.last_lineup(id)
    }

    pub fn honours_board(&self, group: Option<i32>, year: Option<i32>) -> Result<crate::HonoursBoard> {
        self.game()?.honours_board(group, year)
    }

    pub fn managers_table(&self, view: String, nation: Option<i32>, page: Option<i32>) -> Result<crate::ManagersTable> {
        self.game()?.managers_table(&view, nation, page)
    }

    pub fn manager_stats(&self) -> Result<crate::ManagerStats> {
        self.game()?.manager_stats()
    }

    /// "Gravar Jogo" com outro nome: grava, copia para o ficheiro novo e continua nele.
    /// Com um ficheiro desse nome já gravado, só substitui com `overwrite`.
    pub fn save_as(&mut self, name: String, overwrite: bool) -> Result<GameInfo> {
        let stem = crate::game::file_stem(&name)?;
        let target = self.saves_dir.join(format!("{stem}.sqlite"));
        let current = self.game()?.path().to_path_buf();
        if target == current {
            self.game_mut()?.save()?;
        } else {
            if target.exists() && !overwrite {
                return Err(Error::Invalid("Arquivo Existe".into()));
            }
            // O save aberto fica como estava (o Salvar Como do CM): só a cópia leva o jogo de agora
            crate::game::remove_stale_journal(&target)?;
            self.game_mut()?.save_copy(&target)?;
            let copy = rusqlite::Connection::open(&target)?;
            copy.execute("UPDATE game SET name = ?", [name.trim()])?;
            drop(copy);
            self.game = None;
            let mut game = Game::load(&target)?;
            game.set_watch(true);
            game.set_fresh_draws(true);
            game.resume_match_day()?;
            self.game = Some(game);
        }
        self.game()?.info()
    }

    /// "Transferências": os negócios do mundo num mês ("2025-08"), página a página.
    pub fn world_transfers(&self, month: String, page: i64, kind: Option<String>) -> Result<WorldTransfers> {
        self.game()?.world_transfers(&month, page, kind.as_deref())
    }

    /// As competições com jogos acabados hoje (os resultados depois do jogo do treinador).
    pub fn day_competitions(&self) -> Result<Vec<i32>> {
        self.game()?.day_competitions()
    }

    /// Uma conferência de imprensa: as perguntas e as respostas.
    pub fn press_view(&self, id: i32) -> Result<PressView> {
        self.game()?.press_view(id)
    }

    /// As respostas do treinador na conferência (uma por pergunta).
    pub fn answer_press(&mut self, id: i32, answers: Vec<usize>) -> Result<String> {
        self.game_mut()?.answer_press(id, &answers)
    }

    /// Mandar o adjunto à conferência.
    pub fn skip_press(&mut self, id: i32) -> Result<String> {
        self.game_mut()?.skip_press(id)
    }

    /// O que confirmar (ou o que falta) na equipa antes de entrar no dia de jogo.
    pub fn lineup_check(&self) -> Result<LineupCheck> {
        self.game()?.lineup_check()
    }

    /// "Continuar Jogo": avança até o próximo evento (jogo do treinador, notícia...).
    pub fn continue_game(&mut self) -> Result<GameInfo> {
        self.advancing(|game| {
            game.advance_to_next_event()?;
            game.info()
        })
    }

    /// Um dia do Continuar Jogo: a tela repete-o até `stop`, com os resultados do dia na barra
    /// do "Processando" (`idle` = dias que já passaram sem nada).
    pub fn continue_step(&mut self, idle: i32) -> Result<ContinueStep> {
        self.advancing(|game| {
            let (_, stop) = game.advance_step(idle)?;
            Ok(ContinueStep { stop, results: game.day_results(), info: game.info()? })
        })
    }

    /// O jogo do treinador a decorrer (tela da partida).
    pub fn live_match(&self) -> Result<LiveView> {
        self.game()?.live_view()
    }

    /// A Análise do Pré-Jogo (odds, homem-chave, previsão e marcos).
    pub fn match_analysis(&self) -> Result<MatchAnalysis> {
        self.game()?.match_analysis()
    }

    /// O Pós-Jogo (o jornal, os homens-chave e os marcos cumpridos).
    pub fn match_review(&self) -> Result<crate::MatchReview> {
        self.game()?.match_review()
    }

    /// Joga o jogo do treinador até ao minuto dado.
    pub fn live_step(&mut self, minute: i32) -> Result<LiveView> {
        self.game_mut()?.live_step(minute)
    }

    pub fn live_shootout_order(&mut self, order: Vec<i32>) -> Result<LiveView> {
        self.game_mut()?.live_shootout_order(&order)
    }

    pub fn live_substitute(&mut self, out: i32, inn: i32) -> Result<LiveView> {
        self.game_mut()?.live_substitute(out, inn)
    }

    pub fn live_swap(&mut self, a: i32, b: i32) -> Result<LiveView> {
        self.game_mut()?.live_swap(a, b)
    }

    pub fn live_tactics(&self, side: i32) -> Result<ClubTactics> {
        self.game()?.live_tactics(side)
    }

    pub fn live_preview_tactics(&self, selection: &Selection) -> Result<ClubTactics> {
        self.game()?.live_preview_tactics(selection)
    }

    pub fn live_set_tactics(&mut self, selection: Selection) -> Result<LiveView> {
        self.game_mut()?.live_set_tactics(&selection)
    }

    pub fn live_instructions(&mut self, instructions: Instructions) -> Result<LiveView> {
        self.game_mut()?.live_instructions(instructions)
    }

    /// Acaba o jogo do treinador e fecha o dia (resultados, notícias).
    pub fn live_finish(&mut self) -> Result<GameInfo> {
        self.advancing(|game| {
            game.live_finish()?;
            game.info()
        })
    }

    /// Classificação real de uma competição viva; vazia sem jogo ou numa competição parada.
    pub fn league_table(&self, id: i32) -> Result<Vec<StandingRow>> {
        Ok(self.game.as_ref().map(|g| g.table(id)).unwrap_or_default())
    }

    pub fn get_competition(&self, id: i32) -> Result<crate::CompetitionProfile> {
        self.game.as_ref().map_or_else(|| self.world.get_competition(id), |g| g.get_competition(id))
    }

    /// Fases de uma competição viva na época em curso (classificações, grupos, eliminatórias).
    pub fn competition_stages(&self, id: i32) -> Result<Vec<StageView>> {
        Ok(self.game.as_ref().map(|g| g.competition_stages(id)).unwrap_or_default())
    }

    /// O lado de cima do Currículo: dados, contrato e conhecimento das nações.
    pub fn manager_profile(&self) -> Result<crate::ManagerProfile> {
        self.game()?.manager_profile()
    }

    /// Informações do Jogo (Opções Jogo).
    pub fn game_details(&self) -> Result<crate::GameDetails> {
        self.game()?.game_details()
    }

    /// Vistas da Classificação de uma fase de liga: "home", "away", "last5".
    pub fn stage_table_view(&self, id: i32, stage: i32, view: String) -> Result<Vec<StandingRow>> {
        Ok(self.game.as_ref().map(|g| g.stage_table_view(id, stage.max(0) as usize, &view)).unwrap_or_default())
    }

    /// A aba Regras de uma competição viva; vazia sem jogo.
    pub fn competition_rules(&self, id: i32) -> Result<Vec<crate::RuleSection>> {
        Ok(self.game.as_ref().map(|g| g.competition_rules(id)).unwrap_or_default())
    }

    /// Finanças de um clube no jogo em curso.
    pub fn club_finances(&self, id: i32) -> Result<ClubFinances> {
        self.game()?.club_finances(id)
    }

    /// A tela "Números Plantel" do clube do treinador.
    pub fn squad_numbers(&self) -> Result<SquadNumbers> {
        self.game()?.squad_numbers()
    }

    /// O botão Auto: números para quem não tem.
    pub fn auto_squad_numbers(&self, numbers: Vec<NumberAssign>) -> Result<Vec<NumberAssign>> {
        self.game()?.auto_squad_numbers(&numbers)
    }

    /// Grava os números escolhidos pelo treinador.
    pub fn set_squad_numbers(&mut self, numbers: Vec<NumberAssign>) -> Result<SquadNumbers> {
        self.game_mut()?.set_squad_numbers(&numbers)
    }

    /// A ficha de uma partida jogada.
    pub fn match_sheet(&self, id: i32) -> Result<MatchSheet> {
        self.game()?.match_sheet(id)
    }

    /// A tela "<Clube> - Treinos".
    pub fn training_view(&self) -> Result<TrainingView> {
        self.game()?.training_view()
    }

    /// O Ok da tela de Treinos: programas e o programa de cada jogador.
    /// Os prémios de uma competição (vazio sem jogo aberto).
    pub fn competition_awards(&self, id: i32) -> Result<Vec<AwardLine>> {
        match &self.game {
            Some(g) => g.competition_awards(id),
            None => Ok(Vec::new()),
        }
    }

    pub fn club_records(&self, id: i32) -> Result<Option<crate::game::ClubRecords>> {
        self.game.as_ref().map(|g| g.club_records(id)).transpose()
    }

    pub fn competition_records(&self, id: i32) -> Result<Vec<crate::game::RecordCategory>> {
        match &self.game {
            Some(g) => g.competition_records(id),
            None => Ok(Vec::new()),
        }
    }

    pub fn training_strength(&self, coaches: Vec<CoachAreas>) -> Result<Vec<AreaStrength>> {
        self.game()?.training_strength(&coaches)
    }

    pub fn set_training(&mut self, plan: TrainingPlan) -> Result<TrainingView> {
        self.game_mut()?.set_training(&plan)
    }

    /// A direção do clube do treinador: expectativa, confiança e orçamentos.
    pub fn board_view(&self) -> Result<BoardView> {
        self.game()?.board_view()
    }

    pub fn board_confidence(&self) -> Result<BoardConfidence> {
        self.game()?.board_confidence()
    }

    pub fn board_requests(&self) -> Result<Vec<BoardRequest>> {
        self.game()?.board_requests()
    }

    pub fn set_wage_shift(&mut self, shift: i64) -> Result<BoardView> {
        self.game_mut()?.set_wage_shift(shift)
    }

    pub fn board_request(&mut self, key: String) -> Result<String> {
        self.game_mut()?.board_request(&key)
    }

    pub fn discipline_options(&self, id: i32) -> Result<DisciplineOptions> {
        self.game()?.discipline_options(id)
    }

    pub fn discipline(&mut self, id: i32, action: usize, reason: String) -> Result<String> {
        self.game_mut()?.discipline(id, action, &reason)
    }

    pub fn jobs_view(&self, nation: Option<i32>) -> Result<JobsView> {
        self.game()?.jobs_view(nation)
    }

    pub fn apply_job(&mut self, id: i32) -> Result<String> {
        self.game_mut()?.apply_job(id)
    }

    pub fn set_reserve(&mut self, id: i32, reserve: bool) -> Result<String> {
        self.game_mut()?.set_reserve(id, reserve)
    }

    pub fn press_comment(&mut self, id: i32, kind: String) -> Result<String> {
        self.game_mut()?.press_comment(id, &kind)
    }

    pub fn league_requests(&self) -> Result<Vec<BoardRequest>> {
        self.game()?.league_requests()
    }

    pub fn league_request(&mut self, key: String) -> Result<String> {
        self.game_mut()?.league_request(&key)
    }

    /// Aba Transferência do perfil de um jogador.
    pub fn transfer_view(&self, id: i32) -> Result<TransferView> {
        self.game()?.transfer_view(id)
    }

    /// Proposta de transferência por um jogador de outro clube (ou por um livre).
    pub fn make_offer(&mut self, id: i32, terms: DealTerms) -> Result<TransferView> {
        // Quem recebe uma proposta, um pedido ou um olheiro entra na Lista Preferencial
        let g = self.game_mut()?;
        let r = g.make_offer(id, &terms)?;
        g.set_shortlist(id, true)?;
        Ok(r)
    }

    /// "Definir Função no Plantel": as funções de um jogador do plantel.
    pub fn squad_role_view(&self, id: i32) -> Result<SquadRoleView> {
        self.game()?.squad_role_view(id)
    }

    /// Muda a função no plantel de um jogador do treinador.
    pub fn set_squad_role(&mut self, id: i32, role: String) -> Result<String> {
        self.game_mut()?.set_squad_role(id, &role)
    }

    /// Oferecer a Clubes: manda a proposta de um jogador do plantel a todos os clubes.
    pub fn offer_to_clubs(&mut self, id: i32, loan: bool, fee: i64, exclude_rivals: bool) -> Result<String> {
        self.game_mut()?.offer_to_clubs(id, loan, fee, exclude_rivals)
    }

    /// Os jogadores do treinador que o clube do jogador aceita numa troca.
    pub fn exchange_candidates(&self, id: i32) -> Result<Vec<crate::ExchangeCandidate>> {
        self.game()?.exchange_candidates(id)
    }

    /// Pedido de empréstimo de um jogador de outro clube.
    pub fn ask_loan(&mut self, id: i32, terms: LoanTerms) -> Result<TransferView> {
        let g = self.game_mut()?;
        let r = g.ask_loan(id, &terms)?;
        g.set_shortlist(id, true)?;
        Ok(r)
    }

    /// "Pedir Mais" com condições numa proposta recebida.
    pub fn ask_terms(&mut self, id: i32, terms: DealTerms) -> Result<OfferView> {
        self.game_mut()?.ask_terms(id, &terms)
    }

    /// Exercer a opção de compra de um emprestado.
    pub fn exercise_option(&mut self, id: i32) -> Result<TransferView> {
        self.game_mut()?.exercise_option(id)
    }

    /// Funções no clube e o que o jogador pede pela função escolhida.
    pub fn contract_terms(&self, id: i32, role: Option<String>) -> Result<ContractTerms> {
        self.game()?.contract_terms(id, role.as_deref())
    }

    /// Proposta de contrato (renovação ou contratação).
    pub fn negotiate(&mut self, id: i32, role: String, wage: i64, bonus: i64, years: i32, extras: ContractExtras) -> Result<ContractReply> {
        let g = self.game_mut()?;
        let r = g.negotiate(id, &role, wage, bonus, years, &extras)?;
        g.set_shortlist(id, true)?;
        Ok(r)
    }

    /// Listas de transferências e de empréstimos do plantel.
    pub fn set_listing(&mut self, id: i32, transfer: bool, loan: bool, asking: Option<i64>) -> Result<TransferView> {
        self.game_mut()?.set_listing(id, transfer, loan, asking)
    }

    /// Uma proposta com o texto e os botões.
    pub fn offer_view(&self, id: i32) -> Result<OfferView> {
        self.game()?.offer_view(id)
    }

    /// Resposta do treinador numa proposta.
    pub fn scout_player(&mut self, id: i32) -> Result<String> {
        let g = self.game_mut()?;
        let r = g.scout_player(id)?;
        g.set_shortlist(id, true)?;
        Ok(r)
    }

    pub fn report_staff(&self, kind: String) -> Result<Vec<ReportStaff>> {
        self.game()?.report_staff(&kind)
    }

    pub fn staff_report(&mut self, id: i32, kind: String, staff: Vec<i32>) -> Result<usize> {
        self.game_mut()?.staff_report(id, &kind, &staff)
    }

    /// O diálogo de contrato de um membro do staff (4.0, item 24).
    pub fn staff_hire_view(&self, id: i32) -> Result<StaffHireView> {
        self.game()?.staff_hire_view(id)
    }

    pub fn offer_staff_contract(&mut self, id: i32, job: i32, wage: i64, years: i32) -> Result<String> {
        self.game_mut()?.offer_staff_contract(id, job, wage, years)
    }

    pub fn sack_staff(&mut self, id: i32) -> Result<String> {
        self.game_mut()?.sack_staff(id)
    }

    pub fn scout_list(&self, slot: i32) -> Result<ScoutList> {
        self.game()?.scout_list(slot)
    }

    pub fn assign_scout(&mut self, slot: i32, kind: String, target: Option<i32>) -> Result<ScoutList> {
        self.game_mut()?.assign_scout(slot, &kind, target)
    }

    pub fn clear_scout(&mut self, slot: i32) -> Result<ScoutList> {
        self.game_mut()?.clear_scout(slot)
    }

    /// Clubes pelo nome (para escolher o clube de um olheiro).
    pub fn search_clubs(&self, text: String) -> Result<Vec<ClubListItem>> {
        self.db().search_clubs(&text)
    }

    pub fn answer_offer(&mut self, id: i32, key: String, fee: Option<i64>) -> Result<OfferView> {
        self.game_mut()?.answer_offer(id, &key, fee)
    }

    /// "Negociar" a renovação do treinador: o salário e as temporadas que ele pede.
    pub fn ask_renewal(&mut self, id: i32, wage: i64, years: i32) -> Result<OfferView> {
        self.game_mut()?.ask_renewal(id, wage, years)
    }

    /// Entradas e saídas de um clube nos últimos 12 meses.
    /// A aba Transferências do clube, como no CM: a vista do menu Ver e a época.
    pub fn club_moves(&self, id: i32, view: String, season: Option<i32>) -> Result<crate::ClubMoves> {
        self.game()?.club_moves(id, &view, season)
    }

    pub fn send_back_loan(&mut self, id: i32) -> Result<String> {
        self.game_mut()?.send_back_loan(id)
    }

    pub fn recall_loan(&mut self, id: i32) -> Result<String> {
        self.game_mut()?.recall_loan(id)
    }

    pub fn club_transfers(&self, id: i32) -> Result<Vec<TransferItem>> {
        Ok(self.game.as_ref().map(|g| g.club_transfers(id)).transpose()?.unwrap_or_default())
    }

    /// Calendário e resultados de uma competição viva.
    pub fn list_fixtures(&self, id: i32) -> Result<Vec<Fixture>> {
        Ok(self.game.as_ref().map(|g| g.fixtures(id)).unwrap_or_default())
    }

    /// Ficha do "Próximo Jogo".
    pub fn match_preview(&self, id: i32) -> Result<MatchPreview> {
        self.game()?.match_preview(id)
    }

    /// A barra de baixo da tela `kind` (o caminho e os últimos resultados).
    pub fn status_bar(&self, kind: String, id: Option<i32>) -> Result<StatusBar> {
        self.game()?.status_bar(&kind, id)
    }

    /// Partidas de um clube, por data.
    pub fn club_fixtures(&self, id: i32) -> Result<Vec<Fixture>> {
        Ok(self.game.as_ref().map(|g| g.club_fixtures(id)).unwrap_or_default())
    }

    pub fn set_shortlist(&mut self, id: i32, on: bool) -> Result<()> {
        self.game_mut()?.set_shortlist(id, on)
    }

    pub fn reserve_lineup(&self) -> Result<ReserveLineup> {
        self.game()?.reserve_lineup()
    }

    pub fn set_reserve_rhythm(&mut self, on: bool) -> Result<ReserveLineup> {
        self.game_mut()?.set_reserve_rhythm(on)
    }

    pub fn set_reserve_picks(&mut self, ids: Vec<i32>) -> Result<ReserveLineup> {
        self.game_mut()?.set_reserve_picks(&ids)
    }

    /// A aba Estatísticas de uma competição (golos esperados, marco 4.3).
    pub fn competition_stats(&self, id: i32) -> Result<CompetitionStats> {
        self.game()?.competition_stats(id)
    }

    /// Amigáveis: os dias para escolher (com os já escolhidos).
    pub fn friendly_dates(&self, chosen: Vec<String>) -> Result<Vec<FriendlyDay>> {
        self.game()?.friendly_dates(&chosen)
    }

    /// Os países da excursão.
    pub fn tour_nations(&self) -> Result<Vec<TourNation>> {
        self.game()?.tour_nations()
    }

    /// Os clubes de um país livres nas datas escolhidas.
    pub fn friendly_clubs(&self, nation: i32, dates: Vec<String>) -> Result<Vec<FriendlyClub>> {
        self.game()?.friendly_clubs(nation, &dates)
    }

    /// Marca amigáveis ("home", "away" ou "tour").
    pub fn arrange_friendlies(&mut self, kind: String, games: Vec<FriendlyGame>) -> Result<Vec<Fixture>> {
        self.game_mut()?.arrange_friendlies(&kind, &games)
    }

    pub fn cancel_friendly(&mut self, id: i32) -> Result<()> {
        self.game_mut()?.cancel_friendly(id)
    }

    pub fn friendly_invite(&self, id: i32) -> Result<FriendlyInvite> {
        self.game()?.friendly_invite(id)
    }

    pub fn answer_friendly_invite(&mut self, id: i32, accept: bool) -> Result<FriendlyInvite> {
        self.game_mut()?.answer_friendly_invite(id, accept)
    }

    /// "Dar Folga" a quem tem saudades de casa; devolve a frase para a tela.
    pub fn give_leave(&mut self, id: i32) -> Result<String> {
        self.game_mut()?.give_leave(id)
    }

    /// O Calendário das reservas (só do clube do treinador; sem jogo, vazio).
    pub fn reserve_fixtures(&self, id: i32) -> Result<Vec<Fixture>> {
        Ok(self.game.as_ref().map(|g| g.reserve_fixtures(id)).transpose()?.unwrap_or_default())
    }

    pub fn news_subs(&self) -> Result<NewsSubs> {
        self.game()?.news_subs()
    }

    pub fn set_news_sub(&mut self, competition_id: i32, topic: String, on: bool) -> Result<()> {
        self.game_mut()?.set_news_sub(competition_id, &topic, on)
    }

    pub fn news_links(&self, id: i32) -> Result<Vec<NewsLink>> {
        self.game()?.news_links(id)
    }

    /// O quadro ao lado da notícia: a pessoa ou o clube de que ela fala (`None` sem nenhum).
    pub fn news_card(&self, id: i32) -> Result<Option<NewsCard>> {
        let game = self.game()?;
        let Some(subject) = game.news_subject(id)? else { return Ok(None) };
        if subject.kind == "club" {
            return Ok(Some(game.club_card(subject.id)?));
        }
        let p = self.get_person(subject.id)?;
        let kind = if p.player.is_some() { "player" } else { "staff" };
        let mut card = NewsCard::empty(kind, p.id, p.name.clone());
        card.club = p.club.clone();
        card.nation = p.nation.clone();
        card.age = p.age;
        match &p.player {
            Some(pl) => {
                card.role = Some(pl.position.clone());
                card.value = pl.value;
                let apps: i32 = p.season.iter().map(|s| s.apps).sum();
                card.apps = Some(apps);
                card.goals = Some(p.season.iter().map(|s| s.goals).sum());
                card.rating = (apps > 0).then(|| {
                    let total: f64 = p.season.iter().map(|s| s.rating * s.apps as f64).sum();
                    (total / apps as f64 * 100.0).round() / 100.0
                });
            }
            None => card.role = p.job.clone(),
        }
        Ok(Some(card))
    }

    pub fn list_news(&self) -> Result<Vec<NewsItem>> {
        let game = self.game()?;
        let mut news = game.news().to_vec();
        // As mensagens cuja proposta ainda espera uma resposta do treinador
        for n in &mut news {
            if let Some(o) = n.offer_id {
                n.awaiting = game.offer_view(o).is_ok_and(|v| v.actions.iter().any(|a| a.key != "withdraw"));
            }
            // As conferências de imprensa por responder
            if let Some(id) = n.link.as_deref().and_then(|l| l.strip_prefix("press:")).and_then(|i| i.parse().ok()) {
                n.awaiting = game.press_view(id).is_ok_and(|v| v.status == "pending");
            }
        }
        Ok(news)
    }

    pub fn read_news(&mut self, id: i32) -> Result<GameInfo> {
        let game = self.game_mut()?;
        game.mark_news_read(id);
        game.info()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_does_not_lock_the_session_for_good() {
        let Some(path) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let m = std::sync::Mutex::new(Session::open(&path, &std::env::temp_dir()).unwrap());
        // Um comando entra em pânico com a sessão na mão
        std::thread::scope(|s| {
            let _ = s
                .spawn(|| {
                    let _guard = m.lock().unwrap();
                    panic!("erro a meio de um comando");
                })
                .join();
        });
        assert!(m.is_poisoned());
        assert_eq!(Session::lock(&m).err().as_deref(), Some("O jogo encontrou um erro: carregue o último save."));
        assert!(Session::lock(&m).is_ok_and(|s| s.game.is_none()));
    }

    #[test]
    fn an_error_mid_day_closes_the_game_instead_of_saving_half_a_day() {
        let Some(path) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = crate::TempDir::new(format!("nextcm-meio-dia-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Session::open(&path, &dir).unwrap();
        let new = NewGame {
            save_name: "Meio dia".into(),
            first_name: "A".into(),
            last_name: "B".into(),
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
        let start = s.new_game(&new).unwrap().date;
        s.save_game().unwrap();
        // A manhã apaga da lista de transferências quem ficou sem clube: sem a tabela, falha já com o dia novo
        s.game.as_ref().unwrap().world().conn.execute_batch("DROP TABLE transfer_list").unwrap();
        let err = (0..3).find_map(|_| s.advance_day().err()).expect("a manhã falha");
        assert!(err.to_string().contains("carregue o último save"), "{err}");
        assert!(s.game.is_none(), "o jogo a meio fecha");
        // O save continua como foi gravado
        assert_eq!(s.load_game("Meio dia.sqlite").unwrap().date, start);
        drop(s);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_as_copies_and_continues_in_the_new_file() {
        let Some(path) = World::locate(Path::new(env!("CARGO_MANIFEST_DIR"))) else { return };
        let dir = crate::TempDir::new(format!("nextcm-gravar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Session::open(&path, &dir).unwrap();
        let new = NewGame {
            save_name: "Original".into(),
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
        let start = s.new_game(&new).unwrap().date;
        s.save_game().unwrap();
        // Um dia depois, Salvar Como: só a cópia leva o dia novo, o Original fica como estava
        let mut later = start.clone();
        for _ in 0..6 {
            later = s.advance_day().unwrap().date;
            if later != start {
                break;
            }
        }
        assert_ne!(later, start);
        s.save_as("Cópia".into(), false).unwrap();
        let saves = s.list_saves().unwrap();
        let date_of = |n: &str| saves.iter().find(|x| x.name == n).map(|x| x.date.clone());
        assert_eq!(date_of("Original"), Some(start.clone()), "o Original não muda");
        assert_eq!(date_of("Cópia"), Some(later.clone()));
        assert_eq!(s.game_info().unwrap().unwrap().date, later, "continua na cópia");
        // O mesmo nome outra vez: pergunta antes de substituir
        s.save_as("Original".into(), false).unwrap_err();
        s.save_as("Original".into(), true).unwrap();
        drop(s);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

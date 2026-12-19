//! Ponte HTTP só para desenvolvimento: expõe os mesmos comandos do Tauri em
//! `POST /invoke/<comando>` (corpo = argumentos em JSON), para abrir a UI no
//! navegador com `npm run dev` (o Vite repassa `/invoke` para cá).
//!
//! `cargo run -p nextcm-core --example dev_bridge` (porta 1421)

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::thread;

use nextcm_core::{DealTerms, LoanTerms};
use nextcm_core::{Instructions, NewGame, NumberAssign, SearchQuery, Selection, Session, World};
use serde_json::Value;

fn call(session: &mut Session, cmd: &str, args: &Value) -> Result<Value, String> {
    let id = || args["id"].as_i64().map(|v| v as i32).ok_or("falta id".to_string());
    let e = |e: nextcm_core::Error| e.to_string();
    let out = |v: Result<Value, serde_json::Error>| v.map_err(|e| e.to_string());
    let world = session.db();
    match cmd {
        "search_people" => {
            let q: SearchQuery = serde_json::from_value(args["query"].clone()).map_err(|e| e.to_string())?;
            out(serde_json::to_value(session.search_people(&q).map_err(e)?))
        }
        "list_nations" => out(serde_json::to_value(world.list_nations().map_err(e)?)),
        "get_person" => out(serde_json::to_value(session.get_person(id()?).map_err(e)?)),
        "get_club" => out(serde_json::to_value(session.get_club(id()?).map_err(e)?)),
        "get_club_tactics" => out(serde_json::to_value(session.get_club_tactics(id()?).map_err(e)?)),
        "preview_tactics" => {
            let sel: Selection = serde_json::from_value(args["selection"].clone()).map_err(|e| e.to_string())?;
            out(serde_json::to_value(session.preview_tactics(&sel).map_err(e)?))
        }
        "list_tactics" => out(serde_json::to_value(session.list_tactics())),
        "list_lists" => out(serde_json::to_value(session.list_lists())),
        "save_list" => {
            let slot = args["slot"].as_i64().ok_or("falta slot")? as i32;
            let name = args["name"].as_str().ok_or("falta name")?;
            out(serde_json::to_value(session.save_list(slot, name).map_err(e)?))
        }
        "load_list" => {
            let slot = args["slot"].as_i64().ok_or("falta slot")? as i32;
            let file = args["file"].as_str().ok_or("falta file")?;
            out(serde_json::to_value(session.load_list(slot, file).map_err(e)?))
        }
        "save_tactic" => {
            let sel: Selection = serde_json::from_value(args["selection"].clone()).map_err(|e| e.to_string())?;
            let name = args["name"].as_str().ok_or("falta name")?;
            out(serde_json::to_value(session.save_tactic(&sel, name).map_err(e)?))
        }
        "load_tactic" => {
            let sel: Selection = serde_json::from_value(args["selection"].clone()).map_err(|e| e.to_string())?;
            let file = args["file"].as_str().ok_or("falta file")?;
            out(serde_json::to_value(session.load_tactic(&sel, file).map_err(e)?))
        }
        "toggle_player" => {
            let sel: Selection = serde_json::from_value(args["selection"].clone()).map_err(|e| e.to_string())?;
            let player = args["player"].as_i64().ok_or("falta player")? as i32;
            out(serde_json::to_value(session.toggle_player(&sel, player).map_err(e)?))
        }
        "set_tactics" => {
            let sel: Selection = serde_json::from_value(args["selection"].clone()).map_err(|e| e.to_string())?;
            out(serde_json::to_value(session.set_tactics(sel).map_err(e)?))
        }
        "list_continents" => out(serde_json::to_value(world.list_continents().map_err(e)?)),
        "list_competitions" => out(serde_json::to_value(world.list_competitions().map_err(e)?)),
        "get_competition" => out(serde_json::to_value(session.get_competition(id()?).map_err(e)?)),
        "list_nations_full" => out(serde_json::to_value(world.list_nations_full().map_err(e)?)),
        "get_nation" => out(serde_json::to_value(world.get_nation(id()?).map_err(e)?)),
        "match_preview" => out(serde_json::to_value(session.match_preview(id()?).map_err(e)?)),
        "game_info" => out(serde_json::to_value(session.game_info().map_err(e)?)),
        "list_saves" => out(serde_json::to_value(session.list_saves().map_err(e)?)),
        "new_game" => {
            let g: NewGame = serde_json::from_value(args["game"].clone()).map_err(|e| e.to_string())?;
            out(serde_json::to_value(session.new_game(&g).map_err(e)?))
        }
        "load_game" => {
            let file = args["file"].as_str().ok_or("falta file")?;
            out(serde_json::to_value(session.load_game(file).map_err(e)?))
        }
        "delete_save" => {
            let file = args["file"].as_str().ok_or("falta file")?;
            session.delete_save(file).map_err(e)?;
            Ok(Value::Null)
        }
        "save_game" => out(serde_json::to_value(session.save_game().map_err(e)?)),
        "close_game" => {
            session.close_game();
            Ok(Value::Null)
        }
        "advance_day" => out(serde_json::to_value(session.advance_day().map_err(e)?)),
        "list_news" => out(serde_json::to_value(session.list_news().map_err(e)?)),
        "read_news" => out(serde_json::to_value(session.read_news(id()?).map_err(e)?)),
        "continue_game" => out(serde_json::to_value(session.continue_game().map_err(e)?)),
        "continue_step" => {
            let idle = args["idle"].as_i64().unwrap_or(0) as i32;
            out(serde_json::to_value(session.continue_step(idle).map_err(e)?))
        }
        "league_table" => out(serde_json::to_value(session.league_table(id()?).map_err(e)?)),
        "list_fixtures" => out(serde_json::to_value(session.list_fixtures(id()?).map_err(e)?)),
        "stage_table_view" => {
            let stage = args["stage"].as_i64().ok_or("falta stage")? as i32;
            let view = args["view"].as_str().ok_or("falta view")?.to_string();
            out(serde_json::to_value(session.stage_table_view(id()?, stage, view).map_err(e)?))
        }
        "manager_profile" => out(serde_json::to_value(session.manager_profile().map_err(e)?)),
        "game_details" => out(serde_json::to_value(session.game_details().map_err(e)?)),
        "competition_rules" => out(serde_json::to_value(session.competition_rules(id()?).map_err(e)?)),
        "competition_stages" => out(serde_json::to_value(session.competition_stages(id()?).map_err(e)?)),
        "club_finances" => out(serde_json::to_value(session.club_finances(id()?).map_err(e)?)),
        "squad_numbers" => out(serde_json::to_value(session.squad_numbers().map_err(e)?)),
        "auto_squad_numbers" | "set_squad_numbers" => {
            let numbers: Vec<NumberAssign> = serde_json::from_value(args["numbers"].clone()).map_err(|e| e.to_string())?;
            if cmd == "auto_squad_numbers" {
                out(serde_json::to_value(session.auto_squad_numbers(numbers).map_err(e)?))
            } else {
                out(serde_json::to_value(session.set_squad_numbers(numbers).map_err(e)?))
            }
        }
        "match_sheet" => out(serde_json::to_value(session.match_sheet(id()?).map_err(e)?)),
        "training_view" => out(serde_json::to_value(session.training_view().map_err(e)?)),
        "competition_awards" => out(serde_json::to_value(session.competition_awards(id()?).map_err(e)?)),
        "club_records" => out(serde_json::to_value(session.club_records(id()?).map_err(e)?)),
        "competition_records" => out(serde_json::to_value(session.competition_records(id()?).map_err(e)?)),
        "training_strength" => {
            let coaches: Vec<nextcm_core::CoachAreas> = serde_json::from_value(args["coaches"].clone()).map_err(|e| e.to_string())?;
            out(serde_json::to_value(session.training_strength(coaches).map_err(e)?))
        }
        "set_training" => {
            let plan: nextcm_core::TrainingPlan = serde_json::from_value(args["plan"].clone()).map_err(|e| e.to_string())?;
            out(serde_json::to_value(session.set_training(plan).map_err(e)?))
        }
        "board_view" => out(serde_json::to_value(session.board_view().map_err(e)?)),
        "board_confidence" => out(serde_json::to_value(session.board_confidence().map_err(e)?)),
        "board_requests" => out(serde_json::to_value(session.board_requests().map_err(e)?)),
        "league_requests" => out(serde_json::to_value(session.league_requests().map_err(e)?)),
        "discipline_options" => out(serde_json::to_value(session.discipline_options(id()?).map_err(e)?)),
        "discipline" => {
            let action = args["action"].as_u64().ok_or("falta action")? as usize;
            let reason = args["reason"].as_str().ok_or("falta reason")?.to_string();
            out(serde_json::to_value(session.discipline(id()?, action, reason).map_err(e)?))
        }
        "jobs_view" => {
            let nation = args["nation"].as_i64().map(|v| v as i32);
            out(serde_json::to_value(session.jobs_view(nation).map_err(e)?))
        }
        "apply_job" => out(serde_json::to_value(session.apply_job(id()?).map_err(e)?)),
        "news_links" => out(serde_json::to_value(session.news_links(id()?).map_err(e)?)),
        "news_card" => out(serde_json::to_value(session.news_card(id()?).map_err(e)?)),
        "news_subs" => out(serde_json::to_value(session.news_subs().map_err(e)?)),
        "set_news_sub" => {
            let comp = args["competitionId"].as_i64().ok_or("falta competitionId")? as i32;
            let topic = args["topic"].as_str().ok_or("falta topic")?.to_string();
            let on = args["on"].as_bool().ok_or("falta on")?;
            out(serde_json::to_value(session.set_news_sub(comp, topic, on).map_err(e)?))
        }
        "set_shortlist" => {
            let on = args["on"].as_bool().ok_or("falta on")?;
            out(serde_json::to_value(session.set_shortlist(id()?, on).map_err(e)?))
        }
        "reserve_lineup" => out(serde_json::to_value(session.reserve_lineup().map_err(e)?)),
        "set_reserve_rhythm" => {
            let on = args["on"].as_bool().ok_or("falta on")?;
            out(serde_json::to_value(session.set_reserve_rhythm(on).map_err(e)?))
        }
        "set_reserve_picks" => {
            let ids: Vec<i32> = serde_json::from_value(args["ids"].clone()).map_err(|e| e.to_string())?;
            out(serde_json::to_value(session.set_reserve_picks(ids).map_err(e)?))
        }
        "give_leave" => out(serde_json::to_value(session.give_leave(id()?).map_err(e)?)),
        "set_reserve" => {
            let reserve = args["reserve"].as_bool().ok_or("falta reserve")?;
            out(serde_json::to_value(session.set_reserve(id()?, reserve).map_err(e)?))
        }
        "press_comment" => {
            let kind = args["kind"].as_str().ok_or("falta kind")?.to_string();
            out(serde_json::to_value(session.press_comment(id()?, kind).map_err(e)?))
        }
        "league_request" => {
            let key = args["key"].as_str().ok_or("falta key")?.to_string();
            out(serde_json::to_value(session.league_request(key).map_err(e)?))
        }
        "set_wage_shift" => {
            let shift = args["shift"].as_i64().ok_or("falta shift")?;
            out(serde_json::to_value(session.set_wage_shift(shift).map_err(e)?))
        }
        "board_request" => {
            let key = args["key"].as_str().ok_or("falta key")?.to_string();
            out(serde_json::to_value(session.board_request(key).map_err(e)?))
        }
        "transfer_view" => out(serde_json::to_value(session.transfer_view(id()?).map_err(e)?)),
        "make_offer" => {
            let terms: DealTerms = serde_json::from_value(args["terms"].clone()).map_err(|e| e.to_string())?;
            out(serde_json::to_value(session.make_offer(id()?, terms).map_err(e)?))
        }
        "editor_search" => {
            let file = args["file"].as_str().ok_or("falta file")?.to_string();
            let filter: nextcm_core::EditorFilter = serde_json::from_value(args["filter"].clone()).map_err(|e| e.to_string())?;
            out(serde_json::to_value(session.editor_search(file, filter).map_err(e)?))
        }
        "editor_options" => {
            let file = args["file"].as_str().ok_or("falta file")?.to_string();
            out(serde_json::to_value(session.editor_options(file).map_err(e)?))
        }
        "editor_save" => {
            let file = args["file"].as_str().ok_or("falta file")?.to_string();
            let changes: nextcm_core::EditorChanges = serde_json::from_value(args["changes"].clone()).map_err(|e| e.to_string())?;
            out(serde_json::to_value(session.editor_save(file, changes).map_err(e)?))
        }
        "editor_player" => {
            let file = args["file"].as_str().ok_or("falta file")?.to_string();
            out(serde_json::to_value(session.editor_player(file, id()?).map_err(e)?))
        }
        "editor_search_staff" => {
            let file = args["file"].as_str().ok_or("falta file")?.to_string();
            let query = args["query"].as_str().unwrap_or("").to_string();
            out(serde_json::to_value(session.editor_search_staff(file, query).map_err(e)?))
        }
        "editor_staff" => {
            let file = args["file"].as_str().ok_or("falta file")?.to_string();
            out(serde_json::to_value(session.editor_staff(file, id()?).map_err(e)?))
        }
        "editor_profile" => {
            let file = args["file"].as_str().ok_or("falta file")?.to_string();
            out(serde_json::to_value(session.editor_profile(file, id()?).map_err(e)?))
        }
        "editor_search_clubs" => {
            let file = args["file"].as_str().ok_or("falta file")?.to_string();
            let query = args["query"].as_str().unwrap_or("").to_string();
            out(serde_json::to_value(session.editor_search_clubs(file, query).map_err(e)?))
        }
        "editor_export_csv" => {
            let file = args["file"].as_str().ok_or("falta file")?.to_string();
            let ids: Vec<i32> = serde_json::from_value(args["ids"].clone()).map_err(|x| x.to_string())?;
            out(serde_json::to_value(session.editor_export_csv(file, ids).map_err(e)?))
        }
        "editor_commands" => out(serde_json::to_value(session.editor_commands().map_err(e)?)),
        "editor_command" => {
            let file = args["file"].as_str().ok_or("falta file")?.to_string();
            let ids: Vec<i32> = serde_json::from_value(args["ids"].clone()).map_err(|x| x.to_string())?;
            let commands: Vec<String> = serde_json::from_value(args["commands"].clone()).map_err(|x| x.to_string())?;
            let first_team = args["firstTeam"].as_bool().unwrap_or(false);
            out(serde_json::to_value(session.editor_command(file, ids, commands, first_team).map_err(e)?))
        }
        "editor_squad" => {
            let file = args["file"].as_str().ok_or("falta file")?.to_string();
            let club_id = args["clubId"].as_i64().ok_or("falta clubId")? as i32;
            out(serde_json::to_value(session.editor_squad(file, club_id).map_err(e)?))
        }
        "editor_club" => {
            let file = args["file"].as_str().ok_or("falta file")?.to_string();
            out(serde_json::to_value(session.editor_club(file, id()?).map_err(e)?))
        }
        "competition_stats" => out(serde_json::to_value(session.competition_stats(id()?).map_err(e)?)),
        "friendly_dates" => {
            let chosen: Vec<String> = serde_json::from_value(args["chosen"].clone()).map_err(|e| e.to_string())?;
            out(serde_json::to_value(session.friendly_dates(chosen).map_err(e)?))
        }
        "tour_nations" => out(serde_json::to_value(session.tour_nations().map_err(e)?)),
        "friendly_clubs" => {
            let nation = args["nation"].as_i64().ok_or("falta nation")? as i32;
            let dates: Vec<String> = serde_json::from_value(args["dates"].clone()).map_err(|e| e.to_string())?;
            out(serde_json::to_value(session.friendly_clubs(nation, dates).map_err(e)?))
        }
        "arrange_friendlies" => {
            let kind = args["kind"].as_str().ok_or("falta kind")?.to_string();
            let games: Vec<nextcm_core::FriendlyGame> = serde_json::from_value(args["games"].clone()).map_err(|e| e.to_string())?;
            out(serde_json::to_value(session.arrange_friendlies(kind, games).map_err(e)?))
        }
        "cancel_friendly" => out(serde_json::to_value(session.cancel_friendly(id()?).map_err(e)?)),
        "friendly_invite" => out(serde_json::to_value(session.friendly_invite(id()?).map_err(e)?)),
        "answer_friendly_invite" => {
            let accept = args["accept"].as_bool().ok_or("falta accept")?;
            out(serde_json::to_value(session.answer_friendly_invite(id()?, accept).map_err(e)?))
        }
        "status_bar" => {
            let kind = args["kind"].as_str().unwrap_or("").to_string();
            let id = args["id"].as_i64().map(|v| v as i32);
            out(serde_json::to_value(session.status_bar(kind, id).map_err(e)?))
        }
        "squad_role_view" => out(serde_json::to_value(session.squad_role_view(id()?).map_err(e)?)),
        "set_squad_role" => {
            let role = args["role"].as_str().ok_or("falta role")?.to_string();
            out(serde_json::to_value(session.set_squad_role(id()?, role).map_err(e)?))
        }
        "offer_to_clubs" => {
            let loan = args["loan"].as_bool().unwrap_or(false);
            let fee = args["fee"].as_i64().unwrap_or(0);
            let rivals = args["excludeRivals"].as_bool().unwrap_or(false);
            out(serde_json::to_value(session.offer_to_clubs(id()?, loan, fee, rivals).map_err(e)?))
        }
        "exchange_candidates" => out(serde_json::to_value(session.exchange_candidates(id()?).map_err(e)?)),
        "ask_loan" => {
            let terms: LoanTerms = serde_json::from_value(args["terms"].clone()).map_err(|e| e.to_string())?;
            out(serde_json::to_value(session.ask_loan(id()?, terms).map_err(e)?))
        }
        "exercise_option" => out(serde_json::to_value(session.exercise_option(id()?).map_err(e)?)),
        "lineup_check" => out(serde_json::to_value(session.lineup_check().map_err(e)?)),
        "press_view" => out(serde_json::to_value(session.press_view(id()?).map_err(e)?)),
        "answer_press" => {
            let answers: Vec<usize> = serde_json::from_value(args["answers"].clone()).map_err(|e| e.to_string())?;
            out(serde_json::to_value(session.answer_press(id()?, answers).map_err(e)?))
        }
        "skip_press" => out(serde_json::to_value(session.skip_press(id()?).map_err(e)?)),
        "set_nickname" => {
            let nickname = args["nickname"].as_str().unwrap_or("").to_string();
            out(serde_json::to_value(session.set_nickname(id()?, nickname).map_err(e)?))
        }
        "set_note" => {
            let text = args["text"].as_str().unwrap_or("").to_string();
            out(serde_json::to_value(session.set_note(id()?, text).map_err(e)?))
        }
        "release_question" => out(serde_json::to_value(session.release_question(id()?).map_err(e)?)),
        "release_player" => out(serde_json::to_value(session.release_player(id()?).map_err(e)?)),
        "day_competitions" => out(serde_json::to_value(session.day_competitions().map_err(e)?)),
        "resign" => out(serde_json::to_value(session.resign().map_err(e)?)),
        "league_nations" => out(serde_json::to_value(session.league_nations().map_err(e)?)),
        "club_preview" => out(serde_json::to_value(session.club_preview(id()?).map_err(e)?)),
        "talk_view" => out(serde_json::to_value(session.talk_view().map_err(e)?)),
        "give_talks" => {
            let tone: String = serde_json::from_value(args["tone"].clone()).map_err(|e| e.to_string())?;
            let lines: Vec<nextcm_core::TalkLine> = serde_json::from_value(args["lines"].clone()).map_err(|e| e.to_string())?;
            out(serde_json::to_value(session.give_talks(tone, lines).map_err(e)?))
        }
        "give_talk" => {
            let key = args["key"].as_str().ok_or("falta key")?.to_string();
            let tone = args["tone"].as_str().unwrap_or("assertive").to_string();
            let person = args["person"].as_i64().map(|p| p as i32);
            out(serde_json::to_value(session.give_talk(key, tone, person).map_err(e)?))
        }
        "retire_manager" => out(serde_json::to_value(session.retire_manager().map_err(e)?)),
        "start_holiday" => {
            let plan: nextcm_core::HolidayPlan = serde_json::from_value(args["plan"].clone()).map_err(|e| e.to_string())?;
            out(serde_json::to_value(session.start_holiday(&plan).map_err(e)?))
        }
        "holiday_day" => out(serde_json::to_value(session.holiday_day().map_err(e)?)),
        "holiday_view" => out(serde_json::to_value(session.holiday_view().map_err(e)?)),
        "end_holiday" => out(serde_json::to_value(session.end_holiday().map_err(e)?)),
        "manager_career" => out(serde_json::to_value(session.manager_career().map_err(e)?)),
        "manager_stats" => out(serde_json::to_value(session.manager_stats().map_err(e)?)),
        "honours_board" => {
            let group = args.get("group").and_then(|v| v.as_i64()).map(|v| v as i32);
            let year = args.get("year").and_then(|v| v.as_i64()).map(|v| v as i32);
            out(serde_json::to_value(session.honours_board(group, year).map_err(e)?))
        }
        "managers_table" => {
            let view = args.get("view").and_then(|v| v.as_str()).unwrap_or("nation").to_string();
            let nation = args.get("nation").and_then(|v| v.as_i64()).map(|v| v as i32);
            let page = args.get("page").and_then(|v| v.as_i64()).map(|v| v as i32);
            out(serde_json::to_value(session.managers_table(view, nation, page).map_err(e)?))
        }
        "last_lineup" => out(serde_json::to_value(session.last_lineup(id()?).map_err(e)?)),
        "squad_more" => out(serde_json::to_value(session.squad_more(id()?, args["kind"].as_str().unwrap_or("")).map_err(e)?)),
        "squad_attributes" => out(serde_json::to_value(session.squad_attributes(id()?).map_err(e)?)),
        "save_as" => {
            let name = args["name"].as_str().ok_or("falta name")?.to_string();
            let overwrite = args["overwrite"].as_bool().unwrap_or(false);
            out(serde_json::to_value(session.save_as(name, overwrite).map_err(e)?))
        }
        "world_transfers" => {
            let month = args["month"].as_str().unwrap_or("").to_string();
            let page = args["page"].as_i64().unwrap_or(0);
            let kind = args["kind"].as_str().map(str::to_string);
            out(serde_json::to_value(session.world_transfers(month, page, kind).map_err(e)?))
        }
        "ask_terms" => {
            let terms: DealTerms = serde_json::from_value(args["terms"].clone()).map_err(|e| e.to_string())?;
            out(serde_json::to_value(session.ask_terms(id()?, terms).map_err(e)?))
        }
        "contract_terms" => {
            let role = args["role"].as_str().map(str::to_string);
            out(serde_json::to_value(session.contract_terms(id()?, role).map_err(e)?))
        }
        "negotiate" => {
            let role = args["role"].as_str().ok_or("falta role")?.to_string();
            let (wage, bonus) = (args["wage"].as_i64().ok_or("falta wage")?, args["bonus"].as_i64().unwrap_or(0));
            let years = args["years"].as_i64().ok_or("falta years")? as i32;
            let extras: nextcm_core::ContractExtras = serde_json::from_value(args["extras"].clone()).unwrap_or_default();
            out(serde_json::to_value(session.negotiate(id()?, role, wage, bonus, years, extras).map_err(e)?))
        }
        "set_listing" => {
            let (transfer, loan) = (args["transfer"].as_bool().unwrap_or(false), args["loan"].as_bool().unwrap_or(false));
            out(serde_json::to_value(session.set_listing(id()?, transfer, loan, args["asking"].as_i64()).map_err(e)?))
        }
        "offer_view" => out(serde_json::to_value(session.offer_view(id()?).map_err(e)?)),
        "scout_player" => out(serde_json::to_value(session.scout_player(id()?).map_err(e)?)),
        "report_staff" => {
            let kind = args["kind"].as_str().ok_or("falta kind")?.to_string();
            out(serde_json::to_value(session.report_staff(kind).map_err(e)?))
        }
        "staff_report" => {
            let kind = args["kind"].as_str().ok_or("falta kind")?.to_string();
            let staff: Vec<i32> = serde_json::from_value(args["staff"].clone()).map_err(|e| e.to_string())?;
            out(serde_json::to_value(session.staff_report(id()?, kind, staff).map_err(e)?))
        }
        "staff_hire_view" => out(serde_json::to_value(session.staff_hire_view(id()?).map_err(e)?)),
        "offer_staff_contract" => {
            let job = args["job"].as_i64().ok_or("falta job")? as i32;
            let wage = args["wage"].as_i64().ok_or("falta wage")?;
            let years = args["years"].as_i64().ok_or("falta years")? as i32;
            out(serde_json::to_value(session.offer_staff_contract(id()?, job, wage, years).map_err(e)?))
        }
        "sack_staff" => out(serde_json::to_value(session.sack_staff(id()?).map_err(e)?)),
        "scout_list" => {
            let slot = args["slot"].as_i64().ok_or("falta slot")? as i32;
            out(serde_json::to_value(session.scout_list(slot).map_err(e)?))
        }
        "assign_scout" => {
            let slot = args["slot"].as_i64().ok_or("falta slot")? as i32;
            let kind = args["kind"].as_str().ok_or("falta kind")?.to_string();
            let target = args["target"].as_i64().map(|v| v as i32);
            out(serde_json::to_value(session.assign_scout(slot, kind, target).map_err(e)?))
        }
        "clear_scout" => {
            let slot = args["slot"].as_i64().ok_or("falta slot")? as i32;
            out(serde_json::to_value(session.clear_scout(slot).map_err(e)?))
        }
        "find" => {
            let text = args["text"].as_str().unwrap_or("").to_string();
            out(serde_json::to_value(session.find(text).map_err(e)?))
        }
        "search_clubs" => {
            let text = args["text"].as_str().unwrap_or("").to_string();
            out(serde_json::to_value(session.search_clubs(text).map_err(e)?))
        }
        "answer_offer" => {
            let key = args["key"].as_str().ok_or("falta key")?.to_string();
            out(serde_json::to_value(session.answer_offer(id()?, key, args["fee"].as_i64()).map_err(e)?))
        }
        "ask_renewal" => {
            let wage = args["wage"].as_i64().ok_or("falta wage")?;
            let years = args["years"].as_i64().ok_or("falta years")? as i32;
            out(serde_json::to_value(session.ask_renewal(id()?, wage, years).map_err(e)?))
        }
        "club_transfers" => out(serde_json::to_value(session.club_transfers(id()?).map_err(e)?)),
        "recall_loan" => out(serde_json::to_value(session.recall_loan(id()?).map_err(e)?)),
        "send_back_loan" => out(serde_json::to_value(session.send_back_loan(id()?).map_err(e)?)),
        "club_moves" => {
            let view = args["view"].as_str().ok_or("falta view")?.to_string();
            let season = args["season"].as_i64().map(|v| v as i32);
            out(serde_json::to_value(session.club_moves(id()?, view, season).map_err(e)?))
        }
        "club_fixtures" => out(serde_json::to_value(session.club_fixtures(id()?).map_err(e)?)),
        "reserve_fixtures" => out(serde_json::to_value(session.reserve_fixtures(id()?).map_err(e)?)),
        "live_match" => out(serde_json::to_value(session.live_match().map_err(e)?)),
        "match_analysis" => out(serde_json::to_value(session.match_analysis().map_err(e)?)),
        "match_review" => out(serde_json::to_value(session.match_review().map_err(e)?)),
        "live_step" => {
            let minute = args["minute"].as_i64().ok_or("falta minute")? as i32;
            out(serde_json::to_value(session.live_step(minute).map_err(e)?))
        }
        "live_substitute" => {
            let (o, i) = (args["out"].as_i64().ok_or("falta out")?, args["inn"].as_i64().ok_or("falta inn")?);
            out(serde_json::to_value(session.live_substitute(o as i32, i as i32).map_err(e)?))
        }
        "live_shootout_order" => {
            let order: Vec<i32> = serde_json::from_value(args["order"].clone()).map_err(|e| e.to_string())?;
            out(serde_json::to_value(session.live_shootout_order(order).map_err(e)?))
        }
        "live_swap" => {
            let (a, b) = (args["a"].as_i64().ok_or("falta a")?, args["b"].as_i64().ok_or("falta b")?);
            out(serde_json::to_value(session.live_swap(a as i32, b as i32).map_err(e)?))
        }
        "live_instructions" => {
            let i: Instructions = serde_json::from_value(args["instructions"].clone()).map_err(|e| e.to_string())?;
            out(serde_json::to_value(session.live_instructions(i).map_err(e)?))
        }
        "live_tactics" => {
            let side = args["side"].as_i64().ok_or("falta side")? as i32;
            out(serde_json::to_value(session.live_tactics(side).map_err(e)?))
        }
        "live_preview_tactics" => {
            let sel: Selection = serde_json::from_value(args["selection"].clone()).map_err(|e| e.to_string())?;
            out(serde_json::to_value(session.live_preview_tactics(&sel).map_err(e)?))
        }
        "live_set_tactics" => {
            let sel: Selection = serde_json::from_value(args["selection"].clone()).map_err(|e| e.to_string())?;
            out(serde_json::to_value(session.live_set_tactics(sel).map_err(e)?))
        }
        "live_finish" => out(serde_json::to_value(session.live_finish().map_err(e)?)),
        _ => Err(format!("comando desconhecido: {cmd}")),
    }
}

fn main() {
    let path = World::locate(&std::env::current_dir().unwrap()).expect("data/world.sqlite não encontrado");
    // Saves de dev ficam em data/saves (fora do git, como o world.sqlite)
    let saves = path.parent().unwrap().join("saves");
    let mut session = Session::open(&path, &saves).expect("não abriu o world.sqlite");
    // `--port N` para correr ao lado de outra ponte (por omissão a 1421)
    let args: Vec<String> = std::env::args().collect();
    let port = args.iter().position(|a| a == "--port").and_then(|i| args.get(i + 1)).cloned().unwrap_or_else(|| "1421".into());
    let listener = TcpListener::bind(format!("127.0.0.1:{port}")).expect("porta ocupada");
    println!("dev_bridge em http://127.0.0.1:{port} ({})", path.display());

    // Cada conexão é lida numa thread (o navegador abre conexões ociosas que
    // travariam um loop simples); os comandos rodam aqui, pois `World` não é `Sync`.
    let (tx, rx) = mpsc::channel::<Job>();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let tx = tx.clone();
            thread::spawn(move || handle(stream, tx));
        }
    });
    for (cmd, args, reply) in rx {
        let res = match call(&mut session, &cmd, &args) {
            Ok(v) => ("200 OK", v.to_string()),
            Err(msg) => ("500 Internal Server Error", Value::String(msg).to_string()),
        };
        let _ = reply.send(res);
    }
}

type Job = (String, Value, mpsc::Sender<(&'static str, String)>);

fn handle(stream: TcpStream, tx: mpsc::Sender<Job>) {
    let mut reader = BufReader::new(&stream);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    let mut len = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':')
            && k.eq_ignore_ascii_case("content-length")
        {
            len = v.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; len];
    let _ = reader.read_exact(&mut body);

    let path = request_line.split_whitespace().nth(1).unwrap_or("");
    let cmd = path.strip_prefix("/invoke/").unwrap_or("").to_string();
    let args: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    // O passo da criação de um jogo responde já, sem esperar pelo `new_game` que está a correr
    let (status, out) = if cmd == "creation_progress" {
        ("200 OK", serde_json::to_string(&nextcm_core::progress::creation_progress()).unwrap_or_default())
    } else {
        let (reply_tx, reply_rx) = mpsc::channel();
        if tx.send((cmd, args, reply_tx)).is_err() {
            return;
        }
        let Ok(reply) = reply_rx.recv() else { return };
        reply
    };
    let mut s = &stream;
    let _ =
        write!(s, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len());
}

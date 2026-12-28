//! Horizon BedWars & Hub: pure server-side native mod (`horizon_bedwars`).
//!
//! Three isolated zones inside one Horizon server:
//! - `minecraft:overworld` / `the_nether` / `the_end`: persistent Survival (never reset!)
//! - `horizon_bedwars:lobby`: floating Hub island with mode selector menu & NPCs
//! - `horizon_bedwars:arena`: 4-team void BedWars arena with instant in-place reset

mod ai;
mod arena;
mod builtin_hub;
mod builtin_maps;
mod game;
mod hub;
mod keys;
mod model;
mod shop;
mod storage;

use model::{
    ARENA_LEVEL, GamePhase, GenScaleConfig, LOBBY_LEVEL, MenuKind, ModState, NpcKind,
    PendingAction, PlayerZone, ShopTab, TeamColor,
};
use mod_api::{
    AttackEntityEvent, BreakBlockEvent, Command, CommandArgumentValue, CommandSource,
    EntityInteractEvent, EntityPlaceEvent, ExplosionDetonateEvent, Flow, HostSide, Hooks,
    InteractionResult, ItemTossEvent, LivingDeathEvent, LivingIncomingDamageEvent,
    MenuClickedEvent, MenuClosedEvent, PlayerLoggedInEvent, PlayerLoggedOutEvent,
    PlayerRespawnPositionEvent, PlayerRespawnedEvent, RegisterCommandsEvent, Registrar,
    RegistrationContext, RightClickBlockEvent, RightClickItemEvent, RunModCommandEvent,
    RuntimeGenerator, RuntimeLevel, RuntimeLevelError, ServerAboutToStartEvent, ServerHost,
    ServerTickEvent, ServerTickPhase,
};
use std::sync::{Mutex, OnceLock, PoisonError};

static STATE: OnceLock<Mutex<ModState>> = OnceLock::new();

fn lock_state() -> std::sync::MutexGuard<'static, ModState> {
    STATE
        .get_or_init(|| Mutex::new(ModState::default()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

fn try_lock_state() -> Option<std::sync::MutexGuard<'static, ModState>> {
    STATE.get()?.try_lock().ok()
}

#[derive(Default)]
pub struct BedwarsMod;

fn ensure_runtime_levels(host: &mut dyn ServerHost, state: &mut ModState) {
    if !state.lobby_open {
        let lvl = RuntimeLevel::new("minecraft:overworld", RuntimeGenerator::Void, 0);
        match host.runtime_levels().open(LOBBY_LEVEL, lvl) {
            Ok(_) | Err(RuntimeLevelError::AlreadyOpen) => {
                state.lobby_open = true;
                let _ = host.messages().console_log(
                    "horizon_bedwars",
                    mod_api::ConsoleLevel::Info,
                    &format!("opened runtime level '{LOBBY_LEVEL}'"),
                );
            }
            Err(RuntimeLevelError::Unavailable) => return,
            Err(e) => {
                let _ = host.messages().console_log(
                    "horizon_bedwars",
                    mod_api::ConsoleLevel::Error,
                    &format!("failed to open lobby level: {e:?}"),
                );
                state.lobby_open = true;
            }
        }
    }
    if state.lobby_open && !state.lobby_built {
        hub::build_lobby(host, state);
    }

    if !state.arena_open {
        let lvl = RuntimeLevel::new("minecraft:overworld", RuntimeGenerator::Void, 0);
        match host.runtime_levels().open(ARENA_LEVEL, lvl) {
            Ok(_) | Err(RuntimeLevelError::AlreadyOpen) => {
                state.arena_open = true;
                let _ = host.messages().console_log(
                    "horizon_bedwars",
                    mod_api::ConsoleLevel::Info,
                    &format!("opened runtime level '{ARENA_LEVEL}'"),
                );
            }
            Err(RuntimeLevelError::Unavailable) => return,
            Err(e) => {
                let _ = host.messages().console_log(
                    "horizon_bedwars",
                    mod_api::ConsoleLevel::Error,
                    &format!("failed to open arena level: {e:?}"),
                );
                state.arena_open = true;
            }
        }
    }
    if state.arena_open && !state.arena_built {
        arena::build_full_arena(host, state);
    }
}

fn process_pending_actions(host: &mut dyn ServerHost, state: &mut ModState) {
    let actions = std::mem::take(&mut state.pending_actions);
    for action in actions {
        match action {
            PendingAction::OpenMenu(uuid, kind) => shop::open_menu(host, state, uuid, kind),
            PendingAction::GoToHub(uuid) => {
                if let Some(p) = host.player(uuid) {
                    hub::send_to_lobby(host, state, p);
                }
            }
            PendingAction::GoToSurvival(uuid) => {
                if let Some(p) = host.player(uuid) {
                    hub::send_to_survival(host, state, p);
                }
            }
            PendingAction::GoToBedwars(uuid) => {
                if let Some(p) = host.player(uuid) {
                    game::join_bedwars(host, state, p);
                }
            }
            PendingAction::StartMatch(uuid) => {
                game::try_start_match(host, state, Some(uuid));
            }
            PendingAction::UseFireball(uuid) => {
                game::fire_fireball(host, state, uuid);
            }
            PendingAction::UseBridgeEgg(uuid) => {
                game::fire_bridge_egg(host, state, uuid);
            }
            PendingAction::UseRescuePlatform(uuid) => {
                game::use_rescue_platform(host, state, uuid);
            }
            PendingAction::SpawnTnt(pos, _uuid) => {
                state.placed_blocks.remove(&pos);
                game::spawn_lit_tnt(host, pos);
            }
        }
    }
}

#[mod_api::horizon_mod]
impl Hooks for BedwarsMod {
    fn register(&self, registrar: &mut dyn Registrar, _ctx: &RegistrationContext) {
        keys::register_all(registrar);
    }

    fn server_about_to_start(&self, _host: &mut dyn ServerHost, _event: &mut ServerAboutToStartEvent) {
        lock_state().reset_for_server_start();
    }

    fn server_tick(&self, host: &mut dyn ServerHost, event: &mut ServerTickEvent<'_>) {
        if !matches!(event.phase, ServerTickPhase::ServerTickEnd { .. }) {
            return;
        }
        let mut state = lock_state();
        state.tick += 1;
        ensure_runtime_levels(host, &mut state);
        if !state.lobby_built || !state.arena_built {
            return;
        }

        // Keep entity_id -> uuid map fresh for read-only damage hooks.
        state.entity_id_to_uuid.clear();
        for p in host.players().server_players() {
            state.entity_id_to_uuid.insert(p.entity().id(), p.uuid());
        }

        process_pending_actions(host, &mut state);

        // Lobby void rescue + periodic showcase refresh
        if state.showcase_refresh_needed && state.lobby_built {
            hub::refresh_showcase(host, &mut state);
        }
        let lobby_void_y = state.hub_config.void_y;
        let (lobby_spawn, lobby_rot) = state.hub_config.spawn_pos();
        let lobby_players: Vec<u128> = state
            .zones
            .iter()
            .filter_map(|(&u, &z)| (z == PlayerZone::Lobby).then_some(u))
            .collect();
        for u in lobby_players {
            if let Some(p) = host.player(u) {
                if let Some(pos) = p.entity().position(host) {
                    if pos[1] < lobby_void_y {
                        let _ = p.entity().teleport_to(host, lobby_spawn, Some(lobby_rot));
                    }
                }
            }
        }

        // Auto-recover NPCs displaced by accidental `/tp @e` every 5 seconds.
        state.npc_drift_timer += 1;
        if state.npc_drift_timer >= 100 {
            state.npc_drift_timer = 0;
            hub::snap_drifted_npcs(host, &state);
        }

        game::tick_bedwars(host, &mut state);

        // Periodically persist placed blocks so restarts always wipe leftover wool cleanly.
        if state.tick % 60 == 0 && !state.placed_blocks.is_empty() {
            arena::save_placed_blocks(host, &state);
        }

        // Refresh sidebars once per second (20 ticks)
        state.sidebar_timer += 1;
        if state.sidebar_timer >= 20 {
            state.sidebar_timer = 0;
            if state.lobby_npcs.len() < 2 {
                arena::refresh_npc_ids(host, LOBBY_LEVEL, &mut state.lobby_npcs);
            }
            let expected_arena_npcs = state.map_config.enabled_teams().len() * 2;
            if state.arena_npcs.len() < expected_arena_npcs {
                arena::refresh_npc_ids(host, ARENA_LEVEL, &mut state.arena_npcs);
            }
            let zones: Vec<(u128, PlayerZone)> = state.zones.iter().map(|(&u, &z)| (u, z)).collect();
            for (u, z) in zones {
                if let Some(p) = host.player(u) {
                    match z {
                        PlayerZone::Lobby => {
                            // Keep Lobby jump hotbar items always intact (even after accidental toss/clear).
                            let has_compass = p.inventory_slots(host).is_some_and(|s| s.iter().any(|(_, st)| st.item().id(host) == "minecraft:compass"));
                            let has_bed = p.inventory_slots(host).is_some_and(|s| s.iter().any(|(_, st)| st.item().id(host) == "minecraft:red_bed"));
                            let has_grass = p.inventory_slots(host).is_some_and(|s| s.iter().any(|(_, st)| st.item().id(host) == "minecraft:grass_block"));
                            if !has_compass || !has_bed || !has_grass {
                                hub::give_lobby_items(host, p);
                            }
                            hub::send_lobby_sidebar(host, &state, p);
                        }
                        PlayerZone::Bedwars => {
                            // Only ensure waiting hotbar items during Waiting (never overwrite sword with wool during Ending!).
                            if state.phase == GamePhase::Waiting {
                                let has_wool = p.inventory_slots(host).is_some_and(|s| s.iter().any(|(_, st)| st.item().id(host) == "minecraft:white_wool"));
                                let has_star = p.inventory_slots(host).is_some_and(|s| s.iter().any(|(_, st)| st.item().id(host) == "minecraft:nether_star"));
                                let has_compass = p.inventory_slots(host).is_some_and(|s| s.iter().any(|(_, st)| st.item().id(host) == "minecraft:compass"));
                                if !has_wool || !has_star || !has_compass {
                                    game::give_waiting_items(host, p);
                                }
                            }
                            game::send_bedwars_sidebar(host, &state, p);
                        }
                        PlayerZone::Survival => {}
                    }
                }
            }
        }
    }

    fn player_logged_in(&self, host: &mut dyn ServerHost, event: &mut PlayerLoggedInEvent<'_>) {
        let mut state = lock_state();
        ensure_runtime_levels(host, &mut state);
        storage::load_player_record(host, &mut state, event.player, event.name);
        if let Some(player) = host.player(event.player) {
            state.entity_id_to_uuid.insert(player.entity().id(), event.player);
            let dim = player
                .dimension(host)
                .map(|d| d.to_string())
                .unwrap_or_default();
            // If logging in while in a survival dimension for the very first time or returning to lobby,
            // always greet in Lobby Hub so mode jump is front and center!
            if storage::is_survival_dimension(&dim) {
                state.zones.insert(event.player, PlayerZone::Survival);
            }
            if state.lobby_built {
                hub::send_to_lobby(host, &mut state, player);
            } else {
                let _ = player.tell(
                    host,
                    keys::bold("大厅正在初始化，请稍候输入 /hub 进入大厅！", "yellow"),
                );
            }
        }
    }

    fn player_logged_out(&self, host: &mut dyn ServerHost, event: &mut PlayerLoggedOutEvent<'_>) {
        let mut state = lock_state();
        let uuid = event.player;
        // Do NOT snapshot+clear when logging out from Survival: leave the player's live Survival state
        // intact in vanilla playerdata so reconnecting to Lobby snapshots the real state (never an empty one!)
        // and uninstalling the mod never strips Survival items.
        state.open_menus.remove(&uuid);
        state.players.remove(&uuid);
        state.last_attacker.remove(&uuid);
        state.zones.remove(&uuid);
        storage::save_player_record(host, &state, uuid);
        if !state.placed_blocks.is_empty() {
            arena::save_placed_blocks(host, &state);
        }
        if state.phase == GamePhase::Running {
            if state.players.is_empty() {
                game::reset_to_waiting(host, &mut state);
            } else if let Some(w) = state.check_winner() {
                game::end_match(host, &mut state, Some(w));
            }
        }
    }

    fn player_respawn_position(
        &self,
        _host: &mut dyn ServerHost,
        event: &mut PlayerRespawnPositionEvent<'_>,
    ) {
        let state = lock_state();
        let uuid = event.player.uuid();
        match state.zones.get(&uuid).copied() {
            Some(PlayerZone::Lobby) => {
                if let Ok(key) = mod_api::LevelKey::parse(LOBBY_LEVEL) {
                    *event.level = mod_api::LevelDimension::of_level(key);
                    *event.position = state.hub_config.spawn_pos().0;
                }
            }
            Some(PlayerZone::Bedwars) => {
                if let Ok(key) = mod_api::LevelKey::parse(ARENA_LEVEL) {
                    *event.level = mod_api::LevelDimension::of_level(key);
                    *event.position = if let Some(bp) = state.players.get(&uuid) {
                        if state.phase == GamePhase::Running && !bp.eliminated {
                            state
                                .map_config
                                .team(bp.team)
                                .map(|tc| tc.spawn_pos().0)
                                .unwrap_or_else(|| state.map_config.spectator_pos())
                        } else {
                            state.map_config.spectator_pos()
                        }
                    } else {
                        state.map_config.wait_pos()
                    };
                }
            }
            _ => {}
        }
    }

    fn player_respawned(&self, host: &mut dyn ServerHost, event: &mut PlayerRespawnedEvent<'_>) {
        let mut state = lock_state();
        let uuid = event.player;
        let Some(p) = host.player(uuid) else {
            return;
        };
        match state.zones.get(&uuid).copied() {
            Some(PlayerZone::Lobby) => {
                let (sp, rot) = state.hub_config.spawn_pos();
                let _ = p.entity().teleport_to_level(host, LOBBY_LEVEL, sp, Some(rot));
                hub::give_lobby_items(host, p);
            }
            Some(PlayerZone::Bedwars) => {
                if let Some(bp) = state.players.get(&uuid).cloned() {
                    if state.phase == GamePhase::Running && !bp.eliminated {
                        if let Some(tc) = state.map_config.team(bp.team) {
                            let (pos, rot) = tc.spawn_pos();
                            let _ = p.entity().teleport_to_level(host, ARENA_LEVEL, pos, Some(rot));
                            game::give_spawn_kit(host, &state, p, &bp);
                        }
                    }
                }
            }
            _ => {}
        }
        let _ = &mut state;
    }

    fn register_commands(&self, _host: &mut dyn ServerHost, event: &mut RegisterCommandsEvent<'_>) {
        for usage in [
            "hub",
            "hub help",
            "hub maps",
            "hub switch <id:word>",
            "hub rebuild",
            "hub showcase",
            "lobby",
            "lobby help",
            "survival",
            "bedwars",
            "bw",
            "bw help",
            "bw join <team:word>",
            "bw start",
            "bw forcestart",
            "bw restart",
            "bw end",
            "bw forceend",
            "bw forceend <winner:word>",
            "bw reset",
            "bw shop",
            "bw upgrade",
            "bw leave",
            "bw status",
            "bw teamsize <count:integer>",
            "bw bots <count:integer>",
            "bw ai <mode:word>",
            "bw fillteam <mode:word>",
            "bw aiteammates <mode:word>",
            "bw maps",
            "bw map <id:word>",
            "bw rebuildmap",
            "bw rebuildmap <id:word>",
            "bw voidy <y:integer>",
            "bw genrate",
            "bw genrate <start_min:integer> <step_min:integer> <max_min:integer>",
            "bw tpall <target:word>",
            "bw killbots",
            "bw breakbed <team:word>",
        ] {
            event.commands.push(Command::new(usage));
        }
    }

    fn run_mod_command(
        &self,
        host: &mut dyn ServerHost,
        event: &mut RunModCommandEvent<'_>,
    ) -> Flow {
        let first = event.command.literals.first().map(String::as_str).unwrap_or("");
        let sub = event.command.literals.get(1).map(String::as_str).unwrap_or("");

        let CommandSource::Player { player, .. } = &event.source else {
            if first == "hub" || first == "lobby" {
                let mut state = lock_state();
                match sub {
                    "rebuild" => {
                        hub::rebuild_lobby(host, &mut state);
                        let _ = host.commands().feedback(keys::colored("re-importing lobby hub...", "yellow"));
                        return Flow::Cancel;
                    }
                    "showcase" => {
                        hub::refresh_showcase(host, &mut state);
                        let _ = host.commands().feedback(keys::colored("hub showcase refreshed", "green"));
                        return Flow::Cancel;
                    }
                    "maps" => {
                        let avail = hub::list_available_hubs(host).join(", ");
                        let _ = host.commands().feedback(keys::colored(
                            format!("active_hub={} available={avail}", state.active_hub_id),
                            "aqua",
                        ));
                        return Flow::Cancel;
                    }
                    "switch" => {
                        let arg = event.command.arguments.first().and_then(|a| match &a.value {
                            CommandArgumentValue::String(s) => Some(s.as_str()),
                            _ => None,
                        });
                        if let Some(id) = arg {
                            match hub::switch_hub(host, &mut state, id) {
                                Ok(msg) => { let _ = host.commands().feedback(keys::colored(msg, "green")); }
                                Err(err) => { let _ = host.commands().feedback(keys::colored(err, "red")); }
                            }
                        }
                        return Flow::Cancel;
                    }
                    _ => {}
                }
            }
            if first == "bw" {
                let mut state = lock_state();
                match sub {
                    "status" => {
                        let _ = host.commands().feedback(keys::colored(
                            format!(
                                "hub={} lobby_built={} arena_built={} map={} void_y={} team_size={} ai={} fill_team={} gen_mult={:.2}x sv={} lb={} bw={} phase={:?} placed={}",
                                state.active_hub_id,
                                state.lobby_built,
                                state.arena_built,
                                state.active_map_id,
                                state.map_config.void_y,
                                state.effective_team_size(),
                                state.ai_enabled,
                                state.fill_player_team,
                                state.gen_base_multiplier(),
                                state.count_in_zone(PlayerZone::Survival),
                                state.count_in_zone(PlayerZone::Lobby),
                                state.count_in_zone(PlayerZone::Bedwars),
                                state.phase,
                                state.placed_blocks.len(),
                            ),
                            "aqua",
                        ));
                        return Flow::Cancel;
                    }
                    "reset" => {
                        game::reset_to_waiting(host, &mut state);
                        let _ = host.commands().feedback(keys::colored("arena reset done", "green"));
                        return Flow::Cancel;
                    }
                    "restart" => {
                        game::restart_match(host, &mut state);
                        let _ = host.commands().feedback(keys::colored("match restarted", "green"));
                        return Flow::Cancel;
                    }
                    "forcestart" => {
                        game::force_start_match(host, &mut state);
                        let _ = host.commands().feedback(keys::colored("match force-started", "green"));
                        return Flow::Cancel;
                    }
                    "forceend" | "end" => {
                        let w = event.command.arguments.first().and_then(|a| match &a.value {
                            CommandArgumentValue::String(s) => TeamColor::from_name(s),
                            _ => None,
                        });
                        game::end_match(host, &mut state, w);
                        let _ = host.commands().feedback(keys::colored("match ended", "yellow"));
                        return Flow::Cancel;
                    }
                    "killbots" => {
                        crate::ai::clear_all_bots(host, &mut state);
                        let _ = host.commands().feedback(keys::colored("cleared all bots", "yellow"));
                        return Flow::Cancel;
                    }
                    "teamsize" | "bots" => {
                        let n = event.command.arguments.first().and_then(|a| match &a.value {
                            CommandArgumentValue::Integer(v) => Some(*v),
                            _ => None,
                        });
                        let max_sz = state.max_team_size() as i32;
                        if let Some(v) = n.filter(|v| (1..=max_sz).contains(v)) {
                            state.team_size = v as u8;
                            let _ = host.commands().feedback(keys::colored(format!("team_size={v} ai_enabled={}", state.ai_enabled), "green"));
                        } else if n == Some(0) {
                            state.ai_enabled = false;
                            let _ = host.commands().feedback(keys::colored("ai_enabled=false", "yellow"));
                        } else {
                            let _ = host.commands().feedback(keys::colored(format!("usage: bw teamsize <1-{max_sz}>"), "red"));
                        }
                        return Flow::Cancel;
                    }
                    "ai" => {
                        let arg = event.command.arguments.first().and_then(|a| match &a.value {
                            CommandArgumentValue::String(s) => Some(s.as_str()),
                            _ => None,
                        });
                        match arg.map(|s| s.to_ascii_lowercase()).as_deref() {
                            Some("on" | "true" | "1") => {
                                state.ai_enabled = true;
                                let _ = host.commands().feedback(keys::colored(format!("ai_enabled=true team_size={}", state.effective_team_size()), "green"));
                            }
                            Some("off" | "false" | "0") => {
                                state.ai_enabled = false;
                                let _ = host.commands().feedback(keys::colored("ai_enabled=false", "yellow"));
                            }
                            _ => {
                                let _ = host.commands().feedback(keys::colored("usage: bw ai <on|off>", "red"));
                            }
                        }
                        return Flow::Cancel;
                    }
                    "fillteam" | "aiteammates" => {
                        let arg = event.command.arguments.first().and_then(|a| match &a.value {
                            CommandArgumentValue::String(s) => Some(s.as_str()),
                            _ => None,
                        });
                        match arg.map(|s| s.to_ascii_lowercase()).as_deref() {
                            Some("on" | "true" | "1") => {
                                state.fill_player_team = true;
                                let _ = host.commands().feedback(keys::colored("fill_player_team=true", "green"));
                            }
                            Some("off" | "false" | "0") => {
                                state.fill_player_team = false;
                                let _ = host.commands().feedback(keys::colored("fill_player_team=false", "yellow"));
                            }
                            _ => {
                                let _ = host.commands().feedback(keys::colored("usage: bw fillteam <on|off>", "red"));
                            }
                        }
                        return Flow::Cancel;
                    }
                    "voidy" => {
                        let y = event.command.arguments.first().and_then(|a| match &a.value {
                            CommandArgumentValue::Integer(v) => Some(*v),
                            _ => None,
                        });
                        if let Some(v) = y.filter(|v| (-64..=120).contains(v)) {
                            state.map_config.void_y = v as f64;
                            let _ = host.commands().feedback(keys::colored(format!("void_y={v}"), "green"));
                        }
                        return Flow::Cancel;
                    }
                    "maps" => {
                        let avail = arena::list_available_maps(host).join(", ");
                        let _ = host.commands().feedback(keys::colored(
                            format!("active={} available={avail}", state.active_map_id),
                            "aqua",
                        ));
                        return Flow::Cancel;
                    }
                    "map" => {
                        let arg = event.command.arguments.first().and_then(|a| match &a.value {
                            CommandArgumentValue::String(s) => Some(s.as_str()),
                            _ => None,
                        });
                        if let Some(id) = arg {
                            match arena::switch_map(host, &mut state, id) {
                                Ok(msg) => {
                                    let _ = host.commands().feedback(keys::colored(msg, "green"));
                                }
                                Err(err) => {
                                    let _ = host.commands().feedback(keys::colored(err, "red"));
                                }
                            }
                        } else {
                            let _ = host.commands().feedback(keys::colored("usage: bw map <id>", "red"));
                        }
                        return Flow::Cancel;
                    }
                    "rebuildmap" => {
                        let arg = event.command.arguments.first().and_then(|a| match &a.value {
                            CommandArgumentValue::String(s) => Some(s.as_str()),
                            _ => None,
                        });
                        let id = arg.unwrap_or(&state.active_map_id).to_string();
                        if arg.is_some() {
                            let _ = arena::switch_map(host, &mut state, &id);
                        } else {
                            arena::clear_map_marker(host, &id);
                            state.arena_built = false;
                            state.import_active = false;
                        }
                        let _ = host.commands().feedback(keys::colored(format!("re-importing arena map '{id}'..."), "yellow"));
                        return Flow::Cancel;
                    }
                    _ => {}
                }
            }
            return Flow::Continue;
        };
        let player = *player;
        let uuid = player.uuid();
        let mut state = lock_state();

        match first {
            "hub" | "lobby" => {
                match sub {
                    "" => hub::send_to_lobby(host, &mut state, player),
                    "help" => {
                        let _ = player.tell(host, keys::bold("=== 大厅 Hub 指令帮助 ===", "gold"));
                        let _ = player.tell(host, keys::colored("/hub 或 /lobby      - 返回大厅（右键指南针选游戏/红床直达选图）", "white"));
                        let _ = player.tell(host, keys::colored("/survival           - 进入正常生存（独立存档）", "green"));
                        let _ = player.tell(host, keys::colored("/bedwars / /bw help - 进入起床战争 / 查看床战指令", "red"));
                        let _ = player.tell(host, keys::colored("/hub maps           - 查看可用大厅配置", "aqua"));
                        let _ = player.tell(host, keys::colored("/hub switch <id>    - 切换大厅地图 [需 OP 4]", "yellow"));
                        let _ = player.tell(host, keys::colored("/hub rebuild        - 重建当前大厅与 NPC [需 OP 4]", "yellow"));
                        let _ = player.tell(host, keys::colored("/hub showcase       - 刷新玩家展示台与排行榜 [需 OP 4]", "yellow"));
                    }
                    "maps" => {
                        let avail = hub::list_available_hubs(host).join(" / ");
                        let _ = player.tell(host, keys::bold(format!("当前大厅: {} ({})", state.hub_config.display_name, state.active_hub_id), "gold"));
                        let _ = player.tell(host, keys::colored(format!("可用大厅: {avail}"), "aqua"));
                    }
                    "switch" => {
                        if !game::is_op4(host, player) {
                            let _ = player.tell(host, keys::colored("需要 OP 4 级权限！ | Requires OP level 4.", "red"));
                            return Flow::Cancel;
                        }
                        let arg = event.command.arguments.first().and_then(|a| match &a.value {
                            CommandArgumentValue::String(s) => Some(s.as_str()),
                            _ => None,
                        });
                        if let Some(id) = arg {
                            match hub::switch_hub(host, &mut state, id) {
                                Ok(msg) => { let _ = player.tell(host, keys::bold(msg, "green")); }
                                Err(err) => { let _ = player.tell(host, keys::colored(err, "red")); }
                            }
                        } else {
                            let _ = player.tell(host, keys::colored("用法: /hub switch <id> [需 OP 4]", "red"));
                        }
                    }
                    "rebuild" => {
                        if !game::is_op4(host, player) {
                            let _ = player.tell(host, keys::colored("需要 OP 4 级权限！ | Requires OP level 4.", "red"));
                            return Flow::Cancel;
                        }
                        hub::rebuild_lobby(host, &mut state);
                        let _ = player.tell(host, keys::colored("正在重建大厅地图与展示台，请稍候...", "yellow"));
                    }
                    "showcase" => {
                        if !game::is_op4(host, player) {
                            let _ = player.tell(host, keys::colored("需要 OP 4 级权限！ | Requires OP level 4.", "red"));
                            return Flow::Cancel;
                        }
                        hub::refresh_showcase(host, &mut state);
                        let _ = player.tell(host, keys::colored("已刷新大厅玩家展示台与排行榜！", "green"));
                    }
                    _ => hub::send_to_lobby(host, &mut state, player),
                }
                Flow::Cancel
            }
            "survival" => {
                hub::send_to_survival(host, &mut state, player);
                Flow::Cancel
            }
            "bedwars" => {
                game::join_bedwars(host, &mut state, player);
                Flow::Cancel
            }
            "bw" => {
                match sub {
                    "" | "help" => {
                        let _ = player.tell(host, keys::bold("=== Horizon 起床战争 指令 ===", "gold"));
                        let _ = player.tell(host, keys::colored("/bw join <红|蓝|绿|黄> - 选择队伍 | /bw start - 开始对局", "white"));
                        let _ = player.tell(host, keys::colored("/bw shop / /bw upgrade - 道具商店 / 队伍升级", "yellow"));
                        let _ = player.tell(host, keys::colored("/bw maps / /bw status  - 地图列表 / 当前状态 | /bw leave - 回大厅", "aqua"));
                        let _ = player.tell(host, keys::bold("--- 管理员指令 [需 OP 4] ---", "red"));
                        let _ = player.tell(host, keys::colored("/bw teamsize <1-5> | /bw ai <on|off> | /bw fillteam <on|off>", "gray"));
                        let _ = player.tell(host, keys::colored("/bw map <id> | /bw rebuildmap [id] | /bw voidy <y>", "gray"));
                        let _ = player.tell(host, keys::colored("/bw forcestart | /bw restart | /bw reset | /bw forceend [队]", "gray"));
                        let _ = player.tell(host, keys::colored("/bw genrate [起分 间隔分 止分] | /bw breakbed <队> | /bw killbots", "gray"));
                        let _ = player.tell(host, keys::colored("/bw tpall <hub|arena|wait> (安全传送玩家，不动 NPC)", "gray"));
                        let _ = player.tell(host, keys::colored("/hub help 查看大厅指令", "dark_gray"));
                    }
                    "join" => {
                        let arg = event.command.arguments.first().and_then(|a| match &a.value {
                            CommandArgumentValue::String(s) => Some(s.as_str()),
                            _ => None,
                        });
                        if let Some(team) = arg.and_then(TeamColor::from_name) {
                            if state.zones.get(&uuid) != Some(&PlayerZone::Bedwars) {
                                game::join_bedwars(host, &mut state, player);
                            }
                            game::set_team(host, &mut state, player, team);
                        } else {
                            let _ = player.tell(host, keys::colored("用法: /bw join red|blue|green|yellow (或 红/蓝/绿/黄)", "red"));
                        }
                    }
                    "start" => {
                        if state.zones.get(&uuid) != Some(&PlayerZone::Bedwars) {
                            game::join_bedwars(host, &mut state, player);
                        }
                        game::try_start_match(host, &mut state, Some(uuid));
                    }
                    "forcestart" => {
                        if !game::is_op4(host, player) {
                            let _ = player.tell(host, keys::colored("需要 OP 4 级权限！ | Requires OP level 4.", "red"));
                            return Flow::Cancel;
                        }
                        game::force_start_match(host, &mut state);
                        let _ = player.tell(host, keys::bold("已强制立即开局！", "green"));
                    }
                    "restart" => {
                        if !game::is_op4(host, player) {
                            let _ = player.tell(host, keys::colored("需要 OP 4 级权限！ | Requires OP level 4.", "red"));
                            return Flow::Cancel;
                        }
                        game::restart_match(host, &mut state);
                        let _ = player.tell(host, keys::bold("已重置并重开对局！", "green"));
                    }
                    "end" | "forceend" => {
                        if !game::is_op4(host, player) {
                            let _ = player.tell(host, keys::colored("需要 OP 4 级权限！ | Requires OP level 4.", "red"));
                            return Flow::Cancel;
                        }
                        let winner = event.command.arguments.first().and_then(|a| match &a.value {
                            CommandArgumentValue::String(s) => TeamColor::from_name(s),
                            _ => None,
                        });
                        game::end_match(host, &mut state, winner);
                    }
                    "reset" => {
                        if !game::is_op4(host, player) {
                            let _ = player.tell(host, keys::colored("需要 OP 4 级权限！ | Requires OP level 4.", "red"));
                            return Flow::Cancel;
                        }
                        game::reset_to_waiting(host, &mut state);
                        let _ = player.tell(host, keys::colored("已重置起床战争场地。 | Arena reset.", "green"));
                    }
                    "killbots" => {
                        if !game::is_op4(host, player) {
                            let _ = player.tell(host, keys::colored("需要 OP 4 级权限！ | Requires OP level 4.", "red"));
                            return Flow::Cancel;
                        }
                        crate::ai::clear_all_bots(host, &mut state);
                        let _ = player.tell(host, keys::colored("已清除所有 AI 假人。", "yellow"));
                    }
                    "tpall" => {
                        if !game::is_op4(host, player) {
                            let _ = player.tell(host, keys::colored("需要 OP 4 级权限！ | Requires OP level 4.", "red"));
                            return Flow::Cancel;
                        }
                        let dest = event.command.arguments.first().and_then(|a| match &a.value {
                            CommandArgumentValue::String(s) => Some(s.to_ascii_lowercase()),
                            _ => None,
                        });
                        let online: Vec<u128> = host.players().server_players().into_iter().map(|p| p.uuid()).collect();
                        match dest.as_deref() {
                            Some("hub" | "lobby") => {
                                for u in online {
                                    if let Some(p) = host.player(u) {
                                        hub::send_to_lobby(host, &mut state, p);
                                    }
                                }
                                let _ = player.tell(host, keys::colored("已安全传送全部玩家回大厅（不影响 NPC）。", "green"));
                            }
                            Some("wait" | "arena") => {
                                for u in online {
                                    if let Some(p) = host.player(u) {
                                        game::join_bedwars(host, &mut state, p);
                                    }
                                }
                                let _ = player.tell(host, keys::colored("已安全传送全部玩家至床战等待区（不影响 NPC）。", "green"));
                            }
                            _ => {
                                let _ = player.tell(host, keys::colored("用法: /bw tpall <hub|wait|arena> [需 OP 4]", "red"));
                            }
                        }
                    }
                    "voidy" => {
                        if !game::is_op4(host, player) {
                            let _ = player.tell(host, keys::colored("需要 OP 4 级权限！ | Requires OP level 4.", "red"));
                            return Flow::Cancel;
                        }
                        let y = event.command.arguments.first().and_then(|a| match &a.value {
                            CommandArgumentValue::Integer(v) => Some(*v),
                            _ => None,
                        });
                        if let Some(v) = y.filter(|v| (-64..=120).contains(v)) {
                            state.map_config.void_y = v as f64;
                            let _ = player.tell(host, keys::bold(format!("已设置当前地图虚空判定高度: Y={v}"), "green"));
                        } else {
                            let _ = player.tell(host, keys::colored(format!("当前 void_y={}，用法: /bw voidy <-64-120>", state.map_config.void_y), "yellow"));
                        }
                    }
                    "genrate" => {
                        if event.command.arguments.len() < 3 {
                            let cfg = state.active_gen_scaling();
                            let _ = player.tell(
                                host,
                                keys::colored(
                                    format!(
                                        "时间增产: {} 分钟起，每 {} 分钟 +{}x，{} 分钟封顶（当前 {:.2}x）",
                                        cfg.start_ticks / 1200,
                                        cfg.step_ticks / 1200,
                                        cfg.step_bonus,
                                        cfg.max_ticks / 1200,
                                        state.gen_base_multiplier(),
                                    ),
                                    "aqua",
                                ),
                            );
                            let _ = player.tell(host, keys::colored("修改: /bw genrate <起分> <间隔分> <止分> [需 OP 4]", "gray"));
                            return Flow::Cancel;
                        }
                        if !game::is_op4(host, player) {
                            let _ = player.tell(host, keys::colored("需要 OP 4 级权限！ | Requires OP level 4.", "red"));
                            return Flow::Cancel;
                        }
                        let get_i = |idx: usize| -> Option<u64> {
                            event.command.arguments.get(idx).and_then(|a| match &a.value {
                                CommandArgumentValue::Integer(v) if *v >= 1 => Some(*v as u64),
                                _ => None,
                            })
                        };
                        if let (Some(sm), Some(stm), Some(mm)) = (get_i(0), get_i(1), get_i(2)) {
                            state.gen_scaling_override = Some(GenScaleConfig {
                                start_ticks: sm * 1200,
                                step_ticks: stm * 1200,
                                max_ticks: mm.max(sm) * 1200,
                                step_bonus: state.active_gen_scaling().step_bonus,
                            });
                            let _ = player.tell(
                                host,
                                keys::bold(format!("已更新基础产量增产: {sm}m 起，每 {stm}m 升一阶，{mm}m 封顶！"), "green"),
                            );
                        } else {
                            let _ = player.tell(host, keys::colored("用法: /bw genrate <起分> <间隔分> <止分>", "red"));
                        }
                    }
                    "shop" => {
                        if state.zones.get(&uuid) == Some(&PlayerZone::Bedwars) {
                            shop::open_menu(host, &mut state, uuid, MenuKind::ItemShop(ShopTab::Blocks));
                        } else {
                            let _ = player.tell(host, keys::colored("请先输入 /bedwars 进入起床战争！", "yellow"));
                        }
                    }
                    "upgrade" => {
                        if state.zones.get(&uuid) == Some(&PlayerZone::Bedwars) {
                            shop::open_menu(host, &mut state, uuid, MenuKind::UpgradeShop);
                        } else {
                            let _ = player.tell(host, keys::colored("请先输入 /bedwars 进入起床战争！", "yellow"));
                        }
                    }
                    "leave" => {
                        game::leave_bedwars_to_hub(host, &mut state, player);
                    }
                    "teamsize" | "bots" => {
                        if !game::is_op4(host, player) {
                            let _ = player.tell(host, keys::colored("需要 OP 4 级权限才能修改队伍人数！ | Requires OP level 4.", "red"));
                            return Flow::Cancel;
                        }
                        let n = event.command.arguments.first().and_then(|a| match &a.value {
                            CommandArgumentValue::Integer(v) => Some(*v),
                            _ => None,
                        });
                        let max_sz = state.max_team_size() as i32;
                        match n {
                            Some(0) => {
                                state.ai_enabled = false;
                                let _ = player.tell(host, keys::bold("已关闭 AI 补位（纯玩家模式）", "yellow"));
                            }
                            Some(v) if (1..=max_sz).contains(&v) => {
                                state.team_size = v as u8;
                                let _ = player.tell(
                                    host,
                                    keys::bold(
                                        format!("已设置每队目标人数: {v}/{max_sz}（真人不够补 AI，下局生效）"),
                                        "yellow",
                                    ),
                                );
                            }
                            _ => {
                                let _ = player.tell(host, keys::colored(format!("用法: /bw teamsize <1-{max_sz}> [需 OP 4]"), "red"));
                            }
                        }
                    }
                    "ai" => {
                        if !game::is_op4(host, player) {
                            let _ = player.tell(host, keys::colored("需要 OP 4 级权限才能修改 AI 开关！ | Requires OP level 4.", "red"));
                            return Flow::Cancel;
                        }
                        let arg = event.command.arguments.first().and_then(|a| match &a.value {
                            CommandArgumentValue::String(s) => Some(s.as_str()),
                            _ => None,
                        });
                        match arg.map(|s| s.to_ascii_lowercase()).as_deref() {
                            Some("on" | "true" | "1" | "开") => {
                                state.ai_enabled = true;
                                let _ = player.tell(host, keys::bold(format!("已开启 AI 补位（每队目标 {} 人）", state.effective_team_size()), "green"));
                            }
                            Some("off" | "false" | "0" | "关") => {
                                state.ai_enabled = false;
                                let _ = player.tell(host, keys::bold("已关闭 AI 补位（纯玩家模式）", "yellow"));
                            }
                            _ => {
                                let _ = player.tell(host, keys::colored("用法: /bw ai <on|off> [需 OP 4]", "red"));
                            }
                        }
                    }
                    "fillteam" | "aiteammates" => {
                        if !game::is_op4(host, player) {
                            let _ = player.tell(host, keys::colored("需要 OP 4 级权限才能修改己方补位开关！ | Requires OP level 4.", "red"));
                            return Flow::Cancel;
                        }
                        let arg = event.command.arguments.first().and_then(|a| match &a.value {
                            CommandArgumentValue::String(s) => Some(s.as_str()),
                            _ => None,
                        });
                        match arg.map(|s| s.to_ascii_lowercase()).as_deref() {
                            Some("on" | "true" | "1" | "开") => {
                                state.fill_player_team = true;
                                let _ = player.tell(host, keys::bold("已开启己方队伍补 AI（真人+AI 合计达到目标人数）", "aqua"));
                            }
                            Some("off" | "false" | "0" | "关") => {
                                state.fill_player_team = false;
                                let _ = player.tell(host, keys::bold("已关闭己方队伍补 AI（仅敌方空队补齐至目标人数）", "yellow"));
                            }
                            _ => {
                                let _ = player.tell(host, keys::colored("用法: /bw fillteam <on|off> [需 OP 4]", "red"));
                            }
                        }
                    }
                    "maps" => {
                        let avail = arena::list_available_maps(host).join(" / ");
                        let _ = player.tell(
                            host,
                            keys::bold(
                                format!("当前地图: {} ({})", state.map_config.display_name, state.active_map_id),
                                "gold",
                            ),
                        );
                        let _ = player.tell(
                            host,
                            keys::colored(format!("可用地图: {avail}（支持 /bw map <id> 切换）"), "aqua"),
                        );
                    }
                    "map" => {
                        if !game::is_op4(host, player) {
                            let _ = player.tell(host, keys::colored("需要 OP 4 级权限才能切换地图！ | Requires OP level 4.", "red"));
                            return Flow::Cancel;
                        }
                        let arg = event.command.arguments.first().and_then(|a| match &a.value {
                            CommandArgumentValue::String(s) => Some(s.as_str()),
                            _ => None,
                        });
                        if let Some(id) = arg {
                            match arena::switch_map(host, &mut state, id) {
                                Ok(msg) => {
                                    let wp = state.map_config.wait_pos();
                                    let first_team = state.map_config.enabled_teams().first().copied().unwrap_or(TeamColor::Red);
                                    let bw_uuids: Vec<u128> = state.players.keys().copied().collect();
                                    for u in bw_uuids {
                                        if let Some(bp) = state.players.get_mut(&u) {
                                            bp.eliminated = false;
                                            bp.respawn_ticks = 0;
                                            bp.team = first_team;
                                        }
                                        if let Some(p) = host.player(u) {
                                            storage::clear_player_completely(host, p);
                                            let _ = p.set_game_mode(host, mod_api::GameMode::Spectator);
                                            let _ = p.entity().teleport_to_level(host, ARENA_LEVEL, wp, Some([0.0, 0.0]));
                                        }
                                    }
                                    let _ = player.tell(host, keys::bold(msg, "green"));
                                }
                                Err(err) => {
                                    let _ = player.tell(host, keys::colored(err, "red"));
                                }
                            }
                        } else {
                            let avail = arena::list_available_maps(host).join("|");
                            let _ = player.tell(host, keys::colored(format!("用法: /bw map <{avail}>"), "red"));
                        }
                    }
                    "rebuildmap" => {
                        if !game::is_op4(host, player) {
                            let _ = player.tell(host, keys::colored("需要 OP 4 级权限！ | Requires OP level 4.", "red"));
                            return Flow::Cancel;
                        }
                        let arg = event.command.arguments.first().and_then(|a| match &a.value {
                            CommandArgumentValue::String(s) => Some(s.as_str()),
                            _ => None,
                        });
                        let id = arg.unwrap_or(&state.active_map_id).to_string();
                        if arg.is_some() {
                            let _ = arena::switch_map(host, &mut state, &id);
                        } else {
                            arena::clear_map_marker(host, &id);
                            state.arena_built = false;
                            state.import_active = false;
                        }
                        let _ = player.tell(host, keys::colored(format!("正在重新导入地图 '{id}'，请稍候..."), "yellow"));
                    }
                    "breakbed" => {
                        if !game::is_op4(host, player) {
                            let _ = player.tell(host, keys::colored("需要 OP 4 级权限！ | Requires OP level 4.", "red"));
                            return Flow::Cancel;
                        }
                        let arg = event.command.arguments.first().and_then(|a| match &a.value {
                            CommandArgumentValue::String(s) => Some(s.as_str()),
                            _ => None,
                        });
                        if let Some(team) = arg.and_then(TeamColor::from_name) {
                            game::break_team_bed(host, &mut state, team, Some(uuid));
                        } else {
                            let _ = player.tell(host, keys::colored("用法: /bw breakbed red|blue|green|yellow", "red"));
                        }
                    }
                    "status" => {
                        let sv = state.count_in_zone(PlayerZone::Survival);
                        let lb = state.count_in_zone(PlayerZone::Lobby);
                        let bw = state.count_in_zone(PlayerZone::Bedwars);
                        let _ = player.tell(
                            host,
                            keys::colored(
                                format!(
                                    "大厅:{lb} 生存:{sv} 床战:{bw} 阶段:{:?} 地图:{} void_y:{} 产量:{:.2}x 队伍目标:{} 已放:{}",
                                    state.phase,
                                    state.active_map_id,
                                    state.map_config.void_y,
                                    state.gen_base_multiplier(),
                                    state.effective_team_size(),
                                    state.placed_blocks.len(),
                                ),
                                "aqua",
                            ),
                        );
                    }
                    _ => {}
                }
                Flow::Cancel
            }
            _ => Flow::Continue,
        }
    }

    fn break_block(&self, host: &mut dyn ServerHost, event: &mut BreakBlockEvent<'_>) -> Flow {
        let Some(player) = host.players().acting_player() else {
            return Flow::Continue;
        };
        let dim = player
            .dimension(host)
            .map(|d| d.to_string())
            .unwrap_or_default();
        if dim == LOBBY_LEVEL {
            event.cancelled = true;
            return Flow::Cancel;
        }
        if dim != ARENA_LEVEL {
            return Flow::Continue;
        }
        let mut state = lock_state();
        if state.phase != GamePhase::Running {
            event.cancelled = true;
            return Flow::Cancel;
        }
        let uuid = player.uuid();
        if let Some(team) = state.team_of_bed(event.pos) {
            if !state.team_state(team).bed_alive {
                event.cancelled = true;
                return Flow::Cancel;
            }
            let my_team = state.players.get(&uuid).map(|p| p.team);
            if my_team == Some(team) {
                event.cancelled = true;
                let _ = player.action_bar(host, keys::bold("不能破坏自己队伍的床！", "red"));
                let _ = player.play_sound(host, "minecraft:block.note_block.bass", mod_api::SoundSource::Players, 0.7, 0.7);
                return Flow::Cancel;
            }
            // Cancel vanilla bed break (which drops a bed item) and handle cleanly.
            event.cancelled = true;
            game::break_team_bed(host, &mut state, team, Some(uuid));
            return Flow::Cancel;
        }
        if state.placed_blocks.remove(&event.pos) {
            Flow::Continue
        } else {
            event.cancelled = true;
            let _ = player.action_bar(host, keys::colored("只能破坏玩家放置的方块和敌方床！", "red"));
            Flow::Cancel
        }
    }

    fn entity_place(
        &self,
        host: &mut dyn ServerHost,
        event: &mut EntityPlaceEvent,
    ) -> Flow {
        let Some(placer) = event.placer else {
            return Flow::Continue;
        };
        let dim = placer
            .level(host)
            .and_then(|l| l.dimension().id(host))
            .unwrap_or_default();
        if dim == LOBBY_LEVEL {
            event.cancelled = true;
            return Flow::Cancel;
        }
        if dim != ARENA_LEVEL {
            return Flow::Continue;
        }
        let mut state = lock_state();
        if state.building_world {
            return Flow::Continue;
        }
        if state.phase != GamePhase::Running {
            event.cancelled = true;
            return Flow::Cancel;
        }
        let pos = [event.pos.x, event.pos.y, event.pos.z];
        let block_id = event.state.block().id(host);
        if block_id == "minecraft:tnt" {
            let uuid = placer.known_uuid(host).unwrap_or(0);
            state.pending_actions.push(PendingAction::SpawnTnt(pos, uuid));
            return Flow::Continue;
        }
        state.placed_blocks.insert(pos);
        Flow::Continue
    }

    fn explosion_detonate(
        &self,
        host: &mut dyn ServerHost,
        event: &mut ExplosionDetonateEvent<'_>,
    ) {
        if event.dimension == LOBBY_LEVEL {
            event.blocks.clear();
            event.entities.clear();
            return;
        }
        if event.dimension != ARENA_LEVEL {
            return;
        }
        let mut state = lock_state();
        if state.phase != GamePhase::Running {
            event.blocks.clear();
            return;
        }
        let level = storage::find_level(host, ARENA_LEVEL);
        let glass_key = keys::block_key("minecraft:glass");
        let obs_key = keys::block_key("minecraft:obsidian");
        let mut retained = Vec::new();
        for &pos in event.blocks.iter() {
            if !state.placed_blocks.contains(&pos) {
                continue;
            }
            if let (Some(lvl), Some(blk)) = (level, level.and_then(|l| l.block(host, pos))) {
                let _ = lvl;
                if Some(blk) == glass_key || Some(blk) == obs_key {
                    continue;
                }
            }
            state.placed_blocks.remove(&pos);
            retained.push(pos);
        }
        *event.blocks = retained;
    }

    fn attack_entity(&self, host: &mut dyn ServerHost, event: &mut AttackEntityEvent<'_>) -> Flow {
        if event.dimension != LOBBY_LEVEL && event.dimension != ARENA_LEVEL {
            return Flow::Continue;
        }
        let mut state = lock_state();
        if state.npc_kind(event.entity as u32).is_some() {
            event.cancelled = true;
            return Flow::Cancel;
        }
        if event.dimension == LOBBY_LEVEL || state.phase != GamePhase::Running {
            if event.kind == "minecraft:player" {
                event.cancelled = true;
                return Flow::Cancel;
            }
        }
        if event.dimension == ARENA_LEVEL && event.kind == "minecraft:mannequin" {
            if state.phase != GamePhase::Running {
                event.cancelled = true;
                return Flow::Cancel;
            }
            if let Some(attacker) = host.players().acting_player() {
                let att_uuid = attacker.uuid();
                let att_pos = attacker.entity().position(host);
                let att_team = state.players.get(&att_uuid).map(|p| p.team);
                if let Some(bot_idx) = ai::resolve_bot_for_attack(host, &state, event.entity as u32, att_pos) {
                    if att_team == Some(state.bots[bot_idx].team) {
                        event.cancelled = true;
                        return Flow::Cancel;
                    }
                    let tick = state.tick;
                    state.bots[bot_idx].last_attacker = Some((att_uuid, tick));
                }
            }
        }
        if event.dimension == ARENA_LEVEL && event.kind == "minecraft:player" {
            if let (Some(attacker), Some(&victim_uuid)) = (
                host.players().acting_player(),
                state.entity_id_to_uuid.get(&(event.entity as u32)),
            ) {
                let att_uuid = attacker.uuid();
                let att_team = state.players.get(&att_uuid).map(|p| p.team);
                let vic_team = state.players.get(&victim_uuid).map(|p| p.team);
                if att_team.is_some() && att_team == vic_team && att_uuid != victim_uuid {
                    event.cancelled = true;
                    return Flow::Cancel;
                }
                let tick = state.tick;
                state.last_attacker.insert(victim_uuid, (att_uuid, tick));
            }
        }
        Flow::Continue
    }

    fn living_incoming_damage(
        &self,
        _host: &mut dyn mod_api::LevelRandomHost,
        event: &mut LivingIncomingDamageEvent<'_>,
    ) -> Flow {
        let Some(mut state) = try_lock_state() else {
            return Flow::Continue;
        };
        if event.kind == "minecraft:mannequin" {
            if let Some(bot_idx) = state
                .bots
                .iter()
                .position(|b| b.entity_id == Some(event.entity as u32) && !b.eliminated && b.respawn_ticks == 0)
            {
                if state.phase != GamePhase::Running {
                    event.cancelled = true;
                    return Flow::Cancel;
                }
                if event.source.causing > 0 {
                    if let Some(&att_uuid) = state.entity_id_to_uuid.get(&(event.source.causing as u32)) {
                        if state.players.get(&att_uuid).map(|p| p.team) == Some(state.bots[bot_idx].team) {
                            event.cancelled = true;
                            return Flow::Cancel;
                        }
                        let tick = state.tick;
                        state.bots[bot_idx].last_attacker = Some((att_uuid, tick));
                    }
                }
            }
            return Flow::Continue;
        }
        if event.kind != "minecraft:player" {
            if state.npc_kind(event.entity as u32).is_some() {
                event.cancelled = true;
                return Flow::Cancel;
            }
            return Flow::Continue;
        }
        let Some(&victim_uuid) = state.entity_id_to_uuid.get(&(event.entity as u32)) else {
            return Flow::Continue;
        };
        let zone = state.zones.get(&victim_uuid).copied();
        match zone {
            Some(PlayerZone::Lobby) => {
                event.cancelled = true;
                Flow::Cancel
            }
            Some(PlayerZone::Bedwars) => {
                if state.phase != GamePhase::Running {
                    event.cancelled = true;
                    return Flow::Cancel;
                }
                let Some(vp) = state.players.get(&victim_uuid).cloned() else {
                    event.cancelled = true;
                    return Flow::Cancel;
                };
                if vp.eliminated || vp.respawn_ticks > 0 {
                    event.cancelled = true;
                    return Flow::Cancel;
                }
                // Check attacker if player (Sharpness & Protection are now real vanilla item enchantments!).
                if event.source.causing > 0 {
                    if let Some(&att_uuid) = state.entity_id_to_uuid.get(&(event.source.causing as u32)) {
                        if let Some(ap) = state.players.get(&att_uuid).cloned() {
                            if ap.team == vp.team && att_uuid != victim_uuid {
                                event.cancelled = true;
                                return Flow::Cancel;
                            }
                            let tick = state.tick;
                            state.last_attacker.insert(victim_uuid, (att_uuid, tick));
                        }
                    }
                }
                Flow::Continue
            }
            _ => Flow::Continue,
        }
    }

    fn living_death(&self, host: &mut dyn ServerHost, event: &mut LivingDeathEvent<'_>) -> Flow {
        let Some(mut state) = try_lock_state() else {
            return Flow::Continue;
        };
        if event.kind == "minecraft:mannequin" {
            if let Some(bot_idx) = state
                .bots
                .iter()
                .position(|b| b.entity_id == Some(event.entity) && !b.eliminated && b.respawn_ticks == 0)
            {
                let explicit_killer = (event.source.causing > 0)
                    .then(|| state.entity_id_to_uuid.get(&(event.source.causing as u32)).copied())
                    .flatten();
                let pos = state.bots[bot_idx].pos;
                ai::handle_bot_death(host, &mut state, bot_idx, pos, false, explicit_killer);
            }
            return Flow::Continue;
        }
        if event.kind != "minecraft:player" {
            if state.npc_kind(event.entity).is_some() {
                event.cancelled = true;
                return Flow::Cancel;
            }
            return Flow::Continue;
        }
        let Some(&victim_uuid) = state.entity_id_to_uuid.get(&event.entity) else {
            return Flow::Continue;
        };
        let zone = state.zones.get(&victim_uuid).copied();
        match zone {
            Some(PlayerZone::Lobby) => {
                event.cancelled = true;
                if let Some(p) = host.player(victim_uuid) {
                    if let Some(lv) = host.living(p.entity()) {
                        let _ = lv.set_health(host, 20.0);
                    }
                    let (sp, rot) = state.hub_config.spawn_pos();
                    let _ = p.entity().teleport_to_level(host, LOBBY_LEVEL, sp, Some(rot));
                }
                Flow::Cancel
            }
            Some(PlayerZone::Bedwars) => {
                event.cancelled = true;
                if state.phase == GamePhase::Running {
                    let reason = match event.source.damage_type {
                        "minecraft:fall" => "摔死了",
                        "minecraft:explosion" | "minecraft:player_explosion" => "被炸飞了",
                        "minecraft:out_of_world" => "掉入了虚空",
                        "minecraft:arrow" => "被射中阵亡",
                        "minecraft:in_fire" | "minecraft:on_fire" | "minecraft:lava" => "被烧死了",
                        _ => "阵亡了",
                    };
                    game::handle_player_death(host, &mut state, victim_uuid, reason);
                } else if let Some(p) = host.player(victim_uuid) {
                    if let Some(lv) = host.living(p.entity()) {
                        let _ = lv.set_health(host, 20.0);
                    }
                }
                Flow::Cancel
            }
            _ => Flow::Continue,
        }
    }

    fn menu_clicked(&self, host: &mut dyn ServerHost, event: &mut MenuClickedEvent) {
        let mut state = lock_state();
        shop::handle_menu_click(host, &mut state, event.uuid, event.window, event.slot);
    }

    fn menu_closed(&self, _host: &mut dyn ServerHost, event: &mut MenuClosedEvent) {
        let mut state = lock_state();
        if state
            .open_menus
            .get(&event.uuid)
            .is_some_and(|m| m.window == event.window)
        {
            state.open_menus.remove(&event.uuid);
        }
    }

    fn entity_interact(
        &self,
        host: HostSide<'_>,
        event: &mut EntityInteractEvent<'_>,
    ) -> Option<InteractionResult> {
        if event.dimension != LOBBY_LEVEL && event.dimension != ARENA_LEVEL {
            return None;
        }
        let mut state = lock_state();
        let mut kind = state.npc_kind(event.entity as u32);
        let player_opt = match host {
            HostSide::Server(ref sh) => sh.players().acting_player(),
            _ => None,
        };
        let player_pos = match (host, player_opt) {
            (HostSide::Server(sh), Some(p)) => p.entity().position(sh),
            _ => None,
        };
        // Fallback by NPC podium proximity so right-clicking always works even if `all_entities` missed a cross-dimension villager.
        if kind.is_none() && event.kind == "minecraft:villager" {
            if let Some(pos) = player_pos {
                if event.dimension == LOBBY_LEVEL {
                    let mut best: Option<(f64, NpcKind)> = None;
                    for npc in &state.hub_config.npcs {
                        let d2 = (pos[0] - npc.pos[0]).powi(2) + (pos[2] - npc.pos[2]).powi(2);
                        let nk = match npc.kind.as_str() {
                            "bedwars" => NpcKind::LobbyBedwars,
                            "survival" => NpcKind::LobbySurvival,
                            _ => continue,
                        };
                        if best.is_none_or(|(b, _)| d2 < b) {
                            best = Some((d2, nk));
                        }
                    }
                    kind = best.map(|(_, k)| k);
                } else if event.dimension == ARENA_LEVEL {
                    let mut best: Option<(f64, NpcKind)> = None;
                    for team in state.map_config.enabled_teams() {
                        let Some(tc) = state.map_config.team(team) else {
                            continue;
                        };
                        let (ip, _) = tc.item_shop_pos();
                        let d_item = (pos[0] - ip[0]).powi(2) + (pos[2] - ip[2]).powi(2);
                        if best.is_none_or(|(b, _)| d_item < b) {
                            best = Some((d_item, NpcKind::BwItemShop));
                        }
                        let (up, _) = tc.upgrade_shop_pos();
                        let d_upg = (pos[0] - up[0]).powi(2) + (pos[2] - up[2]).powi(2);
                        if best.is_none_or(|(b, _)| d_upg < b) {
                            best = Some((d_upg, NpcKind::BwUpgradeShop));
                        }
                    }
                    if let Some((dist2, k)) = best {
                        if dist2 <= 64.0 {
                            kind = Some(k);
                        }
                    }
                }
            }
        }
        let kind = kind?;
        if let Some(player) = player_opt {
            let uuid = player.uuid();
            match kind {
                NpcKind::LobbyBedwars => state.pending_actions.push(PendingAction::GoToBedwars(uuid)),
                NpcKind::LobbySurvival => state.pending_actions.push(PendingAction::GoToSurvival(uuid)),
                NpcKind::BwItemShop => state.pending_actions.push(PendingAction::OpenMenu(uuid, MenuKind::ItemShop(ShopTab::Blocks))),
                NpcKind::BwUpgradeShop => state.pending_actions.push(PendingAction::OpenMenu(uuid, MenuKind::UpgradeShop)),
            }
        }
        Some(InteractionResult::Success)
    }

    fn right_click_item(
        &self,
        host: HostSide<'_>,
        event: &mut RightClickItemEvent<'_>,
    ) -> Flow {
        let _ = host;
        let item_id = match host {
            HostSide::Server(ref sh) => event.click.stack.item().id(&**sh),
            _ => return Flow::Continue,
        };
        let uuid = event.click.player;
        let mut state = lock_state();
        let zone = state.zones.get(&uuid).copied();
        match (zone, item_id.as_str()) {
            (Some(PlayerZone::Lobby), "minecraft:compass") => {
                state.pending_actions.push(PendingAction::OpenMenu(uuid, MenuKind::HubSelector));
                *event.cancellation_result = InteractionResult::Success;
                Flow::Cancel
            }
            (Some(PlayerZone::Lobby), "minecraft:red_bed") => {
                state.pending_actions.push(PendingAction::OpenMenu(uuid, MenuKind::BedwarsMapSelector));
                *event.cancellation_result = InteractionResult::Success;
                Flow::Cancel
            }
            (Some(PlayerZone::Lobby), "minecraft:grass_block") => {
                state.pending_actions.push(PendingAction::GoToSurvival(uuid));
                *event.cancellation_result = InteractionResult::Success;
                Flow::Cancel
            }
            (Some(PlayerZone::Bedwars), "minecraft:white_wool") if state.phase != GamePhase::Running => {
                state.pending_actions.push(PendingAction::OpenMenu(uuid, MenuKind::TeamSelector));
                *event.cancellation_result = InteractionResult::Success;
                Flow::Cancel
            }
            (Some(PlayerZone::Bedwars), "minecraft:nether_star") if state.phase == GamePhase::Waiting => {
                state.pending_actions.push(PendingAction::StartMatch(uuid));
                *event.cancellation_result = InteractionResult::Success;
                Flow::Cancel
            }
            (Some(PlayerZone::Bedwars), "minecraft:compass") if state.phase != GamePhase::Running => {
                state.pending_actions.push(PendingAction::GoToHub(uuid));
                *event.cancellation_result = InteractionResult::Success;
                Flow::Cancel
            }
            (Some(PlayerZone::Bedwars), "minecraft:fire_charge") if state.phase == GamePhase::Running => {
                state.pending_actions.push(PendingAction::UseFireball(uuid));
                *event.cancellation_result = InteractionResult::Success;
                Flow::Cancel
            }
            (Some(PlayerZone::Bedwars), "minecraft:egg") if state.phase == GamePhase::Running => {
                state.pending_actions.push(PendingAction::UseBridgeEgg(uuid));
                *event.cancellation_result = InteractionResult::Success;
                Flow::Cancel
            }
            (Some(PlayerZone::Bedwars), "minecraft:blaze_rod") if state.phase == GamePhase::Running => {
                state.pending_actions.push(PendingAction::UseRescuePlatform(uuid));
                *event.cancellation_result = InteractionResult::Success;
                Flow::Cancel
            }
            _ => Flow::Continue,
        }
    }

    fn right_click_block(
        &self,
        host: HostSide<'_>,
        event: &mut RightClickBlockEvent<'_>,
    ) -> Flow {
        let uuid = event.click.player;
        let clicked_pos = event.click.pos;
        let mut state = lock_state();
        // Team-lock shared Team Chests even when right-clicking with an empty hand!
        if state.zones.get(&uuid) == Some(&PlayerZone::Bedwars) && state.phase == GamePhase::Running {
            if let Some(owner_team) = state.team_of_chest(clicked_pos) {
                let my_team = state.players.get(&uuid).map(|p| p.team);
                if my_team != Some(owner_team) {
                    event.cancelled = true;
                    *event.cancellation_result = InteractionResult::Fail;
                    if let HostSide::Server(sh) = host {
                        if let Some(p) = sh.player(uuid) {
                            let _ = p.action_bar(sh, keys::bold("这是敌方队伍箱子，不能打开！", "red"));
                        }
                    }
                    return Flow::Cancel;
                }
            }
        }
        let Some(stack) = event.click.stack else {
            return Flow::Continue;
        };
        let item_id = match host {
            HostSide::Server(ref sh) => stack.item().id(&**sh),
            _ => return Flow::Continue,
        };
        if state.zones.get(&uuid) == Some(&PlayerZone::Lobby) {
            match item_id.as_str() {
                "minecraft:compass" => state.pending_actions.push(PendingAction::OpenMenu(uuid, MenuKind::HubSelector)),
                "minecraft:red_bed" => state.pending_actions.push(PendingAction::OpenMenu(uuid, MenuKind::BedwarsMapSelector)),
                "minecraft:grass_block" => state.pending_actions.push(PendingAction::GoToSurvival(uuid)),
                _ => {}
            }
            *event.cancellation_result = InteractionResult::Success;
            return Flow::Cancel;
        }
        if state.zones.get(&uuid) == Some(&PlayerZone::Bedwars)
            && state.phase != GamePhase::Running
        {
            match item_id.as_str() {
                "minecraft:white_wool" if state.phase == GamePhase::Waiting => {
                    state.pending_actions.push(PendingAction::OpenMenu(uuid, MenuKind::TeamSelector));
                }
                "minecraft:nether_star" if state.phase == GamePhase::Waiting => {
                    state.pending_actions.push(PendingAction::StartMatch(uuid));
                }
                "minecraft:compass" if state.phase == GamePhase::Waiting => {
                    state.pending_actions.push(PendingAction::GoToHub(uuid));
                }
                _ => {}
            }
            *event.cancellation_result = InteractionResult::Success;
            return Flow::Cancel;
        }
        if state.zones.get(&uuid) == Some(&PlayerZone::Bedwars)
            && state.phase == GamePhase::Running
            && item_id == "minecraft:egg"
        {
            state.pending_actions.push(PendingAction::UseBridgeEgg(uuid));
            *event.cancellation_result = InteractionResult::Success;
            return Flow::Cancel;
        }
        if state.zones.get(&uuid) == Some(&PlayerZone::Bedwars)
            && state.phase == GamePhase::Running
            && item_id == "minecraft:fire_charge"
        {
            state.pending_actions.push(PendingAction::UseFireball(uuid));
            *event.cancellation_result = InteractionResult::Success;
            return Flow::Cancel;
        }
        if state.zones.get(&uuid) == Some(&PlayerZone::Bedwars)
            && state.phase == GamePhase::Running
            && item_id == "minecraft:blaze_rod"
        {
            state.pending_actions.push(PendingAction::UseRescuePlatform(uuid));
            *event.cancellation_result = InteractionResult::Success;
            return Flow::Cancel;
        }
        Flow::Continue
    }

    fn item_toss(&self, host: &mut dyn ServerHost, event: &mut ItemTossEvent) -> Flow {
        let state = lock_state();
        if state.zones.get(&event.player) == Some(&PlayerZone::Lobby) {
            let _ = event.item.return_on_cancel(host);
            event.cancelled = true;
            return Flow::Cancel;
        }
        if state.zones.get(&event.player) == Some(&PlayerZone::Bedwars) && state.phase != GamePhase::Running {
            let _ = event.item.return_on_cancel(host);
            event.cancelled = true;
            return Flow::Cancel;
        }
        Flow::Continue
    }
}

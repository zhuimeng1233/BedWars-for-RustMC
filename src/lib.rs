//! Horizon BedWars & Hub (`horizon_bedwars` v0.4.0) — pure server-side native mod for Horizon 1231 (`b7fad5b`).
//!
//! Features:
//! - Isolated multi-room BedWars (`horizon_bedwars:arena`, `horizon_bedwars:arena/r{n}`) + persistent Lobby Hub + Survival
//! - Hot-reloaded `server_config.json` + OP 4 `/bw rule` + per-room overrides + Brigadier Tab completion
//! - Auto client-locale i18n (`PlayerRef::locale` / `#31977`) + `/bw lang <auto|zh|en>`
//! - Hardcoded `/bw bug` / `/bw feedback` attribution & diagnostics (+ optional server owner contact)
//! - Fireball ignite toggle (default off), Potions shop tab (Speed II / Jump V / Strength I, no invisibility),
//!   Blindness Trap (60s team CD), auto bed break, forced draw timeout, 3rd built-in map `shattered_glacier_4x5`
//! - Fixes: AI 3D DDA + world-block bed LOS check, Shift-placing directly onto beds/chests
//! - Perf: single-scan entity/item snapshots per room tick, dirty-checked sidebars & disk saves, 3D voxel bitset.

mod ai;
mod arena;
mod builtin_hub;
mod builtin_maps;
mod commands;
mod config;
mod game;
mod hub;
mod i18n;
mod keys;
mod model;
mod shop;
mod storage;

use config::{HORIZON_SDK_TAG, MOD_AUTHOR, MOD_ISSUES_URL, MOD_VERSION, RULE_SPECS};
use i18n::{Lang, LangPref, resolve_lang, tr};
use model::{
    Attacker, DEFAULT_ARENA_LEVEL, DEFAULT_ROOM_ID, DeferredHostAction, FIXED_DAY_TICKS,
    GamePhase, GenScaleConfig, HubState, LOBBY_LEVEL, MenuKind, NpcKind, PendingAction,
    PlayerZone, RoomState, ShopTab, TeamColor,
};
use mod_api::{
    AttackEntityEvent, BreakBlockEvent, ChatRecipientEvent, Command, CommandArgumentValue,
    CommandSource, EntityRef, EntityInteractEvent, EntityJoinLevelEvent, EntityPlaceEvent,
    ExplosionDetonateEvent, Flow, Hand, HostSide, Hooks, InteractionResult, ItemTossEvent,
    LevelTickPostEvent, LivingDeathEvent, LivingEntityUseItemFinishEvent,
    LivingIncomingDamageEvent, MenuClickedEvent, MenuClosedEvent, PlayerLoggedInEvent,
    PlayerLoggedOutEvent, PlayerLoginProfileEvent, PlayerRespawnPositionEvent,
    PlayerRespawnedEvent, RegisterCommandsEvent, Registrar, RegistrationContext,
    RightClickBlockEvent, RightClickItemEvent, RunModCommandEvent, RuntimeGenerator, RuntimeLevel,
    RuntimeLevelError, ServerAboutToStartEvent, ServerChatEvent, ServerHost, ServerTickEvent,
    ServerTickPhase, SoundSource, Text,
};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};

static STATE: OnceLock<Mutex<HubState>> = OnceLock::new();
static PROFILE_CACHE: OnceLock<Mutex<HashMap<u128, (String, Option<String>)>>> = OnceLock::new();
static JOIN_BUFFER: OnceLock<Mutex<Vec<(String, u32, String)>>> = OnceLock::new();

fn lock_state() -> std::sync::MutexGuard<'static, HubState> {
    STATE
        .get_or_init(|| Mutex::new(HubState::default()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

fn try_lock_state() -> Option<std::sync::MutexGuard<'static, HubState>> {
    STATE.get()?.try_lock().ok()
}

fn lock_profile_cache() -> std::sync::MutexGuard<'static, HashMap<u128, (String, Option<String>)>> {
    PROFILE_CACHE
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

fn lock_join_buffer() -> std::sync::MutexGuard<'static, Vec<(String, u32, String)>> {
    JOIN_BUFFER
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Clears captured `entity_join_level` IDs for a specific room dimension before synchronous `summon`.
pub(crate) fn clear_join_buffer(dim: &str) {
    lock_join_buffer().retain(|(d, _, _)| d != dim);
}

/// Pops the latest entity ID matching `(dim, expected_kind)` captured during synchronous `summon`.
pub(crate) fn take_last_join_id(dim: &str, expected_kind: &str) -> Option<u32> {
    let mut buf = lock_join_buffer();
    let idx = buf.iter().rposition(|(d, _, k)| d == dim && k == expected_kind)?;
    Some(buf.remove(idx).1)
}

#[derive(Default)]
pub struct BedwarsMod;

fn ensure_config_loaded(host: &dyn ServerHost, hub: &mut HubState) {
    if !hub.config_loaded {
        let (cfg, corrupt) = config::load_server_config(host, hub.tick);
        hub.config = cfg;
        hub.config_corrupt = corrupt;
        hub.config_loaded = true;
        let def_map = hub.config.default_map_id.clone();
        if let Some(def_room) = hub.rooms.get_mut(DEFAULT_ROOM_ID) {
            def_room.ai_enabled = hub.config.ai_enabled;
            def_room.team_size = hub.config.ai_default_team_size;
            def_room.fill_player_team = hub.config.ai_fill_player_team;
            if !def_room.map_config_loaded {
                if let Some(mcfg) = arena::load_map_config_by_id(host, &def_map) {
                    def_room.active_map_id = def_map;
                    def_room.map_config = mcfg;
                }
            }
        }
        game::sync_room_suggestions(hub);
    }
}

fn ensure_runtime_levels(host: &mut dyn ServerHost, hub: &mut HubState) {
    ensure_config_loaded(host, hub);
        if !hub.lobby_open {
            let lvl = RuntimeLevel::new("minecraft:overworld", RuntimeGenerator::Void, 0);
            match host.runtime_levels().open(LOBBY_LEVEL, lvl) {
                Ok(_) | Err(RuntimeLevelError::AlreadyOpen) => {
                    hub.lobby_open = true;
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
                    hub.lobby_open = true;
                }
            }
        } else if !hub.lobby_built {
            hub::build_lobby(host, hub);
        }

    let global_def_map = hub.config.default_map_id.clone();
    let hub_tick = hub.tick;
    let room_ids = hub.room_ids();
    for rid in room_ids {
        let Some(room) = hub.rooms.get_mut(&rid) else { continue };
        if !room.arena_open {
            let dim = room.level_id.clone();
            let lvl = RuntimeLevel::new("minecraft:overworld", RuntimeGenerator::Void, 0);
            match host.runtime_levels().open(&dim, lvl) {
                Ok(_) | Err(RuntimeLevelError::AlreadyOpen) => {
                    room.arena_open = true;
                    let _ = host.messages().console_log(
                        "horizon_bedwars",
                        mod_api::ConsoleLevel::Info,
                        &format!("opened runtime level '{dim}' for room '{rid}'"),
                    );
                }
                Err(RuntimeLevelError::Unavailable) => return,
                Err(e) => {
                    let _ = host.messages().console_log(
                        "horizon_bedwars",
                        mod_api::ConsoleLevel::Error,
                        &format!("failed to open arena level '{dim}': {e:?}"),
                    );
                    room.arena_open = true;
                }
            }
            // Wait 1 tick for the newly opened RuntimeLevel to register with the command dispatcher.
            continue;
        }
        if room.arena_open && !room.arena_built {
            arena::build_full_arena(host, room, &global_def_map, hub_tick);
        }
    }
}

fn is_player_alive_in_room(hub: &HubState, room_id: &str, uuid: u128) -> bool {
    hub.zones.get(&uuid) == Some(&PlayerZone::Bedwars)
        && hub.player_room.get(&uuid).map(String::as_str) == Some(room_id)
        && hub.rooms.get(room_id).is_some_and(|r| {
            r.phase == GamePhase::Running
                && r.players.get(&uuid).is_some_and(|bp| !bp.eliminated && bp.respawn_ticks == 0)
        })
}

fn is_player_alive_any_room(hub: &HubState, uuid: u128) -> Option<String> {
    if hub.zones.get(&uuid) != Some(&PlayerZone::Bedwars) {
        return None;
    }
    let rid = hub.player_room.get(&uuid)?.clone();
    is_player_alive_in_room(hub, &rid, uuid).then_some(rid)
}

/// Prints hardcoded attribution + GitHub Issues link + copyable diagnostic line
/// + optional owner contact/URL (automatically hidden when empty!).
pub(crate) fn send_bug_report(host: &mut dyn ServerHost, hub: &HubState, player: mod_api::PlayerRef) {
    let uuid = player.uuid();
    let lang = resolve_lang(host, hub.lang_pref(uuid), uuid);
    let (room_id, map_id, phase_str) = match hub.player_room.get(&uuid).and_then(|rid| hub.rooms.get(rid)) {
        Some(r) => (r.room_id.as_str(), r.active_map_id.as_str(), i18n::phase_label(lang, r.phase)),
        None => ("lobby/survival", "-", "-"),
    };
    let diag = format!(
        "mod=horizon_bedwars v{MOD_VERSION} | sdk={HORIZON_SDK_TAG} | room={room_id} | map={map_id} | phase={phase_str}"
    );

    let _ = player.tell(host, keys::bold(tr(lang, "=== Horizon 起床战争 Bug 反馈 ===", "=== Horizon BedWars Bug Report ==="), "gold"));
    let _ = player.tell(
        host,
        keys::colored(
            match lang {
                Lang::Zh => format!("作者: {MOD_AUTHOR} · 版本: v{MOD_VERSION}"),
                Lang::En => format!("Author: {MOD_AUTHOR} · Version: v{MOD_VERSION}"),
            },
            "aqua",
        ),
    );
    let _ = player.tell(
        host,
        i18n::link_text(
            tr(lang, "▶ 点击打开 GitHub Issues 提交反馈", "▶ Click to open GitHub Issues"),
            MOD_ISSUES_URL,
            "green",
        ),
    );
    let _ = player.tell(host, keys::colored(MOD_ISSUES_URL, "gray"));
    let _ = player.tell(
        host,
        i18n::copy_text(
            &format!("{} {diag}", tr(lang, "▶ 点击复制诊断摘要:", "▶ Click to copy diagnostics:")),
            &diag,
            "yellow",
        ),
    );
    if !hub.config.server_owner_contact.is_empty() {
        let _ = player.tell(
            host,
            keys::colored(
                format!("{}: {}", tr(lang, "本服联系方式", "Server Contact"), hub.config.server_owner_contact),
                "white",
            ),
        );
    }
    if config::is_safe_http_url(&hub.config.server_social_url) {
        let _ = player.tell(
            host,
            i18n::link_text(
                tr(lang, "▶ 本服社区链接", "▶ Server Community Link"),
                &hub.config.server_social_url,
                "light_purple",
            ),
        );
    }
}

fn process_pending_actions(host: &mut dyn ServerHost, hub: &mut HubState) {
    let actions = std::mem::take(&mut hub.pending_actions);
    for action in actions {
        match action {
            PendingAction::OpenMenu(uuid, kind) => shop::open_menu(host, hub, uuid, kind),
            PendingAction::GoToHub(uuid) => {
                if let Some(p) = host.player(uuid) { hub::send_to_lobby(host, hub, p); }
            }
            PendingAction::GoToSurvival(uuid) => {
                if let Some(p) = host.player(uuid) { hub::send_to_survival(host, hub, p); }
            }
            PendingAction::StartMatch(uuid) => {
                if let Some(rid) = hub.player_room.get(&uuid).cloned() {
                    if hub.rooms.get(&rid).is_some_and(|r| matches!(r.phase, GamePhase::Waiting | GamePhase::Countdown)) {
                        game::try_start_match(host, hub, &rid, Some(uuid));
                    }
                }
            }
            PendingAction::UseFireball(uuid) => {
                if let Some(rid) = is_player_alive_any_room(hub, uuid) {
                    game::fire_fireball(host, hub, &rid, uuid);
                }
            }
            PendingAction::UseBridgeEgg(uuid) => {
                if let Some(rid) = is_player_alive_any_room(hub, uuid) {
                    game::fire_bridge_egg(host, hub, &rid, uuid);
                }
            }
            PendingAction::UseRescuePlatform(uuid) => {
                if let Some(rid) = is_player_alive_any_room(hub, uuid) {
                    game::use_rescue_platform(host, hub, &rid, uuid);
                }
            }
            PendingAction::UseReturnScroll(uuid) => {
                if let Some(rid) = is_player_alive_any_room(hub, uuid) {
                    game::start_return_scroll(host, hub, &rid, uuid);
                }
            }
            PendingAction::SpawnTnt(rid, pos, attacker) => {
                let now = hub.tick;
                if let Some(room) = hub.rooms.get_mut(&rid) {
                    if room.phase == GamePhase::Running {
                        game::spawn_lit_tnt(host, room, pos, attacker, now);
                    }
                }
            }
        }
    }
}

fn execute_deferred_host_actions(host: &mut dyn ServerHost, actions: Vec<DeferredHostAction>) {
    // Group entity lookup lazily per dimension if needed.
    let mut cached_ents: HashMap<String, HashMap<u32, EntityRef>> = HashMap::new();
    for act in actions {
        match act {
            DeferredHostAction::HurtPlayer {
                room_id,
                victim,
                attacker_tag,
                attacker_entity_id,
                attacker_pos,
                dmg,
                is_crit,
                kb_strength,
                kb_y,
            } => {
                let (dim, proceed) = {
                    let mut hub = lock_state();
                    let tick = hub.tick;
                    let Some(room) = hub.rooms.get_mut(&room_id) else { continue };
                    if room.phase != GamePhase::Running
                        || !room.players.get(&victim).is_some_and(|bp| !bp.eliminated && bp.respawn_ticks == 0)
                    {
                        continue;
                    }
                    let Some(att_idx) = room
                        .bots
                        .iter()
                        .position(|b| b.tag == attacker_tag && !b.eliminated && b.respawn_ticks == 0)
                    else { continue };
                    let att_team = room.bots[att_idx].team;
                    let vic_team = room.players.get(&victim).map(|p| p.team);
                    if vic_team == Some(att_team) {
                        (String::new(), false)
                    } else {
                        if let Some((Attacker::Player(prev_u), pt)) = room.last_attacker.get(&victim).copied() {
                            room.last_human_assist.insert(victim, (prev_u, pt));
                        }
                        room.last_attacker.insert(victim, (Attacker::Bot(att_idx), tick));
                        (room.level_id.clone(), true)
                    }
                };
                if !proceed { continue; }
                if let Some(p) = host.player(victim) {
                    let _ = p.entity().hurt(host, "minecraft:mob_attack", dmg, None, None);
                    if let Some(hpos) = p.entity().position(host) {
                        let kx = hpos[0] - attacker_pos[0];
                        let kz = hpos[2] - attacker_pos[2];
                        let kl = (kx * kx + kz * kz).sqrt().max(0.01);
                        let _ = p.set_velocity(host, [kx / kl * kb_strength, kb_y, kz / kl * kb_strength]);
                    }
                    let snd = if is_crit { "minecraft:entity.player.attack.crit" } else { "minecraft:entity.player.hurt" };
                    let _ = p.play_sound(host, snd, SoundSource::Players, 0.85, 1.0);
                }
                if let Some(aeid) = attacker_entity_id {
                    let map = cached_ents.entry(dim.clone()).or_insert_with(|| {
                        storage::find_level(host, &dim)
                            .and_then(|l| l.all_entities(host))
                            .map(|es| es.into_iter().map(|e| (e.id(), e)).collect())
                            .unwrap_or_default()
                    });
                    if let Some(&e) = map.get(&aeid) {
                        if let Some(lv) = host.living(e) {
                            let _ = lv.swing(host, Hand::Main, true);
                        }
                    }
                }
            }
            DeferredHostAction::DamageBot {
                room_id,
                attacker_tag,
                target_tag,
                target_entity_id,
                attacker_idx,
                target_idx,
                attacker_pos,
                target_pos,
                dmg,
                kb_strength,
                kb_y,
            } => {
                let (dim, origin, radius, proceed, prev_att, prev_human) = {
                    let mut hub = lock_state();
                    let tick = hub.tick;
                    let Some(room) = hub.rooms.get_mut(&room_id) else { continue };
                    let ok = room.phase == GamePhase::Running
                        && room.bots.get(attacker_idx).is_some_and(|b| b.tag == attacker_tag && !b.eliminated)
                        && room.bots.get(target_idx).is_some_and(|b| b.tag == target_tag && !b.eliminated && b.respawn_ticks == 0)
                        && room.bots[attacker_idx].team != room.bots[target_idx].team;
                    let mut pa = None;
                    let mut ph = None;
                    if ok {
                        if let Some(tbot) = room.bots.get_mut(target_idx) {
                            pa = tbot.last_attacker;
                            ph = tbot.prev_human_attacker;
                            if let Some((Attacker::Player(prev_u), pt)) = pa {
                                tbot.prev_human_attacker = Some((prev_u, pt));
                            }
                            tbot.last_attacker = Some((Attacker::Bot(attacker_idx), tick));
                        }
                    }
                    (room.level_id.clone(), room.map_config.center_f64(), room.map_config.entity_radius(), ok, pa, ph)
                };
                if !proceed { continue; }
                let dmg_cmd = format!(
                    "execute in {dim} positioned {:.1} {:.1} {:.1} run damage @e[tag={target_tag},limit=1,distance=..{radius}] {dmg:.1} minecraft:mob_attack by @e[tag={attacker_tag},limit=1,distance=..{radius}]",
                    origin[0], origin[1], origin[2]
                );
                if !host.commands().run_command(&dmg_cmd) {
                    let mut hub = lock_state();
                    if let Some(tbot) = hub.rooms.get_mut(&room_id).and_then(|r| r.bots.get_mut(target_idx)) {
                        if !tbot.eliminated && tbot.respawn_ticks == 0 && tbot.tag == target_tag {
                            tbot.last_attacker = prev_att;
                            tbot.prev_human_attacker = prev_human;
                        }
                    }
                    continue;
                }
                if let Some(teid) = target_entity_id {
                    let map = cached_ents.entry(dim.clone()).or_insert_with(|| {
                        storage::find_level(host, &dim)
                            .and_then(|l| l.all_entities(host))
                            .map(|es| es.into_iter().map(|e| (e.id(), e)).collect())
                            .unwrap_or_default()
                    });
                    if let Some(&ent) = map.get(&teid) {
                        let kx = target_pos[0] - attacker_pos[0];
                        let kz = target_pos[2] - attacker_pos[2];
                        let kl = (kx * kx + kz * kz).sqrt().max(0.01);
                        let _ = ent.set_velocity(host, [kx / kl * kb_strength, kb_y, kz / kl * kb_strength]);
                    }
                }
                if let Some(lvl) = storage::find_level(host, &dim) {
                    let _ = lvl.play_sound(host, "minecraft:entity.player.hurt", target_pos, SoundSource::Players, 0.7, 1.0);
                }
            }
            DeferredHostAction::RunCommand(cmd) => {
                let _ = host.commands().run_command(&cmd);
            }
        }
    }
}

fn is_protected_container_block(block_id: &str) -> bool {
    matches!(
        block_id,
        "minecraft:chest"
            | "minecraft:trapped_chest"
            | "minecraft:barrel"
            | "minecraft:hopper"
            | "minecraft:furnace"
            | "minecraft:blast_furnace"
            | "minecraft:smoker"
            | "minecraft:dispenser"
            | "minecraft:dropper"
            | "minecraft:ender_chest"
    ) || block_id.ends_with("_shulker_box")
}

fn is_lobby_interactive_block(block_id: &str) -> bool {
    is_protected_container_block(block_id)
        || block_id.ends_with("_bed")
        || block_id.ends_with("_door")
        || block_id.ends_with("_trapdoor")
        || block_id.ends_with("_fence_gate")
        || block_id.ends_with("_button")
        || block_id == "minecraft:lever"
        || block_id == "minecraft:crafting_table"
        || block_id == "minecraft:anvil"
        || block_id == "minecraft:chipped_anvil"
        || block_id == "minecraft:damaged_anvil"
}

fn is_fireball_blast_near(room: &RoomState, now: u64, center: [f64; 3]) -> bool {
    let dist_sq = |p: &[f64; 3]| -> f64 {
        let dx = p[0] - center[0];
        let dy = p[1] - center[1];
        let dz = p[2] - center[2];
        dx * dx + dy * dy + dz * dz
    };
    let mut best_fb_d2 = f64::INFINITY;
    for (_, pos, t) in room.active_fireballs.values() {
        if now.saturating_sub(*t) <= 40 {
            best_fb_d2 = best_fb_d2.min(dist_sq(pos));
        }
    }
    for (pos, t) in &room.recent_fireball_blasts {
        if now.saturating_sub(*t) <= 8 {
            best_fb_d2 = best_fb_d2.min(dist_sq(pos));
        }
    }
    if best_fb_d2 > 7.0 * 7.0 {
        return false;
    }
    let mut best_tnt_d2 = f64::INFINITY;
    for (pos, _, t) in &room.active_tnt {
        if now.saturating_sub(*t) <= 160 {
            best_tnt_d2 = best_tnt_d2.min(dist_sq(pos));
        }
    }
    best_fb_d2 <= best_tnt_d2
}

fn resolve_attacker_team(room: &RoomState, att: Attacker) -> Option<TeamColor> {
    match att {
        Attacker::Player(u) => room.players.get(&u).map(|p| p.team),
        Attacker::Bot(i) => room.bots.get(i).map(|b| b.team),
    }
}

fn is_explosive_damage(damage_type: &str) -> bool {
    matches!(
        damage_type,
        "minecraft:explosion"
            | "minecraft:player_explosion"
            | "minecraft:fireball"
            | "minecraft:unattributed_fireball"
    )
}

#[mod_api::horizon_mod]
impl Hooks for BedwarsMod {
    fn register(&self, registrar: &mut dyn Registrar, _ctx: &RegistrationContext) {
        keys::register_all(registrar);
        commands::register_all_args(registrar);
    }

    fn player_login_profile(&self, event: &mut PlayerLoginProfileEvent<'_>) {
        let tex = event.properties.iter().find(|p| p.name == "textures").map(|p| {
            (p.value.clone(), p.signature.clone())
        });
        if let Some(pair) = tex {
            lock_profile_cache().insert(event.player, pair);
        }
    }

    fn entity_join_level(
        &self,
        _host: &mut dyn ServerHost,
        event: &mut EntityJoinLevelEvent<'_>,
    ) -> Flow {
        if event.dimension.starts_with(DEFAULT_ARENA_LEVEL)
            && matches!(event.kind, "minecraft:mannequin" | "minecraft:fireball" | "minecraft:arrow")
        {
            let mut buf = lock_join_buffer();
            if buf.len() >= 128 {
                buf.drain(0..64);
            }
            buf.push((event.dimension.to_string(), event.entity, event.kind.to_string()));
        }
        Flow::Continue
    }

    fn living_entity_use_item_finish(
        &self,
        host: HostSide<'_>,
        event: &mut LivingEntityUseItemFinishEvent<'_>,
    ) {
        let HostSide::Server(sh) = host else { return };
        if event.stack.item().id(&*sh) != "minecraft:potion" {
            return;
        }
        if keys::has_custom_tag(&*sh, event.stack, keys::TAG_POTION_SPEED)
            || keys::has_custom_tag(&*sh, event.stack, keys::TAG_POTION_JUMP)
            || keys::has_custom_tag(&*sh, event.stack, keys::TAG_POTION_STRENGTH)
        {
            // Remove empty glass bottle immediately after drinking a BedWars shop potion!
            *event.result = None;
        }
    }

    fn level_tick_post(&self, host: HostSide<'_>, event: &mut LevelTickPostEvent) {
        let HostSide::Server(sh) = host else { return };
        let dim_id = event.level.dimension_id();

        if dim_id == LOBBY_LEVEL {
            let mut hub = lock_state();
            if hub.lobby_built {
                if hub.showcase_refresh_needed {
                    hub::refresh_showcase(sh, &mut hub);
                }
                if hub.lobby_npcs.len() < hub.hub_config.npcs.len() {
                    arena::refresh_npc_ids(sh, LOBBY_LEVEL, &mut hub.lobby_npcs);
                }
                if hub.npc_snap_pending_lobby {
                    hub.npc_snap_pending_lobby = false;
                    hub::snap_drifted_lobby_npcs(sh, &mut hub);
                }
            }
            if hub.config.always_noon && hub.tick % 10 == 0 {
                let lps: Vec<u128> = hub
                    .zones
                    .iter()
                    .filter_map(|(&u, &z)| (z == PlayerZone::Lobby).then_some(u))
                    .collect();
                for u in lps {
                    if let Some(p) = sh.player(u) {
                        if p.dimension(sh).map(|d| d.to_string()).as_deref() == Some(LOBBY_LEVEL) {
                            let _ = p.set_time(sh, FIXED_DAY_TICKS, false);
                        }
                    }
                }
            }
            return;
        }

        let room_id_opt = {
            let hub = lock_state();
            hub.room_id_for_dim(&dim_id).map(str::to_string)
        };
        let Some(room_id) = room_id_opt else { return };

        // Apply per-player fixed noon INSIDE `level_tick_post` so `dim_id` is the in-place level!
        // (Horizon's `PlayerRef::set_time` returns `false` when called from `server_tick` for another level.)
        {
            let (do_noon, rplayers) = {
                let hub = lock_state();
                let Some(room) = hub.rooms.get(&room_id) else { return };
                let noon = room.rule_overrides.always_noon.unwrap_or(hub.config.always_noon);
                let run = noon && (hub.tick % 10 == 0 || (room.phase == GamePhase::Running && room.elapsed_ticks <= 40));
                if run {
                    (true, room.players.keys().copied().collect::<Vec<u128>>())
                } else {
                    (false, Vec::new())
                }
            };
            if do_noon {
                for u in rplayers {
                    if let Some(p) = sh.player(u) {
                        if p.dimension(sh).map(|d| d.to_string()).as_deref() == Some(dim_id) {
                            if !p.set_time(sh, FIXED_DAY_TICKS, false) {
                                log::warn!("horizon_bedwars: level_tick_post set_time(6000) returned false in '{dim_id}'");
                            }
                        }
                    }
                }
            }
        }

        // Determine what snapshots this room actually needs this tick (at most 1 all_entities + 1 item_entities!).
        let (need_ents, need_items, fire_clears, snap_npcs, do_npc_refresh) = {
            let mut hub = lock_state();
            let Some(room) = hub.rooms.get_mut(&room_id) else { return };
            if !room.arena_built { return; }
            let fc = std::mem::take(&mut room.pending_fire_clears);
            let sn = if room.npc_snap_pending_arena { room.npc_snap_pending_arena = false; true } else { false };
            let expected_npcs = room.map_config.enabled_teams().len() * 2;
            let nr = room.arena_npcs.len() < expected_npcs;
            let running = room.phase == GamePhase::Running;
            let ne = running && (
                !room.pending_fireball_spawns.is_empty()
                    || !room.pending_arrow_spawns.is_empty()
                    || !room.active_fireballs.is_empty()
                    || room.bot_tick_pending
                    || room.bot_heal_pending
            );
            let ni = running; // generators + AI mid-island pickup
            (ne, ni, fc, sn, nr)
        };

        for (center, r) in fire_clears {
            arena::clear_fire_in_box(sh, &dim_id, center, r);
        }

        let level_opt = if need_ents || need_items { storage::find_level(sh, &dim_id) } else { None };
        let ents_opt = if need_ents { level_opt.and_then(|l| l.all_entities(sh)) } else { None };
        let items_opt = if need_items { level_opt.and_then(|l| l.item_entities(sh)) } else { None };
        let entity_scan_ok = ents_opt.is_some();
        let ents_slice: &[EntityRef] = ents_opt.as_deref().unwrap_or(&[]);
        let items_slice: &[(EntityRef, mod_api::ItemStack)] = items_opt.as_deref().unwrap_or(&[]);

        let deferred = {
            let mut hub = lock_state();
            let now = hub.tick;
            let global_cfg = hub.config.clone();

            if do_npc_refresh {
                if let Some(room) = hub.rooms.get_mut(&room_id) {
                    arena::refresh_npc_ids(sh, &dim_id, &mut room.arena_npcs);
                }
            }
            if snap_npcs {
                if let Some(room) = hub.rooms.get_mut(&room_id) {
                    hub::snap_drifted_arena_npcs(sh, room);
                }
            }

            let (run_bots, run_heal, is_running) = {
                let Some(room) = hub.rooms.get_mut(&room_id) else { return };
                let running = room.phase == GamePhase::Running;
                if running {
                    game::resolve_pending_projectiles(sh, room, ents_slice, now);
                    if let Some(lvl) = level_opt {
                        game::tick_arena_generators(sh, room, &global_cfg, lvl, items_slice);
                    }
                    let rb = if room.bot_tick_pending { room.bot_tick_pending = false; true } else { false };
                    let rh = if room.bot_heal_pending { room.bot_heal_pending = false; true } else { false };
                    (rb, rh, true)
                } else {
                    room.bot_tick_pending = false;
                    room.bot_heal_pending = false;
                    (false, false, false)
                }
            };

            if is_running && run_bots {
                ai::tick_bots(sh, &mut hub, &room_id, level_opt, ents_slice, items_slice, entity_scan_ok);
            }
            if is_running && run_heal {
                if let Some(room) = hub.rooms.get(&room_id) {
                    ai::apply_team_heal_pool_to_bots(sh, room, ents_slice);
                }
            }
            std::mem::take(&mut hub.deferred_host_actions)
        };
        if !deferred.is_empty() {
            execute_deferred_host_actions(sh, deferred);
        }
    }

    fn server_about_to_start(&self, _host: &mut dyn ServerHost, _event: &mut ServerAboutToStartEvent) {
        lock_state().reset_for_server_start();
        lock_profile_cache().clear();
        lock_join_buffer().clear();
    }

    fn server_tick(&self, host: &mut dyn ServerHost, event: &mut ServerTickEvent<'_>) {
        if !matches!(event.phase, ServerTickPhase::ServerTickEnd { .. }) {
            return;
        }
        let (deferred, rooms_to_close) = {
            let mut hub = lock_state();
            hub.tick += 1;
            ensure_runtime_levels(host, &mut hub);

            hub.entity_id_to_uuid.clear();
            for p in host.players().server_players() {
                hub.entity_id_to_uuid.insert(p.entity().id(), p.uuid());
            }

            process_pending_actions(host, &mut hub);

            // Lobby void rescue
            if hub.lobby_built {
                let lobby_void_y = hub.hub_config.void_y;
                let (lobby_spawn, lobby_rot) = hub.hub_config.spawn_pos();
                let lobby_players: Vec<u128> = hub
                    .zones
                    .iter()
                    .filter_map(|(&u, &z)| (z == PlayerZone::Lobby).then_some(u))
                    .collect();
                for u in lobby_players {
                    if let Some(p) = host.player(u) {
                        if p.dimension(host).map(|d| d.to_string()).as_deref() == Some(LOBBY_LEVEL) {
                            if let Some(pos) = p.entity().position(host) {
                                if pos[1] < lobby_void_y {
                                    let _ = p.entity().teleport_to_level(host, LOBBY_LEVEL, lobby_spawn, Some(lobby_rot));
                                }
                            }
                        }
                    }
                }
            }

            // Tick every active room independently!
            let room_ids = hub.room_ids();
            let mut empty_reclaim = Vec::new();
            for rid in room_ids {
                game::tick_room(host, &mut hub, &rid);
                let save_now = hub.tick % 100 == 0;
                let reclaim_secs = hub.config.empty_room_reclaim_seconds;
                if let Some(room) = hub.rooms.get_mut(&rid) {
                    if room.arena_built && save_now && room.placed_dirty {
                        arena::save_placed_blocks(host, room);
                    }
                    if !room.is_default && room.phase == GamePhase::Waiting && room.players.is_empty() {
                        if reclaim_secs > 0 {
                            room.empty_ticks = room.empty_ticks.saturating_add(1);
                            if room.empty_ticks >= reclaim_secs.saturating_mul(20) {
                                empty_reclaim.push(rid);
                            }
                        } else {
                            room.empty_ticks = 0;
                        }
                    } else {
                        room.empty_ticks = 0;
                    }
                }
            }

            hub.npc_drift_timer += 1;
            if hub.npc_drift_timer >= 100 {
                hub.npc_drift_timer = 0;
                hub.npc_snap_pending_lobby = true;
                for r in hub.rooms.values_mut() {
                    r.npc_snap_pending_arena = true;
                }
            }

            // Refresh sidebars, enforce dim<->zone isolation, and keep noon (single `inventory_slots()` read!).
            hub.sidebar_timer += 1;
            if hub.sidebar_timer >= 20 {
                hub.sidebar_timer = 0;
                let zones: Vec<(u128, PlayerZone)> = hub.zones.iter().map(|(&u, &z)| (u, z)).collect();
                for (u, z) in zones {
                    let Some(p) = host.player(u) else { continue };
                    let dim = p.dimension(host).map(|d| d.to_string()).unwrap_or_default();
                    let lang = resolve_lang(host, hub.lang_pref(u), u);
                    match z {
                        PlayerZone::Lobby => {
                            if hub.lobby_built {
                                if dim != LOBBY_LEVEL {
                                    log::warn!("horizon_bedwars: lobby player {u:032x} drifted into dim '{dim}'");
                                } else {
                                    let (mut has_c, mut has_b, mut has_g) = (false, false, false);
                                    if let Some(slots) = p.inventory_slots(host) {
                                        for (_, st) in slots {
                                            match st.item().id(host).as_str() {
                                                "minecraft:compass" => has_c = true,
                                                "minecraft:red_bed" => has_b = true,
                                                "minecraft:grass_block" => has_g = true,
                                                _ => {}
                                            }
                                        }
                                    }
                                    if !has_c || !has_b || !has_g {
                                        hub::give_lobby_items(host, p, lang);
                                    }
                                    hub::send_lobby_sidebar(host, &mut hub, p);
                                }
                            }
                        }
                        PlayerZone::Bedwars => {
                            let Some(rid) = hub.player_room.get(&u).cloned() else { continue };
                            let room_info = hub.rooms.get(&rid).map(|r| {
                                (
                                    r.arena_built,
                                    r.level_id.clone(),
                                    r.phase,
                                    r.rule_overrides.always_noon.unwrap_or(hub.config.always_noon),
                                    if r.phase == GamePhase::Running {
                                        r.players
                                            .get(&u)
                                            .filter(|bp| !bp.eliminated)
                                            .and_then(|bp| r.map_config.team(bp.team))
                                            .map(|tc| tc.spawn_pos().0)
                                            .unwrap_or_else(|| r.map_config.spectator_pos())
                                    } else {
                                        r.map_config.wait_pos()
                                    },
                                )
                            });
                            let Some((built, rdim, rphase, _noon, safe_pos)) = room_info else { continue };
                            if !built { continue; }
                            if dim != rdim {
                                log::warn!("horizon_bedwars: room '{rid}' player {u:032x} escaped to '{dim}'; pulling back");
                                let _ = p.entity().teleport_to_level(host, &rdim, safe_pos, Some([0.0, 0.0]));
                            }
                            if rphase == GamePhase::Waiting {
                                let (mut has_w, mut has_s, mut has_c) = (false, false, false);
                                if let Some(slots) = p.inventory_slots(host) {
                                    for (_, st) in slots {
                                        match st.item().id(host).as_str() {
                                            "minecraft:white_wool" => has_w = true,
                                            "minecraft:nether_star" => has_s = true,
                                            "minecraft:compass" => has_c = true,
                                            _ => {}
                                        }
                                    }
                                }
                                if !has_w || !has_s || !has_c {
                                    game::give_waiting_items(host, p, lang);
                                }
                            }
                            game::send_bedwars_sidebar(host, &mut hub, &rid, p);
                        }
                        PlayerZone::Survival => {}
                    }
                }
            }

            (std::mem::take(&mut hub.deferred_host_actions), empty_reclaim)
        };

        if !deferred.is_empty() {
            execute_deferred_host_actions(host, deferred);
        }
        if !rooms_to_close.is_empty() {
            let mut hub = lock_state();
            for rid in rooms_to_close {
                if let Ok(msg) = game::close_room(host, &mut hub, &rid) {
                    let _ = host.messages().console_log("horizon_bedwars", mod_api::ConsoleLevel::Info, &msg);
                }
            }
        }
    }

    fn player_logged_in(&self, host: &mut dyn ServerHost, event: &mut PlayerLoggedInEvent<'_>) {
        let cached_tex = lock_profile_cache().remove(&event.player);
        let mut hub = lock_state();
        ensure_runtime_levels(host, &mut hub);
        storage::load_player_record(host, &mut hub, event.player, event.name, cached_tex);
        if let Some(player) = host.player(event.player) {
            hub.entity_id_to_uuid.insert(player.entity().id(), event.player);
            let dim = player.dimension(host).map(|d| d.to_string()).unwrap_or_default();
            if storage::is_survival_dimension(&dim) {
                hub.zones.insert(event.player, PlayerZone::Survival);
            } else if let Some(rid) = hub.room_id_for_dim(&dim).map(str::to_string) {
                hub.zones.insert(event.player, PlayerZone::Bedwars);
                hub.player_room.insert(event.player, rid);
            } else {
                hub.zones.insert(event.player, PlayerZone::Lobby);
            }
            let lang = resolve_lang(host, hub.lang_pref(event.player), event.player);
            if hub.corrupt_records.contains(&event.player) {
                let _ = player.tell(
                    host,
                    keys::colored(
                        tr(lang, "警告：检测到你的本地存档损坏并已自动备份，请联系管理员！", "Warning: your save file was corrupt and backed up; contact an admin."),
                        "red",
                    ),
                );
            }
            if hub.lobby_built {
                hub::send_to_lobby(host, &mut hub, player);
            } else {
                let (sp, rot) = hub.hub_config.spawn_pos();
                if !storage::is_survival_dimension(&dim) && dim != LOBBY_LEVEL {
                    let _ = player.set_game_mode(host, mod_api::GameMode::Spectator);
                    let _ = player.entity().teleport_to_level(host, LOBBY_LEVEL, [sp[0], sp[1] + 2.0, sp[2]], Some(rot));
                    hub.zones.insert(event.player, PlayerZone::Lobby);
                }
                let _ = player.tell(host, keys::bold(tr(lang, "大厅正在初始化，请稍候...", "Lobby initializing, please wait..."), "yellow"));
            }
        }
    }

    fn player_logged_out(&self, host: &mut dyn ServerHost, event: &mut PlayerLoggedOutEvent<'_>) {
        let uuid = event.player;
        lock_profile_cache().remove(&uuid);
        let mut hub = lock_state();
        let prev_room = hub.player_room.remove(&uuid);
        let was_bw = hub.zones.get(&uuid) == Some(&PlayerZone::Bedwars) || prev_room.is_some();
        if let Some(ref rid) = prev_room {
            game::detach_player_from_room(&mut hub, rid, uuid);
        }
        hub.zones.remove(&uuid);
        hub.lobby_sidebar_sig_cache.remove(&uuid);
        storage::save_player_record(host, &hub, uuid);
        if let Some(def_room) = hub.rooms.get_mut(DEFAULT_ROOM_ID) {
            if def_room.arena_built && def_room.placed_dirty {
                arena::save_placed_blocks(host, def_room);
            }
        }
        if was_bw {
            if let Some(ref rid) = prev_room {
                game::reconcile_match_after_player_left(host, &mut hub, rid);
            }
        }
    }

    fn player_respawn_position(
        &self,
        _host: &mut dyn ServerHost,
        event: &mut PlayerRespawnPositionEvent<'_>,
    ) {
        let hub = lock_state();
        let uuid = event.player.uuid();
        match hub.zones.get(&uuid).copied() {
            Some(PlayerZone::Lobby) => {
                if let Ok(key) = mod_api::LevelKey::parse(LOBBY_LEVEL) {
                    *event.level = mod_api::LevelDimension::of_level(key);
                    *event.position = hub.hub_config.spawn_pos().0;
                }
            }
            Some(PlayerZone::Bedwars) => {
                if let Some(r) = hub.player_room.get(&uuid).and_then(|rid| hub.rooms.get(rid)) {
                    if let Ok(key) = mod_api::LevelKey::parse(&r.level_id) {
                        *event.level = mod_api::LevelDimension::of_level(key);
                        *event.position = if let Some(bp) = r.players.get(&uuid) {
                            if r.phase == GamePhase::Running && !bp.eliminated {
                                r.map_config.team(bp.team).map(|tc| tc.spawn_pos().0).unwrap_or_else(|| r.map_config.spectator_pos())
                            } else if matches!(r.phase, GamePhase::Waiting | GamePhase::Countdown) {
                                r.map_config.wait_pos()
                            } else {
                                r.map_config.spectator_pos()
                            }
                        } else {
                            r.map_config.wait_pos()
                        };
                    }
                }
            }
            _ => {}
        }
    }

    fn player_respawned(&self, host: &mut dyn ServerHost, event: &mut PlayerRespawnedEvent<'_>) {
        let mut hub = lock_state();
        let uuid = event.player;
        let lang = resolve_lang(host, hub.lang_pref(uuid), uuid);
        let Some(p) = host.player(uuid) else { return };
        match hub.zones.get(&uuid).copied() {
            Some(PlayerZone::Lobby) => {
                let (sp, rot) = hub.hub_config.spawn_pos();
                let _ = p.entity().teleport_to_level(host, LOBBY_LEVEL, sp, Some(rot));
                let _ = p.set_game_mode(host, mod_api::GameMode::Adventure);
                if let Some(lv) = host.living(p.entity()) { let _ = lv.set_health(host, 20.0); }
                if hub.config.always_noon { let _ = p.set_time(host, FIXED_DAY_TICKS, false); }
                hub::give_lobby_items(host, p, lang);
            }
            Some(PlayerZone::Bedwars) => {
                let Some(rid) = hub.player_room.get(&uuid).cloned() else { return };
                let info = hub.rooms.get(&rid).map(|r| {
                    (
                        r.level_id.clone(),
                        r.phase,
                        r.rule_overrides.always_noon.unwrap_or(hub.config.always_noon),
                        r.players.get(&uuid).cloned(),
                        r.map_config.wait_pos(),
                        r.map_config.spectator_pos(),
                    )
                });
                let Some((dim, phase, noon, bp_opt, wait_pos, spec_pos)) = info else { return };
                if noon { let _ = p.set_time(host, FIXED_DAY_TICKS, false); }
                if let Some(bp) = bp_opt {
                    if phase == GamePhase::Running && !bp.eliminated && bp.respawn_ticks == 0 {
                        let sp = hub.rooms.get(&rid).and_then(|r| r.map_config.team(bp.team)).map(|tc| tc.spawn_pos());
                        if let Some((pos, rot)) = sp {
                            let _ = p.entity().teleport_to_level(host, &dim, pos, Some(rot));
                            let _ = p.set_game_mode(host, mod_api::GameMode::Survival);
                            game::give_spawn_kit(host, &mut hub, &rid, p, &bp);
                        }
                    } else if matches!(phase, GamePhase::Waiting | GamePhase::Countdown) {
                        let _ = p.entity().teleport_to_level(host, &dim, wait_pos, Some([0.0, 0.0]));
                        let _ = p.set_game_mode(host, mod_api::GameMode::Adventure);
                        game::give_waiting_items(host, p, lang);
                    } else {
                        let _ = p.entity().teleport_to_level(host, &dim, spec_pos, Some([0.0, 20.0]));
                        let _ = p.set_game_mode(host, mod_api::GameMode::Spectator);
                    }
                }
            }
            _ => {}
        }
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
            "bw bug",
            "bw feedback",
            "bw lang <lang:horizon_bedwars:lang>",
            "bw room",
            "bw room list",
            "bw room create",
            "bw room create <map:horizon_bedwars:map_id>",
            "bw room join <id:horizon_bedwars:room_id>",
            "bw room close <id:horizon_bedwars:room_id>",
            "bw rule list",
            "bw rule list <cat:horizon_bedwars:rule_cat>",
            "bw rule reset",
            "bw rule reset <key:horizon_bedwars:rule_key>",
            "bw rule room <key:horizon_bedwars:rule_key> <val:word>",
            "bw rule <key:horizon_bedwars:rule_key>",
            "bw rule <key:horizon_bedwars:rule_key> <val:word>",
            "bw roomrule <key:horizon_bedwars:rule_key> <val:word>",
            "bw join <team:horizon_bedwars:team>",
            "bw start",
            "bw forcestart",
            "bw restart",
            "bw end",
            "bw forceend",
            "bw forceend <winner:horizon_bedwars:team>",
            "bw reset",
            "bw shop",
            "bw upgrade",
            "bw leave",
            "bw status",
            "bw teamsize <count:integer>",
            "bw bots <count:integer>",
            "bw ai <mode:horizon_bedwars:onoff>",
            "bw fillteam <mode:horizon_bedwars:onoff>",
            "bw aiteammates <mode:horizon_bedwars:onoff>",
            "bw maps",
            "bw map <id:horizon_bedwars:map_id>",
            "bw rebuildmap",
            "bw rebuildmap <id:horizon_bedwars:map_id>",
            "bw voidy <y:integer>",
            "bw genrate",
            "bw genrate <start_min:integer> <step_min:integer> <max_min:integer>",
            "bw tpall <target:word>",
            "bw killbots",
            "bw breakbed <team:horizon_bedwars:team>",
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
        let sub2 = event.command.literals.get(2).map(String::as_str).unwrap_or("");
        let get_str = |idx: usize| -> Option<&str> {
            event.command.arguments.get(idx).and_then(|a| match &a.value {
                CommandArgumentValue::String(s) => Some(s.as_str()),
                CommandArgumentValue::Custom { value, .. } => Some(value.as_str()),
                _ => None,
            })
        };
        let get_int = |idx: usize| -> Option<i32> {
            event.command.arguments.get(idx).and_then(|a| match &a.value {
                CommandArgumentValue::Integer(v) => Some(*v),
                _ => None,
            })
        };

        let CommandSource::Player { player, .. } = &event.source else {
            // Console commands
            let mut hub = lock_state();
            ensure_config_loaded(host, &mut hub);
            if first == "hub" || first == "lobby" {
                match sub {
                    "rebuild" => {
                        hub::rebuild_lobby(host, &mut hub);
                        let _ = host.commands().feedback(keys::colored("re-importing lobby hub...", "yellow"));
                    }
                    "showcase" => {
                        hub::refresh_showcase(host, &mut hub);
                        let _ = host.commands().feedback(keys::colored("hub showcase refreshed", "green"));
                    }
                    "maps" => {
                        let avail = hub::list_available_hubs(host).join(", ");
                        let _ = host.commands().feedback(keys::colored(format!("active_hub={} available={avail}", hub.active_hub_id), "aqua"));
                    }
                    "switch" => if let Some(id) = get_str(0) {
                        match hub::switch_hub(host, &mut hub, id) {
                            Ok(m) => { let _ = host.commands().feedback(keys::colored(m, "green")); }
                            Err(e) => { let _ = host.commands().feedback(keys::colored(e, "red")); }
                        }
                    },
                    _ => {}
                }
                return Flow::Cancel;
            }
            if first == "bw" {
                match sub {
                    "status" => {
                        let rlist: Vec<String> = hub
                            .rooms
                            .values()
                            .map(|r| format!("{}:{}({:?},p={},b={})", r.room_id, r.active_map_id, r.phase, r.players.len(), r.bots.len()))
                            .collect();
                        let _ = host.commands().feedback(keys::colored(
                            format!(
                                "v{MOD_VERSION} sdk={HORIZON_SDK_TAG} hub={} lobby_built={} sv={} lb={} bw={} rooms=[{}]",
                                hub.active_hub_id,
                                hub.lobby_built,
                                hub.count_in_zone(PlayerZone::Survival),
                                hub.count_in_zone(PlayerZone::Lobby),
                                hub.count_in_zone(PlayerZone::Bedwars),
                                rlist.join(", "),
                            ),
                            "aqua",
                        ));
                    }
                    "room" => match sub2 {
                        "" | "list" => {
                            for r in hub.rooms.values() {
                                let _ = host.commands().feedback(keys::colored(
                                    format!("[{}] map={} phase={:?} players={}/{} bots={}", r.room_id, r.active_map_id, r.phase, r.players.len(), r.max_room_players(), r.bots.len()),
                                    "aqua",
                                ));
                            }
                        }
                        "create" => {
                            let map = get_str(0).unwrap_or(hub.config.default_map_id.as_str()).to_string();
                            match game::create_room(host, &mut hub, &map) {
                                Ok(rid) => { let _ = host.commands().feedback(keys::colored(format!("created room '{rid}' map='{map}'"), "green")); }
                                Err(e) => { let _ = host.commands().feedback(keys::colored(e, "red")); }
                            }
                        }
                        "close" => if let Some(rid) = get_str(0) {
                            match game::close_room(host, &mut hub, rid) {
                                Ok(m) => { let _ = host.commands().feedback(keys::colored(m, "green")); }
                                Err(e) => { let _ = host.commands().feedback(keys::colored(e, "red")); }
                            }
                        },
                        _ => {}
                    },
                    "rule" => handle_rule_console(host, &mut hub, sub2, get_str(0), get_str(1)),
                    "maps" => {
                        let avail = arena::list_available_maps(host).join(", ");
                        let _ = host.commands().feedback(keys::colored(format!("available={avail}"), "aqua"));
                    }
                    "map" => if let Some(id) = get_str(0) {
                        match arena::switch_map(host, &mut hub, DEFAULT_ROOM_ID, id) {
                            Ok(m) => { let _ = host.commands().feedback(keys::colored(m, "green")); }
                            Err(e) => { let _ = host.commands().feedback(keys::colored(e, "red")); }
                        }
                    },
                    "rebuildmap" => {
                        if let Some(id) = get_str(0) {
                            match arena::switch_map(host, &mut hub, DEFAULT_ROOM_ID, id) {
                                Ok(m) => { let _ = host.commands().feedback(keys::colored(m, "yellow")); }
                                Err(e) => { let _ = host.commands().feedback(keys::colored(e, "red")); }
                            }
                        } else {
                            arena::rebuild_current_map(host, &mut hub, DEFAULT_ROOM_ID);
                            let _ = host.commands().feedback(keys::colored("re-importing default room map...", "yellow"));
                        }
                    }
                    "reset" => {
                        game::reset_to_waiting(host, &mut hub, DEFAULT_ROOM_ID);
                        let _ = host.commands().feedback(keys::colored("default room reset", "green"));
                    }
                    "restart" => {
                        game::restart_match(host, &mut hub, DEFAULT_ROOM_ID);
                        let _ = host.commands().feedback(keys::colored("default room restarted", "green"));
                    }
                    "forcestart" => {
                        game::force_start_match(host, &mut hub, DEFAULT_ROOM_ID);
                        let _ = host.commands().feedback(keys::colored("force-start requested", "green"));
                    }
                    "forceend" | "end" => {
                        let w = get_str(0).and_then(TeamColor::from_name);
                        game::end_match(host, &mut hub, DEFAULT_ROOM_ID, w, None);
                        let _ = host.commands().feedback(keys::colored("match ended", "yellow"));
                    }
                    "killbots" => {
                        if let Some(r) = hub.rooms.get_mut(DEFAULT_ROOM_ID) { ai::clear_all_bots(host, r); }
                        let _ = host.commands().feedback(keys::colored("cleared bots in default room", "yellow"));
                    }
                    "teamsize" | "bots" => if let Some(v) = get_int(0) {
                        if v == 0 {
                            hub.default_room_mut().ai_enabled = false;
                            let _ = host.commands().feedback(keys::colored("ai_enabled=false", "yellow"));
                        } else if let Some(r) = hub.rooms.get_mut(DEFAULT_ROOM_ID) {
                            let max_sz = r.max_team_size() as i32;
                            if (1..=max_sz).contains(&v) {
                                r.team_size = v as u8;
                                let _ = host.commands().feedback(keys::colored(format!("team_size={v}"), "green"));
                            }
                        }
                    },
                    "ai" => match get_str(0).map(|s| s.to_ascii_lowercase()).as_deref() {
                        Some("on" | "true" | "1") => { hub.default_room_mut().ai_enabled = true; let _ = host.commands().feedback(keys::colored("ai_enabled=true", "green")); }
                        Some("off" | "false" | "0") => { hub.default_room_mut().ai_enabled = false; let _ = host.commands().feedback(keys::colored("ai_enabled=false", "yellow")); }
                        _ => { let _ = host.commands().feedback(keys::colored("usage: bw ai <on|off>", "red")); }
                    },
                    "fillteam" | "aiteammates" => match get_str(0).map(|s| s.to_ascii_lowercase()).as_deref() {
                        Some("on" | "true" | "1") => { hub.default_room_mut().fill_player_team = true; let _ = host.commands().feedback(keys::colored("fill_player_team=true", "green")); }
                        Some("off" | "false" | "0") => { hub.default_room_mut().fill_player_team = false; let _ = host.commands().feedback(keys::colored("fill_player_team=false", "yellow")); }
                        _ => { let _ = host.commands().feedback(keys::colored("usage: bw fillteam <on|off>", "red")); }
                    },
                    "voidy" => if let Some(v) = get_int(0).filter(|v| (-64..=120).contains(v)) {
                        hub.default_room_mut().map_config.void_y = v as f64;
                        let _ = host.commands().feedback(keys::colored(format!("void_y={v}"), "green"));
                    },
                    "genrate" => {
                        if let (Some(sm), Some(stm), Some(mm)) = (get_int(0), get_int(1), get_int(2)) {
                            if let Some(cfg) = GenScaleConfig::safe_from_minutes(sm.max(0) as u64, stm.max(0) as u64, mm.max(0) as u64, 0.5) {
                                hub.default_room_mut().gen_scaling_override = Some(cfg);
                                let _ = host.commands().feedback(keys::colored(format!("genrate: {sm}m / {stm}m / {}m", mm.max(sm)), "green"));
                            }
                        } else {
                            let global_cfg = hub.config.clone();
                            let cfg = hub.default_room_mut().active_gen_scaling(&global_cfg);
                            let _ = host.commands().feedback(keys::colored(format!("genrate: start={}m step={}m max={}m", cfg.start_ticks/1200, cfg.step_ticks/1200, cfg.max_ticks/1200), "aqua"));
                        }
                    }
                    "breakbed" => if let Some(team) = get_str(0).and_then(TeamColor::from_name) {
                        let ok = game::break_team_bed(host, &mut hub, DEFAULT_ROOM_ID, team, None, None);
                        let _ = host.commands().feedback(keys::colored(format!("breakbed {}: {ok}", team.id()), "yellow"));
                    },
                    "tpall" => {
                        let dest = get_str(0).map(|s| s.to_ascii_lowercase());
                        let online: Vec<u128> = host.players().server_players().into_iter().map(|p| p.uuid()).collect();
                        let mut skipped = 0usize;
                        for u in online {
                            if hub.zones.get(&u) == Some(&PlayerZone::Survival) { skipped += 1; continue; }
                            if let Some(p) = host.player(u) {
                                match dest.as_deref() {
                                    Some("hub" | "lobby") => hub::send_to_lobby(host, &mut hub, p),
                                    Some("wait" | "arena") => game::join_bedwars_default(host, &mut hub, p),
                                    _ => {}
                                }
                            }
                        }
                        let _ = host.commands().feedback(keys::colored(format!("tpall done (skipped {skipped} survival)"), "green"));
                    }
                    _ => {
                        let _ = host.commands().feedback(keys::colored("bw status|room|rule|maps|map|rebuildmap|genrate|teamsize|ai|fillteam|reset|restart|forcestart|end|breakbed|killbots|tpall|voidy", "aqua"));
                    }
                }
                return Flow::Cancel;
            }
            return Flow::Continue;
        };

        let player = *player;
        let uuid = player.uuid();
        let mut hub = lock_state();
        ensure_config_loaded(host, &mut hub);
        let lang = resolve_lang(host, hub.lang_pref(uuid), uuid);
        let cur_room_id = hub
            .player_room
            .get(&uuid)
            .cloned()
            .unwrap_or_else(|| DEFAULT_ROOM_ID.to_string());

        match first {
            "hub" | "lobby" => {
                match sub {
                    "" => hub::send_to_lobby(host, &mut hub, player),
                    "help" => {
                        let _ = player.tell(host, keys::bold(tr(lang, "=== 大厅 Hub 指令 ===", "=== Hub Commands ==="), "gold"));
                        let _ = player.tell(host, keys::colored("/hub | /survival | /bedwars", "white"));
                        let _ = player.tell(host, keys::colored("/bw room list|create|join|close | /bw lang <auto|zh|en> | /bw bug", "aqua"));
                        let _ = player.tell(host, keys::colored("/hub maps | /hub switch <id> | /hub rebuild | /hub showcase [OP4]", "yellow"));
                    }
                    "maps" => {
                        let avail = hub::list_available_hubs(host).join(" / ");
                        let _ = player.tell(host, keys::colored(format!("active={} avail={avail}", hub.active_hub_id), "aqua"));
                    }
                    "switch" => {
                        if !game::is_op4(host, player) { let _ = player.tell(host, keys::colored(tr(lang, "需要 OP 4！", "Requires OP 4!"), "red")); return Flow::Cancel; }
                        if let Some(id) = get_str(0) {
                            match hub::switch_hub(host, &mut hub, id) {
                                Ok(m) => { let _ = player.tell(host, keys::bold(m, "green")); }
                                Err(e) => { let _ = player.tell(host, keys::colored(e, "red")); }
                            }
                        }
                    }
                    "rebuild" => {
                        if !game::is_op4(host, player) { let _ = player.tell(host, keys::colored(tr(lang, "需要 OP 4！", "Requires OP 4!"), "red")); return Flow::Cancel; }
                        hub::rebuild_lobby(host, &mut hub);
                        let _ = player.tell(host, keys::colored(tr(lang, "正在重建大厅...", "Rebuilding lobby..."), "yellow"));
                    }
                    "showcase" => {
                        if !game::is_op4(host, player) { let _ = player.tell(host, keys::colored(tr(lang, "需要 OP 4！", "Requires OP 4!"), "red")); return Flow::Cancel; }
                        hub::refresh_showcase(host, &mut hub);
                        let _ = player.tell(host, keys::colored(tr(lang, "已刷新展示台！", "Showcase refreshed!"), "green"));
                    }
                    other => {
                        let _ = player.tell(host, keys::colored(format!("Unknown '/hub {other}' (try /hub help)"), "red"));
                    }
                }
                Flow::Cancel
            }
            "survival" => { hub::send_to_survival(host, &mut hub, player); Flow::Cancel }
            "bedwars" => { game::join_bedwars_default(host, &mut hub, player); Flow::Cancel }
            "bw" => {
                match sub {
                    "" | "help" => {
                        let _ = player.tell(host, keys::bold(tr(lang, "=== Horizon 起床战争 v0.4.0 ===", "=== Horizon BedWars v0.4.0 ==="), "gold"));
                        let _ = player.tell(host, keys::colored("/bw room list|create [map]|join <id>|close <id>", "aqua"));
                        let _ = player.tell(host, keys::colored("/bw join <team> | /bw start | /bw shop | /bw upgrade | /bw leave", "white"));
                        let _ = player.tell(host, keys::colored("/bw lang <auto|zh|en> | /bw bug | /bw maps | /bw status", "green"));
                        let _ = player.tell(host, keys::colored("[OP4] /bw rule list|<key> [val]|room <key> <val>|reset [key]", "gray"));
                        let _ = player.tell(host, keys::colored("[OP4] /bw map <id> | /bw teamsize <0-5> | /bw ai <on|off> | /bw fillteam <on|off>", "gray"));
                        let _ = player.tell(host, keys::colored("[OP4] /bw forcestart | /bw restart | /bw reset | /bw end | /bw breakbed <team> | /bw tpall", "gray"));
                    }
                    "bug" | "feedback" => send_bug_report(host, &hub, player),
                    "lang" => {
                        let Some(raw) = get_str(0) else { return Flow::Cancel };
                        let Some(pref) = LangPref::parse(raw) else {
                            let _ = player.tell(host, keys::colored("Usage: /bw lang <auto|zh|en>", "red"));
                            return Flow::Cancel;
                        };
                        if let Some(rec) = hub.player_records.get_mut(&uuid) {
                            rec.lang_pref = pref;
                        }
                        storage::save_player_record(host, &hub, uuid);
                        hub.lobby_sidebar_sig_cache.remove(&uuid);
                        if let Some(r) = hub.rooms.get_mut(&cur_room_id) {
                            r.sidebar_sig_cache.remove(&uuid);
                        }
                        let eff = resolve_lang(host, pref, uuid);
                        let _ = player.tell(
                            host,
                            keys::bold(
                                match eff {
                                    Lang::Zh => format!("语言已切换为: {}（当前生效: 中文）", pref.as_str()),
                                    Lang::En => format!("Language set to: {} (active: English)", pref.as_str()),
                                },
                                "green",
                            ),
                        );
                    }
                    "room" => match sub2 {
                        "" | "list" => {
                            let _ = player.tell(host, keys::bold(format!("{} ({}/{})", tr(lang, "=== 房间列表 ===", "=== Rooms ==="), hub.rooms.len(), hub.config.max_rooms), "gold"));
                            for r in hub.rooms.values() {
                                let _ = player.tell(host, keys::colored(format!("[{}] {} · {} · {}/{}", r.room_id, r.active_map_id, i18n::phase_label(lang, r.phase), r.players.len(), r.max_room_players()), "aqua"));
                            }
                        }
                        "create" => {
                            let map = get_str(0).unwrap_or(hub.config.default_map_id.as_str()).to_string();
                            match game::create_room(host, &mut hub, &map) {
                                Ok(rid) => {
                                    let _ = player.tell(host, keys::bold(format!("{}: [{rid}] ({map})", tr(lang, "已创建房间", "Created room")), "green"));
                                    game::join_room(host, &mut hub, player, &rid);
                                }
                                Err(e) => { let _ = player.tell(host, keys::colored(e, "red")); }
                            }
                        }
                        "join" => if let Some(rid) = get_str(0) {
                            let rid_c = rid.to_string();
                            game::join_room(host, &mut hub, player, &rid_c);
                        },
                        "close" => {
                            if !game::is_op4(host, player) { let _ = player.tell(host, keys::colored(tr(lang, "需要 OP 4！", "Requires OP 4!"), "red")); return Flow::Cancel; }
                            if let Some(rid) = get_str(0) {
                                let rid_c = rid.to_string();
                                match game::close_room(host, &mut hub, &rid_c) {
                                    Ok(m) => { let _ = player.tell(host, keys::colored(m, "green")); }
                                    Err(e) => { let _ = player.tell(host, keys::colored(e, "red")); }
                                }
                            }
                        }
                        _ => {}
                    },
                    "rule" => {
                        if !game::is_op4(host, player) {
                            let _ = player.tell(host, keys::colored(tr(lang, "需要 OP 4！", "Requires OP 4!"), "red"));
                            return Flow::Cancel;
                        }
                        handle_rule_player(host, &mut hub, player, &cur_room_id, lang, sub2, get_str(0), get_str(1));
                    }
                    "roomrule" => {
                        if !game::is_op4(host, player) {
                            let _ = player.tell(host, keys::colored(tr(lang, "需要 OP 4！", "Requires OP 4!"), "red"));
                            return Flow::Cancel;
                        }
                        handle_rule_player(host, &mut hub, player, &cur_room_id, lang, "room", get_str(0), get_str(1));
                    }
                    "join" => if let Some(team) = get_str(0).and_then(TeamColor::from_name) {
                        if hub.zones.get(&uuid) != Some(&PlayerZone::Bedwars) {
                            game::join_bedwars_default(host, &mut hub, player);
                        }
                        let rid = hub.player_room.get(&uuid).cloned().unwrap_or_else(|| DEFAULT_ROOM_ID.to_string());
                        game::set_team(host, &mut hub, &rid, player, team);
                    },
                    "start" => {
                        if hub.zones.get(&uuid) != Some(&PlayerZone::Bedwars) {
                            game::join_bedwars_default(host, &mut hub, player);
                        }
                        let rid = hub.player_room.get(&uuid).cloned().unwrap_or_else(|| DEFAULT_ROOM_ID.to_string());
                        game::try_start_match(host, &mut hub, &rid, Some(uuid));
                    }
                    "forcestart" => {
                        if !game::is_op4(host, player) { let _ = player.tell(host, keys::colored(tr(lang, "需要 OP 4！", "Requires OP 4!"), "red")); return Flow::Cancel; }
                        game::force_start_match(host, &mut hub, &cur_room_id);
                    }
                    "restart" => {
                        if !game::is_op4(host, player) { let _ = player.tell(host, keys::colored(tr(lang, "需要 OP 4！", "Requires OP 4!"), "red")); return Flow::Cancel; }
                        game::restart_match(host, &mut hub, &cur_room_id);
                    }
                    "end" | "forceend" => {
                        if !game::is_op4(host, player) { let _ = player.tell(host, keys::colored(tr(lang, "需要 OP 4！", "Requires OP 4!"), "red")); return Flow::Cancel; }
                        let w = get_str(0).and_then(TeamColor::from_name);
                        game::end_match(host, &mut hub, &cur_room_id, w, None);
                    }
                    "reset" => {
                        if !game::is_op4(host, player) { let _ = player.tell(host, keys::colored(tr(lang, "需要 OP 4！", "Requires OP 4!"), "red")); return Flow::Cancel; }
                        game::reset_to_waiting(host, &mut hub, &cur_room_id);
                    }
                    "killbots" => {
                        if !game::is_op4(host, player) { let _ = player.tell(host, keys::colored(tr(lang, "需要 OP 4！", "Requires OP 4!"), "red")); return Flow::Cancel; }
                        if let Some(r) = hub.rooms.get_mut(&cur_room_id) { ai::clear_all_bots(host, r); }
                        let _ = player.tell(host, keys::colored(tr(lang, "已清除本房间 AI。", "Cleared bots in this room."), "yellow"));
                    }
                    "shop" => if is_player_alive_in_room(&hub, &cur_room_id, uuid) {
                        shop::open_menu(host, &mut hub, uuid, MenuKind::ItemShop(ShopTab::Blocks));
                    } else {
                        let _ = player.tell(host, keys::colored(tr(lang, "仅在对局存活时可打开商店！", "Only alive players can open the shop!"), "yellow"));
                    },
                    "upgrade" => if is_player_alive_in_room(&hub, &cur_room_id, uuid) {
                        shop::open_menu(host, &mut hub, uuid, MenuKind::UpgradeShop);
                    } else {
                        let _ = player.tell(host, keys::colored(tr(lang, "仅在对局存活时可打开升级！", "Only alive players can open upgrades!"), "yellow"));
                    },
                    "leave" => game::leave_bedwars_to_hub(host, &mut hub, player),
                    "teamsize" | "bots" => {
                        if !game::is_op4(host, player) { let _ = player.tell(host, keys::colored(tr(lang, "需要 OP 4！", "Requires OP 4!"), "red")); return Flow::Cancel; }
                        if let Some(v) = get_int(0) {
                            if let Some(r) = hub.rooms.get_mut(&cur_room_id) {
                                let max_sz = r.max_team_size() as i32;
                                if v == 0 {
                                    r.ai_enabled = false;
                                    let _ = player.tell(host, keys::bold(tr(lang, "已关闭本房间 AI 补位", "AI disabled for this room"), "yellow"));
                                } else if (1..=max_sz).contains(&v) {
                                    r.team_size = v as u8;
                                    let _ = player.tell(host, keys::bold(format!("team_size={v}/{max_sz}"), "yellow"));
                                }
                            }
                        }
                    }
                    "ai" => {
                        if !game::is_op4(host, player) { let _ = player.tell(host, keys::colored(tr(lang, "需要 OP 4！", "Requires OP 4!"), "red")); return Flow::Cancel; }
                        if let Some(r) = hub.rooms.get_mut(&cur_room_id) {
                            match get_str(0).map(|s| s.to_ascii_lowercase()).as_deref() {
                                Some("on" | "true" | "1" | "开") => { r.ai_enabled = true; let _ = player.tell(host, keys::bold("AI: ON", "green")); }
                                Some("off" | "false" | "0" | "关") => { r.ai_enabled = false; let _ = player.tell(host, keys::bold("AI: OFF", "yellow")); }
                                _ => {}
                            }
                        }
                    }
                    "fillteam" | "aiteammates" => {
                        if !game::is_op4(host, player) { let _ = player.tell(host, keys::colored(tr(lang, "需要 OP 4！", "Requires OP 4!"), "red")); return Flow::Cancel; }
                        if let Some(r) = hub.rooms.get_mut(&cur_room_id) {
                            match get_str(0).map(|s| s.to_ascii_lowercase()).as_deref() {
                                Some("on" | "true" | "1" | "开") => { r.fill_player_team = true; let _ = player.tell(host, keys::bold("fill_player_team: ON", "aqua")); }
                                Some("off" | "false" | "0" | "关") => { r.fill_player_team = false; let _ = player.tell(host, keys::bold("fill_player_team: OFF", "yellow")); }
                                _ => {}
                            }
                        }
                    }
                    "maps" => {
                        let avail = arena::list_available_maps(host).join(" / ");
                        let _ = player.tell(host, keys::colored(format!("{}: {avail}", tr(lang, "可用地图", "Maps")), "aqua"));
                    }
                    "map" => {
                        if !game::is_op4(host, player) { let _ = player.tell(host, keys::colored(tr(lang, "需要 OP 4！", "Requires OP 4!"), "red")); return Flow::Cancel; }
                        if let Some(id) = get_str(0) {
                            match arena::switch_map(host, &mut hub, &cur_room_id, id) {
                                Ok(m) => { let _ = player.tell(host, keys::bold(m, "green")); }
                                Err(e) => { let _ = player.tell(host, keys::colored(e, "red")); }
                            }
                        }
                    }
                    "rebuildmap" => {
                        if !game::is_op4(host, player) { let _ = player.tell(host, keys::colored(tr(lang, "需要 OP 4！", "Requires OP 4!"), "red")); return Flow::Cancel; }
                        if let Some(id) = get_str(0) {
                            match arena::switch_map(host, &mut hub, &cur_room_id, id) {
                                Ok(m) => { let _ = player.tell(host, keys::bold(m, "yellow")); }
                                Err(e) => { let _ = player.tell(host, keys::colored(e, "red")); }
                            }
                        } else {
                            arena::rebuild_current_map(host, &mut hub, &cur_room_id);
                            let _ = player.tell(host, keys::colored(tr(lang, "正在重新导入本房间地图...", "Re-importing room map..."), "yellow"));
                        }
                    }
                    "voidy" => {
                        if !game::is_op4(host, player) { let _ = player.tell(host, keys::colored(tr(lang, "需要 OP 4！", "Requires OP 4!"), "red")); return Flow::Cancel; }
                        if let Some(v) = get_int(0).filter(|v| (-64..=120).contains(v)) {
                            if let Some(r) = hub.rooms.get_mut(&cur_room_id) {
                                r.map_config.void_y = v as f64;
                                let _ = player.tell(host, keys::bold(format!("void_y={v}"), "green"));
                            }
                        }
                    }
                    "genrate" => {
                        if let (Some(sm), Some(stm), Some(mm)) = (get_int(0), get_int(1), get_int(2)) {
                            if !game::is_op4(host, player) { let _ = player.tell(host, keys::colored(tr(lang, "需要 OP 4！", "Requires OP 4!"), "red")); return Flow::Cancel; }
                            if let Some(cfg) = GenScaleConfig::safe_from_minutes(sm.max(0) as u64, stm.max(0) as u64, mm.max(0) as u64, 0.5) {
                                if let Some(r) = hub.rooms.get_mut(&cur_room_id) {
                                    r.gen_scaling_override = Some(cfg);
                                    let _ = player.tell(host, keys::bold(format!("genrate: {sm}m / {stm}m / {}m", mm.max(sm)), "green"));
                                }
                            }
                        } else if let Some(r) = hub.rooms.get(&cur_room_id) {
                            let cfg = r.active_gen_scaling(&hub.config);
                            let _ = player.tell(host, keys::colored(format!("genrate: start={}m step={}m max={}m", cfg.start_ticks/1200, cfg.step_ticks/1200, cfg.max_ticks/1200), "aqua"));
                        }
                    }
                    "breakbed" => {
                        if !game::is_op4(host, player) { let _ = player.tell(host, keys::colored(tr(lang, "需要 OP 4！", "Requires OP 4!"), "red")); return Flow::Cancel; }
                        if let Some(team) = get_str(0).and_then(TeamColor::from_name) {
                            let _ = game::break_team_bed(host, &mut hub, &cur_room_id, team, Some(uuid), None);
                        }
                    }
                    "tpall" => {
                        if !game::is_op4(host, player) { let _ = player.tell(host, keys::colored(tr(lang, "需要 OP 4！", "Requires OP 4!"), "red")); return Flow::Cancel; }
                        let dest = get_str(0).map(|s| s.to_ascii_lowercase());
                        let online: Vec<u128> = host.players().server_players().into_iter().map(|p| p.uuid()).collect();
                        let mut skipped = 0usize;
                        for u in online {
                            if hub.zones.get(&u) == Some(&PlayerZone::Survival) { skipped += 1; continue; }
                            if let Some(p) = host.player(u) {
                                match dest.as_deref() {
                                    Some("hub" | "lobby") => hub::send_to_lobby(host, &mut hub, p),
                                    Some("wait" | "arena") => game::join_room(host, &mut hub, p, &cur_room_id),
                                    _ => {}
                                }
                            }
                        }
                        let _ = player.tell(host, keys::colored(format!("tpall done (skipped {skipped} survival)"), "green"));
                    }
                    "status" => {
                        let rinfo = hub.rooms.get(&cur_room_id).map(|r| {
                            format!(
                                "[{}] map={} phase={:?} void_y={} placed={} water={} bots={} gen={:.2}x",
                                r.room_id, r.active_map_id, r.phase, r.map_config.void_y,
                                r.placed_blocks.len(), r.placed_water_blocks.len(), r.bots.len(),
                                r.gen_base_multiplier(&hub.config)
                            )
                        }).unwrap_or_default();
                        let _ = player.tell(
                            host,
                            keys::colored(
                                format!("rooms={}/{} sv={} lb={} bw={} | {rinfo}", hub.rooms.len(), hub.config.max_rooms, hub.count_in_zone(PlayerZone::Survival), hub.count_in_zone(PlayerZone::Lobby), hub.count_in_zone(PlayerZone::Bedwars)),
                                "aqua",
                            ),
                        );
                    }
                    other => {
                        let _ = player.tell(host, keys::colored(format!("Unknown '/bw {other}' (try /bw help)"), "red"));
                    }
                }
                Flow::Cancel
            }
            _ => Flow::Continue,
        }
    }

    fn break_block(&self, host: &mut dyn ServerHost, event: &mut BreakBlockEvent<'_>) -> Flow {
        let Some(player) = host.players().acting_player() else { return Flow::Continue };
        let dim = player.dimension(host).map(|d| d.to_string()).unwrap_or_default();
        if dim == LOBBY_LEVEL {
            event.cancelled = true;
            return Flow::Cancel;
        }
        let room_id_opt = {
            let hub = lock_state();
            hub.room_id_for_dim(&dim).map(str::to_string)
        };
        let Some(room_id) = room_id_opt else { return Flow::Continue };

        let mut hub = lock_state();
        let uuid = player.uuid();
        let lang = resolve_lang(host, hub.lang_pref(uuid), uuid);
        if !is_player_alive_in_room(&hub, &room_id, uuid) {
            event.cancelled = true;
            return Flow::Cancel;
        }
        let bed_team = hub.rooms.get(&room_id).and_then(|r| r.team_of_bed(event.pos));
        if let Some(team) = bed_team {
            let (bed_alive, my_team) = {
                let r = hub.rooms.get(&room_id).unwrap();
                (r.team_state(team).bed_alive, r.players.get(&uuid).map(|p| p.team))
            };
            if !bed_alive {
                event.cancelled = true;
                return Flow::Cancel;
            }
            if my_team == Some(team) {
                event.cancelled = true;
                let _ = player.action_bar(host, keys::bold(tr(lang, "不能破坏自己队伍的床！", "Cannot break your own bed!"), "red"));
                let _ = player.play_sound(host, "minecraft:block.note_block.bass", SoundSource::Players, 0.7, 0.7);
                return Flow::Cancel;
            }
            event.cancelled = true;
            let _ = game::break_team_bed(host, &mut hub, &room_id, team, Some(uuid), None);
            return Flow::Cancel;
        }
        // Allow extinguishing fire blocks anywhere in the Arena (when `fireball_ignite = true`).
        if let Some(bid) = storage::find_level(host, &dim).and_then(|l| l.block(host, event.pos)).map(|bk| bk.id(host)) {
            if bid == "minecraft:fire" || bid == "minecraft:soul_fire" {
                if let Some(r) = hub.rooms.get_mut(&room_id) { r.unmark_placed(&event.pos); }
                return Flow::Continue;
            }
        }
        let is_placed = hub.rooms.get(&room_id).is_some_and(|r| r.placed_blocks.contains(&event.pos));
        if is_placed {
            if let Some(r) = hub.rooms.get_mut(&room_id) {
                r.unmark_placed(&event.pos);
                let above = [event.pos[0], event.pos[1] + 1, event.pos[2]];
                if r.placed_blocks.contains(&above) {
                    if let Some(bid) = storage::find_level(host, &dim).and_then(|l| l.block(host, above)).map(|bk| bk.id(host)) {
                        if bid.ends_with("_carpet") || bid.ends_with("_pressure_plate") || bid.ends_with("_button")
                            || bid.ends_with("_sapling") || bid.ends_with("torch") || bid.ends_with("rail")
                            || matches!(bid.as_str(), "minecraft:lever" | "minecraft:redstone_wire" | "minecraft:snow")
                        {
                            r.unmark_placed(&above);
                        }
                    }
                }
            }
            Flow::Continue
        } else {
            event.cancelled = true;
            let _ = player.action_bar(host, keys::colored(tr(lang, "只能破坏玩家放置的方块和敌方床！", "Only player-placed blocks and enemy beds!"), "red"));
            Flow::Cancel
        }
    }

    fn entity_place(&self, host: &mut dyn ServerHost, event: &mut EntityPlaceEvent) -> Flow {
        let pos = [event.pos.x, event.pos.y, event.pos.z];
        let Some(placer) = event.placer else { return Flow::Continue };
        let dim = placer.level(host).and_then(|l| l.dimension().id(host)).unwrap_or_default();
        if dim == LOBBY_LEVEL {
            event.cancelled = true;
            return Flow::Cancel;
        }
        let room_id_opt = {
            let hub = lock_state();
            hub.room_id_for_dim(&dim).map(str::to_string)
        };
        let Some(room_id) = room_id_opt else { return Flow::Continue };

        let mut hub = lock_state();
        let Some(placer_uuid) = placer.known_uuid(host) else {
            event.cancelled = true;
            return Flow::Cancel;
        };
        let block_id = event.state.block().id(host);
        let Some(room) = hub.rooms.get_mut(&room_id) else { return Flow::Continue };
        if room.building_world { return Flow::Continue; }
        if room.phase != GamePhase::Running || !room.players.get(&placer_uuid).is_some_and(|bp| !bp.eliminated && bp.respawn_ticks == 0) {
            event.cancelled = true;
            return Flow::Cancel;
        }
        if block_id == "minecraft:nether_portal" {
            event.cancelled = true;
            return Flow::Cancel;
        }
        let min_y = room.map_config.void_y as i32 + 1;
        let max_y = room.map_config.build_bounds.max[1].max(room.map_config.waiting_box.pos[1] - 2);
        let (bmin, bmax) = (room.map_config.build_bounds.min, room.map_config.build_bounds.max);
        if pos[0] < bmin[0] - 8 || pos[0] > bmax[0] + 8 || pos[2] < bmin[2] - 8 || pos[2] > bmax[2] + 8 || pos[1] < min_y || pos[1] > max_y {
            event.cancelled = true;
            return Flow::Cancel;
        }
        if arena::is_protected_build_cell(room, pos) || room.original_water_blocks.contains(&pos) {
            event.cancelled = true;
            return Flow::Cancel;
        }
        if block_id == "minecraft:tnt" {
            hub.pending_actions.push(PendingAction::SpawnTnt(room_id, pos, Attacker::Player(placer_uuid)));
            return Flow::Continue;
        }
        room.mark_placed(pos);
        if block_id.ends_with("_door") || block_id.ends_with("_bed")
            || matches!(block_id.as_str(), "minecraft:tall_grass" | "minecraft:large_fern" | "minecraft:sunflower" | "minecraft:lilac" | "minecraft:rose_bush" | "minecraft:peony")
        {
            room.mark_placed([pos[0], pos[1] + 1, pos[2]]);
        }
        Flow::Continue
    }

    fn explosion_detonate(&self, host: &mut dyn ServerHost, event: &mut ExplosionDetonateEvent<'_>) {
        if event.dimension == LOBBY_LEVEL {
            event.blocks.clear();
            event.entities.clear();
            return;
        }
        let room_id_opt = {
            let hub = lock_state();
            hub.room_id_for_dim(event.dimension).map(str::to_string)
        };
        let Some(room_id) = room_id_opt else { return };
        let dim = event.dimension.to_string();

        let kb_pushes: Vec<(EntityRef, bool, [f64; 3])> = {
            let mut hub = lock_state();
            let now = hub.tick;
            let global_cfg = hub.config.clone();
            let hub_mut: &mut HubState = &mut *hub;
            let entity_id_to_uuid = &hub_mut.entity_id_to_uuid;
            let Some(room) = hub_mut.rooms.get_mut(&room_id) else { return };
            if room.phase != GamePhase::Running {
                event.blocks.clear();
                event.entities.clear();
                return;
            }
            let eff = room.effective_rules(&global_cfg);
            let level = storage::find_level(host, &dim);
            let glass_keys: Vec<_> = [
                "minecraft:glass", "minecraft:red_stained_glass", "minecraft:blue_stained_glass",
                "minecraft:lime_stained_glass", "minecraft:yellow_stained_glass", "minecraft:white_stained_glass",
                "minecraft:light_blue_stained_glass", "minecraft:black_stained_glass", "minecraft:obsidian",
            ].into_iter().filter_map(keys::block_key).collect();

            let mut retained = Vec::new();
            for &pos in event.blocks.iter() {
                if !room.placed_blocks.contains(&pos) { continue; }
                let Some(blk) = level.and_then(|l| l.block(host, pos)) else { continue };
                if glass_keys.contains(&blk) { continue; }
                if room.rescue_blocks.iter().any(|(rp, rb, _)| *rp == pos && *rb == "minecraft:slime_block") { continue; }
                room.unmark_placed(&pos);
                retained.push(pos);
            }
            *event.blocks = retained;

            let mut kept_entities = Vec::new();
            for &ent in event.entities.iter() {
                let eid = ent.id();
                if room.npc_kind(eid).is_some() { continue; }
                if ent.tags(host).is_some_and(|ts| ts.iter().any(|t| t == "bw_npc" || t == "bw_showcase")) { continue; }
                if let Some(&pu) = entity_id_to_uuid.get(&eid) {
                    if let Some(rc) = room.active_recalls.get_mut(&pu) { rc.2 = true; }
                }
                kept_entities.push(ent);
            }
            let near_recallers: Vec<u128> = room.active_recalls.iter().filter_map(|(&u, &(anchor, _, _))| {
                let dx = anchor[0] - event.center[0];
                let dy = anchor[1] - event.center[1];
                let dz = anchor[2] - event.center[2];
                (dx * dx + dy * dy + dz * dz <= 7.0 * 7.0).then_some(u)
            }).collect();
            for u in near_recallers {
                if let Some(rc) = room.active_recalls.get_mut(&u) { rc.2 = true; }
            }
            *event.entities = kept_entities;

            let is_fireball = event.tnt_owner.is_none() && is_fireball_blast_near(room, now, event.center);
            if is_fireball {
                room.recent_fireball_blasts.push((event.center, now));
                if !eff.fireball_ignite {
                    // Queue same-tick fire sweep so fireball explosions NEVER ignite blocks when disabled!
                    room.pending_fire_clears.push((event.center, 5));
                }
                room.active_fireballs.retain(|_, (_, pos, _)| {
                    let dx = pos[0] - event.center[0];
                    let dy = pos[1] - event.center[1];
                    let dz = pos[2] - event.center[2];
                    dx * dx + dy * dy + dz * dz > 4.5 * 4.5
                });
            }
            let mut pushes = Vec::new();
            if is_fireball {
                let km = eff.fireball_knockback_mult as f64;
                for &ent in event.entities.iter() {
                    let kind = ent.kind(host).map(|k| k.id(host)).unwrap_or_default();
                    let is_player = kind == "minecraft:player";
                    let is_bot = kind == "minecraft:mannequin";
                    if !is_player && !is_bot { continue; }
                    if let Some(epos) = ent.position(host) {
                        let dx = epos[0] - event.center[0];
                        let dy = (epos[1] + 0.5) - event.center[1];
                        let dz = epos[2] - event.center[2];
                        let dist = (dx * dx + dy * dy + dz * dz).sqrt();
                        if dist <= 6.5 {
                            let falloff = (1.0 - dist / 6.8).clamp(0.25, 1.0);
                            let hlen = (dx * dx + dz * dz).sqrt();
                            let (nx, nz) = if hlen > 0.05 { (dx / hlen, dz / hlen) } else { (0.0, 0.0) };
                            let horiz = (1.35 * falloff * km).clamp(0.0, 3.2);
                            let vy = ((0.62 * falloff + 0.22) * km.max(0.4)).clamp(0.15, 1.6);
                            pushes.push((ent, is_player, [nx * horiz, vy, nz * horiz]));
                        }
                    }
                }
            }
            let cp = [event.center[0].floor() as i32, event.center[1].floor() as i32, event.center[2].floor() as i32];
            arena::clear_nether_portals_near(host, &dim, cp);
            pushes
        };

        for (ent, is_player, vel) in kb_pushes {
            if is_player {
                let uuid = lock_state().entity_id_to_uuid.get(&ent.id()).copied();
                if let Some(u) = uuid {
                    if let Some(p) = host.player(u) { let _ = p.set_velocity(host, vel); }
                }
            } else {
                let _ = ent.set_velocity(host, vel);
            }
        }
    }

    fn attack_entity(&self, host: &mut dyn ServerHost, event: &mut AttackEntityEvent<'_>) -> Flow {
        if event.dimension == LOBBY_LEVEL {
            let hub = lock_state();
            let eid = event.entity as u32;
            if hub.lobby_npc_kind(eid).is_some()
                || hub.showcase_entity_ids.contains(&eid)
                || matches!(event.kind, "minecraft:player" | "minecraft:mannequin" | "minecraft:villager")
            {
                event.cancelled = true;
                return Flow::Cancel;
            }
            return Flow::Continue;
        }
        let mut hub = lock_state();
        let Some(room_id) = hub.room_id_for_dim(event.dimension).map(str::to_string) else { return Flow::Continue };
        let tick = hub.tick;
        let eid = event.entity as u32;
        let melee_ff = hub.rooms.get(&room_id).is_some_and(|r| r.rule_overrides.melee_friendly_fire.unwrap_or(hub.config.melee_friendly_fire));
        let victim_uuid_opt = hub.entity_id_to_uuid.get(&eid).copied();
        let Some(room) = hub.rooms.get_mut(&room_id) else { return Flow::Continue };
        if room.npc_kind(eid).is_some() {
            event.cancelled = true;
            return Flow::Cancel;
        }
        if room.phase != GamePhase::Running && matches!(event.kind, "minecraft:player" | "minecraft:mannequin") {
            event.cancelled = true;
            return Flow::Cancel;
        }
        if event.kind == "minecraft:mannequin" {
            if let Some(attacker) = host.players().acting_player() {
                let att_uuid = attacker.uuid();
                if !room.players.get(&att_uuid).is_some_and(|bp| !bp.eliminated && bp.respawn_ticks == 0) {
                    event.cancelled = true;
                    return Flow::Cancel;
                }
                let att_pos = attacker.entity().position(host);
                let att_team = room.players.get(&att_uuid).map(|p| p.team);
                if let Some(bot_idx) = ai::resolve_bot_for_attack(room, eid, att_team, att_pos) {
                    if !melee_ff && att_team == Some(room.bots[bot_idx].team) {
                        event.cancelled = true;
                        return Flow::Cancel;
                    }
                    room.bots[bot_idx].last_attacker = Some((Attacker::Player(att_uuid), tick));
                    room.bots[bot_idx].prev_human_attacker = Some((att_uuid, tick));
                }
            }
        }
        if event.kind == "minecraft:player" {
            if let (Some(attacker), Some(victim_uuid)) = (host.players().acting_player(), victim_uuid_opt) {
                let att_uuid = attacker.uuid();
                if !room.players.get(&att_uuid).is_some_and(|bp| !bp.eliminated && bp.respawn_ticks == 0) {
                    event.cancelled = true;
                    return Flow::Cancel;
                }
                if att_uuid == victim_uuid { return Flow::Continue; }
                let att_team = room.players.get(&att_uuid).map(|p| p.team);
                let vic_team = room.players.get(&victim_uuid).map(|p| p.team);
                if !melee_ff && att_team.is_some() && att_team == vic_team {
                    event.cancelled = true;
                    return Flow::Cancel;
                }
                room.last_attacker.insert(victim_uuid, (Attacker::Player(att_uuid), tick));
                room.last_human_assist.insert(victim_uuid, (att_uuid, tick));
            }
        }
        Flow::Continue
    }

    fn living_incoming_damage(
        &self,
        _host: &mut dyn mod_api::LevelRandomHost,
        event: &mut LivingIncomingDamageEvent<'_>,
    ) -> Flow {
        let Some(mut hub) = try_lock_state() else { return Flow::Continue };
        let eid = event.entity as u32;
        if hub.lobby_npc_kind(eid).is_some() || hub.showcase_entity_ids.contains(&eid) {
            event.cancelled = true;
            return Flow::Cancel;
        }
        let now = hub.tick;
        let global_cfg = hub.config.clone();

        if event.kind == "minecraft:mannequin" {
            // Find owning room by entity_id
            let target = hub.rooms.iter().find_map(|(rid, r)| {
                let bi = r.bots.iter().position(|b| b.entity_id == Some(eid) && !b.eliminated && b.respawn_ticks == 0)?;
                Some((rid.clone(), bi))
            });
            let Some((rid, bot_idx)) = target else { return Flow::Continue };
            let causing_player_uuid = (event.source.causing > 0)
                .then(|| hub.entity_id_to_uuid.get(&(event.source.causing as u32)).copied())
                .flatten();
            let Some(room) = hub.rooms.get_mut(&rid) else { return Flow::Continue };
            if room.phase != GamePhase::Running {
                event.cancelled = true;
                return Flow::Cancel;
            }
            let eff = room.effective_rules(&global_cfg);
            let mut resolved_att: Option<Attacker> = None;
            if event.source.direct > 0 {
                if let Some(&(a, _)) = room.projectile_owner.get(&(event.source.direct as u32)) { resolved_att = Some(a); }
            }
            if resolved_att.is_none() && event.source.causing > 0 {
                let cid = event.source.causing as u32;
                if let Some(u) = causing_player_uuid { resolved_att = Some(Attacker::Player(u)); }
                else if let Some(bi) = room.bots.iter().position(|b| b.entity_id == Some(cid)) { resolved_att = Some(Attacker::Bot(bi)); }
            }
            let dmg_type = event.source.damage_type;
            let is_explosive = is_explosive_damage(dmg_type);
            let is_arrow = dmg_type == "minecraft:arrow";
            let is_fireball_hit = matches!(dmg_type, "minecraft:fireball" | "minecraft:unattributed_fireball")
                || (is_explosive && event.source.position.is_some_and(|p| is_fireball_blast_near(room, now, p)));
            let bot_team = room.bots[bot_idx].team;
            if let Some(att) = resolved_att {
                let att_team = resolve_attacker_team(room, att);
                let ff_ok = if is_explosive { eff.explosive_friendly_fire } else if is_arrow { eff.arrow_friendly_fire } else { eff.melee_friendly_fire };
                if !ff_ok && att != Attacker::Bot(bot_idx) && att_team == Some(bot_team) {
                    event.cancelled = true;
                    return Flow::Cancel;
                }
                if att != Attacker::Bot(bot_idx) && att_team != Some(bot_team) {
                    room.bots[bot_idx].last_attacker = Some((att, now));
                    if let Attacker::Player(au) = att { room.bots[bot_idx].prev_human_attacker = Some((au, now)); }
                }
            }
            if is_fireball_hit {
                event.container.set_new_damage((event.container.original() * eff.fireball_damage_mult).min(eff.fireball_damage_cap));
            }
            return Flow::Continue;
        }

        if event.kind != "minecraft:player" { return Flow::Continue; }
        let Some(&victim_uuid) = hub.entity_id_to_uuid.get(&eid) else { return Flow::Continue };
        match hub.zones.get(&victim_uuid).copied() {
            Some(PlayerZone::Lobby) => { event.cancelled = true; Flow::Cancel }
            Some(PlayerZone::Bedwars) => {
                let Some(rid) = hub.player_room.get(&victim_uuid).cloned() else { event.cancelled = true; return Flow::Cancel };
                let causing_player_uuid = (event.source.causing > 0)
                    .then(|| hub.entity_id_to_uuid.get(&(event.source.causing as u32)).copied())
                    .flatten();
                let Some(room) = hub.rooms.get_mut(&rid) else { event.cancelled = true; return Flow::Cancel };
                if room.phase != GamePhase::Running { event.cancelled = true; return Flow::Cancel; }
                let Some(vp) = room.players.get(&victim_uuid).cloned() else { event.cancelled = true; return Flow::Cancel; };
                if vp.eliminated || vp.respawn_ticks > 0 { event.cancelled = true; return Flow::Cancel; }
                let eff = room.effective_rules(&global_cfg);
                let mut resolved_att: Option<Attacker> = None;
                if event.source.direct > 0 {
                    if let Some(&(a, _)) = room.projectile_owner.get(&(event.source.direct as u32)) { resolved_att = Some(a); }
                }
                if resolved_att.is_none() && event.source.causing > 0 {
                    let cid = event.source.causing as u32;
                    if let Some(u) = causing_player_uuid { resolved_att = Some(Attacker::Player(u)); }
                    else if let Some(bi) = room.bots.iter().position(|b| b.entity_id == Some(cid)) { resolved_att = Some(Attacker::Bot(bi)); }
                }
                let dmg_type = event.source.damage_type;
                let is_explosive = is_explosive_damage(dmg_type);
                let is_arrow = dmg_type == "minecraft:arrow";
                let is_fireball_hit = matches!(dmg_type, "minecraft:fireball" | "minecraft:unattributed_fireball")
                    || (is_explosive && event.source.position.is_some_and(|p| is_fireball_blast_near(room, now, p)));
                if let Some(att) = resolved_att {
                    let att_team = resolve_attacker_team(room, att);
                    let ff_ok = if is_explosive { eff.explosive_friendly_fire } else if is_arrow { eff.arrow_friendly_fire } else { eff.melee_friendly_fire };
                    if !ff_ok && att != Attacker::Player(victim_uuid) && att_team == Some(vp.team) {
                        event.cancelled = true;
                        return Flow::Cancel;
                    }
                    if att != Attacker::Player(victim_uuid) && att_team != Some(vp.team) {
                        if let Some((Attacker::Player(prev_u), pt)) = room.last_attacker.get(&victim_uuid).copied() {
                            if matches!(att, Attacker::Bot(_)) { room.last_human_assist.insert(victim_uuid, (prev_u, pt)); }
                        }
                        room.last_attacker.insert(victim_uuid, (att, now));
                        if let Attacker::Player(au) = att { room.last_human_assist.insert(victim_uuid, (au, now)); }
                    }
                }
                if is_fireball_hit {
                    event.container.set_new_damage((event.container.original() * eff.fireball_damage_mult).min(eff.fireball_damage_cap));
                }
                if let Some(rc) = room.active_recalls.get_mut(&victim_uuid) { rc.2 = true; }
                Flow::Continue
            }
            _ => Flow::Continue,
        }
    }

    fn living_death(&self, host: &mut dyn ServerHost, event: &mut LivingDeathEvent<'_>) -> Flow {
        let Some(mut hub) = try_lock_state() else { return Flow::Continue };
        if hub.lobby_npc_kind(event.entity).is_some() || hub.showcase_entity_ids.contains(&event.entity) {
            event.cancelled = true;
            return Flow::Cancel;
        }
        if event.kind == "minecraft:mannequin" {
            let target = hub.rooms.iter().find_map(|(rid, r)| {
                let bi = r.bots.iter().position(|b| b.entity_id == Some(event.entity) && !b.eliminated && b.respawn_ticks == 0)?;
                Some((rid.clone(), bi, r.bots[bi].pos))
            });
            if let Some((rid, bot_idx, pos)) = target {
                let explicit_att = hub.rooms.get(&rid).and_then(|r| {
                    if event.source.direct > 0 {
                        if let Some(&(a, _)) = r.projectile_owner.get(&(event.source.direct as u32)) { return Some(a); }
                    }
                    if event.source.causing > 0 {
                        let cid = event.source.causing as u32;
                        if let Some(&u) = hub.entity_id_to_uuid.get(&cid) { return Some(Attacker::Player(u)); }
                        if let Some(bi) = r.bots.iter().position(|b| b.entity_id == Some(cid)) { return Some(Attacker::Bot(bi)); }
                    }
                    None
                });
                ai::handle_bot_death(host, &mut hub, &rid, bot_idx, pos, false, explicit_att);
            }
            return Flow::Continue;
        }
        if event.kind != "minecraft:player" { return Flow::Continue; }
        let Some(&victim_uuid) = hub.entity_id_to_uuid.get(&event.entity) else { return Flow::Continue };
        match hub.zones.get(&victim_uuid).copied() {
            Some(PlayerZone::Lobby) => {
                let Some(p) = host.player(victim_uuid) else { return Flow::Continue };
                if p.dimension(host).map(|d| d.to_string()).as_deref() != Some(LOBBY_LEVEL) { return Flow::Continue; }
                event.cancelled = true;
                if let Some(lv) = host.living(p.entity()) { let _ = lv.set_health(host, 20.0); }
                let (sp, rot) = hub.hub_config.spawn_pos();
                let _ = p.entity().teleport_to_level(host, LOBBY_LEVEL, sp, Some(rot));
                Flow::Cancel
            }
            Some(PlayerZone::Bedwars) => {
                let Some(p) = host.player(victim_uuid) else { return Flow::Continue };
                let Some(rid) = hub.player_room.get(&victim_uuid).cloned() else { return Flow::Continue };
                let rinfo = hub.rooms.get(&rid).map(|r| (r.level_id.clone(), r.phase, r.map_config.wait_pos(), r.map_config.spectator_pos()));
                let Some((dim, phase, wait_pos, spec_pos)) = rinfo else { return Flow::Continue };
                if p.dimension(host).map(|d| d.to_string()).as_deref() != Some(dim.as_str()) { return Flow::Continue; }
                event.cancelled = true;
                if phase == GamePhase::Running {
                    game::handle_player_death(host, &mut hub, &rid, victim_uuid, event.source.damage_type);
                } else {
                    if let Some(lv) = host.living(p.entity()) { let _ = lv.set_health(host, 20.0); }
                    let safe = if phase == GamePhase::Ending { spec_pos } else { wait_pos };
                    let _ = p.entity().teleport_to_level(host, &dim, safe, Some([0.0, 0.0]));
                }
                Flow::Cancel
            }
            _ => Flow::Continue,
        }
    }

    fn menu_clicked(&self, host: &mut dyn ServerHost, event: &mut MenuClickedEvent) {
        let mut hub = lock_state();
        shop::handle_menu_click(host, &mut hub, event.uuid, event.window, event.slot, event.button, event.mode);
    }

    fn menu_closed(&self, _host: &mut dyn ServerHost, event: &mut MenuClosedEvent) {
        let mut hub = lock_state();
        if hub.open_menus.get(&event.uuid).is_some_and(|m| m.window == event.window) {
            hub.open_menus.remove(&event.uuid);
        }
    }

    fn entity_interact(&self, host: HostSide<'_>, event: &mut EntityInteractEvent<'_>) -> Option<InteractionResult> {
        let mut hub = lock_state();
        let player_opt = match host { HostSide::Server(ref sh) => sh.players().acting_player(), _ => None };
        let player_pos = match (host, player_opt) { (HostSide::Server(sh), Some(p)) => p.entity().position(sh), _ => None };
        let eid = event.entity as u32;

        let kind = if event.dimension == LOBBY_LEVEL {
            hub.lobby_npc_kind(eid).or_else(|| {
                let pos = player_pos?;
                (event.kind == "minecraft:villager").then(|| {
                    hub.hub_config.npcs.iter().filter_map(|npc| {
                        let d2 = (pos[0] - npc.pos[0]).powi(2) + (pos[1] - npc.pos[1]).powi(2) + (pos[2] - npc.pos[2]).powi(2);
                        let nk = match npc.kind.as_str() {
                            "bedwars" => NpcKind::LobbyBedwars,
                            "survival" => NpcKind::LobbySurvival,
                            "maps" => NpcKind::LobbyMaps,
                            _ => return None,
                        };
                        (d2 <= 42.25).then_some((d2, nk))
                    }).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, k)| k)
                }).flatten()
            })
        } else if let Some(rid) = hub.room_id_for_dim(event.dimension).map(str::to_string) {
            hub.rooms.get(&rid).and_then(|r| {
                r.npc_kind(eid).or_else(|| {
                    let pos = player_pos?;
                    if event.kind != "minecraft:villager" { return None; }
                    let mut best: Option<(f64, NpcKind)> = None;
                    for team in r.map_config.enabled_teams() {
                        let Some(tc) = r.map_config.team(team) else { continue };
                        let (ip, _) = tc.item_shop_pos();
                        let d_i = (pos[0]-ip[0]).powi(2) + (pos[1]-ip[1]).powi(2) + (pos[2]-ip[2]).powi(2);
                        if d_i <= 42.25 && best.is_none_or(|(b, _)| d_i < b) { best = Some((d_i, NpcKind::BwItemShop)); }
                        let (up, _) = tc.upgrade_shop_pos();
                        let d_u = (pos[0]-up[0]).powi(2) + (pos[1]-up[1]).powi(2) + (pos[2]-up[2]).powi(2);
                        if d_u <= 42.25 && best.is_none_or(|(b, _)| d_u < b) { best = Some((d_u, NpcKind::BwUpgradeShop)); }
                    }
                    best.map(|(_, k)| k)
                })
            })
        } else {
            return None;
        }?;

        if let Some(player) = player_opt {
            let uuid = player.uuid();
            match kind {
                NpcKind::LobbyBedwars | NpcKind::LobbyMaps => hub.pending_actions.push(PendingAction::OpenMenu(uuid, MenuKind::BedwarsMapSelector)),
                NpcKind::LobbySurvival => hub.pending_actions.push(PendingAction::GoToSurvival(uuid)),
                NpcKind::BwItemShop => if is_player_alive_any_room(&hub, uuid).is_some() {
                    hub.pending_actions.push(PendingAction::OpenMenu(uuid, MenuKind::ItemShop(ShopTab::Blocks)));
                },
                NpcKind::BwUpgradeShop => if is_player_alive_any_room(&hub, uuid).is_some() {
                    hub.pending_actions.push(PendingAction::OpenMenu(uuid, MenuKind::UpgradeShop));
                },
            }
        }
        Some(InteractionResult::Success)
    }

    fn right_click_item(&self, host: HostSide<'_>, event: &mut RightClickItemEvent<'_>) -> Flow {
        let HostSide::Server(ref sh) = host else { return Flow::Continue };
        let item_id = event.click.stack.item().id(&**sh);
        let uuid = event.click.player;
        let mut hub = lock_state();
        let zone = hub.zones.get(&uuid).copied();
        match (zone, item_id.as_str()) {
            (Some(PlayerZone::Lobby), "minecraft:compass") => { hub.pending_actions.push(PendingAction::OpenMenu(uuid, MenuKind::HubSelector)); *event.cancellation_result = InteractionResult::Success; Flow::Cancel }
            (Some(PlayerZone::Lobby), "minecraft:red_bed") => { hub.pending_actions.push(PendingAction::OpenMenu(uuid, MenuKind::BedwarsMapSelector)); *event.cancellation_result = InteractionResult::Success; Flow::Cancel }
            (Some(PlayerZone::Lobby), "minecraft:grass_block") => { hub.pending_actions.push(PendingAction::GoToSurvival(uuid)); *event.cancellation_result = InteractionResult::Success; Flow::Cancel }
            (Some(PlayerZone::Bedwars), "minecraft:white_wool") if hub.player_room.get(&uuid).and_then(|rid| hub.rooms.get(rid)).is_some_and(|r| r.phase == GamePhase::Waiting) => {
                hub.pending_actions.push(PendingAction::OpenMenu(uuid, MenuKind::TeamSelector)); *event.cancellation_result = InteractionResult::Success; Flow::Cancel
            }
            (Some(PlayerZone::Bedwars), "minecraft:nether_star") if hub.player_room.get(&uuid).and_then(|rid| hub.rooms.get(rid)).is_some_and(|r| matches!(r.phase, GamePhase::Waiting | GamePhase::Countdown)) => {
                hub.pending_actions.push(PendingAction::StartMatch(uuid)); *event.cancellation_result = InteractionResult::Success; Flow::Cancel
            }
            (Some(PlayerZone::Bedwars), "minecraft:compass") if hub.player_room.get(&uuid).and_then(|rid| hub.rooms.get(rid)).is_some_and(|r| r.phase == GamePhase::Waiting) => {
                hub.pending_actions.push(PendingAction::GoToHub(uuid)); *event.cancellation_result = InteractionResult::Success; Flow::Cancel
            }
            (Some(PlayerZone::Bedwars), "minecraft:fire_charge") if is_player_alive_any_room(&hub, uuid).is_some() => {
                hub.pending_actions.push(PendingAction::UseFireball(uuid)); *event.cancellation_result = InteractionResult::Success; Flow::Cancel
            }
            (Some(PlayerZone::Bedwars), "minecraft:egg") if is_player_alive_any_room(&hub, uuid).is_some() => {
                if keys::has_custom_tag(&**sh, &event.click.stack, keys::TAG_BRIDGE_EGG) {
                    hub.pending_actions.push(PendingAction::UseBridgeEgg(uuid)); *event.cancellation_result = InteractionResult::Success; return Flow::Cancel;
                }
                Flow::Continue
            }
            (Some(PlayerZone::Bedwars), "minecraft:blaze_rod") if is_player_alive_any_room(&hub, uuid).is_some() => {
                if keys::has_custom_tag(&**sh, &event.click.stack, keys::TAG_RESCUE_PLATFORM) {
                    hub.pending_actions.push(PendingAction::UseRescuePlatform(uuid)); *event.cancellation_result = InteractionResult::Success; return Flow::Cancel;
                }
                Flow::Continue
            }
            (Some(PlayerZone::Bedwars), "minecraft:paper") if is_player_alive_any_room(&hub, uuid).is_some() => {
                if keys::has_custom_tag(&**sh, &event.click.stack, keys::TAG_RETURN_SCROLL) {
                    hub.pending_actions.push(PendingAction::UseReturnScroll(uuid)); *event.cancellation_result = InteractionResult::Success; return Flow::Cancel;
                }
                Flow::Continue
            }
            _ => Flow::Continue,
        }
    }

    fn right_click_block(&self, host: HostSide<'_>, event: &mut RightClickBlockEvent<'_>) -> Flow {
        let HostSide::Server(sh) = host else { return Flow::Continue };
        let uuid = event.click.player;
        let clicked_pos = event.click.pos;
        let is_sneaking = sh
            .player(uuid)
            .and_then(|p| p.entity().is_shift_key_down(&*sh))
            .unwrap_or(false);

        let mut hub = lock_state();
        let zone = hub.zones.get(&uuid).copied();
        if zone == Some(PlayerZone::Lobby) {
            if let Some(stack) = event.click.stack {
                match stack.item().id(&*sh).as_str() {
                    "minecraft:compass" => hub.pending_actions.push(PendingAction::OpenMenu(uuid, MenuKind::HubSelector)),
                    "minecraft:red_bed" => hub.pending_actions.push(PendingAction::OpenMenu(uuid, MenuKind::BedwarsMapSelector)),
                    "minecraft:grass_block" => hub.pending_actions.push(PendingAction::GoToSurvival(uuid)),
                    _ => {}
                }
                event.cancelled = true;
                *event.cancellation_result = InteractionResult::Success;
                return Flow::Cancel;
            }
            if let Some(lvl) = storage::find_level(&*sh, LOBBY_LEVEL) {
                if let Some(bk) = lvl.block(&*sh, clicked_pos) {
                    if is_lobby_interactive_block(&bk.id(&*sh)) {
                        event.cancelled = true;
                        *event.cancellation_result = InteractionResult::Fail;
                        return Flow::Cancel;
                    }
                }
            }
            return Flow::Continue;
        }

        if zone == Some(PlayerZone::Bedwars) {
            let Some(rid) = hub.player_room.get(&uuid).cloned() else { return Flow::Continue };
            let global_cfg = hub.config.clone();
            let lang = resolve_lang(&*sh, hub.lang_pref(uuid), uuid);
            let Some(room) = hub.rooms.get_mut(&rid) else { return Flow::Continue };
            let eff = room.effective_rules(&global_cfg);
            let alive = room.phase == GamePhase::Running
                && room.players.get(&uuid).is_some_and(|bp| !bp.eliminated && bp.respawn_ticks == 0);
            let block_id_opt = storage::find_level(&*sh, &room.level_id)
                .and_then(|lvl| lvl.block(&*sh, clicked_pos))
                .map(|bk| bk.id(&*sh));

            // FIX: Allow Shift + right-click directly on a bed while holding an item so players can place
            // wool/end_stone/obsidian straight on top of beds without rollback!
            // Still runs lava/water/special-item checks below before permitting placement.
            if block_id_opt.as_deref().is_some_and(|b| b.ends_with("_bed")) {
                let allow_sneak_place = alive && is_sneaking && event.click.stack.is_some();
                if !allow_sneak_place {
                    event.cancelled = true;
                    *event.cancellation_result = InteractionResult::Fail;
                    return Flow::Cancel;
                }
            }

            // Same clean fix for Shift-placing blocks onto chests/ender chests while holding an item.
            if let Some(ref bid) = block_id_opt {
                if is_protected_container_block(bid) {
                    let allow_sneak_place = alive && is_sneaking && event.click.stack.is_some();
                    if !allow_sneak_place {
                        if !alive {
                            event.cancelled = true;
                            *event.cancellation_result = InteractionResult::Fail;
                            return Flow::Cancel;
                        }
                        if bid != "minecraft:ender_chest" {
                            if let Some(owner_team) = room.team_of_chest(clicked_pos) {
                                let my_team = room.players.get(&uuid).map(|p| p.team);
                                if my_team != Some(owner_team) {
                                    event.cancelled = true;
                                    *event.cancellation_result = InteractionResult::Fail;
                                    if let Some(p) = sh.player(uuid) {
                                        let _ = p.action_bar(sh, keys::bold(tr(lang, "这是敌方队伍箱子，不能打开！", "Enemy team chest!"), "red"));
                                    }
                                    return Flow::Cancel;
                                }
                            } else if !room.placed_blocks.contains(&clicked_pos) {
                                event.cancelled = true;
                                *event.cancellation_result = InteractionResult::Fail;
                                return Flow::Cancel;
                            }
                        }
                    }
                }
            }

            let Some(stack) = event.click.stack else { return Flow::Continue };
            let item_id = stack.item().id(&*sh);
            if room.phase != GamePhase::Running {
                if matches!(room.phase, GamePhase::Waiting | GamePhase::Countdown) {
                    match item_id.as_str() {
                        "minecraft:white_wool" if room.phase == GamePhase::Waiting => hub.pending_actions.push(PendingAction::OpenMenu(uuid, MenuKind::TeamSelector)),
                        "minecraft:nether_star" => hub.pending_actions.push(PendingAction::StartMatch(uuid)),
                        "minecraft:compass" => hub.pending_actions.push(PendingAction::GoToHub(uuid)),
                        _ => {}
                    }
                }
                event.cancelled = true;
                *event.cancellation_result = InteractionResult::Success;
                return Flow::Cancel;
            }
            if !alive {
                event.cancelled = true;
                return Flow::Cancel;
            }
            if item_id == "minecraft:lava_bucket" && !eff.lava_bucket_allowed {
                event.cancelled = true;
                *event.cancellation_result = InteractionResult::Fail;
                if let Some(p) = sh.player(uuid) {
                    let _ = p.action_bar(sh, keys::colored(tr(lang, "起床战争禁用岩浆桶！", "Lava buckets are disabled!"), "red"));
                }
                return Flow::Cancel;
            }
            if item_id == "minecraft:water_bucket" {
                if !eff.water_bucket_allowed {
                    event.cancelled = true;
                    *event.cancellation_result = InteractionResult::Fail;
                    if let Some(p) = sh.player(uuid) {
                        let _ = p.action_bar(sh, keys::colored(tr(lang, "本房间已禁用水桶！", "Water buckets are disabled!"), "red"));
                    }
                    return Flow::Cancel;
                }
                let adj = [
                    clicked_pos[0] + event.click.hit.face[0],
                    clicked_pos[1] + event.click.hit.face[1],
                    clicked_pos[2] + event.click.hit.face[2],
                ];
                let min_y = room.map_config.void_y as i32 + 1;
                let max_y = room.map_config.build_bounds.max[1].max(room.map_config.waiting_box.pos[1] - 2);
                let (bmin, bmax) = (room.map_config.build_bounds.min, room.map_config.build_bounds.max);
                if adj[0] < bmin[0] - 8 || adj[0] > bmax[0] + 8 || adj[2] < bmin[2] - 8 || adj[2] > bmax[2] + 8 || adj[1] < min_y || adj[1] > max_y || arena::is_protected_build_cell(room, adj) {
                    event.cancelled = true;
                    *event.cancellation_result = InteractionResult::Fail;
                    return Flow::Cancel;
                }
                room.placed_water_blocks.insert(adj);
                room.placed_dirty = true;
                if !room.original_water_blocks.contains(&clicked_pos) {
                    if let Some(ref bid) = block_id_opt {
                        if bid.ends_with("_slab") || bid.ends_with("_stairs") || bid.ends_with("_fence") || bid.ends_with("_wall")
                            || bid.ends_with("_trapdoor") || bid.ends_with("_sign")
                            || matches!(bid.as_str(), "minecraft:iron_bars" | "minecraft:chain" | "minecraft:ladder")
                        {
                            room.placed_water_blocks.insert(clicked_pos);
                        }
                    }
                }
                return Flow::Continue;
            }
            if item_id == "minecraft:bucket" && room.original_water_blocks.contains(&clicked_pos) {
                event.cancelled = true;
                *event.cancellation_result = InteractionResult::Fail;
                return Flow::Cancel;
            }
            if item_id == "minecraft:egg" && keys::has_custom_tag(&*sh, &stack, keys::TAG_BRIDGE_EGG) {
                hub.pending_actions.push(PendingAction::UseBridgeEgg(uuid));
                *event.cancellation_result = InteractionResult::Success;
                return Flow::Cancel;
            }
            if item_id == "minecraft:fire_charge" {
                hub.pending_actions.push(PendingAction::UseFireball(uuid));
                *event.cancellation_result = InteractionResult::Success;
                return Flow::Cancel;
            }
            if item_id == "minecraft:blaze_rod" && keys::has_custom_tag(&*sh, &stack, keys::TAG_RESCUE_PLATFORM) {
                hub.pending_actions.push(PendingAction::UseRescuePlatform(uuid));
                *event.cancellation_result = InteractionResult::Success;
                return Flow::Cancel;
            }
            if item_id == "minecraft:paper" && keys::has_custom_tag(&*sh, &stack, keys::TAG_RETURN_SCROLL) {
                hub.pending_actions.push(PendingAction::UseReturnScroll(uuid));
                *event.cancellation_result = InteractionResult::Success;
                return Flow::Cancel;
            }
        }
        Flow::Continue
    }

    fn item_toss(&self, host: &mut dyn ServerHost, event: &mut ItemTossEvent) -> Flow {
        let hub = lock_state();
        if hub.zones.get(&event.player) == Some(&PlayerZone::Lobby) {
            let _ = event.item.return_on_cancel(host);
            event.cancelled = true;
            return Flow::Cancel;
        }
        if hub.zones.get(&event.player) == Some(&PlayerZone::Bedwars)
            && is_player_alive_any_room(&hub, event.player).is_none()
        {
            let _ = event.item.return_on_cancel(host);
            event.cancelled = true;
            return Flow::Cancel;
        }
        Flow::Continue
    }

    fn server_chat(&self, host: &mut dyn ServerHost, event: &mut ServerChatEvent<'_>) -> Flow {
        let sender_uuid = event.player;
        let (chat_on, op_bypass, sender_zone, sender_room, sender_team) = {
            let hub = lock_state();
            if !hub.config.chat_isolation {
                return Flow::Continue;
            }
            let z = hub.zones.get(&sender_uuid).copied().unwrap_or(PlayerZone::Lobby);
            let r = hub.player_room.get(&sender_uuid).cloned();
            let t = r
                .as_deref()
                .and_then(|rid| hub.rooms.get(rid))
                .and_then(|rm| rm.players.get(&sender_uuid))
                .map(|bp| bp.team);
            (hub.config.chat_isolation, hub.config.chat_op_bypass, z, r, t)
        };
        if !chat_on {
            return Flow::Continue;
        }
        let sender_is_op = host.player(sender_uuid).is_some_and(|p| game::is_op4(host, p));
        let (prefix_zh, prefix_en, prefix_color) = match sender_zone {
            PlayerZone::Survival => ("生存", "Survival", "green"),
            PlayerZone::Lobby => ("大厅", "Lobby", "gold"),
            PlayerZone::Bedwars => {
                let rid = sender_room.as_deref().unwrap_or(DEFAULT_ROOM_ID);
                (rid, rid, "aqua")
            }
        };
        let name_color = sender_team.map(TeamColor::text_color).unwrap_or(if sender_is_op { "yellow" } else { "white" });

        let recipients: Vec<(u128, bool)> = host
            .players()
            .server_players()
            .into_iter()
            .map(|p| {
                let u = p.uuid();
                (u, game::is_op4(host, p))
            })
            .collect();

        let _ = host.messages().console_log(
            "horizon_bedwars",
            mod_api::ConsoleLevel::Info,
            &format!("[{prefix_zh}][{}] {}", event.username, event.raw_text),
        );

        let hub = lock_state();
        for (ru, rec_is_op) in recipients {
            let allow = if op_bypass && (sender_is_op || rec_is_op) {
                true
            } else {
                let rz = hub.zones.get(&ru).copied().unwrap_or(PlayerZone::Lobby);
                if rz != sender_zone {
                    false
                } else if sender_zone == PlayerZone::Bedwars {
                    hub.player_room.get(&ru) == sender_room.as_ref()
                } else {
                    true
                }
            };
            if !allow {
                continue;
            }
            if let Some(rp) = host.player(ru) {
                let lang = resolve_lang(host, hub.lang_pref(ru), ru);
                let pfx = tr(lang, prefix_zh, prefix_en);
                let mut line = Text::literal("");
                line.children.push(keys::colored(format!("[{pfx}]"), prefix_color));
                line.children.push(keys::colored(format!("[{}]", event.username), name_color));
                line.children.push(keys::colored(format!(" {}", event.raw_text), "white"));
                let _ = rp.tell(host, line);
            }
        }
        event.cancelled = true;
        Flow::Cancel
    }

    fn chat_recipient(&self, host: &mut dyn ServerHost, event: &mut ChatRecipientEvent<'_>) -> Flow {
        let (chat_on, op_bypass, same_scope) = {
            let hub = lock_state();
            if !hub.config.chat_isolation {
                return Flow::Continue;
            }
            let sz = hub.zones.get(&event.sender).copied().unwrap_or(PlayerZone::Lobby);
            let rz = hub.zones.get(&event.recipient).copied().unwrap_or(PlayerZone::Lobby);
            let same = sz == rz
                && (sz != PlayerZone::Bedwars
                    || hub.player_room.get(&event.sender) == hub.player_room.get(&event.recipient));
            (hub.config.chat_isolation, hub.config.chat_op_bypass, same)
        };
        if !chat_on || same_scope {
            return Flow::Continue;
        }
        if op_bypass {
            let sender_op = host.player(event.sender).is_some_and(|p| game::is_op4(host, p));
            let rec_op = host.player(event.recipient).is_some_and(|p| game::is_op4(host, p));
            if sender_op || rec_op {
                return Flow::Continue;
            }
        }
        event.cancelled = true;
        Flow::Cancel
    }
}

fn handle_rule_console(
    host: &mut dyn ServerHost,
    hub: &mut HubState,
    sub2: &str,
    arg0: Option<&str>,
    arg1: Option<&str>,
) {
    match sub2 {
        "list" => {
            let cat_filter = arg0;
            for spec in RULE_SPECS {
                if let Some(c) = cat_filter { if spec.category != c { continue; } }
                let val = config::get_rule_value(&hub.config, spec.key).unwrap_or_default();
                let _ = host.commands().feedback(keys::colored(format!("[{}] {} = {val} ({})", spec.category, spec.key, spec.range_hint), "aqua"));
            }
        }
        "reset" => {
            match config::reset_rule_global(&mut hub.config, arg0) {
                Ok(()) => {
                    let saved = config::save_server_config(host, &hub.config, hub.config_corrupt);
                    let _ = host.commands().feedback(keys::colored(format!("rule reset ok (saved={saved})"), "green"));
                }
                Err(e) => { let _ = host.commands().feedback(keys::colored(e, "red")); }
            }
        }
        "room" => if let (Some(k), Some(v)) = (arg0, arg1) {
            if let Some(r) = hub.rooms.get_mut(DEFAULT_ROOM_ID) {
                match config::apply_rule_to_room(&mut r.rule_overrides, k, v) {
                    Ok(nv) => { let _ = host.commands().feedback(keys::colored(format!("[default] {k} = {nv} (room override)"), "green")); }
                    Err(e) => { let _ = host.commands().feedback(keys::colored(e, "red")); }
                }
            }
        },
        _ => match (arg0, arg1) {
            (Some(k), Some(v)) => match config::apply_rule_to_global(&mut hub.config, k, v) {
                Ok(nv) => {
                    let saved = config::save_server_config(host, &hub.config, hub.config_corrupt);
                    let _ = host.commands().feedback(keys::colored(format!("{k} = {nv} (saved={saved})"), "green"));
                }
                Err(e) => { let _ = host.commands().feedback(keys::colored(e, "red")); }
            },
            (Some(k), None) => {
                if let Some(spec) = config::find_rule_spec(k) {
                    let val = config::get_rule_value(&hub.config, k).unwrap_or_default();
                    let _ = host.commands().feedback(keys::colored(format!("{k} = {val} [{}] - {}", spec.range_hint, spec.desc_en), "aqua"));
                } else {
                    let _ = host.commands().feedback(keys::colored(format!("unknown rule '{k}'"), "red"));
                }
            }
            _ => {
                let _ = host.commands().feedback(keys::colored("usage: bw rule list [cat] | <key> [val] | room <key> <val> | reset [key]", "yellow"));
            }
        },
    }
}

fn handle_rule_player(
    host: &mut dyn ServerHost,
    hub: &mut HubState,
    player: mod_api::PlayerRef,
    room_id: &str,
    lang: Lang,
    sub2: &str,
    arg0: Option<&str>,
    arg1: Option<&str>,
) {
    match sub2 {
        "list" => {
            let cat_filter = arg0;
            let eff = hub.rooms.get(room_id).map(|r| r.effective_rules(&hub.config)).unwrap_or_else(|| hub.config.clone());
            let mut last_cat = "";
            for spec in RULE_SPECS {
                if let Some(c) = cat_filter { if spec.category != c { continue; } }
                if spec.category != last_cat {
                    last_cat = spec.category;
                    let _ = player.tell(host, keys::bold(format!("--- {} ---", config::format_rule_category(last_cat, lang)), "gold"));
                }
                let val = config::get_rule_value(&eff, spec.key).unwrap_or_default();
                let mark = if hub.rooms.get(room_id).is_some_and(|r| r.rule_overrides.is_overridden(spec.key)) { "*" } else { "" };
                let _ = player.tell(host, keys::colored(format!("{}{}: {val} ({})", spec.key, mark, config::rule_desc(spec, lang)), "aqua"));
            }
        }
        "reset" => {
            if let Some(k) = arg0 {
                if let Some(r) = hub.rooms.get_mut(room_id) {
                    r.rule_overrides.clear_key(k);
                }
            }
            match config::reset_rule_global(&mut hub.config, arg0) {
                Ok(()) => {
                    let saved = config::save_server_config(host, &hub.config, hub.config_corrupt);
                    let note = if hub.config_corrupt { tr(lang, "（配置只读，未覆写损坏文件）", " (config locked read-only)") } else if saved { "" } else { " (save failed)" };
                    let _ = player.tell(host, keys::colored(format!("{}{note}", tr(lang, "已重置规则。", "Rules reset.")), "green"));
                }
                Err(e) => { let _ = player.tell(host, keys::colored(e, "red")); }
            }
        }
        "room" => if let (Some(k), Some(v)) = (arg0, arg1) {
            if let Some(r) = hub.rooms.get_mut(room_id) {
                match config::apply_rule_to_room(&mut r.rule_overrides, k, v) {
                    Ok(nv) => { let _ = player.tell(host, keys::bold(format!("[{room_id}*] {k} = {nv}"), "green")); }
                    Err(e) => { let _ = player.tell(host, keys::colored(e, "red")); }
                }
            }
        },
        _ => match (arg0, arg1) {
            (Some(k), Some(v)) => match config::apply_rule_to_global(&mut hub.config, k, v) {
                Ok(nv) => {
                    let saved = config::save_server_config(host, &hub.config, hub.config_corrupt);
                    let suffix = if hub.config_corrupt { tr(lang, " [内存生效，原损坏文件未覆写]", " [RAM only; corrupt file preserved]") } else if saved { "" } else { " [save failed]" };
                    let _ = player.tell(host, keys::bold(format!("{k} = {nv}{suffix}"), "green"));
                }
                Err(e) => { let _ = player.tell(host, keys::colored(e, "red")); }
            },
            (Some(k), None) => {
                if let Some(spec) = config::find_rule_spec(k) {
                    let val = config::get_rule_value(&hub.config, k).unwrap_or_default();
                    let _ = player.tell(host, keys::colored(format!("{k} = {val} [{}] — {}", spec.range_hint, config::rule_desc(spec, lang)), "aqua"));
                } else {
                    let _ = player.tell(host, keys::colored(format!("Unknown rule '{k}'"), "red"));
                }
            }
            _ => {
                let _ = player.tell(host, keys::colored("/bw rule list [cat] | <key> [val] | room <key> <val> | reset [key]", "yellow"));
            }
        },
    }
}

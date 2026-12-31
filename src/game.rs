//! Multi-room BedWars game loop: room creation/lifecycle, joining, teams, countdown,
//! single-scan generators, unified kill attribution, fireball tuning, bridge eggs,
//! rescue platforms, return scroll, blindness traps, auto bed break, forced draw, and i18n.
use crate::arena::{
    block_matches, build_full_arena, clear_waiting_box, fill, fnv1a_hash, is_protected_build_cell,
    load_map_config_by_id, next_builtin_map, reset_arena, set_block, switch_map,
};
use crate::config::ServerConfig;
use crate::hub::send_to_lobby;
use crate::i18n::{Lang, phase_label, resolve_lang, team_name, tr};
use crate::keys;
use crate::model::{
    ATTACKER_MEMORY_TICKS, Attacker, BedwarsPlayer, BridgeEgg, DEFAULT_ARENA_LEVEL,
    DEFAULT_ROOM_ID, FIXED_DAY_TICKS, GamePhase, HubState, PlayerZone, RoomState, TeamColor,
    TeamState, TrapKind, XP_PER_EMERALD, XP_PER_GOLD, XP_PER_IRON,
};
use crate::storage::{
    clear_player_completely, clear_player_inventory_only, find_level, save_player_record,
    snapshot_and_clear_survival, update_showcase_summary,
};
use mod_api::{
    EntityRef, GameMode, ItemStack, LevelRef, PlayerRef, RuntimeGenerator, RuntimeLevel,
    RuntimeLevelError, ServerHost, Sidebar, SidebarLine, SoundSource, Text,
};

pub fn broadcast_room_i18n<F>(host: &mut dyn ServerHost, hub: &HubState, room_id: &str, f: F)
where
    F: Fn(Lang) -> Text,
{
    let uuids: Vec<u128> = match hub.rooms.get(room_id) {
        Some(r) => r.players.keys().copied().collect(),
        None => return,
    };
    let mut cached_zh: Option<Text> = None;
    let mut cached_en: Option<Text> = None;
    for uuid in uuids {
        let lang = resolve_lang(host, hub.lang_pref(uuid), uuid);
        let msg = match lang {
            Lang::Zh => cached_zh.get_or_insert_with(|| f(Lang::Zh)).clone(),
            Lang::En => cached_en.get_or_insert_with(|| f(Lang::En)).clone(),
        };
        if let Some(p) = host.player(uuid) {
            let _ = p.tell(host, msg);
        }
    }
}

pub fn title_room_i18n<F>(
    host: &mut dyn ServerHost,
    hub: &HubState,
    room_id: &str,
    fade_in: i32,
    stay: i32,
    fade_out: i32,
    f: F,
) where
    F: Fn(Lang) -> (Text, Text),
{
    let uuids: Vec<u128> = match hub.rooms.get(room_id) {
        Some(r) => r.players.keys().copied().collect(),
        None => return,
    };
    let mut cached_zh: Option<(Text, Text)> = None;
    let mut cached_en: Option<(Text, Text)> = None;
    for uuid in uuids {
        let lang = resolve_lang(host, hub.lang_pref(uuid), uuid);
        let (t, s) = match lang {
            Lang::Zh => cached_zh.get_or_insert_with(|| f(Lang::Zh)).clone(),
            Lang::En => cached_en.get_or_insert_with(|| f(Lang::En)).clone(),
        };
        if let Some(p) = host.player(uuid) {
            let _ = p.title_times(host, fade_in, stay, fade_out);
            let _ = p.title(host, t);
            let _ = p.subtitle(host, s);
        }
    }
}

pub fn sound_room(host: &mut dyn ServerHost, room: &RoomState, sound: &str, vol: f32, pitch: f32) {
    for &uuid in room.players.keys() {
        if let Some(p) = host.player(uuid) {
            let _ = p.play_sound(host, sound, SoundSource::Players, vol, pitch);
        }
    }
}

pub fn is_op4(host: &dyn ServerHost, player: PlayerRef) -> bool {
    player.permission_level(host).unwrap_or(0) >= 4
}

pub fn sync_room_suggestions(hub: &HubState) {
    crate::commands::update_room_suggestions(hub.room_ids());
}

/// Creates a brand new dynamic BedWars room backed by an isolated `RuntimeLevel`.
pub fn create_room(host: &mut dyn ServerHost, hub: &mut HubState, map_id: &str) -> Result<String, String> {
    if hub.rooms.len() >= hub.config.max_rooms {
        return Err(format!("已达最大并发房间数上限 ({})", hub.config.max_rooms));
    }
    if !keys::is_safe_slug(map_id) {
        return Err(format!("非法地图 ID '{map_id}'"));
    }
    let Some(map_cfg) = load_map_config_by_id(host, map_id) else {
        return Err(format!("找不到有效地图 '{map_id}'"));
    };
    let seq = hub.next_room_seq;
    let room_id = format!("r{seq}");
    let level_id = format!("{DEFAULT_ARENA_LEVEL}/{room_id}");

    let lvl = RuntimeLevel::new("minecraft:overworld", RuntimeGenerator::Void, 0);
    match host.runtime_levels().open(&level_id, lvl) {
        Ok(_) => {
            hub.next_room_seq = seq.saturating_add(1);
            let mut room = RoomState::new(
                room_id.clone(),
                level_id.clone(),
                false,
                map_id.to_string(),
                map_cfg,
                &hub.config,
            );
            room.arena_open = true;
            hub.arena_dim_to_room.insert(level_id.clone(), room_id.clone());
            hub.rooms.insert(room_id.clone(), room);
            sync_room_suggestions(hub);
            let _ = host.messages().console_log(
                "horizon_bedwars",
                mod_api::ConsoleLevel::Info,
                &format!("created dynamic room '{room_id}' [{level_id}] map='{map_id}'"),
            );
            Ok(room_id)
        }
        Err(RuntimeLevelError::CapReached) => {
            log::warn!("horizon_bedwars: server RuntimeLevel cap reached when opening '{level_id}'");
            Err("已达 Horizon 服务端运行时维度上限 (CapReached)".to_string())
        }
        Err(e) => {
            log::error!("horizon_bedwars: failed opening dynamic room '{level_id}': {e:?}");
            Err(format!("创建房间失败: {e:?}"))
        }
    }
}

/// Safely closes a dynamic room (evacuates players to Lobby first, then unloads & deletes runtime level).
pub fn close_room(host: &mut dyn ServerHost, hub: &mut HubState, room_id: &str) -> Result<String, String> {
    if room_id == DEFAULT_ROOM_ID {
        return Err("默认房间 'default' 不可关闭（可用 /bw reset 重置）".to_string());
    }
    let Some((level_id, evac_uuids)) = hub.rooms.get(room_id).map(|r| {
        (r.level_id.clone(), r.players.keys().copied().collect::<Vec<u128>>())
    }) else {
        return Err(format!("找不到房间 '{room_id}'"));
    };
    for u in evac_uuids {
        if let Some(p) = host.player(u) {
            send_to_lobby(host, hub, p);
        } else {
            detach_player_from_room(hub, room_id, u);
            hub.player_room.remove(&u);
        }
    }
    if let Some(room) = hub.rooms.get_mut(room_id) {
        crate::ai::clear_all_bots(host, room);
        if let Some((omin, omax)) = room.arena_forceload_union.take() {
            let _ = host.commands().run_command(&format!(
                "execute in {level_id} run forceload remove {} {} {} {}",
                omin[0], omin[2], omax[0], omax[2]
            ));
        }
    }
    match host.runtime_levels().delete(&level_id) {
        Ok(_) | Err(RuntimeLevelError::NotOpen) => {
            hub.arena_dim_to_room.remove(&level_id);
            hub.rooms.remove(room_id);
            sync_room_suggestions(hub);
            Ok(format!("已关闭并清理房间 '{room_id}'"))
        }
        Err(RuntimeLevelError::PlayersInside) => {
            // Try unload fallback; caller may retry after teleport settles next tick.
            Err(format!("房间 '{room_id}' 仍有玩家正在离场，请 1 秒后重试关闭"))
        }
        Err(e) => {
            let _ = host.runtime_levels().unload(&level_id);
            hub.arena_dim_to_room.remove(&level_id);
            hub.rooms.remove(room_id);
            sync_room_suggestions(hub);
            log::warn!("horizon_bedwars: delete('{level_id}') returned {e:?}, unloaded instead");
            Ok(format!("已卸载房间 '{room_id}' ({e:?})"))
        }
    }
}

pub fn give_waiting_items(host: &mut dyn ServerHost, player: PlayerRef, lang: Lang) {
    let team_item = keys::make_display_item(
        host,
        "minecraft:white_wool",
        1,
        keys::bold(tr(lang, "选择队伍 [右键]", "Select Team [Right-Click]"), "yellow"),
        &[keys::colored(tr(lang, "点击选择队伍", "Click to pick a team"), "gray")],
    );
    let start_item = keys::make_display_item(
        host,
        "minecraft:nether_star",
        1,
        keys::bold(tr(lang, "准备 / 开始游戏 [右键]", "Ready / Start [Right-Click]"), "gold"),
        &[keys::colored(tr(lang, "单人直接开始 · 多人全员准备后开局", "Solo starts now · All ready in multiplayer"), "yellow")],
    );
    let back_item = keys::make_display_item(
        host,
        "minecraft:compass",
        1,
        keys::bold(tr(lang, "返回大厅 [右键]", "Back to Hub [Right-Click]"), "white"),
        &[keys::colored(tr(lang, "快捷指令: /hub", "Command: /hub"), "gray")],
    );
    let _ = player.set_inventory_slot(host, 0, team_item);
    let _ = player.set_inventory_slot(host, 4, start_item);
    let _ = player.set_inventory_slot(host, 8, back_item);
}

pub fn give_armor_set(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    team: TeamColor,
    tier: u8,
    prot_level: u8,
) {
    let rgb = keys::team_dyed_rgb(team);
    let ench = if prot_level > 0 { vec![("minecraft:protection", prot_level)] } else { Vec::new() };
    let helm = keys::make_equipment(host, "minecraft:leather_helmet", Some(rgb), &ench);
    let chest = keys::make_equipment(host, "minecraft:leather_chestplate", Some(rgb), &ench);
    let _ = player.set_inventory_slot(host, 39, helm);
    let _ = player.set_inventory_slot(host, 38, chest);
    let (legs, boots, legs_dye) = match tier {
        1 => ("minecraft:chainmail_leggings", "minecraft:chainmail_boots", None),
        2 => ("minecraft:iron_leggings", "minecraft:iron_boots", None),
        3 => ("minecraft:diamond_leggings", "minecraft:diamond_boots", None),
        4 => ("minecraft:netherite_leggings", "minecraft:netherite_boots", None),
        _ => ("minecraft:leather_leggings", "minecraft:leather_boots", Some(rgb)),
    };
    let legs_stack = keys::make_equipment(host, legs, legs_dye, &ench);
    let boots_stack = keys::make_equipment(host, boots, legs_dye, &ench);
    let _ = player.set_inventory_slot(host, 37, legs_stack);
    let _ = player.set_inventory_slot(host, 36, boots_stack);
}

pub fn make_sword_for_team(
    host: &dyn ServerHost,
    id: &str,
    sharp_level: u8,
) -> Option<mod_api::ItemStack> {
    let ench = if sharp_level > 0 { vec![("minecraft:sharpness", sharp_level)] } else { Vec::new() };
    keys::make_equipment(host, id, None, &ench)
}

pub fn refresh_team_gear(host: &mut dyn ServerHost, room: &RoomState, team: TeamColor) {
    let up = room.team_state(team).upgrades;
    let members: Vec<BedwarsPlayer> = room
        .players
        .values()
        .filter(|p| p.team == team && !p.eliminated && p.respawn_ticks == 0)
        .cloned()
        .collect();
    for bp in members {
        let Some(player) = host.player(bp.uuid) else { continue };
        give_armor_set(host, player, team, bp.armor_tier, up.protection);
        if let Some(slots) = player.inventory_slots(host) {
            for (slot, stack) in slots {
                let id = stack.item().id(host);
                if id.ends_with("_sword") {
                    let mut existing = keys::read_enchantments_from_stack(host, &stack);
                    existing.retain(|(k, _)| k != "minecraft:sharpness");
                    if up.sharpness > 0 {
                        existing.push(("minecraft:sharpness".to_string(), up.sharpness));
                    }
                    let borrowed: Vec<(&str, u8)> = existing.iter().map(|(k, v)| (k.as_str(), *v)).collect();
                    if let Some(new_sw) = keys::make_equipment(host, &id, None, &borrowed) {
                        let _ = player.set_inventory_slot(host, slot, Some(new_sw));
                    }
                }
            }
        }
    }
    crate::ai::refresh_team_bot_gear(host, room, team);
}

pub fn give_spawn_kit(
    host: &mut dyn ServerHost,
    hub: &mut HubState,
    room_id: &str,
    player: PlayerRef,
    bp: &BedwarsPlayer,
) {
    clear_player_inventory_only(host, hub, player);
    let (up, always_noon) = match hub.rooms.get(room_id) {
        Some(r) => (r.team_state(bp.team).upgrades, r.rule_overrides.always_noon.unwrap_or(hub.config.always_noon)),
        None => return,
    };
    if let Some(sword) = make_sword_for_team(host, "minecraft:wooden_sword", up.sharpness) {
        let _ = player.set_inventory_slot(host, 0, Some(sword));
    }
    give_armor_set(host, player, bp.team, bp.armor_tier, up.protection);
    if bp.has_shears {
        if let Some(st) = keys::make_equipment(host, "minecraft:shears", None, &[]) {
            let _ = player.give_stack(host, st);
        }
    }
    let _ = player.set_food_level(host, 20);
    let _ = player.set_saturation(host, 0.0);
    let _ = player.set_exhaustion(host, 0.0);
    if always_noon {
        let _ = player.set_time(host, FIXED_DAY_TICKS, false);
    }
}

pub fn detach_player_from_room(hub: &mut HubState, room_id: &str, uuid: u128) {
    if let Some(room) = hub.rooms.get_mut(room_id) {
        room.players.remove(&uuid);
        room.ready_players.remove(&uuid);
        room.fireball_cooldown.remove(&uuid);
        room.egg_cooldown.remove(&uuid);
        room.rescue_cooldown.remove(&uuid);
        room.return_scroll_cooldown.remove(&uuid);
        room.start_vote_cooldown.remove(&uuid);
        room.active_recalls.remove(&uuid);
        room.sidebar_sig_cache.remove(&uuid);
        room.clear_attackers_for_player(uuid);
    }
    hub.open_menus.remove(&uuid);
}

pub fn reconcile_match_after_player_left(host: &mut dyn ServerHost, hub: &mut HubState, room_id: &str) {
    let global_cfg = hub.config.clone();
    let action = {
        let Some(room) = hub.rooms.get_mut(room_id) else { return };
        room.ready_players.retain(|u| room.players.contains_key(u));
        match room.phase {
            GamePhase::Waiting => {
                let req_all = room.rule_overrides.start_vote_require_all.unwrap_or(global_cfg.start_vote_require_all);
                if req_all && !room.players.is_empty() && room.ready_players.len() >= room.players.len() {
                    Some(20u8)
                } else {
                    None
                }
            }
            GamePhase::Countdown => {
                if room.players.is_empty() {
                    room.phase = GamePhase::Waiting;
                    room.phase_ticks = 0;
                    room.solo_practice_mode = false;
                } else {
                    let teams = room.active_teams();
                    let has_bots = crate::ai::will_spawn_any_bot(room);
                    room.solo_practice_mode = teams.len() <= 1 && !has_bots;
                }
                None
            }
            GamePhase::Running => {
                if room.players.is_empty() {
                    Some(1u8)
                } else if let Some(w) = room.check_winner() {
                    Some(2 + w as u8)
                } else if room.alive_teams().is_empty() {
                    Some(10)
                } else {
                    None
                }
            }
            _ => None,
        }
    };
    match action {
        Some(20) => begin_countdown(host, hub, room_id),
        Some(1) => reset_to_waiting(host, hub, room_id),
        Some(10) => end_match(host, hub, room_id, None, None),
        Some(c) if c >= 2 => {
            let w = TeamColor::ALL[(c - 2) as usize];
            end_match(host, hub, room_id, Some(w), None);
        }
        _ => {}
    }
}

/// Smart matchmaking entry from Lobby map selector:
/// 1) Joins an existing `Waiting` room for `map_id` that isn't full.
/// 2) Otherwise opens a new dynamic room (if `< max_rooms`).
/// 3) Otherwise allows OP4 to switch the default room if idle, else warns clearly.
pub fn join_bedwars_map(host: &mut dyn ServerHost, hub: &mut HubState, player: PlayerRef, map_id: &str) {
    let uuid = player.uuid();
    let lang = resolve_lang(host, hub.lang_pref(uuid), uuid);

    // 1. Prefer existing Waiting room matching `map_id` with free slots.
    if let Some(rid) = hub
        .rooms
        .values()
        .find(|r| {
            r.active_map_id == map_id
                && r.phase == GamePhase::Waiting
                && r.players.len() < r.max_room_players()
        })
        .map(|r| r.room_id.clone())
    {
        join_room(host, hub, player, &rid);
        return;
    }

    // 2. Open a fresh dynamic room if capacity allows.
    if hub.rooms.len() < hub.config.max_rooms {
        match create_room(host, hub, map_id) {
            Ok(rid) => {
                join_room(host, hub, player, &rid);
                return;
            }
            Err(err) => {
                let _ = player.tell(host, keys::colored(err, "red"));
            }
        }
    }

    // 3. Fallback: if default room is empty & Waiting and caller is OP4, switch it.
    let can_switch_default = hub.rooms.get(DEFAULT_ROOM_ID).is_some_and(|r| {
        r.phase == GamePhase::Waiting && r.players.is_empty() && r.bots.is_empty()
    });
    if can_switch_default && is_op4(host, player) {
        if let Ok(msg) = switch_map(host, hub, DEFAULT_ROOM_ID, map_id) {
            let _ = player.tell(host, keys::bold(msg, "gold"));
            join_room(host, hub, player, DEFAULT_ROOM_ID);
            return;
        }
    }

    let _ = player.tell(
        host,
        keys::colored(
            tr(
                lang,
                "当前没有该地图的空闲房间，且已达房间上限！可用 /bw room list 查看。",
                "No open room for this map and room cap is reached! Try /bw room list.",
            ),
            "yellow",
        ),
    );
}

pub fn join_bedwars_default(host: &mut dyn ServerHost, hub: &mut HubState, player: PlayerRef) {
    let rid = hub
        .player_room
        .get(&player.uuid())
        .cloned()
        .unwrap_or_else(|| DEFAULT_ROOM_ID.to_string());
    join_room(host, hub, player, &rid);
}

pub fn join_room(host: &mut dyn ServerHost, hub: &mut HubState, player: PlayerRef, room_id: &str) {
    let uuid = player.uuid();
    let lang = resolve_lang(host, hub.lang_pref(uuid), uuid);
    if !hub.rooms.contains_key(room_id) {
        let _ = player.tell(
            host,
            keys::colored(
                match lang {
                    Lang::Zh => format!("找不到房间 '{room_id}'！"),
                    Lang::En => format!("Room '{room_id}' not found!"),
                },
                "red",
            ),
        );
        return;
    }

    // Guard duplicate join to the SAME room.
    if hub.zones.get(&uuid) == Some(&PlayerZone::Bedwars)
        && hub.player_room.get(&uuid).map(String::as_str) == Some(room_id)
        && hub.rooms.get(room_id).is_some_and(|r| r.players.contains_key(&uuid))
    {
        let _ = player.tell(
            host,
            keys::colored(
                tr(lang, "你已经在该房间里了！如需退出请输入 /hub。", "You are already in this room! Use /hub to leave."),
                "yellow",
            ),
        );
        return;
    }

    // Detach cleanly from any previous BedWars room first.
    let old_room = hub.player_room.get(&uuid).cloned();
    if let Some(ref orid) = old_room {
        if orid != room_id {
            detach_player_from_room(hub, orid, uuid);
            reconcile_match_after_player_left(host, hub, orid);
        }
    }

    let name = player.name(host).unwrap_or_else(|| format!("{uuid:032x}"));
    let prev = hub.zones.get(&uuid).copied();
    let dim = player.dimension(host).map(|d| d.to_string()).unwrap_or_default();
    crate::shop::close_player_menu(host, hub, uuid);

    if prev == Some(PlayerZone::Survival) {
        if !crate::storage::is_survival_dimension(&dim) {
            clear_player_completely(host, hub, player);
        } else if !snapshot_and_clear_survival(host, hub, player) {
            let _ = player.tell(
                host,
                keys::colored(
                    tr(lang, "保存生存背包失败，已取消进入床战以防物品丢失！", "Failed to save Survival inventory; join cancelled."),
                    "red",
                ),
            );
            return;
        }
    } else {
        clear_player_completely(host, hub, player);
    }

    let (level_id, arena_built, is_running, team, wait_pos, spec_pos, map_display, map_id, always_noon, paused_countdown) = {
        let global_def = hub.config.default_map_id.clone();
        let hub_tick = hub.tick;
        let room = hub.rooms.get_mut(room_id).unwrap();
        if !room.arena_built && room.arena_open {
            let _ = build_full_arena(host, room, &global_def, hub_tick);
        }
        let team = room.smallest_team();
        let is_running = matches!(room.phase, GamePhase::Running | GamePhase::Ending);
        let mut bp = BedwarsPlayer::new(uuid, name, team);
        if is_running {
            bp.eliminated = true;
            bp.participated = false;
        }
        room.empty_ticks = 0;
        room.players.insert(uuid, bp);
        room.ready_players.remove(&uuid);
        room.sidebar_sig_cache.remove(&uuid);
        let req_all = room.rule_overrides.start_vote_require_all.unwrap_or(hub.config.start_vote_require_all);
        let mut paused_countdown = false;
        if room.phase == GamePhase::Countdown {
            if req_all && room.players.len() > 1 {
                room.phase = GamePhase::Waiting;
                room.phase_ticks = 0;
                paused_countdown = true;
            } else {
                let teams = room.active_teams();
                let has_bots = crate::ai::will_spawn_any_bot(room);
                room.solo_practice_mode = teams.len() <= 1 && !has_bots;
            }
        }
        let always_noon = room.rule_overrides.always_noon.unwrap_or(hub.config.always_noon);
        (
            room.level_id.clone(),
            room.arena_built,
            is_running,
            team,
            room.map_config.wait_pos(),
            room.map_config.spectator_pos(),
            room.map_config.display_name.clone(),
            room.active_map_id.clone(),
            always_noon,
            paused_countdown,
        )
    };

    hub.zones.insert(uuid, PlayerZone::Bedwars);
    hub.player_room.insert(uuid, room_id.to_string());
    hub.lobby_sidebar_sig_cache.remove(&uuid);
    if let Some(rec) = hub.player_records.get_mut(&uuid) {
        rec.last_zone = Some(PlayerZone::Bedwars);
    }
    save_player_record(host, hub, uuid);

    if is_running {
        let _ = player.entity().teleport_to_level(host, &level_id, spec_pos, Some([0.0, 20.0]));
        let _ = player.set_game_mode(host, GameMode::Spectator);
        if always_noon {
            let _ = player.set_time(host, FIXED_DAY_TICKS, false);
        }
        let _ = player.tell(
            host,
            keys::colored(
                tr(lang, "该房间对局正在进行中，已进入观战模式。", "Match in progress — joined as spectator."),
                "yellow",
            ),
        );
    } else if !arena_built {
        let _ = player.entity().teleport_to_level(host, &level_id, wait_pos, Some([0.0, 0.0]));
        let _ = player.set_game_mode(host, GameMode::Spectator);
        if always_noon {
            let _ = player.set_time(host, FIXED_DAY_TICKS, false);
        }
        let _ = player.tell(
            host,
            keys::bold(
                match lang {
                    Lang::Zh => format!("房间 [{room_id}] 正在加载地图 {map_display}，请稍候..."),
                    Lang::En => format!("Room [{room_id}] is loading map {map_id}, please wait..."),
                },
                "yellow",
            ),
        );
    } else {
        let _ = player.entity().teleport_to_level(host, &level_id, wait_pos, Some([0.0, 0.0]));
        let _ = player.set_game_mode(host, GameMode::Adventure);
        if always_noon {
            let _ = player.set_time(host, FIXED_DAY_TICKS, false);
        }
        give_waiting_items(host, player, lang);
        let _ = player.tell(
            host,
            keys::bold(
                match lang {
                    Lang::Zh => format!("已进入房间 [{room_id}] {map_display}（{}）！右键下界之星或 /bw start 开局", team.display_zh()),
                    Lang::En => format!("Joined room [{room_id}] {map_id} ({})! Use Nether Star or /bw start.", team.display_en()),
                },
                team.text_color(),
            ),
        );
    }
    if paused_countdown {
        broadcast_room_i18n(host, hub, room_id, |l| {
            keys::colored(
                tr(l, "有新玩家加入，已暂停倒计时，请等待全员准备！", "New player joined — countdown paused until everyone is ready!"),
                "yellow",
            )
        });
    }
    send_bedwars_sidebar(host, hub, room_id, player);
}

pub fn set_team(host: &mut dyn ServerHost, hub: &mut HubState, room_id: &str, player: PlayerRef, team: TeamColor) {
    let uuid = player.uuid();
    let lang = resolve_lang(host, hub.lang_pref(uuid), uuid);
    let err = {
        let Some(room) = hub.rooms.get_mut(room_id) else { return };
        if room.phase != GamePhase::Waiting {
            Some(tr(lang, "仅在等待阶段可以切换队伍！", "You can only switch teams while Waiting!").to_string())
        } else if room.map_config.team(team).is_none() {
            Some(match lang {
                Lang::Zh => format!("当前地图未启用 {}！", team.display_zh()),
                Lang::En => format!("{} is disabled on this map!", team.display_en()),
            })
        } else if !room.players.contains_key(&uuid) {
            Some(tr(lang, "请先进入一个房间！", "Join a BedWars room first!").to_string())
        } else {
            let already = room.players.get(&uuid).is_some_and(|p| p.team == team);
            let max_p = room.max_team_size() as usize;
            let count = room.players.values().filter(|p| p.team == team).count();
            if !already && count >= max_p {
                Some(match lang {
                    Lang::Zh => format!("{} 人数已满 ({count}/{max_p})！", team.display_zh()),
                    Lang::En => format!("{} is full ({count}/{max_p})!", team.display_en()),
                })
            } else {
                if let Some(bp) = room.players.get_mut(&uuid) {
                    bp.team = team;
                }
                room.sidebar_sig_cache.remove(&uuid);
                None
            }
        }
    };
    if let Some(e) = err {
        let _ = player.tell(host, keys::colored(e, "red"));
    } else {
        let _ = player.tell(
            host,
            keys::bold(
                match lang {
                    Lang::Zh => format!("已加入 {}！", team.display_zh()),
                    Lang::En => format!("Joined {}!", team.display_en()),
                },
                team.text_color(),
            ),
        );
        send_bedwars_sidebar(host, hub, room_id, player);
    }
}

fn begin_countdown(host: &mut dyn ServerHost, hub: &mut HubState, room_id: &str) {
    let info = {
        let cfg_cd = hub.config.countdown_seconds;
        let Some(room) = hub.rooms.get_mut(room_id) else { return };
        if room.phase != GamePhase::Waiting || !room.arena_built || room.players.is_empty() {
            return;
        }
        let cd_secs = room.rule_overrides.countdown_seconds.unwrap_or(cfg_cd).clamp(3, 60);
        room.phase = GamePhase::Countdown;
        room.phase_ticks = cd_secs * 20;
        let teams = room.active_teams();
        let has_bots = crate::ai::will_spawn_any_bot(room);
        room.solo_practice_mode = teams.len() <= 1 && !has_bots;
        (cd_secs, room.solo_practice_mode, has_bots, teams.len())
    };
    let (cd_secs, solo, has_bots, tlen) = info;
    broadcast_room_i18n(host, hub, room_id, move |lang| {
        let note = if solo {
            tr(lang, "单人自由练习模式（OP4 可开 AI）", "Solo Practice (OP4 can enable AI)")
        } else if !has_bots {
            tr(lang, "纯玩家对战已开启！", "Pure PvP match (no AI bots)!")
        } else if tlen <= 1 {
            tr(lang, "AI 敌人已就绪！摧毁敌床并消灭全部 AI 即可获胜！", "AI opponents ready! Destroy beds and eliminate all AI!")
        } else {
            tr(lang, "最后存活的队伍获胜！", "Last team standing wins!")
        };
        let msg = match lang {
            Lang::Zh => format!("全员已准备，起床战争 {cd_secs} 秒后开始！{note}"),
            Lang::En => format!("All ready — BedWars starting in {cd_secs}s! {note}"),
        };
        keys::bold(msg, "gold")
    });
    if let Some(room) = hub.rooms.get(room_id) {
        sound_room(host, room, "minecraft:block.note_block.pling", 0.9, 1.0);
    }
}

pub fn try_start_match(host: &mut dyn ServerHost, hub: &mut HubState, room_id: &str, voter_uuid: Option<u128>) {
    let voter_name = voter_uuid
        .and_then(|u| hub.rooms.get(room_id)?.players.get(&u).map(|p| p.name.clone()))
        .unwrap_or_default();
    let cfg_req_all = hub.config.start_vote_require_all;
    let cfg_lock = hub.config.countdown_lock_seconds;

    enum VoteOutcome {
        StartNow,
        Toggled { ready: bool, count: usize, total: usize },
        CancelledByUnready { count: usize, total: usize },
        CancelledSolo,
        Locked { lock_secs: u32 },
        Noop,
    }

    let now = hub.tick;
    let outcome = {
        let Some(room) = hub.rooms.get_mut(room_id) else { return };
        if !room.arena_built || room.players.is_empty() {
            return;
        }
        // Debounce rapid / dual-hook (`right_click_block` + `right_click_item`) toggles.
        if let Some(vu) = voter_uuid {
            if room
                .start_vote_cooldown
                .get(&vu)
                .is_some_and(|&prev| now.saturating_sub(prev) < 8)
            {
                return;
            }
            room.start_vote_cooldown.insert(vu, now);
        }
        room.ready_players.retain(|u| room.players.contains_key(u));
        let req_all = room.rule_overrides.start_vote_require_all.unwrap_or(cfg_req_all);
        let lock_secs = room.rule_overrides.countdown_lock_seconds.unwrap_or(cfg_lock).min(30);
        let total = room.players.len();
        if !req_all || total <= 1 || voter_uuid.is_none() {
            match room.phase {
                GamePhase::Waiting => VoteOutcome::StartNow,
                GamePhase::Countdown => {
                    if room.phase_ticks <= lock_secs * 20 {
                        VoteOutcome::Locked { lock_secs }
                    } else {
                        room.ready_players.clear();
                        room.phase = GamePhase::Waiting;
                        room.phase_ticks = 0;
                        VoteOutcome::CancelledSolo
                    }
                }
                _ => VoteOutcome::Noop,
            }
        } else {
            let vu = voter_uuid.unwrap();
            match room.phase {
                GamePhase::Waiting => {
                    let now_ready = if room.ready_players.contains(&vu) {
                        room.ready_players.remove(&vu);
                        false
                    } else {
                        room.ready_players.insert(vu);
                        true
                    };
                    let count = room.ready_players.len();
                    if now_ready && count >= total {
                        VoteOutcome::StartNow
                    } else {
                        VoteOutcome::Toggled { ready: now_ready, count, total }
                    }
                }
                GamePhase::Countdown => {
                    if room.phase_ticks <= lock_secs * 20 {
                        VoteOutcome::Locked { lock_secs }
                    } else {
                        room.ready_players.remove(&vu);
                        room.phase = GamePhase::Waiting;
                        room.phase_ticks = 0;
                        VoteOutcome::CancelledByUnready { count: room.ready_players.len(), total }
                    }
                }
                _ => VoteOutcome::Noop,
            }
        }
    };

    match outcome {
        VoteOutcome::StartNow => begin_countdown(host, hub, room_id),
        VoteOutcome::Toggled { ready, count, total } => {
            let vn = voter_name.clone();
            broadcast_room_i18n(host, hub, room_id, move |lang| {
                let msg = match (lang, ready) {
                    (Lang::Zh, true) => format!("{vn} 已准备开局（{count}/{total}），再次右键可取消"),
                    (Lang::Zh, false) => format!("{vn} 已取消准备（{count}/{total}）"),
                    (Lang::En, true) => format!("{vn} is ready ({count}/{total}) — right-click again to unready"),
                    (Lang::En, false) => format!("{vn} unreadied ({count}/{total})"),
                };
                keys::colored(msg, if ready { "green" } else { "yellow" })
            });
            if let Some(room) = hub.rooms.get(room_id) {
                sound_room(host, room, "minecraft:block.note_block.hat", 0.7, if ready { 1.25 } else { 0.85 });
            }
        }
        VoteOutcome::CancelledByUnready { count, total } => {
            let vn = voter_name.clone();
            broadcast_room_i18n(host, hub, room_id, move |lang| {
                let msg = match lang {
                    Lang::Zh => format!("{vn} 取消了准备（{count}/{total}），已暂停倒计时"),
                    Lang::En => format!("{vn} unreadied ({count}/{total}) — countdown paused"),
                };
                keys::bold(msg, "yellow")
            });
            if let Some(room) = hub.rooms.get(room_id) {
                sound_room(host, room, "minecraft:block.note_block.bass", 0.8, 0.8);
            }
        }
        VoteOutcome::CancelledSolo => {
            broadcast_room_i18n(host, hub, room_id, |lang| {
                keys::bold(tr(lang, "已取消开局倒计时。", "Match countdown cancelled."), "yellow")
            });
            if let Some(room) = hub.rooms.get(room_id) {
                sound_room(host, room, "minecraft:block.note_block.bass", 0.8, 0.8);
            }
        }
        VoteOutcome::Locked { lock_secs } => {
            if let Some(vu) = voter_uuid {
                let lang = resolve_lang(host, hub.lang_pref(vu), vu);
                if let Some(p) = host.player(vu) {
                    let msg = match lang {
                        Lang::Zh => format!("最后 {lock_secs} 秒内无法取消开局！"),
                        Lang::En => format!("Cannot cancel in the final {lock_secs}s!"),
                    };
                    let _ = p.action_bar(host, keys::bold(msg, "red"));
                    let _ = p.play_sound(host, "minecraft:block.note_block.bass", SoundSource::Players, 0.7, 0.6);
                }
            }
        }
        VoteOutcome::Noop => {}
    }
}

pub fn force_start_match(host: &mut dyn ServerHost, hub: &mut HubState, room_id: &str) {
    let needs_reset = match hub.rooms.get(room_id) {
        Some(r) if !r.players.is_empty() && r.arena_built => {
            matches!(r.phase, GamePhase::Running | GamePhase::Ending) || r.arena_reset_dirty
        }
        _ => return,
    };
    if needs_reset {
        reset_to_waiting(host, hub, room_id);
    }
    begin_running_match(host, hub, room_id);
}

pub fn restart_match(host: &mut dyn ServerHost, hub: &mut HubState, room_id: &str) {
    reset_to_waiting(host, hub, room_id);
    if hub.rooms.get(room_id).is_some_and(|r| !r.players.is_empty() && r.arena_built) {
        begin_running_match(host, hub, room_id);
    }
}

fn begin_running_match(host: &mut dyn ServerHost, hub: &mut HubState, room_id: &str) {
    let level_id = match hub.rooms.get_mut(room_id) {
        Some(r) => {
            r.ready_players.clear();
            r.level_id.clone()
        }
        None => return,
    };
    if find_level(host, &level_id).is_none() {
        if let Some(room) = hub.rooms.get_mut(room_id) {
            room.phase = GamePhase::Waiting;
            room.phase_ticks = 0;
        }
        broadcast_room_i18n(host, hub, room_id, |lang| {
            keys::colored(tr(lang, "竞技场维度暂不可用，已取消开局！", "Arena dimension unavailable; start cancelled."), "red")
        });
        return;
    }

    let (player_ids, first_team, solo_flag) = {
        let room = hub.rooms.get_mut(room_id).unwrap();
        let active_teams = room.active_teams();
        let has_bots = crate::ai::will_spawn_any_bot(room);
        room.solo_practice_mode = active_teams.len() <= 1 && !has_bots;
        room.teams = [
            TeamState::new(TeamColor::Red),
            TeamState::new(TeamColor::Blue),
            TeamState::new(TeamColor::Green),
            TeamState::new(TeamColor::Yellow),
        ];
        room.clear_combat_and_timers();
        room.arena_reset_dirty = true;
        clear_waiting_box(host, room);
        let ft = room.map_config.enabled_teams().first().copied().unwrap_or(TeamColor::Red);
        (room.players.keys().copied().collect::<Vec<u128>>(), ft, room.solo_practice_mode)
    };

    for uuid in player_ids {
        crate::shop::close_player_menu(host, hub, uuid);
        let Some(player) = host.player(uuid) else {
            if let Some(room) = hub.rooms.get_mut(room_id) {
                room.players.remove(&uuid);
            }
            hub.player_room.remove(&uuid);
            continue;
        };
        let lang = resolve_lang(host, hub.lang_pref(uuid), uuid);
        let (bp, tc_spawn, spec_pos) = {
            let room = hub.rooms.get_mut(room_id).unwrap();
            let bp = match room.players.get_mut(&uuid) {
                Some(bp) => {
                    if room.map_config.team(bp.team).is_none() {
                        bp.team = first_team;
                    }
                    bp.eliminated = false;
                    bp.participated = true;
                    bp.respawn_ticks = 0;
                    bp.armor_tier = 0;
                    bp.has_shears = false;
                    bp.kills = 0;
                    bp.final_kills = 0;
                    bp.beds_broken = 0;
                    bp.clone()
                }
                None => continue,
            };
            let tc_sp = room.map_config.team(bp.team).map(|tc| tc.spawn_pos());
            (bp, tc_sp, room.map_config.spectator_pos())
        };
        let Some((pos, rot)) = tc_spawn else {
            if let Some(room) = hub.rooms.get_mut(room_id) {
                if let Some(m) = room.players.get_mut(&uuid) {
                    m.eliminated = true;
                    m.participated = false;
                }
            }
            let _ = player.set_game_mode(host, GameMode::Spectator);
            let _ = player.entity().teleport_to_level(host, &level_id, spec_pos, Some([0.0, 20.0]));
            continue;
        };
        let _ = player.entity().teleport_to_level(host, &level_id, pos, Some(rot));
        let _ = player.set_game_mode(host, GameMode::Survival);
        if hub.rooms.get(room_id).is_some_and(|r| r.rule_overrides.always_noon.unwrap_or(hub.config.always_noon)) {
            let _ = player.set_time(host, FIXED_DAY_TICKS, false);
        }
        give_spawn_kit(host, hub, room_id, player, &bp);
        for slot in 0..27u32 {
            let _ = player.set_ender_chest_slot(host, slot, None);
        }
        let _ = player.title_times(host, 5, 45, 10);
        let _ = player.title(host, keys::bold(tr(lang, "起床战争开始！", "BEDWARS STARTED!"), "gold"));
        let sub = if solo_flag {
            match lang {
                Lang::Zh => format!("你是 {} · 自由练习（右键村民开商店 /bw shop）", bp.team.display_zh()),
                Lang::En => format!("{} · Solo Practice (Villager or /bw shop)", bp.team.display_en()),
            }
        } else {
            match lang {
                Lang::Zh => format!("你是 {} · 保护自家床，摧毁敌方床！", bp.team.display_zh()),
                Lang::En => format!("{} · Protect your bed, destroy enemy beds!", bp.team.display_en()),
            }
        };
        let _ = player.subtitle(host, keys::colored(sub, bp.team.text_color()));
    }

    if let Some(room) = hub.rooms.get_mut(room_id) {
        let active_after = room.active_teams();
        let has_bots_after = crate::ai::will_spawn_any_bot(room);
        room.solo_practice_mode = active_after.len() <= 1 && !has_bots_after;
        room.phase = GamePhase::Running;
        crate::ai::spawn_match_bots(host, room);
        sound_room(host, room, "minecraft:entity.ender_dragon.growl", 0.5, 1.2);
    }
}

pub fn end_match(
    host: &mut dyn ServerHost,
    hub: &mut HubState,
    room_id: &str,
    winner: Option<TeamColor>,
    skip_title_for: Option<u128>,
) {
    let (ending_ticks, safe_pos, void_y, always_noon, uuids) = {
        let global_end = hub.config.ending_seconds;
        let global_noon = hub.config.always_noon;
        let Some(room) = hub.rooms.get_mut(room_id) else { return };
        if !matches!(room.phase, GamePhase::Running | GamePhase::Countdown) {
            return;
        }
        let esecs = room.rule_overrides.ending_seconds.unwrap_or(global_end).clamp(3, 30);
        room.winner = winner;
        room.phase = GamePhase::Ending;
        room.phase_ticks = esecs * 20;
        room.arena_reset_dirty = true;
        room.recent_fireball_blasts.clear();
        room.pending_fire_clears.clear();
        (
            esecs,
            room.map_config.wait_pos(),
            room.map_config.void_y,
            room.rule_overrides.always_noon.unwrap_or(global_noon),
            room.players.keys().copied().collect::<Vec<u128>>(),
        )
    };
    let level_id = hub.rooms.get(room_id).map(|r| r.level_id.clone()).unwrap_or_default();

    for &uuid in &uuids {
        crate::shop::close_player_menu(host, hub, uuid);
        if let Some(p) = host.player(uuid) {
            let needs_safe_tp = hub
                .rooms
                .get(room_id)
                .and_then(|r| r.players.get(&uuid))
                .is_some_and(|bp| bp.eliminated || bp.respawn_ticks > 0)
                || p.entity().position(host).is_some_and(|pos| pos[1] < void_y + 16.0);
            clear_player_completely(host, hub, p);
            if needs_safe_tp {
                let _ = p.entity().teleport_to_level(host, &level_id, safe_pos, Some([0.0, 0.0]));
            }
            let _ = p.set_game_mode(host, GameMode::Adventure);
            if always_noon {
                let _ = p.set_time(host, FIXED_DAY_TICKS, false);
            }
        }
    }

    if let Some(w) = winner {
        for &uuid in &uuids {
            if skip_title_for == Some(uuid) { continue; }
            let lang = resolve_lang(host, hub.lang_pref(uuid), uuid);
            if let Some(p) = host.player(uuid) {
                let _ = p.title_times(host, 10, 80, 20);
                let _ = p.title(
                    host,
                    keys::bold(
                        match lang {
                            Lang::Zh => format!("{} 胜利！", w.display_zh()),
                            Lang::En => format!("{} Wins!", w.display_en()),
                        },
                        w.text_color(),
                    ),
                );
                let _ = p.subtitle(
                    host,
                    keys::colored(
                        match lang {
                            Lang::Zh => format!("{ending_ticks} 秒后自动重置并返回等待区"),
                            Lang::En => format!("Resetting arena in {ending_ticks}s..."),
                        },
                        "gray",
                    ),
                );
            }
        }
        broadcast_room_i18n(host, hub, room_id, move |lang| {
            keys::bold(
                match lang {
                    Lang::Zh => format!("=== {} 赢得本局起床战争！ ===", w.display_zh()),
                    Lang::En => format!("=== {} won BedWars! ===", w.display_en()),
                },
                w.text_color(),
            )
        });
        let winners: Vec<u128> = hub
            .rooms
            .get(room_id)
            .map(|r| {
                r.players
                    .iter()
                    .filter_map(|(&u, bp)| (bp.team == w && bp.participated).then_some(u))
                    .collect()
            })
            .unwrap_or_default();
        for uuid in winners {
            let updated = if let Some(rec) = hub.player_records.get_mut(&uuid) {
                rec.bw_wins += 1;
                Some(rec.clone())
            } else {
                None
            };
            if let Some(rec) = updated {
                update_showcase_summary(hub, uuid, &rec);
            }
            save_player_record(host, hub, uuid);
        }
        if let Some(room) = hub.rooms.get(room_id) {
            sound_room(host, room, "minecraft:ui.toast.challenge_complete", 0.9, 1.0);
        }
    } else {
        for &uuid in &uuids {
            if skip_title_for == Some(uuid) { continue; }
            let lang = resolve_lang(host, hub.lang_pref(uuid), uuid);
            if let Some(p) = host.player(uuid) {
                let _ = p.title_times(host, 5, 50, 10);
                let _ = p.title(host, keys::bold(tr(lang, "对局结束 / 平局", "MATCH DRAW / ENDED"), "yellow"));
                let _ = p.subtitle(
                    host,
                    keys::colored(tr(lang, "正在重置起床战争场地...", "Resetting BedWars arena..."), "gray"),
                );
            }
        }
        broadcast_room_i18n(host, hub, room_id, move |lang| {
            keys::colored(
                match lang {
                    Lang::Zh => format!("对局已结束（平局不计胜场），{ending_ticks} 秒后重置场地。"),
                    Lang::En => format!("Match ended (draw — no win awarded). Resetting in {ending_ticks}s."),
                },
                "yellow",
            )
        });
    }
    hub.showcase_refresh_needed = true;
}

pub fn reset_to_waiting(host: &mut dyn ServerHost, hub: &mut HubState, room_id: &str) {
    let rotate_target = {
        let global_rot = hub.config.auto_rotate_map;
        let Some(room) = hub.rooms.get_mut(room_id) else { return };
        if room.rule_overrides.auto_rotate_map.unwrap_or(global_rot) {
            Some(next_builtin_map(&room.active_map_id).to_string())
        } else {
            reset_arena(host, room);
            room.phase = GamePhase::Waiting;
            room.phase_ticks = 0;
            room.solo_practice_mode = false;
            room.clear_combat_and_timers();
            room.teams = [
                TeamState::new(TeamColor::Red),
                TeamState::new(TeamColor::Blue),
                TeamState::new(TeamColor::Green),
                TeamState::new(TeamColor::Yellow),
            ];
            None
        }
    };
    if let Some(next_map) = rotate_target {
        let _ = switch_map(host, hub, room_id, &next_map);
        return;
    }

    let (level_id, wait_pos, always_noon, uuids) = {
        let Some(room) = hub.rooms.get(room_id) else { return };
        (
            room.level_id.clone(),
            room.map_config.wait_pos(),
            room.rule_overrides.always_noon.unwrap_or(hub.config.always_noon),
            room.players.keys().copied().collect::<Vec<u128>>(),
        )
    };
    for uuid in uuids {
        crate::shop::close_player_menu(host, hub, uuid);
        if let Some(room) = hub.rooms.get_mut(room_id) {
            if let Some(bp) = room.players.get_mut(&uuid) {
                bp.eliminated = false;
                bp.participated = false;
                bp.respawn_ticks = 0;
                bp.armor_tier = 0;
                bp.has_shears = false;
                bp.kills = 0;
                bp.final_kills = 0;
                bp.beds_broken = 0;
            }
        }
        let lang = resolve_lang(host, hub.lang_pref(uuid), uuid);
        if let Some(p) = host.player(uuid) {
            clear_player_completely(host, hub, p);
            let _ = p.entity().teleport_to_level(host, &level_id, wait_pos, Some([0.0, 0.0]));
            let _ = p.set_game_mode(host, GameMode::Adventure);
            if always_noon {
                let _ = p.set_time(host, FIXED_DAY_TICKS, false);
            }
            give_waiting_items(host, p, lang);
            send_bedwars_sidebar(host, hub, room_id, p);
        }
    }
}

pub fn leave_bedwars_to_hub(host: &mut dyn ServerHost, hub: &mut HubState, player: PlayerRef) {
    send_to_lobby(host, hub, player);
}

pub fn break_team_bed(
    host: &mut dyn ServerHost,
    hub: &mut HubState,
    room_id: &str,
    team: TeamColor,
    breaker_uuid: Option<u128>,
    breaker_name_override: Option<&str>,
) -> bool {
    let (dim, foot, head, bed_id) = {
        let Some(room) = hub.rooms.get_mut(room_id) else { return false };
        if room.phase != GamePhase::Running || !room.team_state(team).bed_alive {
            return false;
        }
        if let Some(u) = breaker_uuid {
            if let Some(bp) = room.players.get(&u) {
                if bp.team == team || bp.eliminated || bp.respawn_ticks > 0 {
                    return false;
                }
            }
        }
        room.team_state_mut(team).bed_alive = false;
        let Some(tc) = room.map_config.team(team) else { return false };
        let [foot, head] = tc.bed_blocks();
        room.building_world = true;
        fill(
            host,
            &room.level_id.clone(),
            foot[0].min(head[0]),
            foot[1].min(head[1]),
            foot[2].min(head[2]),
            foot[0].max(head[0]),
            foot[1].max(head[1]),
            foot[2].max(head[2]),
            "minecraft:air",
        );
        room.building_world = false;
        (room.level_id.clone(), foot, head, team.bed_block())
    };
    let _ = head;
    let _ = host.commands().run_command(&format!(
        "execute in {dim} positioned {} {} {} run kill @e[type=minecraft:item,distance=..12,nbt={{Item:{{id:\"{bed_id}\"}}}}]",
        foot[0], foot[1], foot[2]
    ));

    let breaker_name = if let Some(ov) = breaker_name_override {
        ov.to_string()
    } else if let Some(u) = breaker_uuid {
        let mut name_out = "神秘力量".to_string();
        if let Some(room) = hub.rooms.get_mut(room_id) {
            if let Some(bp) = room.players.get_mut(&u) {
                bp.beds_broken += 1;
                name_out = bp.name.clone();
            }
        }
        let updated = if let Some(rec) = hub.player_records.get_mut(&u) {
            rec.bw_beds += 1;
            Some(rec.clone())
        } else {
            None
        };
        if let Some(rec) = updated {
            update_showcase_summary(hub, u, &rec);
        }
        save_player_record(host, hub, u);
        name_out
    } else {
        "System".to_string()
    };

    let bn_c = breaker_name.clone();
    broadcast_room_i18n(host, hub, room_id, move |lang| {
        keys::bold(
            match lang {
                Lang::Zh => format!("【床被摧毁】{} 的床被 {bn_c} 挖掉了！", team.display_zh()),
                Lang::En => format!("[BED DESTROYED] {}'s bed was broken by {bn_c}!", team.display_en()),
            },
            team.text_color(),
        )
    });
    if let Some(room) = hub.rooms.get(room_id) {
        sound_room(host, room, "minecraft:entity.ender_dragon.growl", 0.9, 0.9);
        let defenders: Vec<u128> = room
            .players
            .iter()
            .filter_map(|(&u, bp)| (bp.team == team && !bp.eliminated).then_some(u))
            .collect();
        for u in defenders {
            let lang = resolve_lang(host, hub.lang_pref(u), u);
            if let Some(p) = host.player(u) {
                let _ = p.title_times(host, 5, 50, 10);
                let _ = p.title(host, keys::bold(tr(lang, "床已被摧毁！", "BED DESTROYED!"), "red"));
                let _ = p.subtitle(
                    host,
                    keys::colored(tr(lang, "你阵亡后将无法再复活！", "You will no longer respawn!"), "yellow"),
                );
            }
        }
    }
    true
}

/// Auto bed break: destroys ALL living beds without crediting `bw_beds`.
fn trigger_auto_bed_break(host: &mut dyn ServerHost, hub: &mut HubState, room_id: &str) {
    let (dim, beds_to_break) = {
        let Some(room) = hub.rooms.get_mut(room_id) else { return };
        if room.phase != GamePhase::Running || room.auto_bed_broken {
            return;
        }
        room.auto_bed_broken = true;
        let mut list = Vec::new();
        for team in room.map_config.enabled_teams() {
            if room.team_state(team).bed_alive {
                room.team_state_mut(team).bed_alive = false;
                if let Some(tc) = room.map_config.team(team) {
                    let [foot, head] = tc.bed_blocks();
                    list.push((team, foot, head));
                }
            }
        }
        room.building_world = true;
        let d = room.level_id.clone();
        for &(_, foot, head) in &list {
            fill(
                host,
                &d,
                foot[0].min(head[0]),
                foot[1].min(head[1]),
                foot[2].min(head[2]),
                foot[0].max(head[0]),
                foot[1].max(head[1]),
                foot[2].max(head[2]),
                "minecraft:air",
            );
        }
        room.building_world = false;
        (d, list)
    };
    if beds_to_break.is_empty() {
        return;
    }
    for (team, foot, _) in &beds_to_break {
        let bed_id = team.bed_block();
        let _ = host.commands().run_command(&format!(
            "execute in {dim} positioned {} {} {} run kill @e[type=minecraft:item,distance=..12,nbt={{Item:{{id:\"{bed_id}\"}}}}]",
            foot[0], foot[1], foot[2]
        ));
    }
    broadcast_room_i18n(host, hub, room_id, |lang| {
        keys::bold(
            tr(
                lang,
                "【自动破床】所有剩余床已被摧毁！现在进入终极决战（不计破床统计）！",
                "[AUTO BED BREAK] All remaining beds have been destroyed! Sudden death!",
            ),
            "red",
        )
    });
    title_room_i18n(host, hub, room_id, 5, 60, 10, |lang| {
        (
            keys::bold(tr(lang, "所有床已被摧毁！", "ALL BEDS DESTROYED!"), "red"),
            keys::colored(tr(lang, "阵亡后无法复活！", "No more respawns!"), "yellow"),
        )
    });
    if let Some(room) = hub.rooms.get(room_id) {
        sound_room(host, room, "minecraft:entity.wither.spawn", 0.85, 0.9);
    }
}

pub fn resolve_valid_killer(
    hub: &HubState,
    room: &RoomState,
    victim_team: TeamColor,
    victim_self: Attacker,
    entry: Option<(Attacker, u64)>,
) -> Option<Attacker> {
    let (att, t) = entry?;
    if hub.tick.saturating_sub(t) > ATTACKER_MEMORY_TICKS || att == victim_self {
        return None;
    }
    match att {
        Attacker::Player(ku) => {
            if hub.zones.get(&ku) != Some(&PlayerZone::Bedwars) {
                return None;
            }
            let kp = room.players.get(&ku)?;
            if kp.team == victim_team || kp.eliminated || kp.respawn_ticks > 0 {
                return None;
            }
            Some(att)
        }
        Attacker::Bot(bi) => {
            let b = room.bots.get(bi)?;
            if b.team == victim_team || b.eliminated {
                return None;
            }
            Some(att)
        }
    }
}

pub fn give_or_drop_diamonds(
    host: &mut dyn ServerHost,
    dim: &str,
    killer: PlayerRef,
    stacks: Vec<mod_api::ItemStack>,
    lang: Lang,
) {
    let mut dropped_count = 0u32;
    let drop_pos = killer.entity().position(host);
    for st in stacks {
        let cnt = st.count();
        if killer.give_stack(host, st).is_err() {
            dropped_count = dropped_count.saturating_add(cnt);
        }
    }
    if dropped_count > 0 {
        if let Some(pos) = drop_pos {
            let mut rem = dropped_count;
            while rem > 0 {
                let chunk = rem.min(64);
                let _ = host.commands().run_command(&format!(
                    "execute in {dim} run summon minecraft:item {:.2} {:.2} {:.2} {{Item:{{id:\"minecraft:diamond\",count:{chunk}}}}}",
                    pos[0], pos[1] + 0.3, pos[2]
                ));
                rem -= chunk;
            }
        }
        let _ = killer.tell(
            host,
            keys::colored(
                match lang {
                    Lang::Zh => format!("背包已满，{dropped_count} 颗钻石已掉落在你脚下！"),
                    Lang::En => format!("Inventory full — {dropped_count} diamonds dropped at your feet!"),
                },
                "yellow",
            ),
        );
    }
}

pub fn handle_player_death(
    host: &mut dyn ServerHost,
    hub: &mut HubState,
    room_id: &str,
    victim_uuid: u128,
    dmg_type: &str,
) {
    let cfg = match hub.rooms.get(room_id) {
        Some(r) if r.phase == GamePhase::Running => r.effective_rules(&hub.config),
        _ => return,
    };
    if hub.zones.get(&victim_uuid) != Some(&PlayerZone::Bedwars) {
        return;
    }
    let Some(victim) = host.player(victim_uuid) else { return };
    let (v_info, raw_att, assist_opt, bed_alive, dim, spec_pos) = {
        let Some(room) = hub.rooms.get_mut(room_id) else { return };
        let Some(v_info) = room.players.get(&victim_uuid).cloned() else { return };
        if v_info.eliminated || v_info.respawn_ticks > 0 {
            return;
        }
        let raw_att = room.last_attacker.remove(&victim_uuid);
        let assist_opt = room.last_human_assist.remove(&victim_uuid);
        room.active_recalls.remove(&victim_uuid);
        let bed_alive = room.team_state(v_info.team).bed_alive;
        (v_info, raw_att, assist_opt, bed_alive, room.level_id.clone(), room.map_config.spectator_pos())
    };
    let killer_opt = hub.rooms.get(room_id).and_then(|room| {
        resolve_valid_killer(hub, room, v_info.team, Attacker::Player(victim_uuid), raw_att)
    });
    let _ = raw_att;

    let mut dropped_diamonds = Vec::new();
    let mut diamond_count = 0u32;
    let mut raw_xp = 0u32;
    if let Some(slots) = victim.inventory_slots(host) {
        for (_, stack) in slots {
            match stack.item().id(host).as_str() {
                "minecraft:diamond" => {
                    diamond_count = diamond_count.saturating_add(stack.count());
                    dropped_diamonds.push(stack);
                }
                "minecraft:iron_ingot" => raw_xp = raw_xp.saturating_add(stack.count().saturating_mul(XP_PER_IRON)),
                "minecraft:gold_ingot" => raw_xp = raw_xp.saturating_add(stack.count().saturating_mul(XP_PER_GOLD)),
                "minecraft:emerald" => raw_xp = raw_xp.saturating_add(stack.count().saturating_mul(XP_PER_EMERALD)),
                _ => {}
            }
        }
    }
    let victim_xp_total = (victim.experience(host).map(|e| e.level).unwrap_or(0).max(0) as u32)
        .saturating_add(raw_xp);
    let transfer_xp = ((victim_xp_total as f64) * cfg.kill_xp_transfer_ratio).floor() as i32;
    let transfer_dia = if cfg.kill_diamond_transfer { diamond_count } else { 0 };

    let mut killer_name: Option<String> = None;
    match killer_opt {
        Some(Attacker::Player(k_uuid)) => {
            let klang = resolve_lang(host, hub.lang_pref(k_uuid), k_uuid);
            if let Some(killer) = host.player(k_uuid) {
                if cfg.kill_diamond_transfer && !dropped_diamonds.is_empty() {
                    give_or_drop_diamonds(host, &dim, killer, dropped_diamonds, klang);
                }
                if transfer_xp > 0 {
                    let _ = killer.give_levels(host, transfer_xp);
                    let _ = killer.action_bar(
                        host,
                        keys::bold(
                            match klang {
                                Lang::Zh => format!("击杀 {}！+{transfer_xp} 经验", v_info.name),
                                Lang::En => format!("Killed {}! +{transfer_xp} XP", v_info.name),
                            },
                            "green",
                        ),
                    );
                } else {
                    let _ = killer.action_bar(
                        host,
                        keys::bold(
                            match klang {
                                Lang::Zh => format!("击杀 {}！", v_info.name),
                                Lang::En => format!("Killed {}!", v_info.name),
                            },
                            "green",
                        ),
                    );
                }
                let _ = killer.play_sound(host, "minecraft:entity.experience_orb.pickup", SoundSource::Players, 0.7, 1.35);
            }
            if let Some(room) = hub.rooms.get_mut(room_id) {
                if let Some(kp) = room.players.get_mut(&k_uuid) {
                    kp.kills += 1;
                    if !bed_alive { kp.final_kills += 1; }
                    killer_name = Some(kp.name.clone());
                }
            }
            let updated = if let Some(rec) = hub.player_records.get_mut(&k_uuid) {
                rec.bw_kills += 1;
                Some(rec.clone())
            } else {
                None
            };
            if let Some(rec) = updated { update_showcase_summary(hub, k_uuid, &rec); }
            save_player_record(host, hub, k_uuid);
        }
        Some(Attacker::Bot(bi)) => {
            if let Some(room) = hub.rooms.get_mut(room_id) {
                if let Some(b) = room.bots.get_mut(bi) {
                    b.xp += transfer_xp as f64;
                    b.diamonds = b.diamonds.saturating_add(transfer_dia);
                    killer_name = Some(b.name.clone());
                }
                if let Some((au, at)) = assist_opt {
                    if hub.tick.saturating_sub(at) <= ATTACKER_MEMORY_TICKS
                        && hub.zones.get(&au) == Some(&PlayerZone::Bedwars)
                        && room.players.get(&au).is_some_and(|p| p.team != v_info.team && !p.eliminated)
                    {
                        let alang = resolve_lang(host, hub.lang_pref(au), au);
                        if let Some(ap) = host.player(au) {
                            let msg = match alang {
                                Lang::Zh => format!("助攻: {}", v_info.name),
                                Lang::En => format!("Assist: {}", v_info.name),
                            };
                            let _ = ap.action_bar(host, keys::colored(msg, "yellow"));
                        }
                    }
                }
            }
        }
        None => {}
    }

    let vname = v_info.name.clone();
    let vteam = v_info.team;
    let kn_c = killer_name.clone();
    let dt_owned = dmg_type.to_string();
    broadcast_room_i18n(host, hub, room_id, move |lang| {
        let reason = crate::i18n::death_reason(lang, &dt_owned);
        let msg = match (&kn_c, bed_alive, lang) {
            (Some(kn), true, Lang::Zh) => format!("{} {vname} 被 {kn} 击杀", vteam.display_zh()),
            (Some(kn), false, Lang::Zh) => format!("{} {vname} 被 {kn} 击杀 [终极击杀!]", vteam.display_zh()),
            (Some(kn), true, Lang::En) => format!("{} {vname} was killed by {kn}", vteam.display_en()),
            (Some(kn), false, Lang::En) => format!("{} {vname} was killed by {kn} [FINAL KILL!]", vteam.display_en()),
            (None, true, Lang::Zh) => format!("{} {vname} {reason}", vteam.display_zh()),
            (None, false, Lang::Zh) => format!("{} {vname} {reason} [终极击杀!]", vteam.display_zh()),
            (None, true, Lang::En) => format!("{} {vname} {reason}", vteam.display_en()),
            (None, false, Lang::En) => format!("{} {vname} {reason} [FINAL KILL!]", vteam.display_en()),
        };
        keys::colored(msg, if bed_alive { "gray" } else { "aqua" })
    });

    clear_player_inventory_only(host, hub, victim);
    let _ = victim.set_game_mode(host, GameMode::Spectator);
    let _ = victim.entity().teleport_to_level(host, &dim, spec_pos, Some([0.0, 20.0]));

    let respawn_ticks = cfg.respawn_seconds.saturating_mul(20).max(20);
    if let Some(room) = hub.rooms.get_mut(room_id) {
        if let Some(vp) = room.players.get_mut(&victim_uuid) {
            if bed_alive {
                vp.respawn_ticks = respawn_ticks;
            } else {
                vp.eliminated = true;
                vp.respawn_ticks = 0;
            }
        }
    }

    if !bed_alive {
        let vlang = resolve_lang(host, hub.lang_pref(victim_uuid), victim_uuid);
        let _ = victim.title_times(host, 5, 60, 10);
        let _ = victim.title(host, keys::bold(tr(vlang, "你已被淘汰！", "ELIMINATED!"), "red"));
        let _ = victim.subtitle(
            host,
            keys::colored(tr(vlang, "你已进入观战模式，可输入 /hub 回大厅", "Now spectating — use /hub to return."), "gray"),
        );
        let outcome = hub.rooms.get(room_id).map(|r| (r.check_winner(), r.alive_teams().is_empty()));
        if let Some((Some(w), _)) = outcome {
            end_match(host, hub, room_id, Some(w), Some(victim_uuid));
        } else if let Some((_, true)) = outcome {
            end_match(host, hub, room_id, None, Some(victim_uuid));
        }
    }
}

pub fn team_base_xp_per_tick(room: &RoomState, global: &ServerConfig, team: TeamColor) -> f64 {
    let base_mult = room.gen_base_multiplier(global);
    let forge = room.team_state(team).upgrades.forge;
    let base_iron = match forge {
        0 => 40.0,
        1 => 28.0,
        2 => 20.0,
        3 => 14.0,
        _ => 10.0,
    };
    let base_gold = match forge {
        0 => 140.0,
        1 => 100.0,
        2 => 75.0,
        3 => 55.0,
        _ => 40.0,
    };
    let iron_int = (base_iron / base_mult).round().max(4.0);
    let gold_int = (base_gold / base_mult).round().max(12.0);
    let mut rate = (XP_PER_IRON as f64) / iron_int + (XP_PER_GOLD as f64) / gold_int;
    if forge >= 3 {
        let em_int = (600.0 / base_mult).round().max(60.0);
        rate += (XP_PER_EMERALD as f64) / em_int;
    }
    rate
}

/// Helper: counts items matching `item_id` within generator radius from a single pre-fetched snapshot!
fn bucket_count(
    snapshot: &[([f64; 3], String, u32)],
    pos: [f64; 3],
    item_id: &str,
) -> usize {
    let mut total = 0usize;
    for (ep, id, cnt) in snapshot {
        if id == item_id
            && (ep[0] - pos[0]).abs() <= 2.5
            && (ep[1] - pos[1]).abs() <= 2.0
            && (ep[2] - pos[2]).abs() <= 2.5
        {
            total = total.saturating_add(*cnt as usize);
        }
    }
    total
}

fn spawn_resource_item_native(
    host: &mut dyn ServerHost,
    level: LevelRef,
    dim: &str,
    snapshot: &mut Vec<([f64; 3], String, u32)>,
    pos: [f64; 3],
    item_id: &str,
    cap: usize,
) {
    if bucket_count(snapshot, pos, item_id) >= cap {
        return;
    }
    let spawned = keys::make_item(host, item_id, 1)
        .and_then(|st| level.spawn_item(host, pos[0], pos[1], pos[2], st, 0).ok())
        .flatten()
        .is_some();
    if !spawned {
        let _ = host.commands().run_command(&format!(
            "execute in {dim} run summon minecraft:item {:.2} {:.2} {:.2} {{Item:{{id:\"{item_id}\",count:1}}}}",
            pos[0], pos[1], pos[2]
        ));
    }
    snapshot.push((pos, item_id.to_string(), 1));
}

/// Single-scan resource generator tick (replaces up to 14× full `item_entities()` scans per tick!).
pub fn tick_arena_generators(
    host: &mut dyn ServerHost,
    room: &mut RoomState,
    global: &ServerConfig,
    level: LevelRef,
    items: &[(EntityRef, ItemStack)],
) {
    if room.phase != GamePhase::Running {
        return;
    }
    let dim = room.level_id.clone();
    let mut snapshot: Vec<([f64; 3], String, u32)> = Vec::with_capacity(items.len());
    for (e, st) in items {
        let id = st.item().id(host);
        if matches!(
            id.as_str(),
            "minecraft:iron_ingot" | "minecraft:gold_ingot" | "minecraft:emerald" | "minecraft:diamond"
        ) {
            if let Some(ep) = e.position(host) {
                snapshot.push((ep, id, st.count()));
            }
        }
    }

    let base_mult = room.gen_base_multiplier(global);
    let enabled_teams = room.map_config.enabled_teams();
    for team in enabled_teams {
        let Some(tc) = room.map_config.team(team) else { continue };
        let gp = tc.iron_gen;
        let gpos = tc.gold_gen;
        let forge = room.team_state(team).upgrades.forge;
        let base_iron = match forge { 0 => 40.0, 1 => 28.0, 2 => 20.0, 3 => 14.0, _ => 10.0 };
        let base_gold = match forge { 0 => 140.0, 1 => 100.0, 2 => 75.0, 3 => 55.0, _ => 40.0 };
        let iron_interval = ((base_iron / base_mult).round() as u32).max(4);
        let gold_interval = ((base_gold / base_mult).round() as u32).max(12);
        let forge_em_interval = ((600.0 / base_mult).round() as u32).max(60);
        let iron_pos = [gp[0] as f64 + 0.5, gp[1] as f64 + 0.6, gp[2] as f64 + 0.5];
        let gold_pos = [gpos[0] as f64 + 0.5, gpos[1] as f64 + 0.6, gpos[2] as f64 + 0.5];

        let (si, sg, se) = {
            let ts = room.team_state_mut(team);
            ts.iron_timer += 1;
            ts.gold_timer += 1;
            let si = if ts.iron_timer >= iron_interval { ts.iron_timer = 0; true } else { false };
            let sg = if ts.gold_timer >= gold_interval { ts.gold_timer = 0; true } else { false };
            let se = if forge >= 3 {
                ts.emerald_timer += 1;
                if ts.emerald_timer >= forge_em_interval { ts.emerald_timer = 0; true } else { false }
            } else { false };
            (si, sg, se)
        };
        if si { spawn_resource_item_native(host, level, &dim, &mut snapshot, iron_pos, "minecraft:iron_ingot", 24); }
        if sg { spawn_resource_item_native(host, level, &dim, &mut snapshot, gold_pos, "minecraft:gold_ingot", 8); }
        if se { spawn_resource_item_native(host, level, &dim, &mut snapshot, gold_pos, "minecraft:emerald", 3); }
    }

    room.diamond_timer += 1;
    if room.diamond_timer >= room.diamond_interval_ticks(global) {
        room.diamond_timer = 0;
        let islands = room.map_config.diamond_islands.clone();
        for [dx, dy, dz] in islands {
            spawn_resource_item_native(host, level, &dim, &mut snapshot, [dx as f64 + 0.5, dy as f64 + 0.6, dz as f64 + 0.5], "minecraft:diamond", 4);
        }
    }

    room.emerald_timer += 1;
    if room.emerald_timer >= room.emerald_interval_ticks(global) {
        room.emerald_timer = 0;
        let ems = room.map_config.emerald_gens.clone();
        for [ex, ey, ez] in ems {
            spawn_resource_item_native(host, level, &dim, &mut snapshot, [ex as f64 + 0.5, ey as f64 + 0.6, ez as f64 + 0.5], "minecraft:emerald", 4);
        }
    }
}

/// Checks queued Blindness Traps (*It's a Trap!*) every 10 ticks (0.5s).
/// Per-team global cooldown (`trap_cooldown_seconds`, default 60s) prevents spam triggers.
fn tick_blindness_traps(host: &mut dyn ServerHost, hub: &mut HubState, room_id: &str) {
    let (cfg, now, level_id, candidates) = {
        let Some(room) = hub.rooms.get(room_id) else { return };
        if room.phase != GamePhase::Running {
            return;
        }
        let cfg = room.effective_rules(&hub.config);
        if !cfg.traps_enabled {
            return;
        }
        let mut active_teams = Vec::new();
        for t in room.map_config.enabled_teams() {
            let ti = t as usize;
            if !room.team_state(t).bed_alive || room.trap_queues[ti].is_empty() {
                continue;
            }
            let cd_ticks = (cfg.trap_cooldown_seconds as u64) * 20;
            if let Some(last) = room.trap_last_trigger_tick[ti] {
                if hub.tick.saturating_sub(last) < cd_ticks {
                    continue;
                }
            }
            if let Some(tc) = room.map_config.team(t) {
                let bf = tc.bed_blocks()[0];
                active_teams.push((t, [bf[0] as f64 + 0.5, bf[1] as f64, bf[2] as f64 + 0.5]));
            }
        }
        if active_teams.is_empty() {
            return;
        }
        (cfg, hub.tick, room.level_id.clone(), active_teams)
    };

    let rad = cfg.trap_trigger_radius as f64;
    let rad2 = rad * rad;
    let mut triggered: Vec<(TeamColor, Option<u128>, Option<u32>, String)> = Vec::new();

    if let Some(room) = hub.rooms.get(room_id) {
        let human_pos: Vec<(u128, TeamColor, [f64; 3], String)> = room
            .players
            .iter()
            .filter_map(|(&u, bp)| {
                if bp.eliminated || bp.respawn_ticks > 0 { return None; }
                let p = host.player(u)?;
                if p.dimension(host).map(|d| d.to_string()).as_deref() != Some(level_id.as_str()) { return None; }
                Some((u, bp.team, p.entity().position(host)?, bp.name.clone()))
            })
            .collect();

        for (def_team, bed_f) in candidates {
            let mut hit: Option<(Option<u128>, Option<u32>, String)> = None;
            for (u, ht, pos, name) in &human_pos {
                if *ht != def_team
                    && (pos[1] - bed_f[1]).abs() <= 12.0
                    && (pos[0] - bed_f[0]).powi(2) + (pos[2] - bed_f[2]).powi(2) <= rad2
                {
                    hit = Some((Some(*u), None, name.clone()));
                    break;
                }
            }
            if hit.is_none() {
                for b in &room.bots {
                    if b.eliminated || b.respawn_ticks > 0 || !b.alive_entity || b.team == def_team {
                        continue;
                    }
                    if (b.pos[1] - bed_f[1]).abs() <= 12.0
                        && (b.pos[0] - bed_f[0]).powi(2) + (b.pos[2] - bed_f[2]).powi(2) <= rad2
                    {
                        hit = Some((None, b.entity_id, b.name.clone()));
                        break;
                    }
                }
            }
            if let Some((hu, beid, intr_name)) = hit {
                triggered.push((def_team, hu, beid, intr_name));
            }
        }
    }

    if triggered.is_empty() {
        return;
    }

    let blind_ticks = cfg.trap_blindness_seconds.saturating_mul(20);
    let slow_ticks = cfg.trap_slowness_seconds.saturating_mul(20);
    let level_opt = find_level(host, &level_id);
    let ent_map: std::collections::HashMap<u32, EntityRef> = level_opt
        .and_then(|l| l.all_entities(host))
        .map(|es| es.into_iter().map(|e| (e.id(), e)).collect())
        .unwrap_or_default();

    for (def_team, hu_opt, beid_opt, intr_name) in triggered {
        let popped = hub.rooms.get_mut(room_id).and_then(|r| {
            let ti = def_team as usize;
            if r.trap_queues[ti].is_empty() {
                return None;
            }
            let kind = r.trap_queues[ti].remove(0);
            r.trap_last_trigger_tick[ti] = Some(now);
            Some(kind)
        });
        if popped != Some(TrapKind::Blindness) {
            continue;
        }
        // Apply Blindness + Slowness to intruder!
        let apply_effects = |h: &mut dyn ServerHost, ent: EntityRef| {
            if let Some(lv) = h.living(ent) {
                if let Some(eff) = keys::make_effect("minecraft:blindness", blind_ticks, 0, true) {
                    let _ = lv.add_effect(h, &eff);
                }
                if slow_ticks > 0 {
                    if let Some(eff) = keys::make_effect("minecraft:slowness", slow_ticks, 0, true) {
                        let _ = lv.add_effect(h, &eff);
                    }
                }
            }
        };
        if let Some(hu) = hu_opt {
            if let Some(p) = host.player(hu) {
                apply_effects(host, p.entity());
                let hlang = resolve_lang(host, hub.lang_pref(hu), hu);
                let _ = p.action_bar(
                    host,
                    keys::bold(tr(hlang, "你触发了敌方的失明陷阱！", "You triggered an enemy Blindness Trap!"), "dark_purple"),
                );
                let _ = p.play_sound(host, "minecraft:block.bell.resonate", SoundSource::Players, 1.0, 0.7);
            }
        } else if let Some(eid) = beid_opt {
            if let Some(&ent) = ent_map.get(&eid) {
                apply_effects(host, ent);
            }
        }

        // Alert defenders!
        let defs: Vec<u128> = hub
            .rooms
            .get(room_id)
            .map(|r| {
                r.players
                    .iter()
                    .filter_map(|(&u, bp)| (bp.team == def_team && !bp.eliminated).then_some(u))
                    .collect()
            })
            .unwrap_or_default();
        for du in defs {
            let dlang = resolve_lang(host, hub.lang_pref(du), du);
            if let Some(dp) = host.player(du) {
                let _ = dp.title_times(host, 5, 45, 10);
                let _ = dp.title(host, keys::bold(tr(dlang, "陷阱已触发！", "TRAP TRIGGERED!"), "red"));
                let _ = dp.subtitle(
                    host,
                    keys::colored(
                        match dlang {
                            Lang::Zh => format!("{} 闯入基地，已施加失明+缓慢（冷却 {}s）", intr_name, cfg.trap_cooldown_seconds),
                            Lang::En => format!("{} hit your Blindness Trap (CD {}s)", intr_name, cfg.trap_cooldown_seconds),
                        },
                        "yellow",
                    ),
                );
                let _ = dp.play_sound(host, "minecraft:block.bell.resonate", SoundSource::Players, 1.0, 1.15);
                let _ = dp.tell(
                    host,
                    keys::bold(
                        match dlang {
                            Lang::Zh => format!("【陷阱】{} 触发了本队失明陷阱！", intr_name),
                            Lang::En => format!("[TRAP] {intr_name} triggered your team's trap!"),
                        },
                        "red",
                    ),
                );
            }
        }
    }
}

pub fn tick_room(host: &mut dyn ServerHost, hub: &mut HubState, room_id: &str) {
    let phase = match hub.rooms.get(room_id) {
        Some(r) if r.arena_built => r.phase,
        _ => return,
    };
    let global_cfg = hub.config.clone();
    let now = hub.tick;

    match phase {
        GamePhase::Waiting => {
            let (dim, wait_pos, uuids) = {
                let r = hub.rooms.get(room_id).unwrap();
                (r.level_id.clone(), r.map_config.wait_pos(), r.players.keys().copied().collect::<Vec<u128>>())
            };
            for u in uuids {
                if let Some(p) = host.player(u) {
                    if p.dimension(host).map(|d| d.to_string()).as_deref() == Some(dim.as_str()) {
                        if let Some(pos) = p.entity().position(host) {
                            if pos[1] < wait_pos[1] - 14.0 {
                                let _ = p.entity().teleport_to_level(host, &dim, wait_pos, Some([0.0, 0.0]));
                            }
                        }
                    }
                }
            }
        }
        GamePhase::Countdown => {
            let (is_empty, dim, wait_pos, uuids, pticks) = {
                let r = hub.rooms.get_mut(room_id).unwrap();
                if r.players.is_empty() {
                    r.phase = GamePhase::Waiting;
                    r.phase_ticks = 0;
                    return;
                }
                (false, r.level_id.clone(), r.map_config.wait_pos(), r.players.keys().copied().collect::<Vec<u128>>(), r.phase_ticks)
            };
            let _ = is_empty;
            for u in uuids {
                if let Some(p) = host.player(u) {
                    if p.dimension(host).map(|d| d.to_string()).as_deref() == Some(dim.as_str()) {
                        if let Some(pos) = p.entity().position(host) {
                            if pos[1] < wait_pos[1] - 14.0 {
                                let _ = p.entity().teleport_to_level(host, &dim, wait_pos, Some([0.0, 0.0]));
                            }
                        }
                    }
                }
            }
            if pticks == 0 {
                begin_running_match(host, hub, room_id);
                return;
            }
            if pticks % 20 == 0 {
                let secs = pticks / 20;
                title_room_i18n(host, hub, room_id, 0, 22, 3, |lang| {
                    (
                        keys::bold(format!("{secs}"), if secs <= 2 { "red" } else { "yellow" }),
                        keys::colored(tr(lang, "起床战争即将开始", "BedWars starting soon"), "white"),
                    )
                });
                let pitch = 1.0 + (5u32.saturating_sub(secs)) as f32 * 0.1;
                if let Some(r) = hub.rooms.get(room_id) {
                    sound_room(host, r, "minecraft:block.note_block.pling", 0.8, pitch);
                }
            }
            if let Some(r) = hub.rooms.get_mut(room_id) {
                r.phase_ticks = r.phase_ticks.saturating_sub(1);
            }
        }
        GamePhase::Running => {
            let (eff_cfg, elapsed, gen_announce, do_auto_break, do_draw, do_trap_check, do_xp, do_heal, do_bot_respawn) = {
                let r = hub.rooms.get_mut(room_id).unwrap();
                let eff_cfg = r.effective_rules(&global_cfg);
                r.elapsed_ticks += 1;
                let elapsed = r.elapsed_ticks;
                r.active_fireballs.retain(|_, (_, _, t)| now.saturating_sub(*t) <= 40);
                r.recent_fireball_blasts.retain(|(_, t)| now.saturating_sub(*t) <= 8);
                r.active_tnt.retain(|(_, _, t)| now.saturating_sub(*t) <= 160);
                r.projectile_owner.retain(|_, (_, t)| now.saturating_sub(*t) <= 400);

                let gen_tier = r.gen_base_tier(&global_cfg);
                let ga = if gen_tier > r.last_gen_tier {
                    r.last_gen_tier = gen_tier;
                    let mult = r.gen_base_multiplier(&global_cfg);
                    let max_t = r.active_gen_scaling(&global_cfg).max_tier();
                    Some((gen_tier, max_t, mult))
                } else {
                    None
                };

                let do_auto_break = eff_cfg.auto_bed_break_enabled
                    && !r.auto_bed_broken
                    && elapsed >= (eff_cfg.auto_bed_break_minutes as u64) * 1200;
                let do_draw = eff_cfg.draw_timeout_minutes > 0
                    && elapsed >= (eff_cfg.draw_timeout_minutes as u64) * 1200;

                r.trap_check_timer += 1;
                let do_trap = if r.trap_check_timer >= 10 { r.trap_check_timer = 0; true } else { false };
                r.xp_timer += 1;
                let do_xp = if r.xp_timer >= 5 { r.xp_timer = 0; true } else { false };
                r.bot_timer += 1;
                if r.bot_timer >= 6 { r.bot_timer = 0; r.bot_tick_pending = true; }
                r.heal_pool_timer += 1;
                let do_heal = if r.heal_pool_timer >= 40 { r.heal_pool_timer = 0; r.bot_heal_pending = true; true } else { false };
                (eff_cfg, elapsed, ga, do_auto_break, do_draw, do_trap, do_xp, do_heal, true)
            };
            let _ = elapsed;

            if let Some((gen_tier, max_t, mult)) = gen_announce {
                broadcast_room_i18n(host, hub, room_id, move |lang| {
                    let cap = if gen_tier >= max_t { tr(lang, "（已达上限）", " (MAX)") } else { "" };
                    keys::bold(
                        match lang {
                            Lang::Zh => format!("【资源产量升级 {gen_tier}/{max_t}】全图基础产量提升至 {mult:.2}x{cap}"),
                            Lang::En => format!("[GEN TIER {gen_tier}/{max_t}] Base resource rate now {mult:.2}x{cap}"),
                        },
                        "gold",
                    )
                });
                title_room_i18n(host, hub, room_id, 5, 50, 10, move |lang| {
                    (
                        keys::bold(match lang { Lang::Zh => format!("基础产量 {mult:.2}x"), Lang::En => format!("Gen Rate {mult:.2}x") }, "gold"),
                        keys::colored(format!("Tier {gen_tier}/{max_t}"), "yellow"),
                    )
                });
                if let Some(r) = hub.rooms.get(room_id) {
                    sound_room(host, r, "minecraft:block.note_block.chime", 0.9, 1.2);
                }
            }

            if do_auto_break {
                trigger_auto_bed_break(host, hub, room_id);
            }
            if do_draw {
                end_match(host, hub, room_id, None, None);
                return;
            }
            if do_bot_respawn {
                if let Some(r) = hub.rooms.get_mut(room_id) {
                    crate::ai::tick_bot_respawn_timers(host, r);
                }
            }

            // Player respawn timers & void checks
            let mut to_kill_void = Vec::new();
            let mut to_respawn = Vec::new();
            let mut to_remove = Vec::new();
            let mut to_dead_title = Vec::new();
            let (dim, void_y) = {
                let r = hub.rooms.get_mut(room_id).unwrap();
                let d = r.level_id.clone();
                let vy = r.map_config.void_y;
                for (&uuid, bp) in r.players.iter_mut() {
                    if bp.eliminated { continue; }
                    if bp.respawn_ticks > 0 {
                        bp.respawn_ticks -= 1;
                        if bp.respawn_ticks == 0 {
                            to_respawn.push((uuid, bp.clone()));
                        } else if bp.respawn_ticks % 20 == 0 {
                            to_dead_title.push((uuid, bp.respawn_ticks / 20));
                        }
                        continue;
                    }
                    if let Some(p) = host.player(uuid) {
                        if p.dimension(host).map(|dm| dm.to_string()).as_deref() == Some(d.as_str()) {
                            if let Some(pos) = p.entity().position(host) {
                                if pos[1] < vy { to_kill_void.push(uuid); }
                            }
                        }
                    } else {
                        to_remove.push(uuid);
                    }
                }
                (d, vy)
            };
            let _ = void_y;

            for (uuid, secs) in to_dead_title {
                let lang = resolve_lang(host, hub.lang_pref(uuid), uuid);
                if let Some(p) = host.player(uuid) {
                    let _ = p.title_times(host, 0, 22, 2);
                    let _ = p.title(host, keys::bold(tr(lang, "阵亡", "DEAD"), "red"));
                    let sub = match lang {
                        Lang::Zh => format!("{secs} 秒后复活..."),
                        Lang::En => format!("Respawning in {secs}s..."),
                    };
                    let _ = p.subtitle(host, keys::colored(sub, "yellow"));
                }
            }

            if !to_remove.is_empty() {
                for u in to_remove {
                    if let Some(r) = hub.rooms.get_mut(room_id) { r.players.remove(&u); }
                    hub.player_room.remove(&u);
                }
                let outcome = hub.rooms.get(room_id).map(|r| (r.check_winner(), r.alive_teams().is_empty()));
                if let Some((Some(w), _)) = outcome { end_match(host, hub, room_id, Some(w), None); return; }
                if let Some((_, true)) = outcome { end_match(host, hub, room_id, None, None); return; }
            }
            for uuid in to_kill_void {
                handle_player_death(host, hub, room_id, uuid, "minecraft:out_of_world");
                if hub.rooms.get(room_id).is_none_or(|r| r.phase != GamePhase::Running) { return; }
            }
            for (uuid, bp) in to_respawn {
                if hub.rooms.get(room_id).is_none_or(|r| r.phase != GamePhase::Running) { return; }
                let Some(p) = host.player(uuid) else {
                    if let Some(r) = hub.rooms.get_mut(room_id) { r.players.remove(&uuid); }
                    hub.player_room.remove(&uuid);
                    continue;
                };
                let sp_opt = hub.rooms.get(room_id).and_then(|r| r.map_config.team(bp.team)).map(|tc| tc.spawn_pos());
                let Some((pos, rot)) = sp_opt else {
                    if let Some(r) = hub.rooms.get_mut(room_id) {
                        if let Some(m) = r.players.get_mut(&uuid) { m.eliminated = true; }
                    }
                    continue;
                };
                let _ = p.entity().teleport_to_level(host, &dim, pos, Some(rot));
                let _ = p.set_game_mode(host, GameMode::Survival);
                give_spawn_kit(host, hub, room_id, p, &bp);
                let lang = resolve_lang(host, hub.lang_pref(uuid), uuid);
                let _ = p.title_times(host, 0, 25, 10);
                let _ = p.title(host, keys::bold(tr(lang, "已复活！", "RESPAWNED!"), "green"));
                let _ = p.subtitle(host, keys::colored(tr(lang, "继续战斗！", "Back in the fight!"), "gray"));
            }
            if hub.rooms.get(room_id).is_none_or(|r| r.phase != GamePhase::Running) { return; }

            if elapsed <= 40 && elapsed % 10 == 0 && eff_cfg.always_noon {
                let ps: Vec<u128> = hub
                    .rooms
                    .get(room_id)
                    .map(|r| r.players.keys().copied().collect())
                    .unwrap_or_default();
                for u in ps {
                    if let Some(p) = host.player(u) {
                        let _ = p.set_time(host, FIXED_DAY_TICKS, false);
                    }
                }
            }
            if do_xp {
                convert_currencies_to_xp(host, hub, room_id);
            }
            if do_trap_check {
                tick_blindness_traps(host, hub, room_id);
            }
            let langs: std::collections::HashMap<u128, Lang> = hub
                .rooms
                .get(room_id)
                .map(|r| r.active_recalls.keys().map(|&u| (u, resolve_lang(host, hub.lang_pref(u), u))).collect())
                .unwrap_or_default();
            if let Some(r) = hub.rooms.get_mut(room_id) {
                tick_bridge_eggs(host, r);
                tick_rescue_blocks(host, r);
                tick_active_recalls(host, r, &eff_cfg, now, &langs);
            }
            if do_heal {
                let players: Vec<(u128, TeamColor)> = hub
                    .rooms
                    .get(room_id)
                    .map(|r| r.players.iter().filter_map(|(&u, bp)| (!bp.eliminated && bp.respawn_ticks == 0).then_some((u, bp.team))).collect())
                    .unwrap_or_default();
                for (u, team) in players {
                    let Some(p) = host.player(u) else { continue };
                    let (up, near) = {
                        let Some(r) = hub.rooms.get(room_id) else { break };
                        let up = r.team_state(team).upgrades;
                        let near = if up.heal_pool {
                            p.entity().position(host).is_some_and(|pos| {
                                r.map_config.team(team).is_some_and(|tc| tc.is_near_base(pos, r.map_config.island_heal_radius))
                            })
                        } else { false };
                        (up, near)
                    };
                    if let Some(lv) = host.living(p.entity()) {
                        if up.haste > 0 {
                            if let Some(eff) = keys::make_effect("minecraft:haste", 80, (up.haste - 1) as i32, false) {
                                let _ = lv.add_effect(host, &eff);
                            }
                        }
                        if near {
                            if let Some(eff) = keys::make_effect("minecraft:regeneration", 80, 0, false) {
                                let _ = lv.add_effect(host, &eff);
                            }
                        }
                    }
                }
            }
        }
        GamePhase::Ending => {
            let (dim, safe_pos, void_y, uuids, reset_now) = {
                let r = hub.rooms.get_mut(room_id).unwrap();
                let res = if r.phase_ticks == 0 { true } else { r.phase_ticks -= 1; false };
                (r.level_id.clone(), r.map_config.wait_pos(), r.map_config.void_y, r.players.keys().copied().collect::<Vec<u128>>(), res)
            };
            for u in uuids {
                if let Some(p) = host.player(u) {
                    if p.dimension(host).map(|d| d.to_string()).as_deref() == Some(dim.as_str()) {
                        if let Some(pos) = p.entity().position(host) {
                            if pos[1] < void_y + 16.0 {
                                let _ = p.entity().teleport_to_level(host, &dim, safe_pos, Some([0.0, 0.0]));
                            }
                        }
                    }
                }
            }
            if reset_now {
                reset_to_waiting(host, hub, room_id);
            }
        }
    }
}

pub fn send_bedwars_sidebar(host: &mut dyn ServerHost, hub: &mut HubState, room_id: &str, player: PlayerRef) {
    let uuid = player.uuid();
    let lang = resolve_lang(host, hub.lang_pref(uuid), uuid);
    let global_cfg = hub.config.clone();
    let xp = host.player(uuid).and_then(|p| p.experience(host)).map(|e| e.level).unwrap_or(0);

    let (title, lines, sig) = {
        let Some(room) = hub.rooms.get(room_id) else { return };
        let eff_cfg = room.effective_rules(&global_cfg);
        let bp = room.players.get(&uuid);
        let secs = room.elapsed_ticks / 20;
        let clock = format!("{:02}:{:02}", secs / 60, secs % 60);
        let status_line = match room.phase {
            GamePhase::Waiting => format!("[{room_id}] {}", phase_label(lang, room.phase)),
            GamePhase::Countdown => format!("[{room_id}] {} {}s", phase_label(lang, room.phase), (room.phase_ticks + 19) / 20),
            GamePhase::Running => format!("[{room_id}] {clock}"),
            GamePhase::Ending => format!("[{room_id}] {}", phase_label(lang, room.phase)),
        };

        let mut sig_buf = format!("{:?}|{status_line}|{xp}", lang);
        let mut lines = vec![
            SidebarLine::new(keys::colored(status_line, "gray"), None),
            SidebarLine::new(keys::colored("──────────────", "dark_gray"), None),
        ];

        // Upcoming event countdown during Running, or ready-vote status during Waiting
        if room.phase == GamePhase::Waiting && eff_cfg.start_vote_require_all && room.players.len() > 1 {
            let r_cnt = room.ready_players.iter().filter(|u| room.players.contains_key(*u)).count();
            let t_cnt = room.players.len();
            let lbl = match lang {
                Lang::Zh => format!("准备就绪: {r_cnt}/{t_cnt}"),
                Lang::En => format!("Ready: {r_cnt}/{t_cnt}"),
            };
            sig_buf.push('|');
            sig_buf.push_str(&lbl);
            lines.push(SidebarLine::new(keys::colored(lbl, if r_cnt >= t_cnt { "green" } else { "yellow" }), None));
        }
        if room.phase == GamePhase::Running {
            let mut next_ev: Option<(u64, String, &'static str)> = None;
            let gen_cfg = room.active_gen_scaling(&eff_cfg);
            let cur_tier = gen_cfg.tier(room.elapsed_ticks);
            let max_tier = gen_cfg.max_tier();
            if cur_tier < max_tier && gen_cfg.step_ticks > 0 {
                let next_tick = gen_cfg
                    .start_ticks
                    .saturating_add((cur_tier as u64).saturating_mul(gen_cfg.step_ticks))
                    .min(gen_cfg.max_ticks);
                let rem = next_tick.saturating_sub(room.elapsed_ticks) / 20;
                let next_mult = 1.0 + ((cur_tier + 1) as f64) * gen_cfg.step_bonus;
                let lbl = match lang {
                    Lang::Zh => format!("增产 {next_mult:.1}x: {}:{:02}", rem / 60, rem % 60),
                    Lang::En => format!("Gen {next_mult:.1}x: {}:{:02}", rem / 60, rem % 60),
                };
                next_ev = Some((rem, lbl, "aqua"));
            }
            if eff_cfg.auto_bed_break_enabled && !room.auto_bed_broken {
                let target = (eff_cfg.auto_bed_break_minutes as u64) * 1200;
                let rem = target.saturating_sub(room.elapsed_ticks) / 20;
                if next_ev.as_ref().is_none_or(|(b, _, _)| rem < *b) {
                    let lbl = match lang {
                        Lang::Zh => format!("破床倒计时: {}:{:02}", rem / 60, rem % 60),
                        Lang::En => format!("Bed Break: {}:{:02}", rem / 60, rem % 60),
                    };
                    next_ev = Some((rem, lbl, "red"));
                }
            }
            if eff_cfg.draw_timeout_minutes > 0 {
                let target = (eff_cfg.draw_timeout_minutes as u64) * 1200;
                let rem = target.saturating_sub(room.elapsed_ticks) / 20;
                if next_ev.as_ref().is_none_or(|(b, _, _)| rem < *b) {
                    let lbl = match lang {
                        Lang::Zh => format!("强平倒计时: {}:{:02}", rem / 60, rem % 60),
                        Lang::En => format!("Draw In: {}:{:02}", rem / 60, rem % 60),
                    };
                    next_ev = Some((rem, lbl, "yellow"));
                }
            }
            if let Some((_, lbl, color)) = next_ev {
                sig_buf.push('|');
                sig_buf.push_str(&lbl);
                lines.push(SidebarLine::new(keys::colored(lbl, color), None));
            }
        }

        for team in room.map_config.enabled_teams() {
            let human_alive = room.players.values().filter(|p| p.team == team && !p.eliminated).count();
            let bot_alive = room.bots.iter().filter(|b| b.team == team && !b.eliminated).count();
            let alive_count = human_alive + bot_alive;
            let bed_alive = room.team_state(team).bed_alive;
            let mark = if bed_alive { "✓" } else if alive_count > 0 { "!" } else { "×" };
            let tag = if bp.is_some_and(|b| b.team == team) {
                tr(lang, " (你)", " (You)")
            } else if bot_alive > 0 && human_alive == 0 {
                " (AI)"
            } else if bot_alive > 0 {
                tr(lang, " (混)", " (Mix)")
            } else {
                ""
            };
            let row = format!("{mark} {} ({alive_count}){tag}", team_name(lang, team));
            sig_buf.push('|');
            sig_buf.push_str(&row);
            lines.push(SidebarLine::new(keys::colored(row, team.text_color()), None));
        }

        lines.push(SidebarLine::new(keys::colored("──────────────", "dark_gray"), None));
        if room.phase == GamePhase::Running {
            let tier = room.gen_base_tier(&global_cfg);
            if tier > 0 {
                let mult = room.gen_base_multiplier(&global_cfg);
                let gtxt = format!("{}: {mult:.2}x (T{tier})", tr(lang, "产量", "Gen"));
                sig_buf.push('|');
                sig_buf.push_str(&gtxt);
                lines.push(SidebarLine::new(keys::colored(gtxt, "gold"), None));
            }
            if eff_cfg.traps_enabled {
                if let Some(b) = bp {
                    let ti = b.team as usize;
                    let qn = room.trap_queues[ti].len();
                    let cd_rem = room.trap_last_trigger_tick[ti]
                        .map(|lt| ((eff_cfg.trap_cooldown_seconds as u64) * 20).saturating_sub(hub.tick.saturating_sub(lt)))
                        .unwrap_or(0);
                    let ttxt = if cd_rem > 0 {
                        let s = (cd_rem + 19) / 20;
                        format!("{}: {qn}/{} ({s}s CD)", tr(lang, "陷阱", "Trap"), eff_cfg.trap_max_queue)
                    } else {
                        format!("{}: {qn}/{}", tr(lang, "陷阱", "Trap"), eff_cfg.trap_max_queue)
                    };
                    sig_buf.push('|');
                    sig_buf.push_str(&ttxt);
                    lines.push(SidebarLine::new(keys::colored(ttxt, "light_purple"), None));
                }
            }
        }
        if let Some(b) = bp {
            let stxt = match lang {
                Lang::Zh => format!("XP:{xp} 杀:{} 终:{} 床:{}", b.kills, b.final_kills, b.beds_broken),
                Lang::En => format!("XP:{xp} K:{} F:{} B:{}", b.kills, b.final_kills, b.beds_broken),
            };
            sig_buf.push('|');
            sig_buf.push_str(&stxt);
            lines.push(SidebarLine::new(keys::colored(stxt, "green"), None));
        }
        lines.push(SidebarLine::new(keys::colored("/bw shop  /bw bug", "gray"), None));
        (tr(lang, "  起床战争 BEDWARS  ", "  BEDWARS  "), lines, fnv1a_hash(sig_buf.as_bytes()))
    };

    let should_send = hub
        .rooms
        .get(room_id)
        .is_some_and(|r| r.sidebar_sig_cache.get(&uuid) != Some(&sig));
    if !should_send {
        return;
    }
    if let Some(r) = hub.rooms.get_mut(room_id) {
        r.sidebar_sig_cache.insert(uuid, sig);
    }
    let sidebar = Sidebar::new(keys::bold(title, "red"), lines);
    let _ = player.set_sidebar(host, Some(sidebar));
}

/// Reuses the single `level_tick_post` entity snapshot to track active fireballs & resolve pending arrows!
pub fn resolve_pending_projectiles(
    host: &dyn ServerHost,
    room: &mut RoomState,
    ents: &[EntityRef],
    now: u64,
) {
    room.recent_fireball_blasts.retain(|(_, t)| now.saturating_sub(*t) <= 8);
    if room.pending_fireball_spawns.is_empty()
        && room.pending_arrow_spawns.is_empty()
        && room.active_fireballs.is_empty()
    {
        return;
    }
    let mut fb_found = Vec::new();
    let mut ar_found = Vec::new();
    let mut seen_active_fb = std::collections::HashSet::new();
    for &e in ents {
        let id = e.id();
        let pos = e.position(host).unwrap_or([0.0, 0.0, 0.0]);
        if let Some(entry) = room.active_fireballs.get_mut(&id) {
            entry.1 = pos;
            entry.2 = now;
            seen_active_fb.insert(id);
        }
        if room.pending_fireball_spawns.is_empty() && room.pending_arrow_spawns.is_empty() {
            continue;
        }
        let Some(tags) = e.tags(host) else { continue };
        if !room.pending_fireball_spawns.is_empty() {
            if let Some((ptag, owner, _)) = room
                .pending_fireball_spawns
                .iter()
                .find(|(t, _, _)| tags.iter().any(|x| x == t))
            {
                fb_found.push((ptag.clone(), id, *owner, pos));
                seen_active_fb.insert(id);
            }
        }
        if !room.pending_arrow_spawns.is_empty() {
            if let Some((ptag, owner, _)) = room
                .pending_arrow_spawns
                .iter()
                .find(|(t, _, _)| tags.iter().any(|x| x == t))
            {
                ar_found.push((ptag.clone(), id, *owner));
            }
        }
    }
    let vanished: Vec<u32> = room
        .active_fireballs
        .keys()
        .copied()
        .filter(|id| !seen_active_fb.contains(id))
        .collect();
    for vid in vanished {
        if let Some((_, last_pos, _)) = room.active_fireballs.remove(&vid) {
            room.recent_fireball_blasts.push((last_pos, now));
        }
    }
    for (ptag, id, owner, pos) in fb_found {
        room.projectile_owner.insert(id, (owner, now));
        room.active_fireballs.insert(id, (owner, pos, now));
        room.pending_fireball_spawns.retain(|(t, _, _)| t != &ptag);
    }
    for (ptag, id, owner) in ar_found {
        room.projectile_owner.insert(id, (owner, now));
        room.pending_arrow_spawns.retain(|(t, _, _)| t != &ptag);
    }
    room.pending_fireball_spawns.retain(|(_, _, t)| now.saturating_sub(*t) <= 40);
    room.pending_arrow_spawns.retain(|(_, _, t)| now.saturating_sub(*t) <= 40);
}

pub fn fire_fireball(host: &mut dyn ServerHost, hub: &mut HubState, room_id: &str, uuid: u128) {
    let (dim, eff_cd, now, last, valid) = {
        let global_cfg = &hub.config;
        let Some(room) = hub.rooms.get(room_id) else { return };
        let eff = room.effective_rules(global_cfg);
        let ok = room.phase == GamePhase::Running
            && hub.zones.get(&uuid) == Some(&PlayerZone::Bedwars)
            && room.players.get(&uuid).is_some_and(|bp| !bp.eliminated && bp.respawn_ticks == 0);
        (room.level_id.clone(), eff.fireball_cooldown_ticks, hub.tick, room.fireball_cooldown.get(&uuid).copied().unwrap_or(0), ok)
    };
    if !valid || now.saturating_sub(last) < eff_cd {
        return;
    }
    let Some(player) = host.player(uuid) else { return };
    let Some(eye) = player.entity().eye_position(host) else { return };
    let Some(dir) = player.entity().view_vector(host) else { return };
    if !eye.iter().all(|v| v.is_finite()) || !dir.iter().all(|v| v.is_finite()) {
        return;
    }
    let dlen = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
    if dlen < 1e-4 { return; }
    let nd = [dir[0] / dlen, dir[1] / dlen, dir[2] / dlen];
    let charge_slot = player.inventory_slots(host).and_then(|slots| {
        slots.into_iter().find(|(_, st)| st.item().id(host) == "minecraft:fire_charge")
    });
    let Some((slot, mut stack)) = charge_slot else { return };

    let mut spawn_dist = 0.25;
    if let Some(room) = hub.rooms.get(room_id) {
        for step in 1..=5 {
            let d = step as f64 * 0.24;
            let test = [(eye[0] + nd[0] * d).floor() as i32, (eye[1] + nd[1] * d).floor() as i32, (eye[2] + nd[2] * d).floor() as i32];
            if room.is_solid(test) { break; }
            spawn_dist = d;
        }
    }
    let pos = [eye[0] + nd[0] * spawn_dist, eye[1] + nd[1] * spawn_dist, eye[2] + nd[2] * spawn_dist];
    let vel = [nd[0] * 1.15, nd[1] * 1.15, nd[2] * 1.15];
    let seq = {
        let room = hub.rooms.get_mut(room_id).unwrap();
        let s = room.next_proj_seq;
        room.next_proj_seq = s.wrapping_add(1);
        s
    };
    let proj_tag = format!("bw_fb_{seq}");
    let owner_arr = keys::uuid_to_nbt_int_array(uuid);
    let cmd = format!(
        "execute in {dim} run summon minecraft:fireball {:.3} {:.3} {:.3} {{Owner:{owner_arr},Tags:[\"bw_fb\",\"{proj_tag}\"],Motion:[{:.3},{:.3},{:.3}],acceleration_power:0.1d,ExplosionPower:2b}}",
        pos[0], pos[1], pos[2], vel[0], vel[1], vel[2]
    );
    crate::clear_join_buffer(&dim);
    if !host.commands().run_command(&cmd) {
        let lang = resolve_lang(host, hub.lang_pref(uuid), uuid);
        let _ = player.tell(host, keys::colored(tr(lang, "烈焰弹发射失败，未消耗物品。", "Fireball failed; item kept."), "red"));
        return;
    }
    let c = stack.count();
    if c <= 1 {
        let _ = player.set_inventory_slot(host, slot, None);
    } else {
        let _ = stack.set_count(c - 1);
        let _ = player.set_inventory_slot(host, slot, Some(stack));
    }
    if let Some(room) = hub.rooms.get_mut(room_id) {
        room.fireball_cooldown.insert(uuid, now);
        if let Some(eid) = crate::take_last_join_id(&dim, "minecraft:fireball") {
            room.projectile_owner.insert(eid, (Attacker::Player(uuid), now));
            room.active_fireballs.insert(eid, (Attacker::Player(uuid), pos, now));
        } else {
            room.pending_fireball_spawns.push((proj_tag, Attacker::Player(uuid), now));
        }
    }
    let _ = player.play_sound(host, "minecraft:item.firecharge.use", SoundSource::Players, 0.9, 1.0);
}

pub fn convert_currencies_to_xp(host: &mut dyn ServerHost, hub: &HubState, room_id: &str) {
    let (dim, alive_uuids) = match hub.rooms.get(room_id) {
        Some(r) => (
            r.level_id.clone(),
            r.players
                .iter()
                .filter_map(|(&u, bp)| (!bp.eliminated && bp.respawn_ticks == 0).then_some(u))
                .collect::<Vec<u128>>(),
        ),
        None => return,
    };
    for uuid in alive_uuids {
        let Some(player) = host.player(uuid) else { continue };
        if player.dimension(host).map(|d| d.to_string()).as_deref() != Some(dim.as_str()) {
            continue;
        }
        let _ = player.set_food_level(host, 20);
        let _ = player.set_saturation(host, 0.0);
        let _ = player.set_exhaustion(host, 0.0);
        let Some(slots) = player.inventory_slots(host) else { continue };
        let mut gained = 0u32;
        let mut iron_n = 0u32;
        let mut gold_n = 0u32;
        let mut em_n = 0u32;
        let mut to_clear = Vec::new();
        for (slot, stack) in slots {
            match stack.item().id(host).as_str() {
                "minecraft:iron_ingot" => {
                    let c = stack.count();
                    iron_n = iron_n.saturating_add(c);
                    gained = gained.saturating_add(c.saturating_mul(XP_PER_IRON));
                    to_clear.push(slot);
                }
                "minecraft:gold_ingot" => {
                    let c = stack.count();
                    gold_n = gold_n.saturating_add(c);
                    gained = gained.saturating_add(c.saturating_mul(XP_PER_GOLD));
                    to_clear.push(slot);
                }
                "minecraft:emerald" => {
                    let c = stack.count();
                    em_n = em_n.saturating_add(c);
                    gained = gained.saturating_add(c.saturating_mul(XP_PER_EMERALD));
                    to_clear.push(slot);
                }
                _ => {}
            }
        }
        if gained > 0 {
            for slot in to_clear { let _ = player.set_inventory_slot(host, slot, None); }
            let _ = player.give_levels(host, gained.min(i32::MAX as u32) as i32);
            let _ = player.play_sound(host, "minecraft:entity.experience_orb.pickup", SoundSource::Players, 0.5, 1.25);
            let lang = resolve_lang(host, hub.lang_pref(uuid), uuid);
            let mut parts = Vec::new();
            if iron_n > 0 { parts.push(match lang { Lang::Zh => format!("{iron_n}铁"), Lang::En => format!("{iron_n} Iron") }); }
            if gold_n > 0 { parts.push(match lang { Lang::Zh => format!("{gold_n}金"), Lang::En => format!("{gold_n} Gold") }); }
            if em_n > 0 { parts.push(match lang { Lang::Zh => format!("{em_n}绿宝石"), Lang::En => format!("{em_n} Em") }); }
            let _ = player.action_bar(host, keys::bold(format!("+{gained} XP ({})", parts.join("+")), "green"));
        }
    }
}

pub fn spawn_bridge_egg_at(
    host: &mut dyn ServerHost,
    room: &mut RoomState,
    team: TeamColor,
    feet: [f64; 3],
    dir: [f64; 3],
) -> bool {
    if !feet.iter().all(|v| v.is_finite()) || !dir.iter().all(|v| v.is_finite()) {
        return false;
    }
    let dlen = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
    if dlen < 1e-4 { return false; }
    let nd = [dir[0] / dlen, dir[1] / dlen, dir[2] / dlen];
    let base_y = feet[1].floor();
    let player_cell = [feet[0].floor() as i32, base_y as i32, feet[2].floor() as i32];
    let head_cell = [player_cell[0], player_cell[1] + 1, player_cell[2]];
    let min_x = room.map_config.build_bounds.min[0] - 8;
    let max_x = room.map_config.build_bounds.max[0] + 8;
    let min_z = room.map_config.build_bounds.min[2] - 8;
    let max_z = room.map_config.build_bounds.max[2] + 8;
    let min_y = room.map_config.void_y as i32 + 1;
    let max_y = room.map_config.build_bounds.max[1].max(room.map_config.waiting_box.pos[1] - 2);
    if player_cell[0] < min_x || player_cell[0] > max_x || player_cell[2] < min_z || player_cell[2] > max_z || player_cell[1] < min_y || player_cell[1] > max_y {
        return false;
    }
    let dim = room.level_id.clone();
    let pos = [feet[0] + nd[0] * 0.5, base_y + 0.5, feet[2] + nd[2] * 0.5];
    let vel = [nd[0] * 1.15, (nd[1] * 0.75).clamp(-0.25, 0.35), nd[2] * 1.15];
    let start_bx = pos[0].floor() as i32;
    let start_by = base_y as i32;
    let start_bz = pos[2].floor() as i32;
    let start_side = if vel[0].abs() >= vel[2].abs() { [start_bx, start_by, start_bz + 1] } else { [start_bx + 1, start_by, start_bz] };
    let mut left_launch = false;
    if start_by >= min_y && start_by <= max_y && [start_bx, start_by, start_bz] != player_cell {
        room.building_world = true;
        for p in [[start_bx, start_by, start_bz], start_side] {
            if p != player_cell
                && p != head_cell
                && !is_protected_build_cell(room, p)
                && !room.solid_blocks.contains(&p)
                && !room.placed_blocks.contains(&p)
                && block_matches(host, &dim, p, "minecraft:air")
            {
                set_block(host, &dim, p, team.wool_block());
                room.mark_placed(p);
                left_launch = true;
            }
        }
        room.building_world = false;
    }
    room.bridge_eggs.push(BridgeEgg {
        team,
        pos,
        vel,
        age: 0,
        max_age: 28,
        left_launch,
        launcher_cell: player_cell,
    });
    if let Some(level) = find_level(host, &dim) {
        let _ = level.play_sound(host, "minecraft:entity.egg.throw", pos, SoundSource::Players, 0.9, 1.0);
    }
    true
}

pub fn fire_bridge_egg(host: &mut dyn ServerHost, hub: &mut HubState, room_id: &str, uuid: u128) {
    let now = hub.tick;
    let (team, ok) = {
        let Some(room) = hub.rooms.get(room_id) else { return };
        let last = room.egg_cooldown.get(&uuid).copied().unwrap_or(0);
        if room.phase != GamePhase::Running || now.saturating_sub(last) < 10 { return; }
        let Some(bp) = room.players.get(&uuid) else { return };
        (bp.team, !bp.eliminated && bp.respawn_ticks == 0)
    };
    if !ok { return; }
    let Some(player) = host.player(uuid) else { return };
    let Some(feet) = player.entity().position(host) else { return };
    let Some(dir) = player.entity().view_vector(host) else { return };
    let egg_slot = player.inventory_slots(host).and_then(|slots| {
        slots.into_iter().find(|(_, st)| {
            st.item().id(host) == "minecraft:egg" && keys::has_custom_tag(host, st, keys::TAG_BRIDGE_EGG)
        })
    });
    let Some((slot, mut stack)) = egg_slot else { return };
    let launched = hub.rooms.get_mut(room_id).is_some_and(|r| spawn_bridge_egg_at(host, r, team, feet, dir));
    let lang = resolve_lang(host, hub.lang_pref(uuid), uuid);
    if !launched {
        let _ = player.action_bar(host, keys::colored(tr(lang, "当前位置无法发射搭桥蛋！", "Cannot throw Bridge Egg here!"), "red"));
        return;
    }
    let c = stack.count();
    if c <= 1 { let _ = player.set_inventory_slot(host, slot, None); }
    else { let _ = stack.set_count(c - 1); let _ = player.set_inventory_slot(host, slot, Some(stack)); }
    if let Some(r) = hub.rooms.get_mut(room_id) { r.egg_cooldown.insert(uuid, now); }
    let _ = player.action_bar(host, keys::bold(tr(lang, "搭桥蛋发射！", "Bridge Egg launched!"), "aqua"));
}

pub fn tick_bridge_eggs(host: &mut dyn ServerHost, room: &mut RoomState) {
    if room.bridge_eggs.is_empty() { return; }
    let dim = room.level_id.clone();
    let mut eggs = std::mem::take(&mut room.bridge_eggs);
    let mut keep = Vec::new();
    let mut placed_sound: Option<[f64; 3]> = None;

    let min_x = room.map_config.build_bounds.min[0] - 8;
    let max_x = room.map_config.build_bounds.max[0] + 8;
    let min_z = room.map_config.build_bounds.min[2] - 8;
    let max_z = room.map_config.build_bounds.max[2] + 8;
    let min_y = room.map_config.void_y as i32 + 1;
    let max_y = room.map_config.build_bounds.max[1].max(room.map_config.waiting_box.pos[1] - 2);
    for mut egg in eggs.drain(..) {
        egg.age += 1;
        if egg.age > egg.max_age || !egg.vel.iter().all(|v| v.is_finite()) { continue; }
        let start = egg.pos;
        let end = [start[0] + egg.vel[0], start[1] + egg.vel[1], start[2] + egg.vel[2]];
        egg.vel[1] -= 0.008;

        let dx = end[0] - start[0];
        let dy = end[1] - start[1];
        let dz = end[2] - start[2];
        let seg_len = (dx * dx + dy * dy + dz * dz).sqrt();
        let steps = ((seg_len / 0.25).ceil() as usize).max(1);
        let mut hit_solid = false;
        let mut last_cell: Option<[i32; 3]> = None;
        let launcher_head = [egg.launcher_cell[0], egg.launcher_cell[1] + 1, egg.launcher_cell[2]];

        for s in 1..=steps {
            let t = s as f64 / steps as f64;
            let bx = (start[0] + dx * t).floor() as i32;
            let by = (start[1] + dy * t).floor() as i32;
            let bz = (start[2] + dz * t).floor() as i32;
            if by < min_y || by > max_y || bx < min_x || bx > max_x || bz < min_z || bz > max_z {
                hit_solid = true;
                break;
            }
            let center = [bx, by, bz];
            if last_cell == Some(center) { continue; }
            if center == egg.launcher_cell || center == launcher_head {
                last_cell = Some(center);
                continue;
            }
            if room.solid_blocks.contains(&center) && !room.placed_blocks.contains(&center) {
                hit_solid = true;
                break;
            }
            egg.left_launch = true;

            let side = if egg.vel[0].abs() >= egg.vel[2].abs() { [bx, by, bz + 1] } else { [bx + 1, by, bz] };
            let corner = last_cell.and_then(|prev| {
                if prev[0] != bx && prev[2] != bz { Some([prev[0], prev[1].min(by), bz]) } else { None }
            });
            let vlink = last_cell.and_then(|prev| {
                if (prev[1] - by).abs() >= 1 { Some([bx, prev[1], bz]) } else { None }
            });

            room.building_world = true;
            for p in [Some(center), Some(side), corner, vlink].into_iter().flatten() {
                if p != egg.launcher_cell
                    && p != launcher_head
                    && !is_protected_build_cell(room, p)
                    && !room.solid_blocks.contains(&p)
                    && !room.placed_blocks.contains(&p)
                    && block_matches(host, &dim, p, "minecraft:air")
                {
                    set_block(host, &dim, p, egg.team.wool_block());
                    room.mark_placed(p);
                    placed_sound = Some([bx as f64 + 0.5, by as f64 + 0.5, bz as f64 + 0.5]);
                }
            }
            room.building_world = false;
            last_cell = Some(center);
        }
        egg.pos = end;
        if !hit_solid { keep.push(egg); }
    }
    if let Some(sp) = placed_sound {
        if let Some(level) = find_level(host, &dim) {
            let _ = level.play_sound(host, "minecraft:block.wool.place", sp, SoundSource::Blocks, 0.5, 1.2);
        }
    }
    room.bridge_eggs = keep;
}

pub fn spawn_rescue_platform_at(
    host: &mut dyn ServerHost,
    room: &mut RoomState,
    team: TeamColor,
    pos: [f64; 3],
) -> (usize, i32) {
    let dim = room.level_id.clone();
    let cx = pos[0].floor() as i32;
    let min_ry = room.map_config.void_y as i32 + 1;
    let max_ry = room
        .map_config
        .build_bounds
        .max[1]
        .max(room.map_config.waiting_box.pos[1] - 2)
        .max(min_ry);
    let cy = ((pos[1] - 1.0).floor() as i32).clamp(min_ry, max_ry);
    let cz = pos[2].floor() as i32;
    let expire = room.elapsed_ticks + 160;
    let glass: &'static str = team.glass_block();
    let mut placed = 0usize;

    room.building_world = true;
    for dz in -2i32..=2 {
        for dx in -2i32..=2 {
            if dx.abs() == 2 && dz.abs() == 2 { continue; }
            let p = [cx + dx, cy, cz + dz];
            if is_protected_build_cell(room, p) { continue; }
            let blk: &'static str = if dx == 0 && dz == 0 { "minecraft:slime_block" } else { glass };
            if block_matches(host, &dim, p, "minecraft:air") {
                set_block(host, &dim, p, blk);
                room.mark_placed(p);
                if let Some(existing) = room.rescue_blocks.iter_mut().find(|(ep, _, _)| *ep == p) {
                    existing.1 = blk;
                    existing.2 = expire;
                } else {
                    room.rescue_blocks.push((p, blk, expire));
                }
                placed += 1;
            } else if let Some(existing) = room.rescue_blocks.iter_mut().find(|(ep, eb, _)| *ep == p && *eb == blk) {
                existing.2 = expire;
                placed += 1;
            }
        }
    }
    room.building_world = false;
    if placed > 0 {
        if let Some(level) = find_level(host, &dim) {
            let _ = level.play_sound(
                host,
                "minecraft:block.slime_block.place",
                [cx as f64 + 0.5, cy as f64 + 0.5, cz as f64 + 0.5],
                SoundSource::Players,
                0.9,
                1.0,
            );
        }
    }
    (placed, cy)
}

pub fn use_rescue_platform(host: &mut dyn ServerHost, hub: &mut HubState, room_id: &str, uuid: u128) {
    let now = hub.tick;
    let lang = resolve_lang(host, hub.lang_pref(uuid), uuid);
    let (dim, team, cd_ticks) = {
        let global_cfg = &hub.config;
        let Some(room) = hub.rooms.get(room_id) else { return };
        if room.phase != GamePhase::Running { return; }
        let eff = room.effective_rules(global_cfg);
        if let Some(&last) = room.rescue_cooldown.get(&uuid) {
            let elapsed = now.saturating_sub(last);
            if elapsed < eff.rescue_cooldown_ticks {
                let rem_s = (eff.rescue_cooldown_ticks - elapsed + 19) / 20;
                if let Some(p) = host.player(uuid) {
                    let _ = p.action_bar(
                        host,
                        keys::colored(
                            match lang {
                                Lang::Zh => format!("自救平台冷却中，还需 {rem_s} 秒！"),
                                Lang::En => format!("Rescue Platform on cooldown ({rem_s}s)!"),
                            },
                            "red",
                        ),
                    );
                }
                return;
            }
        }
        let Some(bp) = room.players.get(&uuid) else { return };
        if bp.eliminated || bp.respawn_ticks > 0 { return; }
        (room.level_id.clone(), bp.team, eff.rescue_cooldown_ticks)
    };
    let _ = cd_ticks;
    let Some(player) = host.player(uuid) else { return };
    let Some(pos) = player.entity().position(host) else { return };
    let rod_slot = player.inventory_slots(host).and_then(|slots| {
        slots.into_iter().find(|(_, st)| {
            st.item().id(host) == "minecraft:blaze_rod" && keys::has_custom_tag(host, st, keys::TAG_RESCUE_PLATFORM)
        })
    });
    let Some((slot, mut stack)) = rod_slot else { return };
    let vel_y = player.entity().velocity(host).map(|v| v[1]).unwrap_or(0.0);
    let (placed, cy) = match hub.rooms.get_mut(room_id) {
        Some(r) => spawn_rescue_platform_at(host, r, team, pos),
        None => return,
    };
    if placed == 0 {
        let _ = player.action_bar(host, keys::colored(tr(lang, "此处没有空间展开自救平台！", "No space for Rescue Platform!"), "red"));
        return;
    }
    let c = stack.count();
    if c <= 1 { let _ = player.set_inventory_slot(host, slot, None); }
    else { let _ = stack.set_count(c - 1); let _ = player.set_inventory_slot(host, slot, Some(stack)); }
    if let Some(r) = hub.rooms.get_mut(room_id) { r.rescue_cooldown.insert(uuid, now); }

    let falling = vel_y < -0.15 || pos[1] < cy as f64 + 0.6;
    if pos[1] < cy as f64 + 0.6 {
        let _ = player.entity().teleport_to_level(host, &dim, [pos[0], cy as f64 + 1.1, pos[2]], None);
    }
    let _ = player.entity().reset_fall_distance(host);
    let _ = player.set_velocity(host, [0.0, 0.08, 0.0]);
    if falling {
        if let Some(lv) = host.living(player.entity()) {
            if let Some(eff) = keys::make_effect("minecraft:resistance", 20, 1, false) {
                let _ = lv.add_effect(host, &eff);
            }
        }
    }
    let _ = player.action_bar(host, keys::bold(tr(lang, "自救平台已展开！（8 秒后消失）", "Rescue Platform deployed! (8s)"), "gold"));
}

pub fn tick_rescue_blocks(host: &mut dyn ServerHost, room: &mut RoomState) {
    if room.rescue_blocks.is_empty() { return; }
    let dim = room.level_id.clone();
    let now = room.elapsed_ticks;
    let mut keep = Vec::new();
    let mut expired = Vec::new();
    for (pos, expected_blk, exp) in room.rescue_blocks.drain(..) {
        if now >= exp { expired.push((pos, expected_blk)); } else { keep.push((pos, expected_blk, exp)); }
    }
    if !expired.is_empty() {
        let level = find_level(host, &dim);
        room.building_world = true;
        for (pos, expected_blk) in expired {
            let expected_key = keys::block_key(expected_blk);
            let still_same = level.and_then(|lvl| lvl.block(host, pos)).is_some_and(|bk| Some(bk) == expected_key);
            if still_same {
                room.unmark_placed(&pos);
                set_block(host, &dim, pos, "minecraft:air");
            }
        }
        room.building_world = false;
    }
    room.rescue_blocks = keep;
}

pub fn start_return_scroll(host: &mut dyn ServerHost, hub: &mut HubState, room_id: &str, uuid: u128) {
    let now = hub.tick;
    let lang = resolve_lang(host, hub.lang_pref(uuid), uuid);
    let eff = match hub.rooms.get(room_id) {
        Some(r) => r.effective_rules(&hub.config),
        None => return,
    };
    if !eff.return_scroll_enabled {
        if let Some(p) = host.player(uuid) {
            let _ = p.action_bar(host, keys::colored(tr(lang, "回城卷轴已被禁用！", "Return Scroll is disabled!"), "red"));
        }
        return;
    }
    let Some(player) = host.player(uuid) else { return };
    if let Some(room) = hub.rooms.get(room_id) {
        if room.phase != GamePhase::Running || !room.players.get(&uuid).is_some_and(|bp| !bp.eliminated && bp.respawn_ticks == 0) {
            return;
        }
        if room.active_recalls.contains_key(&uuid) {
            let _ = player.action_bar(host, keys::colored(tr(lang, "正在回城读条中，请勿移动！", "Already channeling recall!"), "yellow"));
            return;
        }
        if let Some(&last) = room.return_scroll_cooldown.get(&uuid) {
            let elapsed = now.saturating_sub(last);
            if elapsed < eff.return_scroll_cooldown_ticks {
                let rem_s = (eff.return_scroll_cooldown_ticks - elapsed + 19) / 20;
                let _ = player.action_bar(
                    host,
                    keys::colored(
                        match lang {
                            Lang::Zh => format!("回城卷轴冷却中，还需 {rem_s} 秒！"),
                            Lang::En => format!("Return Scroll on cooldown ({rem_s}s)!"),
                        },
                        "red",
                    ),
                );
                return;
            }
        }
    }
    let has_scroll = player.inventory_slots(host).is_some_and(|slots| {
        slots.into_iter().any(|(_, st)| {
            st.item().id(host) == "minecraft:paper" && keys::has_custom_tag(host, &st, keys::TAG_RETURN_SCROLL)
        })
    });
    if !has_scroll { return; }
    let Some(pos) = player.entity().position(host) else { return };
    let secs = (eff.return_scroll_channel_ticks + 19) / 20;
    if let Some(room) = hub.rooms.get_mut(room_id) {
        room.active_recalls.insert(uuid, (pos, eff.return_scroll_channel_ticks, false));
    }
    let _ = player.play_sound(host, "minecraft:block.note_block.harp", SoundSource::Players, 0.8, 1.0);
    let _ = player.action_bar(
        host,
        keys::bold(
            match lang {
                Lang::Zh => format!("回城读条中... {secs} 秒（原地勿动，爆炸/受伤打断）"),
                Lang::En => format!("Recalling... {secs}s (stand still; damage/blast cancels)"),
            },
            "aqua",
        ),
    );
}

pub fn tick_active_recalls(
    host: &mut dyn ServerHost,
    room: &mut RoomState,
    eff_cfg: &ServerConfig,
    now: u64,
    langs: &std::collections::HashMap<u128, Lang>,
) {
    if room.active_recalls.is_empty() { return; }
    let dim = room.level_id.clone();
    let entries: Vec<(u128, [f64; 3], u32, bool)> = room
        .active_recalls
        .iter()
        .map(|(&u, &(anchor, rem, intr))| (u, anchor, rem, intr))
        .collect();
    for (uuid, anchor, rem, interrupted) in entries {
        let Some(player) = host.player(uuid) else { room.active_recalls.remove(&uuid); continue };
        let Some(bp) = room.players.get(&uuid).cloned() else { room.active_recalls.remove(&uuid); continue };
        let lang = langs.get(&uuid).copied().unwrap_or(Lang::En);
        if room.phase != GamePhase::Running
            || bp.eliminated
            || bp.respawn_ticks > 0
            || player.dimension(host).map(|d| d.to_string()).as_deref() != Some(dim.as_str())
        {
            room.active_recalls.remove(&uuid);
            continue;
        }
        if interrupted {
            room.active_recalls.remove(&uuid);
            let _ = player.play_sound(host, "minecraft:block.note_block.bass", SoundSource::Players, 0.85, 0.65);
            let _ = player.action_bar(host, keys::bold(tr(lang, "回城被爆炸/伤害打断！（卷轴未消耗）", "Recall interrupted by blast/damage! (scroll kept)"), "red"));
            continue;
        }
        let Some(pos) = player.entity().position(host) else { room.active_recalls.remove(&uuid); continue };
        let dx = pos[0] - anchor[0];
        let dy = pos[1] - anchor[1];
        let dz = pos[2] - anchor[2];
        if dx * dx + dy * dy + dz * dz > 0.12 * 0.12 {
            room.active_recalls.remove(&uuid);
            let _ = player.play_sound(host, "minecraft:block.note_block.bass", SoundSource::Players, 0.85, 0.65);
            let _ = player.action_bar(host, keys::bold(tr(lang, "回城已因移动打断！（卷轴未消耗）", "Recall cancelled by movement! (scroll kept)"), "red"));
            continue;
        }
        if rem == 0 {
            room.active_recalls.remove(&uuid);
            let scroll_slot = player.inventory_slots(host).and_then(|slots| {
                slots.into_iter().find(|(_, st)| {
                    st.item().id(host) == "minecraft:paper" && keys::has_custom_tag(host, st, keys::TAG_RETURN_SCROLL)
                })
            });
            let Some((slot, mut stack)) = scroll_slot else {
                let _ = player.action_bar(host, keys::colored(tr(lang, "背包中已无回城卷轴。", "No Return Scroll in inventory."), "red"));
                continue;
            };
            let Some(tc) = room.map_config.team(bp.team) else { continue };
            let c = stack.count();
            if c <= 1 { let _ = player.set_inventory_slot(host, slot, None); }
            else { let _ = stack.set_count(c - 1); let _ = player.set_inventory_slot(host, slot, Some(stack)); }
            let (spawn, rot) = tc.spawn_pos();
            let _ = player.entity().teleport_to_level(host, &dim, spawn, Some(rot));
            let _ = player.entity().reset_fall_distance(host);
            let _ = player.set_velocity(host, [0.0, 0.0, 0.0]);
            let _ = player.play_sound(host, "minecraft:entity.enderman.teleport", SoundSource::Players, 0.9, 1.0);
            room.return_scroll_cooldown.insert(uuid, now);
            let cd_s = (eff_cfg.return_scroll_cooldown_ticks + 19) / 20;
            let _ = player.action_bar(
                host,
                keys::bold(
                    match lang {
                        Lang::Zh => format!("已传送回基地！（冷却 {cd_s} 秒）"),
                        Lang::En => format!("Teleported to base! ({cd_s}s CD)"),
                    },
                    "green",
                ),
            );
        } else {
            let next_rem = rem - 1;
            room.active_recalls.insert(uuid, (anchor, next_rem, false));
            if next_rem > 0 && next_rem % 20 == 0 {
                let secs = next_rem / 20;
                let pitch = 1.0 + (5u32.saturating_sub(secs)) as f32 * 0.08;
                let _ = player.play_sound(host, "minecraft:block.note_block.harp", SoundSource::Players, 0.5, pitch);
                let _ = player.action_bar(
                    host,
                    keys::bold(
                        match lang {
                            Lang::Zh => format!("回城读条中... {secs} 秒（请勿移动）"),
                            Lang::En => format!("Recalling... {secs}s (stand still)"),
                        },
                        "aqua",
                    ),
                );
            }
        }
    }
}

pub fn spawn_lit_tnt(host: &mut dyn ServerHost, room: &mut RoomState, pos: [i32; 3], attacker: Attacker, now: u64) {
    let dim = room.level_id.clone();
    room.unmark_placed(&pos);
    room.building_world = true;
    set_block(host, &dim, pos, "minecraft:air");
    room.building_world = false;
    let center = [pos[0] as f64 + 0.5, pos[1] as f64 + 0.2, pos[2] as f64 + 0.5];
    let owner_nbt = match attacker {
        Attacker::Player(uuid) => format!("owner:{},", keys::uuid_to_nbt_int_array(uuid)),
        Attacker::Bot(_) => String::new(),
    };
    let cmd = format!(
        "execute in {dim} run summon minecraft:tnt {:.2} {:.2} {:.2} {{{owner_nbt}fuse:45s}}",
        center[0], center[1], center[2]
    );
    let _ = host.commands().run_command(&cmd);
    room.active_tnt.push((center, attacker, now));
    if let Some(level) = find_level(host, &dim) {
        let _ = level.play_sound(
            host,
            "minecraft:entity.tnt.primed",
            [pos[0] as f64 + 0.5, pos[1] as f64 + 0.5, pos[2] as f64 + 0.5],
            SoundSource::Blocks,
            0.9,
            1.0,
        );
    }
}

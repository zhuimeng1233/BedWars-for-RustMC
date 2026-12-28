//! BedWars game loop: joining, teams, countdown, generators, combat, bed breaks, respawn, victory.
use crate::arena::{block_matches, build_full_arena, clear_waiting_box, fill, reset_arena, set_block};
use crate::hub::send_to_lobby;
use crate::keys;
use crate::model::{
    ARENA_LEVEL, ATTACKER_MEMORY_TICKS, BedwarsPlayer, BridgeEgg, COUNTDOWN_TICKS, END_TICKS,
    GamePhase, ModState, PlayerZone, RESPAWN_TICKS, TeamColor, TeamState, XP_PER_EMERALD,
    XP_PER_GOLD, XP_PER_IRON,
};
use crate::storage::{
    clear_player_completely, find_level, save_player_record, snapshot_and_clear_survival,
};
use mod_api::{
    GameMode, LevelRef, PlayerRef, ServerHost, Sidebar, SidebarLine, SoundSource,
};

#[allow(dead_code)]
fn is_bedwars_currency(id: &str) -> bool {
    matches!(
        id,
        "minecraft:iron_ingot" | "minecraft:gold_ingot" | "minecraft:diamond" | "minecraft:emerald"
    )
}

pub fn broadcast_arena(host: &mut dyn ServerHost, state: &ModState, msg: mod_api::Text) {
    for &uuid in state.players.keys() {
        if let Some(p) = host.player(uuid) {
            let _ = p.tell(host, msg.clone());
        }
    }
}

pub fn title_arena(
    host: &mut dyn ServerHost,
    state: &ModState,
    title: mod_api::Text,
    subtitle: mod_api::Text,
    fade_in: i32,
    stay: i32,
    fade_out: i32,
) {
    for &uuid in state.players.keys() {
        if let Some(p) = host.player(uuid) {
            let _ = p.title_times(host, fade_in, stay, fade_out);
            let _ = p.title(host, title.clone());
            let _ = p.subtitle(host, subtitle.clone());
        }
    }
}

pub fn sound_arena(host: &mut dyn ServerHost, state: &ModState, sound: &str, vol: f32, pitch: f32) {
    for &uuid in state.players.keys() {
        if let Some(p) = host.player(uuid) {
            let _ = p.play_sound(host, sound, SoundSource::Players, vol, pitch);
        }
    }
}

pub fn give_waiting_items(host: &mut dyn ServerHost, player: PlayerRef) {
    let team_item = keys::make_display_item(
        host,
        "minecraft:white_wool",
        1,
        keys::bold("选择队伍 | Select Team [右键/RC]", "yellow"),
        &[keys::colored("点击选择队伍 | Click to pick a team", "gray")],
    );
    let start_item = keys::make_display_item(
        host,
        "minecraft:nether_star",
        1,
        keys::bold("开始游戏 | Start Match [右键/RC]", "gold"),
        &[keys::colored("支持单人 + AI 对战 | Solo + AI supported!", "yellow")],
    );
    let back_item = keys::make_display_item(
        host,
        "minecraft:compass",
        1,
        keys::bold("返回大厅 | Back to Hub [右键/RC]", "white"),
        &[keys::colored("快捷指令 | Command: /hub", "gray")],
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
    let ench = if prot_level > 0 {
        vec![("minecraft:protection", prot_level)]
    } else {
        Vec::new()
    };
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
    let ench = if sharp_level > 0 {
        vec![("minecraft:sharpness", sharp_level)]
    } else {
        Vec::new()
    };
    keys::make_equipment(host, id, None, &ench)
}

/// Immediately re-applies team Sharpness & Protection enchantments to all living teammates'
/// swords and armor right after buying a Diamond Team Upgrade (and updates AI teammates too).
pub fn refresh_team_gear(host: &mut dyn ServerHost, state: &ModState, team: TeamColor) {
    let up = state.team_state(team).upgrades;
    let members: Vec<BedwarsPlayer> = state
        .players
        .values()
        .filter(|p| p.team == team && !p.eliminated && p.respawn_ticks == 0)
        .cloned()
        .collect();
    for bp in members {
        let Some(player) = host.player(bp.uuid) else {
            continue;
        };
        give_armor_set(host, player, team, bp.armor_tier, up.protection);
        if let Some(slots) = player.inventory_slots(host) {
            for (slot, stack) in slots {
                let id = stack.item().id(host);
                if id.ends_with("_sword") {
                    if let Some(new_sw) = make_sword_for_team(host, &id, up.sharpness) {
                        let _ = player.set_inventory_slot(host, slot, Some(new_sw));
                    }
                }
            }
        }
    }
    crate::ai::refresh_team_bot_gear(host, state, team);
}

pub fn give_tool_set(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    pick_tier: u8,
    axe_tier: u8,
    give_shears: bool,
    replace_existing: bool,
) {
    if replace_existing {
        if let Some(slots) = player.inventory_slots(host) {
            for (slot, stack) in slots {
                let id = stack.item().id(host);
                if pick_tier > 0 && id.ends_with("_pickaxe") {
                    let _ = player.set_inventory_slot(host, slot, None);
                }
                if axe_tier > 0 && id.ends_with("_axe") {
                    let _ = player.set_inventory_slot(host, slot, None);
                }
            }
        }
    }
    let pick = match pick_tier {
        1 => Some("minecraft:wooden_pickaxe"),
        2 => Some("minecraft:stone_pickaxe"),
        3 => Some("minecraft:iron_pickaxe"),
        4 => Some("minecraft:diamond_pickaxe"),
        _ => None,
    };
    if let Some(id) = pick {
        if let Some(st) = keys::make_equipment(host, id, None, &[]) {
            let _ = player.give_stack(host, st);
        }
    }
    let axe = match axe_tier {
        1 => Some("minecraft:wooden_axe"),
        2 => Some("minecraft:stone_axe"),
        3 => Some("minecraft:iron_axe"),
        4 => Some("minecraft:diamond_axe"),
        _ => None,
    };
    if let Some(id) = axe {
        if let Some(st) = keys::make_equipment(host, id, None, &[]) {
            let _ = player.give_stack(host, st);
        }
    }
    if give_shears {
        if let Some(st) = keys::make_equipment(host, "minecraft:shears", None, &[]) {
            let _ = player.give_stack(host, st);
        }
    }
}

pub fn give_spawn_kit(host: &mut dyn ServerHost, state: &ModState, player: PlayerRef, bp: &BedwarsPlayer) {
    clear_player_completely(host, player);
    let up = state.team_state(bp.team).upgrades;
    if let Some(sword) = make_sword_for_team(host, "minecraft:wooden_sword", up.sharpness) {
        let _ = player.set_inventory_slot(host, 0, Some(sword));
    }
    give_armor_set(host, player, bp.team, bp.armor_tier, up.protection);
    give_tool_set(host, player, bp.pickaxe_tier, bp.axe_tier, bp.has_shears, false);
    // Pin food at 20 with 0 saturation (full bar, infinite sprint, slow 4s/0.5-heart vanilla regen, no 0.5s fast saturation regen).
    let _ = player.set_food_level(host, 20);
    let _ = player.set_saturation(host, 0.0);
    let _ = player.set_exhaustion(host, 0.0);
}

pub fn is_op4(host: &dyn ServerHost, player: PlayerRef) -> bool {
    player.permission_level(host).unwrap_or(0) >= 4
}

pub fn join_bedwars_map(
    host: &mut dyn ServerHost,
    state: &mut ModState,
    player: PlayerRef,
    map_id: &str,
) {
    if state.active_map_id != map_id {
        if !is_op4(host, player) {
            let _ = player.tell(
                host,
                keys::colored(
                    "切换地图需要 OP 4 级权限！ | Requires OP level 4 to switch maps.",
                    "red",
                ),
            );
            return;
        }
        let other_playing = state.phase == GamePhase::Running
            && state.players.keys().any(|&u| u != player.uuid());
        if other_playing {
            let _ = player.tell(
                host,
                keys::colored(
                    "当前有其他玩家正在对局中，暂不可切换地图！ | Another match is currently running.",
                    "yellow",
                ),
            );
            return;
        }
        match crate::arena::switch_map(host, state, map_id) {
            Ok(msg) => {
                let _ = player.tell(host, keys::bold(msg, "gold"));
            }
            Err(err) => {
                let _ = player.tell(host, keys::colored(err, "red"));
                return;
            }
        }
    }
    join_bedwars(host, state, player);
}

pub fn join_bedwars(host: &mut dyn ServerHost, state: &mut ModState, player: PlayerRef) {
    if !state.arena_built {
        let _ = build_full_arena(host, state);
    }
    let uuid = player.uuid();
    let name = player.name(host).unwrap_or_else(|| format!("{uuid:032x}"));
    let prev = state.zones.get(&uuid).copied();
    if prev == Some(PlayerZone::Survival) {
        snapshot_and_clear_survival(host, state, player);
    } else {
        clear_player_completely(host, player);
    }

    let team = state.smallest_team();
    let is_running = matches!(state.phase, GamePhase::Running | GamePhase::Ending);
    let mut bp = BedwarsPlayer::new(uuid, name.clone(), team);
    if is_running {
        bp.eliminated = true;
    }
    state.players.insert(uuid, bp);
    state.zones.insert(uuid, PlayerZone::Bedwars);
    if let Some(rec) = state.player_records.get_mut(&uuid) {
        rec.last_zone = Some(PlayerZone::Bedwars);
    }
    save_player_record(host, state, uuid);

    if is_running {
        let _ = player.entity().teleport_to_level(host, ARENA_LEVEL, state.map_config.spectator_pos(), Some([0.0, 20.0]));
        let _ = player.set_game_mode(host, GameMode::Spectator);
        let _ = player.tell(
            host,
            keys::colored("当前对局正在进行中，已进入观战模式 | Match in progress, joined as spectator.", "yellow"),
        );
    } else if !state.arena_built {
        // Hold safely in Spectator during the ~1s map import; `finish_arena_setup` switches to Adventure + waiting box!
        let _ = player.entity().teleport_to_level(host, ARENA_LEVEL, state.map_config.wait_pos(), Some([0.0, 0.0]));
        let _ = player.set_game_mode(host, GameMode::Spectator);
        let _ = player.tell(
            host,
            keys::bold(
                format!(
                    "正在加载地图 {}，请稍候 1-2 秒... | Loading map {}...",
                    state.map_config.display_name, state.active_map_id
                ),
                "yellow",
            ),
        );
    } else {
        let _ = player.entity().teleport_to_level(host, ARENA_LEVEL, state.map_config.wait_pos(), Some([0.0, 0.0]));
        let _ = player.set_game_mode(host, GameMode::Adventure);
        give_waiting_items(host, player);
        let _ = player.tell(
            host,
            keys::bold(
                format!(
                    "已加入 {}（默认{}）！右键下界之星或输入 /bw start 开始 | Joined {} ({}), use /bw start!",
                    state.map_config.display_name,
                    team.display_zh(),
                    state.active_map_id,
                    team.display_en()
                ),
                team.text_color(),
            ),
        );
    }
    send_bedwars_sidebar(host, state, player);
}

pub fn set_team(host: &mut dyn ServerHost, state: &mut ModState, player: PlayerRef, team: TeamColor) {
    let uuid = player.uuid();
    if state.phase == GamePhase::Running {
        let _ = player.tell(host, keys::colored("对局已经开始，不能切换队伍！", "red"));
        return;
    }
    if state.map_config.team(team).is_none() {
        let _ = player.tell(host, keys::colored(format!("当前地图未启用 {}！", team.display_zh()), "red"));
        return;
    }
    if let Some(bp) = state.players.get_mut(&uuid) {
        bp.team = team;
        let _ = player.tell(host, keys::bold(format!("已加入 {}！", team.display_zh()), team.text_color()));
    }
}

pub fn try_start_match(host: &mut dyn ServerHost, state: &mut ModState, _starter: Option<u128>) {
    if state.phase != GamePhase::Waiting {
        return;
    }
    if state.players.is_empty() {
        return;
    }
    state.phase = GamePhase::Countdown;
    state.phase_ticks = COUNTDOWN_TICKS;
    let teams = state.active_teams();
    let has_bots = crate::ai::will_spawn_any_bot(state);
    state.solo_practice_mode = teams.len() <= 1 && !has_bots;
    let note = if state.solo_practice_mode {
        "单人自由练习模式 | Solo Practice（可随时 /bw end 结束，OP4 可开启 AI）"
    } else if !has_bots {
        "纯玩家对战已开启！ | Pure PvP match (no AI bots)!"
    } else if teams.len() <= 1 {
        "AI 敌人已就绪！摧毁敌方床并消灭全部 AI 即可获胜！"
    } else {
        "最后存活的队伍获胜！"
    };
    broadcast_arena(host, state, keys::bold(format!("起床战争即将开始！5 秒后传送。{note}"), "gold"));
    sound_arena(host, state, "minecraft:block.note_block.pling", 0.9, 1.0);
}

pub fn force_start_match(host: &mut dyn ServerHost, state: &mut ModState) {
    if state.players.is_empty() {
        return;
    }
    let teams = state.active_teams();
    let has_bots = crate::ai::will_spawn_any_bot(state);
    state.solo_practice_mode = teams.len() <= 1 && !has_bots;
    begin_running_match(host, state);
}

pub fn restart_match(host: &mut dyn ServerHost, state: &mut ModState) {
    reset_to_waiting(host, state);
    if !state.players.is_empty() {
        force_start_match(host, state);
    }
}

fn begin_running_match(host: &mut dyn ServerHost, state: &mut ModState) {
    let Some(level) = find_level(host, ARENA_LEVEL) else {
        return;
    };
    state.teams = [
        TeamState::new(TeamColor::Red),
        TeamState::new(TeamColor::Blue),
        TeamState::new(TeamColor::Green),
        TeamState::new(TeamColor::Yellow),
    ];
    state.elapsed_ticks = 0;
    state.diamond_timer = 0;
    state.emerald_timer = 0;
    state.last_gen_tier = 0;
    state.heal_pool_timer = 0;
    state.winner = None;
    state.last_attacker.clear();

    // Remove waiting glass box
    let _ = level;
    clear_waiting_box(host, state);

    // Prepare every BedWars player and teleport to their island
    let player_ids: Vec<u128> = state.players.keys().copied().collect();
    for uuid in player_ids {
        let Some(player) = host.player(uuid) else {
            continue;
        };
        let bp = match state.players.get_mut(&uuid) {
            Some(bp) => {
                bp.eliminated = false;
                bp.respawn_ticks = 0;
                bp.armor_tier = 0;
                bp.pickaxe_tier = 0;
                bp.axe_tier = 0;
                bp.has_shears = false;
                bp.kills = 0;
                bp.final_kills = 0;
                bp.beds_broken = 0;
                bp.clone()
            }
            None => continue,
        };
        let Some(tc) = state.map_config.team(bp.team) else {
            continue;
        };
        let (pos, rot) = tc.spawn_pos();
        let _ = player.entity().teleport_to_level(host, ARENA_LEVEL, pos, Some(rot));
        let _ = player.set_game_mode(host, GameMode::Survival);
        give_spawn_kit(host, state, player, &bp);
        let _ = player.title_times(host, 5, 45, 10);
        let _ = player.title(host, keys::bold("起床战争开始！", "gold"));
        let _ = player.subtitle(
            host,
            keys::colored(
                if state.solo_practice_mode {
                    format!("你是 {} · 自由练习（右键村民开商店 /bw shop）", bp.team.display_zh())
                } else {
                    format!("你是 {} · 保护自家床，摧毁敌方床！", bp.team.display_zh())
                },
                bp.team.text_color(),
            ),
        );
    }

    state.phase = GamePhase::Running;
    state.bot_timer = 0;
    crate::ai::spawn_match_bots(host, state);
    sound_arena(host, state, "minecraft:entity.ender_dragon.growl", 0.5, 1.2);
}

pub fn end_match(host: &mut dyn ServerHost, state: &mut ModState, winner: Option<TeamColor>) {
    state.winner = winner;
    state.phase = GamePhase::Ending;
    state.phase_ticks = END_TICKS;
    // Clear inventories and switch to Adventure immediately so nothing can be swapped or placed during the ending delay.
    let uuids: Vec<u128> = state.players.keys().copied().collect();
    for uuid in uuids {
        if let Some(p) = host.player(uuid) {
            clear_player_completely(host, p);
            let _ = p.set_game_mode(host, GameMode::Adventure);
        }
    }
    if let Some(w) = winner {
        title_arena(
            host,
            state,
            keys::bold(format!("{} 胜利！", w.display_zh()), w.text_color()),
            keys::colored("7 秒后自动重置场地并返回等待大厅", "gray"),
            10,
            80,
            20,
        );
        broadcast_arena(host, state, keys::bold(format!("=== {} 赢得本局起床战争！ ===", w.display_zh()), w.text_color()));
        for (uuid, bp) in &state.players {
            if bp.team == w {
                if let Some(rec) = state.player_records.get_mut(uuid) {
                    rec.bw_wins += 1;
                }
                save_player_record(host, state, *uuid);
            }
        }
        state.showcase_refresh_needed = true;
        sound_arena(host, state, "minecraft:ui.toast.challenge_complete", 0.9, 1.0);
    } else {
        title_arena(
            host,
            state,
            keys::bold("对局结束", "yellow"),
            keys::colored("正在重置起床战争场地...", "gray"),
            5,
            50,
            10,
        );
        broadcast_arena(host, state, keys::colored("对局已结束，7 秒后重置场地。", "yellow"));
    }
}

pub fn reset_to_waiting(host: &mut dyn ServerHost, state: &mut ModState) {
    reset_arena(host, state);
    state.phase = GamePhase::Waiting;
    state.phase_ticks = 0;
    state.elapsed_ticks = 0;
    state.last_gen_tier = 0;
    state.winner = None;
    state.solo_practice_mode = false;
    state.last_attacker.clear();
    state.teams = [
        TeamState::new(TeamColor::Red),
        TeamState::new(TeamColor::Blue),
        TeamState::new(TeamColor::Green),
        TeamState::new(TeamColor::Yellow),
    ];

    let uuids: Vec<u128> = state.players.keys().copied().collect();
    for uuid in uuids {
        if let Some(bp) = state.players.get_mut(&uuid) {
            bp.eliminated = false;
            bp.respawn_ticks = 0;
        }
        if let Some(p) = host.player(uuid) {
            clear_player_completely(host, p);
            let _ = p.entity().teleport_to_level(host, ARENA_LEVEL, state.map_config.wait_pos(), Some([0.0, 0.0]));
            let _ = p.set_game_mode(host, GameMode::Adventure);
            give_waiting_items(host, p);
            send_bedwars_sidebar(host, state, p);
        }
    }
}

pub fn leave_bedwars_to_hub(host: &mut dyn ServerHost, state: &mut ModState, player: PlayerRef) {
    send_to_lobby(host, state, player);
}

pub fn break_team_bed(
    host: &mut dyn ServerHost,
    state: &mut ModState,
    team: TeamColor,
    breaker_uuid: Option<u128>,
) {
    if !state.team_state(team).bed_alive {
        return;
    }
    state.team_state_mut(team).bed_alive = false;
    let Some(tc) = state.map_config.team(team) else {
        return;
    };
    let [foot, head] = tc.bed_blocks();
    let bed_id = team.bed_block();
    state.building_world = true;
    // Remove both bed halves atomically in ONE fill so vanilla never breaks the paired half into a dropped bed item!
    fill(
        host,
        ARENA_LEVEL,
        foot[0].min(head[0]),
        foot[1].min(head[1]),
        foot[2].min(head[2]),
        foot[0].max(head[0]),
        foot[1].max(head[1]),
        foot[2].max(head[2]),
        "minecraft:air",
    );
    state.building_world = false;
    // Belt-and-suspenders: remove any bed item entity right at the bed coordinates.
    let _ = host.commands().run_command(&format!(
        "execute in {ARENA_LEVEL} positioned {} {} {} run kill @e[type=minecraft:item,distance=..6,nbt={{Item:{{id:\"{bed_id}\"}}}}]",
        foot[0], foot[1], foot[2]
    ));

    let breaker_name = breaker_uuid
        .and_then(|u| state.players.get(&u).map(|p| p.name.clone()))
        .unwrap_or_else(|| "神秘力量".into());
    if let Some(u) = breaker_uuid {
        if let Some(bp) = state.players.get_mut(&u) {
            bp.beds_broken += 1;
        }
        if let Some(rec) = state.player_records.get_mut(&u) {
            rec.bw_beds += 1;
        }
        save_player_record(host, state, u);
    }

    broadcast_arena(
        host,
        state,
        keys::bold(
            format!("【床被摧毁】{} 的床被 {breaker_name} 挖掉了！", team.display_zh()),
            team.text_color(),
        ),
    );
    sound_arena(host, state, "minecraft:entity.ender_dragon.growl", 0.9, 0.9);
    for (uuid, bp) in &state.players {
        if bp.team == team {
            if let Some(p) = host.player(*uuid) {
                let _ = p.title_times(host, 5, 50, 10);
                let _ = p.title(host, keys::bold("床已被摧毁！", "red"));
                let _ = p.subtitle(host, keys::colored("你阵亡后将无法再复活！", "yellow"));
            }
        }
    }
}

pub fn handle_player_death(
    host: &mut dyn ServerHost,
    state: &mut ModState,
    victim_uuid: u128,
    reason: &str,
) {
    let Some(victim) = host.player(victim_uuid) else {
        return;
    };
    let Some(v_info) = state.players.get(&victim_uuid).cloned() else {
        return;
    };
    if v_info.eliminated || v_info.respawn_ticks > 0 {
        return;
    }

    // Resolve killer within attribution window
    let killer_uuid = state.last_attacker.remove(&victim_uuid).and_then(|(k, t)| {
        if state.tick.saturating_sub(t) <= ATTACKER_MEMORY_TICKS && k != victim_uuid {
            Some(k)
        } else {
            None
        }
    });

    // Transfer BedWars diamonds + XP levels to killer!
    let mut dropped_diamonds = Vec::new();
    if let Some(slots) = victim.inventory_slots(host) {
        for (_, stack) in slots {
            if stack.item().id(host) == "minecraft:diamond" {
                dropped_diamonds.push(stack);
            }
        }
    }
    let victim_xp = victim.experience(host).map(|e| e.level).unwrap_or(0).max(0);
    if let Some(k_uuid) = killer_uuid {
        if let Some(killer) = host.player(k_uuid) {
            for st in dropped_diamonds {
                let _ = killer.give_stack(host, st);
            }
            if victim_xp > 0 {
                let _ = killer.give_levels(host, victim_xp);
                let _ = killer.action_bar(host, keys::bold(format!("击杀奖励 +{victim_xp} 经验！"), "green"));
            }
        }
    }

    let bed_alive = state.team_state(v_info.team).bed_alive;
    let killer_name = killer_uuid
        .and_then(|u| state.players.get(&u).map(|p| p.name.clone()));

    if let Some(k_uuid) = killer_uuid {
        if let Some(kp) = state.players.get_mut(&k_uuid) {
            kp.kills += 1;
            if !bed_alive {
                kp.final_kills += 1;
            }
        }
        if let Some(rec) = state.player_records.get_mut(&k_uuid) {
            rec.bw_kills += 1;
        }
        save_player_record(host, state, k_uuid);
    }

    let msg = match (killer_name, bed_alive) {
        (Some(kn), true) => format!("{} {} 被 {kn} 击杀", v_info.team.display_zh(), v_info.name),
        (Some(kn), false) => format!("{} {} 被 {kn} 击杀 [终极击杀!]", v_info.team.display_zh(), v_info.name),
        (None, true) => format!("{} {} {reason}", v_info.team.display_zh(), v_info.name),
        (None, false) => format!("{} {} {reason} [终极击杀!]", v_info.team.display_zh(), v_info.name),
    };
    broadcast_arena(host, state, keys::colored(msg, if bed_alive { "gray" } else { "aqua" }));

    clear_player_completely(host, victim);
    let _ = victim.set_game_mode(host, GameMode::Spectator);
    let _ = victim.entity().teleport_to_level(host, ARENA_LEVEL, state.map_config.spectator_pos(), Some([0.0, 20.0]));

    if let Some(vp) = state.players.get_mut(&victim_uuid) {
        vp.downgrade_tools();
        if bed_alive {
            vp.respawn_ticks = RESPAWN_TICKS;
        } else {
            vp.eliminated = true;
            vp.respawn_ticks = 0;
        }
    }

    if !bed_alive {
        let _ = victim.title_times(host, 5, 60, 10);
        let _ = victim.title(host, keys::bold("你已被淘汰！", "red"));
        let _ = victim.subtitle(host, keys::colored("你已进入观战模式，可输入 /hub 回大厅", "gray"));
        if let Some(w) = state.check_winner() {
            end_match(host, state, Some(w));
        }
    }
}

fn spawn_resource_item(
    host: &mut dyn ServerHost,
    level: LevelRef,
    pos: [f64; 3],
    item_id: &str,
    cap: usize,
) {
    let min = [pos[0] - 2.5, pos[1] - 2.0, pos[2] - 2.5];
    let max = [pos[0] + 2.5, pos[1] + 2.0, pos[2] + 2.5];
    if let Some(ents) = level.entities_in(host, min, max) {
        let mut count = 0usize;
        for e in ents {
            if e.kind(host).map(|k| k.id(host)).as_deref() == Some("minecraft:item") {
                count += 1;
            }
        }
        if count >= cap {
            return;
        }
    }
    let cmd = format!(
        "execute in {ARENA_LEVEL} run summon minecraft:item {:.2} {:.2} {:.2} {{Item:{{id:\"{item_id}\",count:1}}}}",
        pos[0], pos[1], pos[2]
    );
    let _ = host.commands().run_command(&cmd);
}

pub fn tick_bedwars(host: &mut dyn ServerHost, state: &mut ModState) {
    match state.phase {
        GamePhase::Waiting => {
            // Rescue anyone falling out of the waiting box.
            let wait_pos = state.map_config.wait_pos();
            let uuids: Vec<u128> = state.players.keys().copied().collect();
            for u in uuids {
                if let Some(p) = host.player(u) {
                    if let Some(pos) = p.entity().position(host) {
                        if pos[1] < wait_pos[1] - 14.0 {
                            let _ = p.entity().teleport_to(host, wait_pos, Some([0.0, 0.0]));
                        }
                    }
                }
            }
        }
        GamePhase::Countdown => {
            if state.phase_ticks == 0 {
                begin_running_match(host, state);
                return;
            }
            if state.phase_ticks % 20 == 0 {
                let secs = state.phase_ticks / 20;
                title_arena(
                    host,
                    state,
                    keys::bold(format!("{secs}"), if secs <= 2 { "red" } else { "yellow" }),
                    keys::colored("起床战争即将开始", "white"),
                    0,
                    22,
                    3,
                );
                sound_arena(host, state, "minecraft:block.note_block.pling", 0.8, 1.0 + (5 - secs) as f32 * 0.1);
            }
            state.phase_ticks -= 1;
        }
        GamePhase::Running => {
            state.elapsed_ticks += 1;

            // Announce time-based base generator escalation milestones (default 10m / 15m / 20m).
            let gen_tier = state.gen_base_tier();
            if gen_tier > state.last_gen_tier {
                state.last_gen_tier = gen_tier;
                let mult = state.gen_base_multiplier();
                let max_t = state.active_gen_scaling().max_tier();
                let cap_note = if gen_tier >= max_t { "（已达上限）" } else { "" };
                broadcast_arena(
                    host,
                    state,
                    keys::bold(
                        format!("【资源产量升级 {gen_tier}/{max_t}】全图基础产量提升至 {mult:.2}x{cap_note}（与钻石熔炉升级相乘！）"),
                        "gold",
                    ),
                );
                title_arena(
                    host,
                    state,
                    keys::bold(format!("基础产量 {mult:.2}x"), "gold"),
                    keys::colored(format!("时间增产阶梯 {gen_tier}/{max_t}{cap_note}"), "yellow"),
                    5,
                    50,
                    10,
                );
                sound_arena(host, state, "minecraft:block.note_block.chime", 0.9, 1.2);
            }

            // Tick player respawn timers & void check & permanent buffs
            let mut to_kill_void = Vec::new();
            let mut to_respawn = Vec::new();
            for (&uuid, bp) in state.players.iter_mut() {
                if bp.eliminated {
                    continue;
                }
                if bp.respawn_ticks > 0 {
                    bp.respawn_ticks -= 1;
                    if bp.respawn_ticks == 0 {
                        to_respawn.push((uuid, bp.clone()));
                    } else if bp.respawn_ticks % 20 == 0 {
                        let secs = bp.respawn_ticks / 20;
                        if let Some(p) = host.player(uuid) {
                            let _ = p.title_times(host, 0, 22, 2);
                            let _ = p.title(host, keys::bold("你已阵亡", "red"));
                            let _ = p.subtitle(host, keys::colored(format!("{secs} 秒后复活..."), "yellow"));
                        }
                    }
                    continue;
                }
                if let Some(p) = host.player(uuid) {
                    if let Some(pos) = p.entity().position(host) {
                        if pos[1] < state.map_config.void_y {
                            to_kill_void.push(uuid);
                        }
                    }
                }
            }
            for uuid in to_kill_void {
                handle_player_death(host, state, uuid, "掉入了虚空");
            }
            for (uuid, bp) in to_respawn {
                if let Some(p) = host.player(uuid) {
                    let Some(tc) = state.map_config.team(bp.team) else {
                        continue;
                    };
                    let (pos, rot) = tc.spawn_pos();
                    let _ = p.entity().teleport_to_level(host, ARENA_LEVEL, pos, Some(rot));
                    let _ = p.set_game_mode(host, GameMode::Survival);
                    give_spawn_kit(host, state, p, &bp);
                    let _ = p.title_times(host, 0, 25, 10);
                    let _ = p.title(host, keys::bold("已复活！", "green"));
                    let _ = p.subtitle(host, keys::colored("继续战斗！", "gray"));
                }
            }

            // Resource generators
            if let Some(level) = find_level(host, ARENA_LEVEL) {
                let enabled_teams = state.map_config.enabled_teams();
                for team in enabled_teams {
                    let Some(tc) = state.map_config.team(team) else {
                        continue;
                    };
                    let gp = tc.iron_gen;
                    let gpos = tc.gold_gen;
                    let base_mult = state.gen_base_multiplier();
                    let forge = state.team_state(team).upgrades.forge;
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
                    let iron_interval = ((base_iron / base_mult).round() as u32).max(4);
                    let gold_interval = ((base_gold / base_mult).round() as u32).max(12);
                    let forge_em_interval = ((600.0 / base_mult).round() as u32).max(60);
                    let iron_pos = [gp[0] as f64 + 0.5, gp[1] as f64 + 0.6, gp[2] as f64 + 0.5];
                    let gold_pos = [gpos[0] as f64 + 0.5, gpos[1] as f64 + 0.6, gpos[2] as f64 + 0.5];

                    let (spawn_iron, spawn_gold, spawn_em) = {
                        let ts = state.team_state_mut(team);
                        ts.iron_timer += 1;
                        ts.gold_timer += 1;
                        let si = if ts.iron_timer >= iron_interval {
                            ts.iron_timer = 0;
                            true
                        } else {
                            false
                        };
                        let sg = if ts.gold_timer >= gold_interval {
                            ts.gold_timer = 0;
                            true
                        } else {
                            false
                        };
                        let se = if forge >= 3 {
                            ts.emerald_timer += 1;
                            if ts.emerald_timer >= forge_em_interval {
                                ts.emerald_timer = 0;
                                true
                            } else {
                                false
                            }
                        } else {
                            false
                        };
                        (si, sg, se)
                    };
                    if spawn_iron {
                        spawn_resource_item(host, level, iron_pos, "minecraft:iron_ingot", 24);
                    }
                    if spawn_gold {
                        spawn_resource_item(host, level, gold_pos, "minecraft:gold_ingot", 8);
                    }
                    if spawn_em {
                        spawn_resource_item(host, level, gold_pos, "minecraft:emerald", 3);
                    }
                }

                // Diamond islands
                state.diamond_timer += 1;
                if state.diamond_timer >= state.diamond_interval_ticks() {
                    state.diamond_timer = 0;
                    let islands = state.map_config.diamond_islands.clone();
                    for [dx, dy, dz] in islands {
                        spawn_resource_item(
                            host,
                            level,
                            [dx as f64 + 0.5, dy as f64 + 0.6, dz as f64 + 0.5],
                            "minecraft:diamond",
                            4,
                        );
                    }
                }

                // Center emerald generators
                state.emerald_timer += 1;
                if state.emerald_timer >= state.emerald_interval_ticks() {
                    state.emerald_timer = 0;
                    let ems = state.map_config.emerald_gens.clone();
                    for [ex, ey, ez] in ems {
                        spawn_resource_item(
                            host,
                            level,
                            [ex as f64 + 0.5, ey as f64 + 0.6, ez as f64 + 0.5],
                            "minecraft:emerald",
                            4,
                        );
                    }
                }
            }

            // Auto-convert picked-up iron/gold/emerald into XP levels (keep Diamonds!)
            // and pin food at 20 with 0 saturation (full bar, infinite sprint, gentle 4s/0.5-heart natural regen only).
            state.xp_timer += 1;
            if state.xp_timer >= 5 {
                state.xp_timer = 0;
                convert_currencies_to_xp(host, state);
                for (&uuid, bp) in &state.players {
                    if bp.eliminated || bp.respawn_ticks > 0 {
                        continue;
                    }
                    if let Some(p) = host.player(uuid) {
                        let _ = p.set_food_level(host, 20);
                        let _ = p.set_saturation(host, 0.0);
                        let _ = p.set_exhaustion(host, 0.0);
                    }
                }
            }

            // Advance active Bridge Eggs (2-wide team wool trail!).
            tick_bridge_eggs(host, state);

            // Auto-expire temporary Rescue Platform blocks after 8 seconds.
            tick_rescue_blocks(host, state);

            // Tick BedWars Steve AI bots every 6 ticks (0.3s) with smooth 3D A* waypoints!
            state.bot_timer += 1;
            if state.bot_timer >= 6 {
                state.bot_timer = 0;
                crate::ai::tick_bots(host, state);
            }

            // Heal pool & Haste upgrades (refresh every 2s)
            state.heal_pool_timer += 1;
            if state.heal_pool_timer >= 40 {
                state.heal_pool_timer = 0;
                let players: Vec<BedwarsPlayer> = state.players.values().cloned().collect();
                for bp in players {
                    if bp.eliminated || bp.respawn_ticks > 0 {
                        continue;
                    }
                    let Some(p) = host.player(bp.uuid) else {
                        continue;
                    };
                    let up = state.team_state(bp.team).upgrades;
                    if let Some(lv) = host.living(p.entity()) {
                        if up.haste > 0 {
                            if let Some(eff) = keys::make_effect("minecraft:haste", 80, (up.haste - 1) as i32, false) {
                                let _ = lv.add_effect(host, &eff);
                            }
                        }
                        if up.heal_pool {
                            if let Some(pos) = p.entity().position(host) {
                                let near = state
                                    .map_config
                                    .team(bp.team)
                                    .is_some_and(|tc| tc.is_near_base(pos, state.map_config.island_heal_radius));
                                if near {
                                    if let Some(eff) = keys::make_effect("minecraft:regeneration", 80, 0, false) {
                                        let _ = lv.add_effect(host, &eff);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        GamePhase::Ending => {
            if state.phase_ticks == 0 {
                reset_to_waiting(host, state);
            } else {
                state.phase_ticks -= 1;
            }
        }
    }
}

pub fn send_bedwars_sidebar(host: &mut dyn ServerHost, state: &ModState, player: PlayerRef) {
    let bp = state.players.get(&player.uuid());
    let secs = state.elapsed_ticks / 20;
    let clock = format!("{:02}:{:02}", secs / 60, secs % 60);
    let mut lines = vec![
        SidebarLine::new(
            keys::colored(
                match state.phase {
                    GamePhase::Waiting => "状态: 等待开局".into(),
                    GamePhase::Countdown => format!("倒计时: {}s", (state.phase_ticks + 19) / 20),
                    GamePhase::Running => format!("时间: {clock}"),
                    GamePhase::Ending => "状态: 结算中".into(),
                },
                "gray",
            ),
            None,
        ),
        SidebarLine::new(keys::colored("──────────────", "dark_gray"), None),
    ];

    for team in state.map_config.enabled_teams() {
        let human_alive = state.players.values().filter(|p| p.team == team && !p.eliminated).count();
        let bot_alive = state.bots.iter().filter(|b| b.team == team && !b.eliminated).count();
        let alive_count = human_alive + bot_alive;
        let bed_alive = state.team_state(team).bed_alive;
        let mark = if bed_alive {
            "✓"
        } else if alive_count > 0 {
            "!"
        } else {
            "×"
        };
        let tag = if bp.is_some_and(|b| b.team == team) {
            " (你)"
        } else if bot_alive > 0 {
            " (AI)"
        } else {
            ""
        };
        lines.push(SidebarLine::new(
            keys::colored(format!("{mark} {} ({alive_count}){tag}", team.display_zh()), team.text_color()),
            None,
        ));
    }

    lines.push(SidebarLine::new(keys::colored("──────────────", "dark_gray"), None));
    if state.phase == GamePhase::Running && state.gen_base_tier() > 0 {
        let mult = state.gen_base_multiplier();
        lines.push(SidebarLine::new(
            keys::colored(format!("产量速率: {mult:.2}x (T{})", state.gen_base_tier()), "gold"),
            None,
        ));
    }
    if let Some(b) = bp {
        let xp = host.player(player.uuid()).and_then(|p| p.experience(host)).map(|e| e.level).unwrap_or(0);
        lines.push(SidebarLine::new(
            keys::colored(format!("经验:{xp}  击杀:{} 挖床:{}", b.kills, b.beds_broken), "green"),
            None,
        ));
    }
    if state.solo_practice_mode && state.phase == GamePhase::Running {
        lines.push(SidebarLine::new(keys::colored("[自由练习 | Practice]", "gold"), None));
    }
    lines.push(SidebarLine::new(keys::colored("/bw shop  /hub", "gray"), None));

    let sidebar = Sidebar::new(keys::bold("  起床战争 BEDWARS  ", "red"), lines);
    let _ = player.set_sidebar(host, Some(sidebar));
}

pub fn fire_fireball(host: &mut dyn ServerHost, state: &mut ModState, uuid: u128) {
    let last = state.fireball_cooldown.get(&uuid).copied().unwrap_or(0);
    if state.tick.saturating_sub(last) < 12 {
        return;
    }
    let Some(player) = host.player(uuid) else {
        return;
    };
    let Some(eye) = player.entity().eye_position(host) else {
        return;
    };
    let Some(dir) = player.entity().view_vector(host) else {
        return;
    };
    // Consume 1 fire charge
    let mut consumed = false;
    if let Some(slots) = player.inventory_slots(host) {
        for (slot, mut stack) in slots {
            if stack.item().id(host) == "minecraft:fire_charge" {
                let c = stack.count();
                if c <= 1 {
                    let _ = player.set_inventory_slot(host, slot, None);
                } else {
                    let _ = stack.set_count(c - 1);
                    let _ = player.set_inventory_slot(host, slot, Some(stack));
                }
                consumed = true;
                break;
            }
        }
    }
    if !consumed {
        return;
    }
    state.fireball_cooldown.insert(uuid, state.tick);
    let pos = [eye[0] + dir[0] * 1.4, eye[1] + dir[1] * 1.4, eye[2] + dir[2] * 1.4];
    let vel = [dir[0] * 1.15, dir[1] * 1.15, dir[2] * 1.15];
    let cmd = format!(
        "execute in {ARENA_LEVEL} run summon minecraft:fireball {:.3} {:.3} {:.3} {{Motion:[{:.3},{:.3},{:.3}],power:[{:.3},{:.3},{:.3}],ExplosionPower:2b}}",
        pos[0], pos[1], pos[2], vel[0], vel[1], vel[2], dir[0] * 0.12, dir[1] * 0.12, dir[2] * 0.12
    );
    let _ = host.commands().run_command(&cmd);
    let _ = player.play_sound(host, "minecraft:item.firecharge.use", SoundSource::Players, 0.9, 1.0);
}

pub fn convert_currencies_to_xp(host: &mut dyn ServerHost, state: &ModState) {
    for (&uuid, bp) in &state.players {
        if bp.eliminated || bp.respawn_ticks > 0 {
            continue;
        }
        let Some(player) = host.player(uuid) else {
            continue;
        };
        let Some(slots) = player.inventory_slots(host) else {
            continue;
        };
        let mut gained = 0u32;
        let mut iron_n = 0u32;
        let mut gold_n = 0u32;
        let mut em_n = 0u32;
        let mut to_clear = Vec::new();
        for (slot, stack) in slots {
            match stack.item().id(host).as_str() {
                "minecraft:iron_ingot" => {
                    let c = stack.count();
                    iron_n += c;
                    gained += c * XP_PER_IRON;
                    to_clear.push(slot);
                }
                "minecraft:gold_ingot" => {
                    let c = stack.count();
                    gold_n += c;
                    gained += c * XP_PER_GOLD;
                    to_clear.push(slot);
                }
                "minecraft:emerald" => {
                    let c = stack.count();
                    em_n += c;
                    gained += c * XP_PER_EMERALD;
                    to_clear.push(slot);
                }
                _ => {}
            }
        }
        if gained > 0 {
            for slot in to_clear {
                let _ = player.set_inventory_slot(host, slot, None);
            }
            let _ = player.give_levels(host, gained as i32);
            let _ = player.play_sound(
                host,
                "minecraft:entity.experience_orb.pickup",
                SoundSource::Players,
                0.5,
                1.25,
            );
            let mut parts = Vec::new();
            if iron_n > 0 {
                parts.push(format!("{iron_n}铁"));
            }
            if gold_n > 0 {
                parts.push(format!("{gold_n}金"));
            }
            if em_n > 0 {
                parts.push(format!("{em_n}绿宝石"));
            }
            let _ = player.action_bar(
                host,
                keys::bold(format!("+{gained} 经验 ({})", parts.join("+")), "green"),
            );
        }
    }
}

pub fn fire_bridge_egg(host: &mut dyn ServerHost, state: &mut ModState, uuid: u128) {
    let last = state.egg_cooldown.get(&uuid).copied().unwrap_or(0);
    if state.tick.saturating_sub(last) < 10 {
        return;
    }
    let Some(bp) = state.players.get(&uuid).cloned() else {
        return;
    };
    let Some(player) = host.player(uuid) else {
        return;
    };
    let Some(feet) = player.entity().position(host) else {
        return;
    };
    let Some(dir) = player.entity().view_vector(host) else {
        return;
    };
    // Consume 1 egg
    let mut consumed = false;
    if let Some(slots) = player.inventory_slots(host) {
        for (slot, mut stack) in slots {
            if stack.item().id(host) == "minecraft:egg" {
                let c = stack.count();
                if c <= 1 {
                    let _ = player.set_inventory_slot(host, slot, None);
                } else {
                    let _ = stack.set_count(c - 1);
                    let _ = player.set_inventory_slot(host, slot, Some(stack));
                }
                consumed = true;
                break;
            }
        }
    }
    if !consumed {
        return;
    }
    state.egg_cooldown.insert(uuid, state.tick);
    // Launch at the exact block level the player is standing in (feet[1].floor(), 1 block above the floor)
    // so standing back inside home base flies cleanly across the floor instead of colliding with it!
    let base_y = feet[1].floor();
    let player_cell = [feet[0].floor() as i32, base_y as i32, feet[2].floor() as i32];
    let pos = [feet[0] + dir[0] * 0.5, base_y + 0.5, feet[2] + dir[2] * 0.5];
    let vel = [dir[0] * 1.15, (dir[1] * 0.75).clamp(-0.25, 0.45), dir[2] * 1.15];
    let start_bx = pos[0].floor() as i32;
    let start_by = base_y as i32;
    let start_bz = pos[2].floor() as i32;
    let start_side = if vel[0].abs() >= vel[2].abs() {
        [start_bx, start_by, start_bz + 1]
    } else {
        [start_bx + 1, start_by, start_bz]
    };
    let min_y = state.map_config.void_y as i32 + 1;
    let mut left_launch = false;
    if start_by >= min_y && [start_bx, start_by, start_bz] != player_cell {
        state.building_world = true;
        for p in [[start_bx, start_by, start_bz], start_side] {
            if p != player_cell && !state.solid_blocks.contains(&p) && !state.placed_blocks.contains(&p) {
                if block_matches(host, ARENA_LEVEL, p, "minecraft:air") {
                    set_block(host, ARENA_LEVEL, p, bp.team.wool_block());
                    state.placed_blocks.insert(p);
                    left_launch = true;
                }
            }
        }
        state.building_world = false;
    }
    state.bridge_eggs.push(BridgeEgg {
        team: bp.team,
        pos,
        vel,
        age: 0,
        max_age: 28,
        left_launch,
    });
    let _ = player.play_sound(host, "minecraft:entity.egg.throw", SoundSource::Players, 0.9, 1.0);
    let _ = player.action_bar(host, keys::bold("搭桥蛋发射！", "aqua"));
}

pub fn tick_bridge_eggs(host: &mut dyn ServerHost, state: &mut ModState) {
    if state.bridge_eggs.is_empty() {
        return;
    }
    let mut eggs = std::mem::take(&mut state.bridge_eggs);
    let mut keep = Vec::new();
    let mut placed_sound: Option<[f64; 3]> = None;

    let min_x = state.map_config.build_bounds.min[0] - 8;
    let max_x = state.map_config.build_bounds.max[0] + 8;
    let min_z = state.map_config.build_bounds.min[2] - 8;
    let max_z = state.map_config.build_bounds.max[2] + 8;
    let min_y = state.map_config.void_y as i32 + 1;
    let max_y = state.map_config.waiting_box.pos[1] + 6;
    for mut egg in eggs.drain(..) {
        egg.age += 1;
        if egg.age > egg.max_age {
            continue;
        }
        let start = egg.pos;
        let end = [
            start[0] + egg.vel[0],
            start[1] + egg.vel[1],
            start[2] + egg.vel[2],
        ];
        egg.vel[1] -= 0.008;

        // Sub-step raymarch every 0.25 blocks so diagonal & angled bridges NEVER skip voxels!
        let dx = end[0] - start[0];
        let dy = end[1] - start[1];
        let dz = end[2] - start[2];
        let seg_len = (dx * dx + dy * dy + dz * dz).sqrt();
        let steps = ((seg_len / 0.25).ceil() as usize).max(1);
        let mut hit_solid = false;
        let mut last_cell: Option<[i32; 3]> = None;

        for s in 1..=steps {
            let t = s as f64 / steps as f64;
            let px = start[0] + dx * t;
            let py = start[1] + dy * t;
            let pz = start[2] + dz * t;
            let bx = px.floor() as i32;
            let by = py.floor() as i32;
            let bz = pz.floor() as i32;
            if by < min_y || by > max_y || bx < min_x || bx > max_x || bz < min_z || bz > max_z {
                hit_solid = true;
                break;
            }
            let center = [bx, by, bz];
            if last_cell == Some(center) {
                continue;
            }
            // Allow gliding cleanly over the player's own launch-floor island blocks before stopping on enemy terrain!
            if state.solid_blocks.contains(&center) && !state.placed_blocks.contains(&center) {
                if !egg.left_launch && egg.age <= 3 {
                    last_cell = Some(center);
                    continue;
                }
                hit_solid = true;
                break;
            }
            egg.left_launch = true;

            let side = if egg.vel[0].abs() >= egg.vel[2].abs() {
                [bx, by, bz + 1]
            } else {
                [bx + 1, by, bz]
            };
            // Connect diagonal horizontal transitions cleanly so players can sprint without falling between corners!
            let corner = last_cell.and_then(|prev| {
                if prev[0] != bx && prev[2] != bz {
                    Some([prev[0], prev[1].min(by), bz])
                } else {
                    None
                }
            });
            // Connect vertical 1-block changes cleanly so ascending/descending bridges stay continuous!
            let vlink = last_cell.and_then(|prev| {
                if (prev[1] - by).abs() >= 1 {
                    Some([bx, prev[1], bz])
                } else {
                    None
                }
            });

            state.building_world = true;
            for p in [Some(center), Some(side), corner, vlink].into_iter().flatten() {
                if !state.solid_blocks.contains(&p) && !state.placed_blocks.contains(&p) {
                    if block_matches(host, ARENA_LEVEL, p, "minecraft:air") {
                        set_block(host, ARENA_LEVEL, p, egg.team.wool_block());
                        state.placed_blocks.insert(p);
                        placed_sound = Some([bx as f64 + 0.5, by as f64 + 0.5, bz as f64 + 0.5]);
                    }
                }
            }
            state.building_world = false;
            last_cell = Some(center);
        }

        egg.pos = end;
        if !hit_solid {
            keep.push(egg);
        }
    }

    if let Some(sp) = placed_sound {
        if let Some(level) = find_level(host, ARENA_LEVEL) {
            let _ = level.play_sound(host, "minecraft:block.wool.place", sp, SoundSource::Blocks, 0.5, 1.2);
        }
    }
    state.bridge_eggs = keep;
}

pub fn use_rescue_platform(host: &mut dyn ServerHost, state: &mut ModState, uuid: u128) {
    let last = state.rescue_cooldown.get(&uuid).copied().unwrap_or(0);
    if state.tick.saturating_sub(last) < 15 {
        return;
    }
    let Some(bp) = state.players.get(&uuid).cloned() else {
        return;
    };
    let Some(player) = host.player(uuid) else {
        return;
    };
    let Some(pos) = player.entity().position(host) else {
        return;
    };
    let mut consumed = false;
    if let Some(slots) = player.inventory_slots(host) {
        for (slot, mut stack) in slots {
            if stack.item().id(host) == "minecraft:blaze_rod" {
                let c = stack.count();
                if c <= 1 {
                    let _ = player.set_inventory_slot(host, slot, None);
                } else {
                    let _ = stack.set_count(c - 1);
                    let _ = player.set_inventory_slot(host, slot, Some(stack));
                }
                consumed = true;
                break;
            }
        }
    }
    if !consumed {
        return;
    }
    state.rescue_cooldown.insert(uuid, state.tick);

    let cx = pos[0].floor() as i32;
    let min_ry = state.map_config.void_y as i32 + 1;
    let max_ry = state.map_config.build_bounds.max[1].max(state.map_config.waiting_box.pos[1] - 2);
    let cy = ((pos[1] - 1.0).floor() as i32).clamp(min_ry, max_ry);
    let cz = pos[2].floor() as i32;
    let expire = state.tick + 160; // 8 seconds
    let glass = bp.team.glass_block();

    state.building_world = true;
    for dz in -2i32..=2 {
        for dx in -2i32..=2 {
            if dx.abs() == 2 && dz.abs() == 2 {
                continue;
            }
            let p = [cx + dx, cy, cz + dz];
            if block_matches(host, ARENA_LEVEL, p, "minecraft:air") {
                let blk = if dx == 0 && dz == 0 {
                    "minecraft:slime_block"
                } else {
                    glass
                };
                set_block(host, ARENA_LEVEL, p, blk);
                state.placed_blocks.insert(p);
                state.rescue_blocks.push((p, expire));
            }
        }
    }
    state.building_world = false;

    // Arrest vertical fall cleanly and grant brief fall-damage resistance on landing.
    let _ = player.set_velocity(host, [0.0, 0.08, 0.0]);
    if let Some(lv) = host.living(player.entity()) {
        if let Some(eff) = keys::make_effect("minecraft:resistance", 30, 4, false) {
            let _ = lv.add_effect(host, &eff);
        }
    }
    let _ = player.play_sound(host, "minecraft:block.slime_block.place", SoundSource::Players, 0.9, 1.0);
    let _ = player.action_bar(host, keys::bold("自救平台已展开！（8 秒后消失）", "gold"));
}

pub fn tick_rescue_blocks(host: &mut dyn ServerHost, state: &mut ModState) {
    if state.rescue_blocks.is_empty() {
        return;
    }
    let now = state.tick;
    let mut keep = Vec::new();
    let mut expired = Vec::new();
    for (pos, exp) in state.rescue_blocks.drain(..) {
        if now >= exp {
            expired.push(pos);
        } else {
            keep.push((pos, exp));
        }
    }
    if !expired.is_empty() {
        state.building_world = true;
        for pos in expired {
            if state.placed_blocks.remove(&pos) {
                set_block(host, ARENA_LEVEL, pos, "minecraft:air");
            }
        }
        state.building_world = false;
    }
    state.rescue_blocks = keep;
}

pub fn spawn_lit_tnt(host: &mut dyn ServerHost, pos: [i32; 3]) {
    set_block(host, ARENA_LEVEL, pos, "minecraft:air");
    let cmd = format!(
        "execute in {ARENA_LEVEL} run summon minecraft:tnt {:.2} {:.2} {:.2} {{fuse:45s}}",
        pos[0] as f64 + 0.5,
        pos[1] as f64 + 0.2,
        pos[2] as f64 + 0.5
    );
    let _ = host.commands().run_command(&cmd);
    if let Some(level) = find_level(host, ARENA_LEVEL) {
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

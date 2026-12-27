//! Persistent Lobby Hub (`horizon_bedwars:lobby`) and mode switching (`Survival <-> Lobby <-> BedWars`).
use crate::arena::{block_matches, clear_old_npcs, cmd_ok, fill, refresh_npc_ids, set_block, spawn_frozen_villager};
use crate::keys;
use crate::model::{
    GamePhase, HUB_ITEM_BEDWARS, HUB_ITEM_MENU, HUB_ITEM_SURVIVAL, LOBBY_LEVEL,
    LOBBY_NPC_BEDWARS, LOBBY_NPC_SURVIVAL, LOBBY_SPAWN, LOBBY_SPAWN_ROT, ModState, PlayerZone,
};
use crate::storage::{
    clear_player_completely, restore_survival, save_player_record, set_player_slot,
    snapshot_and_clear_survival,
};
use mod_api::{ConsoleLevel, GameMode, PlayerRef, ServerHost, Sidebar, SidebarLine};

pub fn build_lobby(host: &mut dyn ServerHost, state: &mut ModState) -> bool {
    cmd_ok(host, &format!("execute in {LOBBY_LEVEL} run forceload add -16 -16 16 16"));
    let _ = set_block(host, LOBBY_LEVEL, [0, 64, 0], "minecraft:sea_lantern");
    if !block_matches(host, LOBBY_LEVEL, [0, 64, 0], "minecraft:sea_lantern") {
        if state.tick <= 5 || state.tick % 20 == 0 {
            let _ = host.messages().console_log(
                "horizon_bedwars",
                ConsoleLevel::Warn,
                &format!("waiting for lobby chunks (tick {})", state.tick),
            );
        }
        return false;
    }

    state.building_world = true;
    fill(host, LOBBY_LEVEL, -13, 65, -13, 13, 71, 13, "minecraft:air");

    for z in -12i32..=12 {
        for x in -12i32..=12 {
            let r2 = x * x + z * z;
            if r2 > 148 {
                continue;
            }
            let floor = if x == 0 && z == 0 {
                "minecraft:sea_lantern"
            } else if z <= -7 && x.abs() <= 2 {
                "minecraft:red_concrete"
            } else if z >= 7 && x.abs() <= 2 {
                "minecraft:lime_concrete"
            } else if x >= 7 && z.abs() <= 2 {
                "minecraft:light_blue_concrete"
            } else if r2 >= 121 {
                "minecraft:quartz_pillar"
            } else if (x + z).rem_euclid(2) == 0 {
                "minecraft:quartz_block"
            } else {
                "minecraft:smooth_stone"
            };
            set_block(host, LOBBY_LEVEL, [x, 64, z], floor);
            if r2 <= 100 {
                set_block(host, LOBBY_LEVEL, [x, 63, z], "minecraft:stone_bricks");
            }
            if r2 <= 64 {
                set_block(host, LOBBY_LEVEL, [x, 62, z], "minecraft:stone");
            }
            if r2 >= 121 && r2 <= 148 && (x.abs() > 2 || z.abs() > 2) {
                if (x + z).rem_euclid(4) == 0 {
                    // Solid pillar directly under every lantern so it never pops off glass!
                    set_block(host, LOBBY_LEVEL, [x, 65, z], "minecraft:quartz_pillar");
                    set_block(host, LOBBY_LEVEL, [x, 66, z], "minecraft:lantern");
                } else {
                    set_block(host, LOBBY_LEVEL, [x, 65, z], "minecraft:glass");
                }
            }
        }
    }

    // North Gate (BedWars: z = -10)
    fill(host, LOBBY_LEVEL, -3, 65, -10, 3, 65, -10, "minecraft:red_terracotta");
    fill(host, LOBBY_LEVEL, -3, 69, -10, 3, 69, -10, "minecraft:red_concrete");
    fill(host, LOBBY_LEVEL, -3, 65, -10, -3, 69, -10, "minecraft:red_concrete");
    fill(host, LOBBY_LEVEL, 3, 65, -10, 3, 69, -10, "minecraft:red_concrete");
    fill(host, LOBBY_LEVEL, -2, 66, -10, 2, 68, -10, "minecraft:red_stained_glass");
    set_block(host, LOBBY_LEVEL, [0, 69, -10], "minecraft:sea_lantern");
    set_block(host, LOBBY_LEVEL, [0, 64, -8], "minecraft:gold_block");

    // South Gate (Survival: z = +10)
    fill(host, LOBBY_LEVEL, -3, 65, 10, 3, 65, 10, "minecraft:grass_block");
    fill(host, LOBBY_LEVEL, -3, 69, 10, 3, 69, 10, "minecraft:lime_concrete");
    fill(host, LOBBY_LEVEL, -3, 65, 10, -3, 69, 10, "minecraft:oak_log");
    fill(host, LOBBY_LEVEL, 3, 65, 10, 3, 69, 10, "minecraft:oak_log");
    fill(host, LOBBY_LEVEL, -2, 66, 10, 2, 68, 10, "minecraft:lime_stained_glass");
    set_block(host, LOBBY_LEVEL, [0, 69, 10], "minecraft:sea_lantern");
    set_block(host, LOBBY_LEVEL, [0, 64, 8], "minecraft:emerald_block");

    // Corner decorative quartz towers
    for &[cx, cz] in &[[-7, -7], [7, -7], [7, 7], [-7, 7]] {
        fill(host, LOBBY_LEVEL, cx, 65, cz, cx, 68, cz, "minecraft:quartz_pillar");
        set_block(host, LOBBY_LEVEL, [cx, 69, cz], "minecraft:sea_lantern");
    }

    // Team color accents on east side
    set_block(host, LOBBY_LEVEL, [8, 65, -2], "minecraft:red_wool");
    set_block(host, LOBBY_LEVEL, [8, 65, -1], "minecraft:blue_wool");
    set_block(host, LOBBY_LEVEL, [8, 65, 1], "minecraft:lime_wool");
    set_block(host, LOBBY_LEVEL, [8, 65, 2], "minecraft:yellow_wool");

    state.building_world = false;

    // Remove any stray dropped items (e.g. popped lanterns from earlier layout).
    let _ = host.commands().run_console_command(&format!(
        "execute in {LOBBY_LEVEL} positioned 0 64 0 run kill @e[type=minecraft:item,distance=..64]"
    ));

    clear_old_npcs(host, LOBBY_LEVEL, 120, &mut state.lobby_npcs);
    spawn_frozen_villager(
        host,
        LOBBY_LEVEL,
        LOBBY_NPC_BEDWARS,
        0.0,
        "bw_lobby_bedwars",
        "起床战争 BedWars [右键]",
        "red",
    );
    spawn_frozen_villager(
        host,
        LOBBY_LEVEL,
        LOBBY_NPC_SURVIVAL,
        180.0,
        "bw_lobby_survival",
        "正常生存 Survival [右键]",
        "green",
    );
    refresh_npc_ids(host, LOBBY_LEVEL, &mut state.lobby_npcs);

    cmd_ok(host, &format!("execute in {LOBBY_LEVEL} run time set noon"));
    state.lobby_built = true;
    let _ = host.messages().console_log(
        "horizon_bedwars",
        ConsoleLevel::Info,
        &format!("built lobby dimension '{LOBBY_LEVEL}' ({} NPCs)", state.lobby_npcs.len()),
    );
    true
}

pub fn give_lobby_items(host: &mut dyn ServerHost, player: PlayerRef) {
    let menu = keys::make_display_item(
        host,
        "minecraft:compass",
        1,
        keys::bold("大厅菜单 | Hub Menu [右键/RC]", "gold"),
        &[keys::colored("选择生存 / 4队床战 / 2队床战 | Survival / 4-Team / 2-Team", "gray")],
    );
    let bw = keys::make_display_item(
        host,
        "minecraft:red_bed",
        1,
        keys::bold("进入起床战争 | BedWars [右键/RC]", "red"),
        &[keys::colored("快捷指令 | Cmd: /bedwars or /bw", "gray")],
    );
    let sv = keys::make_display_item(
        host,
        "minecraft:grass_block",
        1,
        keys::bold("进入正常生存 | Survival [右键/RC]", "green"),
        &[keys::colored("进度独立保存 | Separate saved state (/survival)", "gray")],
    );
    set_player_slot(host, player, HUB_ITEM_MENU as u32, menu);
    set_player_slot(host, player, HUB_ITEM_BEDWARS as u32, bw);
    set_player_slot(host, player, HUB_ITEM_SURVIVAL as u32, sv);
}

pub fn send_lobby_sidebar(host: &mut dyn ServerHost, state: &ModState, player: PlayerRef) {
    let total = host.players().server_players().len();
    let in_sv = state.count_in_zone(PlayerZone::Survival);
    let in_bw = state.count_in_zone(PlayerZone::Bedwars);
    let bw_status = match state.phase {
        GamePhase::Waiting => "等待 | Waiting",
        GamePhase::Countdown => "倒计时 | Starting",
        GamePhase::Running => "进行中 | In Game",
        GamePhase::Ending => "结算中 | Ending",
    };
    let sidebar = Sidebar::new(
        keys::bold("  大厅 HUB  ", "gold"),
        vec![
            SidebarLine::new(keys::colored("──────────────", "dark_gray"), None),
            SidebarLine::new(keys::colored(format!("在线 Online: {total}"), "white"), None),
            SidebarLine::new(keys::colored(format!("生存 Survival: {in_sv}"), "green"), None),
            SidebarLine::new(keys::colored(format!("床战 BedWars: {in_bw}"), "red"), None),
            SidebarLine::new(keys::colored(format!("状态 Status: {bw_status}"), "yellow"), None),
            SidebarLine::new(keys::colored("──────────────", "dark_gray"), None),
            SidebarLine::new(keys::colored("/survival | /bedwars", "gray"), None),
            SidebarLine::new(keys::colored("/bw maps  | /hub", "gray"), None),
        ],
    );
    let _ = player.set_sidebar(host, Some(sidebar));
}

/// Transfers any player cleanly into `horizon_bedwars:lobby`, saving Survival state if leaving Survival.
pub fn send_to_lobby(host: &mut dyn ServerHost, state: &mut ModState, player: PlayerRef) {
    let uuid = player.uuid();
    let prev = state.zones.get(&uuid).copied();

    if prev == Some(PlayerZone::Survival) {
        snapshot_and_clear_survival(host, state, player);
    } else {
        if prev == Some(PlayerZone::Bedwars) {
            state.players.remove(&uuid);
            state.last_attacker.remove(&uuid);
        }
        clear_player_completely(host, player);
    }

    let _ = player
        .entity()
        .teleport_to_level(host, LOBBY_LEVEL, LOBBY_SPAWN, Some(LOBBY_SPAWN_ROT));
    let _ = player.set_game_mode(host, GameMode::Adventure);
    give_lobby_items(host, player);
    state.zones.insert(uuid, PlayerZone::Lobby);
    if let Some(rec) = state.player_records.get_mut(&uuid) {
        rec.last_zone = Some(PlayerZone::Lobby);
    }
    save_player_record(host, state, uuid);
    send_lobby_sidebar(host, state, player);
    let _ = player.play_sound(
        host,
        "minecraft:entity.enderman.teleport",
        mod_api::SoundSource::Players,
        0.7,
        1.2,
    );
    let _ = player.tell(
        host,
        keys::bold("欢迎回到大厅！右键指南针选择模式 | Welcome to Hub! Right-click the compass to pick a mode.", "gold"),
    );
}

/// Transfers a player into Survival mode, restoring their saved Survival state cleanly.
pub fn send_to_survival(host: &mut dyn ServerHost, state: &mut ModState, player: PlayerRef) {
    let uuid = player.uuid();
    if state.zones.get(&uuid) == Some(&PlayerZone::Survival) {
        let _ = player.tell(host, keys::colored("你已经在正常生存世界了~", "green"));
        return;
    }
    if state.zones.get(&uuid) == Some(&PlayerZone::Bedwars) {
        state.players.remove(&uuid);
        state.last_attacker.remove(&uuid);
    }
    restore_survival(host, state, player);
    let _ = player.play_sound(
        host,
        "minecraft:entity.player.levelup",
        mod_api::SoundSource::Players,
        0.7,
        1.3,
    );
    let _ = player.tell(
        host,
        keys::bold("已进入正常生存！输入 /hub 返回大厅 | Entered Survival (auto-saved). Use /hub to return.", "green"),
    );
}

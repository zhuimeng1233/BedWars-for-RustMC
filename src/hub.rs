//! Configurable Lobby Hub (`horizon_bedwars:lobby`), Player Showcase & Leaderboards,
//! NPC drift auto-recovery, and mode switching (`Survival <-> Lobby <-> BedWars`).
use crate::arena::{
    block_matches, clear_old_npcs, cmd_ok, refresh_npc_ids, set_block, spawn_frozen_villager,
};
use crate::keys;
use crate::model::{
    ARENA_LEVEL, DEFAULT_HUB_ID, GamePhase, HUB_ITEM_BEDWARS, HUB_ITEM_MENU, HUB_ITEM_SURVIVAL,
    HubConfig, LOBBY_LEVEL, ModState, PlayerZone,
};
use crate::storage::{
    clear_player_completely, load_all_player_records, restore_survival, save_player_record,
    set_player_slot, snapshot_and_clear_survival,
};
use mod_api::{ConfigEntryKind, ConfigPath, ConsoleLevel, GameMode, PlayerRef, ServerHost, Sidebar, SidebarLine};

const ACTIVE_HUB_FILE: &str = "active_hub.txt";
const HUB_FILLS_PER_TICK: usize = 300;
pub const BUILTIN_HUBS: &[&str] = &[DEFAULT_HUB_ID];

fn hub_marker_name(hub_id: &str) -> String {
    format!("hub_{hub_id}.done")
}

pub fn load_active_hub_id(host: &dyn ServerHost) -> String {
    if let Ok(path) = ConfigPath::new(ACTIVE_HUB_FILE) {
        if let Ok(bytes) = host.world_data_files().read(&path) {
            if let Ok(s) = String::from_utf8(bytes) {
                let id = s.trim();
                if !id.is_empty() {
                    return id.to_string();
                }
            }
        }
    }
    DEFAULT_HUB_ID.to_string()
}

pub fn save_active_hub_id(host: &dyn ServerHost, hub_id: &str) {
    if let Ok(path) = ConfigPath::new(ACTIVE_HUB_FILE) {
        let _ = host.world_data_files().write(&path, format!("{hub_id}\n").as_bytes());
    }
}

pub fn list_available_hubs(host: &dyn ServerHost) -> Vec<String> {
    let mut ids: Vec<String> = BUILTIN_HUBS.iter().map(|s| (*s).to_string()).collect();
    if let Ok(folder) = ConfigPath::new("hubs") {
        let mut after: Option<String> = None;
        loop {
            let Ok(entries) = host.world_data_files().list(&folder, after.as_deref(), 128) else {
                break;
            };
            if entries.is_empty() {
                break;
            }
            for entry in &entries {
                if entry.stat.kind == ConfigEntryKind::Folder && !ids.contains(&entry.name) {
                    let cfg_path = format!("hubs/{}/config.json", entry.name);
                    if ConfigPath::new(&cfg_path)
                        .ok()
                        .and_then(|p| host.world_data_files().stat(&p).ok().flatten())
                        .is_some()
                    {
                        ids.push(entry.name.clone());
                    }
                }
            }
            after = entries.last().map(|e| e.name.clone());
            if entries.len() < 128 {
                break;
            }
        }
    }
    ids
}

pub fn load_hub_config_by_id(host: &dyn ServerHost, hub_id: &str) -> Option<HubConfig> {
    let custom_cfg = format!("hubs/{hub_id}/config.json");
    if let Ok(path) = ConfigPath::new(&custom_cfg) {
        if let Ok(bytes) = host.world_data_files().read(&path) {
            if let Ok(cfg) = serde_json::from_slice::<HubConfig>(&bytes) {
                return Some(cfg);
            }
        }
    }
    HubConfig::embedded(hub_id)
}

fn read_hub_rle(host: &dyn ServerHost, hub_id: &str) -> Option<String> {
    let custom_rle = format!("hubs/{hub_id}/hub.rle");
    if let Ok(path) = ConfigPath::new(&custom_rle) {
        if let Ok(bytes) = host.world_data_files().read(&path) {
            if let Ok(text) = String::from_utf8(bytes) {
                return Some(text);
            }
        }
    }
    if hub_id == DEFAULT_HUB_ID {
        Some(crate::builtin_hub::DEFAULT_HUB_RLE.to_string())
    } else {
        None
    }
}

pub fn clear_hub_marker(host: &dyn ServerHost, hub_id: &str) {
    if let Ok(path) = ConfigPath::new(&hub_marker_name(hub_id)) {
        let _ = host.world_data_files().delete(&path);
    }
}

fn has_hub_marker(host: &dyn ServerHost, hub_id: &str) -> bool {
    ConfigPath::new(&hub_marker_name(hub_id))
        .ok()
        .and_then(|p| host.world_data_files().read(&p).ok())
        .is_some()
}

fn write_hub_marker(host: &dyn ServerHost, hub_id: &str) {
    if let Ok(path) = ConfigPath::new(&hub_marker_name(hub_id)) {
        let _ = host.world_data_files().write(&path, format!("{hub_id}\n").as_bytes());
    }
}

pub fn switch_hub(host: &mut dyn ServerHost, state: &mut ModState, hub_id: &str) -> Result<String, String> {
    let Some(new_cfg) = load_hub_config_by_id(host, hub_id) else {
        let avail = list_available_hubs(host).join(", ");
        return Err(format!("找不到大厅 '{hub_id}'（可用: {avail}）"));
    };
    let old_bounds = state.hub_config.aligned_clear_bounds();
    clear_hub_marker(host, hub_id);
    state.hub_prev_clear_bounds = Some(old_bounds);
    state.active_hub_id = hub_id.to_string();
    state.hub_config = new_cfg.clone();
    state.hub_config_loaded = true;
    state.lobby_built = false;
    state.hub_import_active = false;
    state.hub_import_lines.clear();
    state.hub_import_cursor = 0;
    state.showcase_refresh_needed = true;
    save_active_hub_id(host, hub_id);

    // Move lobby players gently up into Spectator while importing so nobody drops into void.
    let (sp, rot) = new_cfg.spawn_pos();
    let lobby_uuids: Vec<u128> = state
        .zones
        .iter()
        .filter_map(|(&u, &z)| (z == PlayerZone::Lobby).then_some(u))
        .collect();
    for u in lobby_uuids {
        if let Some(p) = host.player(u) {
            let _ = p.set_game_mode(host, GameMode::Spectator);
            let _ = p.entity().teleport_to_level(host, LOBBY_LEVEL, [sp[0], sp[1] + 2.0, sp[2]], Some(rot));
        }
    }
    Ok(format!("正在切换大厅至 {} ({hub_id})...", new_cfg.display_name))
}

pub fn rebuild_lobby(host: &mut dyn ServerHost, state: &mut ModState) {
    let id = state.active_hub_id.clone();
    clear_hub_marker(host, &id);
    state.hub_prev_clear_bounds = Some(state.hub_config.aligned_clear_bounds());
    state.lobby_built = false;
    state.hub_import_active = false;
    state.hub_import_lines.clear();
    state.hub_import_cursor = 0;
    state.showcase_refresh_needed = true;
}

fn finish_lobby_setup(host: &mut dyn ServerHost, state: &mut ModState) {
    let radius = state.hub_config.entity_radius();
    // Remove any stray dropped items.
    let _ = host.commands().run_command(&format!(
        "execute in {LOBBY_LEVEL} positioned 0 64 0 run kill @e[type=minecraft:item,distance=..{radius}]"
    ));

    clear_old_npcs(host, LOBBY_LEVEL, radius, &mut state.lobby_npcs);
    let npcs = state.hub_config.npcs.clone();
    for npc in npcs {
        spawn_frozen_villager(host, LOBBY_LEVEL, npc.pos, npc.yaw, &npc.tag, &npc.label, &npc.color);
    }
    refresh_npc_ids(host, LOBBY_LEVEL, &mut state.lobby_npcs);
    refresh_showcase(host, state);

    cmd_ok(host, &format!("execute in {LOBBY_LEVEL} run time set noon"));
    state.lobby_built = true;

    // Return any players waiting during hub switch cleanly to spawn.
    let (sp, rot) = state.hub_config.spawn_pos();
    let lobby_uuids: Vec<u128> = state
        .zones
        .iter()
        .filter_map(|(&u, &z)| (z == PlayerZone::Lobby).then_some(u))
        .collect();
    for u in lobby_uuids {
        if let Some(p) = host.player(u) {
            let _ = p.entity().teleport_to_level(host, LOBBY_LEVEL, sp, Some(rot));
            let _ = p.set_game_mode(host, GameMode::Adventure);
            give_lobby_items(host, p);
        }
    }

    let _ = host.messages().console_log(
        "horizon_bedwars",
        ConsoleLevel::Info,
        &format!(
            "built lobby '{}' ({}) ({} NPCs, {} showcase slots)",
            state.hub_config.display_name,
            state.active_hub_id,
            state.hub_config.npcs.len(),
            state.hub_config.showcase_slots.len(),
        ),
    );
}

pub fn build_lobby(host: &mut dyn ServerHost, state: &mut ModState) -> bool {
    if !state.hub_config_loaded {
        let id = load_active_hub_id(host);
        if let Some(cfg) = load_hub_config_by_id(host, &id) {
            state.active_hub_id = id;
            state.hub_config = cfg;
        } else {
            state.active_hub_id = DEFAULT_HUB_ID.to_string();
            state.hub_config = HubConfig::default_hub();
        }
        state.hub_config_loaded = true;
    }

    let (mut cmin, mut cmax) = state.hub_config.aligned_clear_bounds();
    if let Some((pmin, pmax)) = state.hub_prev_clear_bounds {
        cmin = [cmin[0].min(pmin[0]), cmin[1].min(pmin[1]), cmin[2].min(pmin[2])];
        cmax = [cmax[0].max(pmax[0]), cmax[1].max(pmax[1]), cmax[2].max(pmax[2])];
    }
    cmd_ok(
        host,
        &format!("execute in {LOBBY_LEVEL} run forceload add {} {} {} {}", cmin[0], cmin[2], cmax[0], cmax[2]),
    );

    let (sp, _) = state.hub_config.spawn_pos();
    let probe = [sp[0].floor() as i32, (sp[1] - 1.0).floor() as i32, sp[2].floor() as i32];
    let _ = set_block(host, LOBBY_LEVEL, probe, "minecraft:sea_lantern");
    if !block_matches(host, LOBBY_LEVEL, probe, "minecraft:sea_lantern") {
        if state.tick <= 5 || state.tick % 20 == 0 {
            let _ = host.messages().console_log(
                "horizon_bedwars",
                ConsoleLevel::Warn,
                &format!("waiting for lobby chunks (tick {})", state.tick),
            );
        }
        return false;
    }

    // Fast path: already imported for this hub version (wait a few ticks so chunk entities finish loading).
    let marker_id = format!("{}_v2", state.active_hub_id);
    if has_hub_marker(host, &marker_id) && state.hub_prev_clear_bounds.is_none() {
        if state.tick < 10 {
            return false;
        }
        finish_lobby_setup(host, state);
        return true;
    }

    if !state.hub_import_active {
        let hub_id = state.active_hub_id.clone();
        let Some(text) = read_hub_rle(host, &hub_id) else {
            let _ = host.messages().console_log(
                "horizon_bedwars",
                ConsoleLevel::Error,
                &format!("missing hub RLE for '{hub_id}'"),
            );
            finish_lobby_setup(host, state);
            return true;
        };
        let mut lines = Vec::new();
        let mut y0 = cmin[1];
        while y0 <= cmax[1] {
            let y1 = (y0 + 29).min(cmax[1]);
            let mut z = cmin[2];
            while z <= cmax[2] {
                let z1 = (z + 31).min(cmax[2]);
                let mut x = cmin[0];
                while x <= cmax[0] {
                    let x1 = (x + 31).min(cmax[0]);
                    lines.push(format!("{x} {y0} {z} {x1} {y1} {z1} minecraft:air"));
                    x += 32;
                }
                z += 32;
            }
            y0 += 30;
        }
        lines.extend(
            text.lines()
                .filter(|l| !l.trim().is_empty())
                .map(str::to_string),
        );
        state.hub_import_lines = lines;
        state.hub_import_cursor = 0;
        state.hub_import_last_pct = 0;
        state.hub_import_active = true;
    }

    let total = state.hub_import_lines.len().max(1);
    let end = (state.hub_import_cursor + HUB_FILLS_PER_TICK).min(state.hub_import_lines.len());
    state.building_world = true;
    for i in state.hub_import_cursor..end {
        let cmd = format!("execute in {LOBBY_LEVEL} run fill {} replace", state.hub_import_lines[i]);
        let _ = host.commands().run_command(&cmd);
    }
    state.building_world = false;
    state.hub_import_cursor = end;

    let pct = ((end as u64 * 100) / total as u64) as u32;
    if pct / 50 > state.hub_import_last_pct / 50 || end == total {
        state.hub_import_last_pct = pct;
        let _ = host.messages().console_log(
            "horizon_bedwars",
            ConsoleLevel::Info,
            &format!("importing hub '{}': {pct}% ({end}/{total})", state.active_hub_id),
        );
    }

    if end >= state.hub_import_lines.len() {
        state.hub_import_lines.clear();
        state.hub_import_lines.shrink_to_fit();
        state.hub_import_active = false;
        state.hub_prev_clear_bounds = None;
        write_hub_marker(host, &marker_id);
        finish_lobby_setup(host, state);
        true
    } else {
        false
    }
}

fn snbt_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Refreshes the Lobby Player Showcase statues (`minecraft:mannequin`) and Top 5 floating leaderboards (`minecraft:text_display`).
pub fn refresh_showcase(host: &mut dyn ServerHost, state: &mut ModState) {
    state.showcase_refresh_needed = false;
    let radius = state.hub_config.entity_radius();
    let _ = host.commands().run_command(&format!(
        "execute in {LOBBY_LEVEL} positioned 0 65 0 run kill @e[tag=bw_showcase,distance=..{radius}]"
    ));

    if state.hub_config.showcase_slots.is_empty() {
        return;
    }

    let records = load_all_player_records(host, state);
    let slots = state.hub_config.showcase_slots.clone();
    for slot in slots {
        let mut ranked: Vec<(String, u32)> = records
            .iter()
            .filter_map(|r| {
                let val = match slot.stat.as_str() {
                    "wins" => r.bw_wins,
                    "kills" => r.bw_kills,
                    "beds" => r.bw_beds,
                    _ => 0,
                };
                (val > 0).then_some((r.name.clone(), val))
            })
            .collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        let unit = match slot.stat.as_str() {
            "wins" => "胜",
            "kills" => "杀",
            "beds" => "床",
            _ => "",
        };
        let (armor_chest, armor_legs, armor_boots, sword) = match slot.stat.as_str() {
            "wins" => (
                "minecraft:golden_chestplate",
                "minecraft:golden_leggings",
                "minecraft:golden_boots",
                "minecraft:golden_sword",
            ),
            "kills" => (
                "minecraft:diamond_chestplate",
                "minecraft:diamond_leggings",
                "minecraft:diamond_boots",
                "minecraft:diamond_sword",
            ),
            _ => (
                "minecraft:iron_chestplate",
                "minecraft:iron_leggings",
                "minecraft:iron_boots",
                "minecraft:iron_sword",
            ),
        };

        let champ_label = if let Some((name, val)) = ranked.first() {
            format!("#1 {} ({}{})", snbt_escape(name), val, unit)
        } else {
            "虚位以待 | Open".to_string()
        };
        let statue_cmd = format!(
            "execute in {LOBBY_LEVEL} run summon minecraft:mannequin {:.2} {:.2} {:.2} {{Invulnerable:1b,NoGravity:1b,immovable:1b,PersistenceRequired:1b,hide_description:1b,Rotation:[{:.1}f,0.0f],Tags:[\"bw_showcase\",\"bw_showcase_{}\"],CustomName:{{\"text\":\"{champ_label}\",\"color\":\"{}\",\"bold\":true}},CustomNameVisible:1b,drop_chances:{{mainhand:0.0f,chest:0.0f,legs:0.0f,feet:0.0f}},equipment:{{mainhand:{{id:\"{sword}\",count:1}},chest:{{id:\"{armor_chest}\",count:1}},legs:{{id:\"{armor_legs}\",count:1}},feet:{{id:\"{armor_boots}\",count:1}}}}}}",
            slot.pos[0], slot.pos[1], slot.pos[2], slot.yaw, slot.stat, slot.color
        );
        let _ = host.commands().run_command(&statue_cmd);

        // Floating Top 5 leaderboard via `minecraft:text_display`.
        let mut extra_lines = Vec::new();
        extra_lines.push(format!("{{\"text\":\"{}\\n\",\"color\":\"{}\",\"bold\":true}}", snbt_escape(&slot.title), slot.color));
        if ranked.is_empty() {
            extra_lines.push("{\"text\":\"暂无战绩 · Play a match!\",\"color\":\"gray\"}".to_string());
        } else {
            for (i, (name, val)) in ranked.iter().take(5).enumerate() {
                let rank_color = match i {
                    0 => "gold",
                    1 => "white",
                    2 => "yellow",
                    _ => "gray",
                };
                let nl = if i + 1 < ranked.len().min(5) { "\\n" } else { "" };
                extra_lines.push(format!(
                    "{{\"text\":\"#{}: {} - {}{}{nl}\",\"color\":\"{rank_color}\"}}",
                    i + 1,
                    snbt_escape(name),
                    val,
                    unit
                ));
            }
        }
        let text_comp = format!("{{\"text\":\"\",\"extra\":[{}]}}", extra_lines.join(","));
        let board_cmd = format!(
            "execute in {LOBBY_LEVEL} run summon minecraft:text_display {:.2} {:.2} {:.2} {{billboard:\"center\",background:1342177280,alignment:\"center\",line_width:200,Tags:[\"bw_showcase\",\"bw_showcase_board\"],text:{text_comp}}}",
            slot.board_pos[0], slot.board_pos[1], slot.board_pos[2]
        );
        let _ = host.commands().run_command(&board_cmd);
    }
}

/// Auto-recovers any Lobby or Arena NPC accidentally moved (e.g. by `/tp @e` without tag exclusion).
pub fn snap_drifted_npcs(host: &mut dyn ServerHost, state: &ModState) {
    let lrad = state.hub_config.entity_radius();
    for npc in &state.hub_config.npcs {
        let cmd = format!(
            "execute in {LOBBY_LEVEL} positioned {:.2} {:.2} {:.2} as @e[tag={},distance=1.5..{lrad},limit=1] run tp @s {:.2} {:.2} {:.2} {:.1} 0",
            npc.pos[0], npc.pos[1], npc.pos[2], npc.tag, npc.pos[0], npc.pos[1], npc.pos[2], npc.yaw
        );
        let _ = host.commands().run_command(&cmd);
    }
    let arad = state.map_config.entity_radius();
    for team in state.map_config.enabled_teams() {
        let Some(tc) = state.map_config.team(team) else {
            continue;
        };
        let (ip, iy) = tc.item_shop_pos();
        let (up, uy) = tc.upgrade_shop_pos();
        let t_id = team.id();
        let _ = host.commands().run_command(&format!(
            "execute in {ARENA_LEVEL} positioned {:.2} {:.2} {:.2} as @e[tag=bw_item_shop_{t_id},distance=1.5..{arad},limit=1] run tp @s {:.2} {:.2} {:.2} {:.1} 0",
            ip[0], ip[1], ip[2], ip[0], ip[1], ip[2], iy
        ));
        let _ = host.commands().run_command(&format!(
            "execute in {ARENA_LEVEL} positioned {:.2} {:.2} {:.2} as @e[tag=bw_upgrade_shop_{t_id},distance=1.5..{arad},limit=1] run tp @s {:.2} {:.2} {:.2} {:.1} 0",
            up[0], up[1], up[2], up[0], up[1], up[2], uy
        ));
    }
}

pub fn give_lobby_items(host: &mut dyn ServerHost, player: PlayerRef) {
    let menu = keys::make_display_item(
        host,
        "minecraft:compass",
        1,
        keys::bold("大厅菜单 | Hub Menu [右键/RC]", "gold"),
        &[keys::colored("选择游戏模式（生存 / 起床战争） | Select game mode", "gray")],
    );
    let bw = keys::make_display_item(
        host,
        "minecraft:red_bed",
        1,
        keys::bold("起床战争 | BedWars [右键选图]", "red"),
        &[keys::colored("打开地图选择菜单（4队 / 2队 / 自定义）", "gray")],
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
            SidebarLine::new(keys::colored("/hub help | /bw help", "gray"), None),
            SidebarLine::new(keys::colored("/survival | /bedwars", "gray"), None),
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

    let (sp, rot) = state.hub_config.spawn_pos();
    let _ = player
        .entity()
        .teleport_to_level(host, LOBBY_LEVEL, sp, Some(rot));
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
        keys::bold("欢迎回到大厅！右键指南针选游戏，或红床直达选图（/hub help）", "gold"),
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

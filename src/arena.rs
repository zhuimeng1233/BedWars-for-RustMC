//! Multi-map BedWars arena importer (embedded MIT maps + custom `maps/<id>/` overrides),
//! waiting box, 3D RLE solid collision cache, team wool sweep, reset, and shop NPCs.
use crate::model::{
    ARENA_LEVEL, DEFAULT_MAP_ID, MapConfig, ModState, NpcInfo, NpcKind, TeamColor,
};
use crate::storage::find_level;
use mod_api::{ConfigPath, ConsoleLevel, ServerHost};

const ACTIVE_MAP_FILE: &str = "active_map.txt";
const PLACED_FILE: &str = "placed_blocks.txt";
const FILLS_PER_TICK: usize = 450;

pub const BUILTIN_MAPS: &[&str] = &["autumn_garden_4x5", "twin_castle_2x4"];

/// Lists built-in maps plus any custom map folder found under `world/horizon-mod-data/horizon_bedwars/maps/<id>/`.
pub fn list_available_maps(host: &dyn ServerHost) -> Vec<String> {
    let mut ids: Vec<String> = BUILTIN_MAPS.iter().map(|s| (*s).to_string()).collect();
    if let Ok(folder) = ConfigPath::new("maps") {
        let mut after: Option<String> = None;
        loop {
            let Ok(entries) = host.world_data_files().list(&folder, after.as_deref(), 128) else {
                break;
            };
            if entries.is_empty() {
                break;
            }
            for entry in &entries {
                if entry.stat.kind == mod_api::ConfigEntryKind::Folder && !ids.contains(&entry.name) {
                    let cfg_path = format!("maps/{}/config.json", entry.name);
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

fn embedded_map_rle(map_id: &str) -> Option<&'static str> {
    match map_id {
        "autumn_garden_4x5" => Some(crate::builtin_maps::AUTUMN_GARDEN_RLE),
        "twin_castle_2x4" => Some(crate::builtin_maps::TWIN_CASTLE_RLE),
        _ => None,
    }
}

fn map_marker_name(map_id: &str) -> String {
    format!("map_{map_id}.done")
}

pub fn load_active_map_id(host: &dyn ServerHost) -> String {
    if let Ok(path) = ConfigPath::new(ACTIVE_MAP_FILE) {
        if let Ok(bytes) = host.world_data_files().read(&path) {
            if let Ok(s) = String::from_utf8(bytes) {
                let id = s.trim();
                if !id.is_empty() {
                    return id.to_string();
                }
            }
        }
    }
    DEFAULT_MAP_ID.to_string()
}

pub fn save_active_map_id(host: &dyn ServerHost, map_id: &str) {
    if let Ok(path) = ConfigPath::new(ACTIVE_MAP_FILE) {
        let _ = host.world_data_files().write(&path, format!("{map_id}\n").as_bytes());
    }
}

pub fn load_map_config_by_id(host: &dyn ServerHost, map_id: &str) -> Option<MapConfig> {
    let custom_cfg = format!("maps/{map_id}/config.json");
    if let Ok(path) = ConfigPath::new(&custom_cfg) {
        if let Ok(bytes) = host.world_data_files().read(&path) {
            if let Ok(cfg) = serde_json::from_slice::<MapConfig>(&bytes) {
                return Some(cfg);
            }
        }
    }
    MapConfig::embedded(map_id)
}

fn read_map_rle(host: &dyn ServerHost, map_id: &str) -> Option<String> {
    let custom_rle = format!("maps/{map_id}/map.rle");
    if let Ok(path) = ConfigPath::new(&custom_rle) {
        if let Ok(bytes) = host.world_data_files().read(&path) {
            if let Ok(text) = String::from_utf8(bytes) {
                return Some(text);
            }
        }
    }
    embedded_map_rle(map_id).map(str::to_string)
}

pub fn switch_map(host: &mut dyn ServerHost, state: &mut ModState, map_id: &str) -> Result<String, String> {
    let Some(new_cfg) = load_map_config_by_id(host, map_id) else {
        return Err(format!("找不到地图 '{map_id}'（内置: {}）", BUILTIN_MAPS.join(", ")));
    };
    let old_bounds = state.map_config.aligned_clear_bounds();
    crate::ai::clear_all_bots(host, state);
    state.bridge_eggs.clear();
    state.rescue_blocks.clear();
    state.placed_blocks.clear();
    save_placed_blocks(host, state);
    clear_map_marker_for(host, map_id);

    state.prev_clear_bounds = Some(old_bounds);
    state.active_map_id = map_id.to_string();
    state.map_config = new_cfg.clone();
    state.map_config_loaded = true;
    state.solid_blocks.clear();
    state.arena_built = false;
    state.import_active = false;
    state.import_lines.clear();
    state.import_cursor = 0;
    state.phase = crate::model::GamePhase::Waiting;
    state.phase_ticks = 0;
    state.elapsed_ticks = 0;
    state.winner = None;
    save_active_map_id(host, map_id);

    Ok(format!("正在切换到 {} ({map_id})...", new_cfg.display_name))
}

pub fn cmd_ok(host: &mut dyn ServerHost, cmd: &str) -> bool {
    host.commands().run_command(cmd)
}

pub fn set_block(host: &mut dyn ServerHost, dim: &str, pos: [i32; 3], name: &str) -> bool {
    let cmd = format!(
        "execute in {dim} run setblock {} {} {} {name} replace",
        pos[0], pos[1], pos[2]
    );
    cmd_ok(host, &cmd)
}

pub fn fill(
    host: &mut dyn ServerHost,
    dim: &str,
    x0: i32,
    y0: i32,
    z0: i32,
    x1: i32,
    y1: i32,
    z1: i32,
    name: &str,
) -> bool {
    let cmd = format!("execute in {dim} run fill {x0} {y0} {z0} {x1} {y1} {z1} {name} replace");
    cmd_ok(host, &cmd)
}

pub fn block_matches(host: &mut dyn ServerHost, dim: &str, pos: [i32; 3], name: &str) -> bool {
    let cmd = format!(
        "execute in {dim} if block {} {} {} {name}",
        pos[0], pos[1], pos[2]
    );
    cmd_ok(host, &cmd)
}

pub fn build_waiting_box(host: &mut dyn ServerHost, state: &mut ModState) {
    let [wx, wy, wz] = state.map_config.wait_floor_pos();
    state.building_world = true;
    fill(host, ARENA_LEVEL, wx - 6, wy, wz - 6, wx + 6, wy + 6, wz + 6, "minecraft:air");
    for dz in -5i32..=5 {
        for dx in -5i32..=5 {
            let border = dx.abs() == 5 || dz.abs() == 5;
            let checker = ((dx + dz) & 1) == 0;
            let floor_blk = if border {
                "minecraft:sea_lantern"
            } else if checker {
                "minecraft:white_stained_glass"
            } else {
                "minecraft:light_blue_stained_glass"
            };
            set_block(host, ARENA_LEVEL, [wx + dx, wy, wz + dz], floor_blk);
        }
    }
    fill(host, ARENA_LEVEL, wx - 5, wy + 1, wz - 5, wx + 5, wy + 1, wz - 5, "minecraft:quartz_block");
    fill(host, ARENA_LEVEL, wx - 5, wy + 1, wz + 5, wx + 5, wy + 1, wz + 5, "minecraft:quartz_block");
    fill(host, ARENA_LEVEL, wx - 5, wy + 1, wz - 5, wx - 5, wy + 1, wz + 5, "minecraft:quartz_block");
    fill(host, ARENA_LEVEL, wx + 5, wy + 1, wz - 5, wx + 5, wy + 1, wz + 5, "minecraft:quartz_block");

    fill(host, ARENA_LEVEL, wx - 4, wy + 2, wz - 5, wx + 4, wy + 4, wz - 5, "minecraft:glass");
    fill(host, ARENA_LEVEL, wx - 4, wy + 2, wz + 5, wx + 4, wy + 4, wz + 5, "minecraft:glass");
    fill(host, ARENA_LEVEL, wx - 5, wy + 2, wz - 4, wx - 5, wy + 4, wz + 4, "minecraft:glass");
    fill(host, ARENA_LEVEL, wx + 5, wy + 2, wz - 4, wx + 5, wy + 4, wz + 4, "minecraft:glass");

    for &[cx, cz] in &[[-5, -5], [5, -5], [5, 5], [-5, 5]] {
        fill(host, ARENA_LEVEL, wx + cx, wy + 1, wz + cz, wx + cx, wy + 4, wz + cz, "minecraft:quartz_pillar");
        set_block(host, ARENA_LEVEL, [wx + cx, wy + 5, wz + cz], "minecraft:sea_lantern");
    }
    state.building_world = false;
}

pub fn clear_waiting_box(host: &mut dyn ServerHost, state: &mut ModState) {
    let [wx, wy, wz] = state.map_config.wait_floor_pos();
    state.building_world = true;
    fill(host, ARENA_LEVEL, wx - 6, wy, wz - 6, wx + 6, wy + 6, wz + 6, "minecraft:air");
    state.building_world = false;
}

pub fn place_team_bed(host: &mut dyn ServerHost, state: &ModState, team: TeamColor) {
    let Some(tc) = state.map_config.team(team) else {
        return;
    };
    let [foot, head] = tc.bed_blocks();
    let facing = tc.bed_facing();
    let bed = team.bed_block();
    let cmd_foot = format!(
        "execute in {ARENA_LEVEL} run setblock {} {} {} {bed}[facing={facing},part=foot,occupied=false] replace",
        foot[0], foot[1], foot[2]
    );
    let cmd_head = format!(
        "execute in {ARENA_LEVEL} run setblock {} {} {} {bed}[facing={facing},part=head,occupied=false] replace",
        head[0], head[1], head[2]
    );
    cmd_ok(host, &cmd_foot);
    cmd_ok(host, &cmd_head);
}

/// Places (and resets/empties!) each team's shared Team Chest and personal Ender Chest.
pub fn place_team_chests(host: &mut dyn ServerHost, state: &ModState, team: TeamColor) {
    let Some(tc) = state.map_config.team(team) else {
        return;
    };
    let team_chest = tc.resolved_team_chest();
    let ender_chest = tc.resolved_ender_chest();
    // Clear via air first so any old chest inventory is wiped without dropping items on the floor!
    let _ = host.commands().run_command(&format!(
        "execute in {ARENA_LEVEL} run data remove block {} {} {} Items",
        team_chest.pos[0], team_chest.pos[1], team_chest.pos[2]
    ));
    let _ = set_block(host, ARENA_LEVEL, team_chest.pos, "minecraft:air");
    let _ = set_block(
        host,
        ARENA_LEVEL,
        team_chest.pos,
        &format!("minecraft:chest[facing={},type=single]", team_chest.facing),
    );
    let _ = set_block(
        host,
        ARENA_LEVEL,
        ender_chest.pos,
        &format!("minecraft:ender_chest[facing={}]", ender_chest.facing),
    );
}

fn build_diamond_shrine(host: &mut dyn ServerHost, cx: i32, cy: i32, cz: i32) {
    for dz in -3i32..=3 {
        for dx in -3i32..=3 {
            let x = cx + dx;
            let z = cz + dz;
            let dist = dx.abs() + dz.abs();
            if dist > 4 {
                continue;
            }
            let top = if dx == 0 && dz == 0 {
                "minecraft:diamond_block"
            } else if dx.abs() == 1 && dz.abs() == 1 {
                "minecraft:sea_lantern"
            } else if dist == 4 {
                "minecraft:light_blue_concrete"
            } else {
                "minecraft:quartz_block"
            };
            set_block(host, ARENA_LEVEL, [x, cy, z], top);
            if dist <= 3 {
                set_block(host, ARENA_LEVEL, [x, cy - 1, z], "minecraft:stone_bricks");
            }
            if dist <= 2 {
                set_block(host, ARENA_LEVEL, [x, cy - 2, z], "minecraft:stone");
            }
        }
    }
}

pub fn spawn_frozen_villager(
    host: &mut dyn ServerHost,
    dim: &str,
    pos: [f64; 3],
    yaw: f32,
    tag: &str,
    label: &str,
    label_color: &str,
) -> bool {
    let tags_json = format!("\"bw_npc\",\"{tag}\"");
    spawn_frozen_villager_tags(host, dim, pos, yaw, &tags_json, label, label_color)
}

pub fn spawn_frozen_villager_tags(
    host: &mut dyn ServerHost,
    dim: &str,
    pos: [f64; 3],
    yaw: f32,
    tags_json: &str,
    label: &str,
    label_color: &str,
) -> bool {
    let cmd = format!(
        "execute in {dim} run summon minecraft:villager {:.2} {:.2} {:.2} {{NoAI:1b,Invulnerable:1b,Silent:1b,PersistenceRequired:1b,Rotation:[{:.1}f,0.0f],Tags:[{tags_json}],CustomName:{{\"text\":\"{label}\",\"color\":\"{label_color}\",\"bold\":true}},CustomNameVisible:1b}}",
        pos[0], pos[1], pos[2], yaw
    );
    cmd_ok(host, &cmd)
}

pub fn refresh_npc_ids(host: &dyn ServerHost, dim: &str, out: &mut Vec<NpcInfo>) {
    out.clear();
    let Some(level) = find_level(host, dim) else {
        return;
    };
    let Some(entities) = level.all_entities(host) else {
        return;
    };
    for e in entities {
        let Some(tags) = e.tags(host) else {
            continue;
        };
        let kind = if tags.iter().any(|t| t == "bw_lobby_bedwars") {
            Some(NpcKind::LobbyBedwars)
        } else if tags.iter().any(|t| t == "bw_lobby_survival") {
            Some(NpcKind::LobbySurvival)
        } else if tags.iter().any(|t| t == "bw_item_shop") {
            Some(NpcKind::BwItemShop)
        } else if tags.iter().any(|t| t == "bw_upgrade_shop") {
            Some(NpcKind::BwUpgradeShop)
        } else {
            None
        };
        if let Some(kind) = kind {
            out.push(NpcInfo {
                entity_id: e.id(),
                kind,
            });
        }
    }
}

pub fn clear_old_npcs(host: &mut dyn ServerHost, dim: &str, radius: i32, list: &mut Vec<NpcInfo>) {
    let _ = host.commands().run_command(&format!(
        "execute in {dim} positioned 0 72 0 run kill @e[tag=bw_npc,distance=..{radius}]"
    ));
    list.clear();
}

pub fn clear_loose_arena_entities(host: &mut dyn ServerHost, radius: i32) {
    for kind in [
        "minecraft:item",
        "minecraft:tnt",
        "minecraft:arrow",
        "minecraft:fireball",
        "minecraft:small_fireball",
        "minecraft:ender_pearl",
        "minecraft:egg",
    ] {
        let _ = host.commands().run_command(&format!(
            "execute in {ARENA_LEVEL} positioned 0 72 0 run kill @e[type={kind},distance=..{radius}]"
        ));
    }
}

pub fn spawn_arena_npcs(host: &mut dyn ServerHost, state: &mut ModState) {
    let radius = state.map_config.entity_radius();
    clear_old_npcs(host, ARENA_LEVEL, radius, &mut state.arena_npcs);
    for team in state.map_config.enabled_teams() {
        let Some(tc) = state.map_config.team(team) else {
            continue;
        };
        let t_id = team.id();
        let (ipos, iyaw) = tc.item_shop_pos();
        spawn_frozen_villager_tags(
            host,
            ARENA_LEVEL,
            ipos,
            iyaw,
            &format!("\"bw_npc\",\"bw_item_shop\",\"bw_item_shop_{t_id}\""),
            "道具商店 [右键]",
            "yellow",
        );
        let (upos, uyaw) = tc.upgrade_shop_pos();
        spawn_frozen_villager_tags(
            host,
            ARENA_LEVEL,
            upos,
            uyaw,
            &format!("\"bw_npc\",\"bw_upgrade_shop\",\"bw_upgrade_shop_{t_id}\""),
            "队伍升级 [右键]",
            "aqua",
        );
    }
    refresh_npc_ids(host, ARENA_LEVEL, &mut state.arena_npcs);
}

fn is_passable_block_name(st: &str) -> bool {
    st == "minecraft:air"
        || st.contains("torch")
        || st.contains("short_grass")
        || st.contains("tall_grass")
        || st.contains("fern")
        || st.contains("flower")
        || st.contains("poppy")
        || st.contains("orchid")
        || st.contains("allium")
        || st.contains("tulip")
        || st.contains("daisy")
        || st.contains("dandelion")
        || st.contains("mushroom")
        || st.contains("wheat")
        || st.contains("lily_pad")
        || st.contains("sunflower")
        || st.contains("lilac")
        || st.contains("rose_bush")
        || st.contains("peony")
        || st.contains("pot")
        || st.contains("water")
        || st.contains("dead_bush")
        || st.contains("carpet")
        || st.contains("bluet")
        || st.contains("fence_gate")
        || st.contains("_bed")
        || st.contains("sapling")
        || st.contains("red_shrub")
}

/// Loads all solid block coordinates from the active map's 3D box RLE for fast zero-IPC 3D A*.
pub fn load_solid_cache(host: &dyn ServerHost, state: &mut ModState) {
    state.solid_blocks.clear();
    let Some(text) = read_map_rle(host, &state.active_map_id) else {
        return;
    };
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(x0s), Some(y0s), Some(z0s), Some(x1s), Some(y1s), Some(z1s), Some(blk)) = (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) else {
            continue;
        };
        if is_passable_block_name(blk) || blk.ends_with("_wool") {
            continue;
        }
        let (Ok(x0), Ok(y0), Ok(z0), Ok(x1), Ok(y1), Ok(z1)) = (
            x0s.parse::<i32>(),
            y0s.parse::<i32>(),
            z0s.parse::<i32>(),
            x1s.parse::<i32>(),
            y1s.parse::<i32>(),
            z1s.parse::<i32>(),
        ) else {
            continue;
        };
        for x in x0.min(x1)..=x0.max(x1) {
            for y in y0.min(y1)..=y0.max(y1) {
                for z in z0.min(z1)..=z0.max(z1) {
                    state.solid_blocks.insert([x, y, z]);
                }
            }
        }
    }
    if state.map_config.build_diamond_shrines {
        for &[cx, cy, cz] in &state.map_config.diamond_islands {
            for dz in -3i32..=3 {
                for dx in -3i32..=3 {
                    if dx.abs() + dz.abs() <= 4 {
                        state.solid_blocks.insert([cx + dx, cy - 1, cz + dz]);
                    }
                }
            }
        }
    }
}

pub fn save_placed_blocks(host: &dyn ServerHost, state: &ModState) {
    let Ok(path) = ConfigPath::new(PLACED_FILE) else {
        return;
    };
    if state.placed_blocks.is_empty() {
        let _ = host.world_data_files().delete(&path);
        return;
    }
    let mut buf = String::with_capacity(state.placed_blocks.len() * 14);
    for p in &state.placed_blocks {
        use std::fmt::Write;
        let _ = writeln!(buf, "{} {} {}", p[0], p[1], p[2]);
    }
    let _ = host.world_data_files().write(&path, buf.as_bytes());
}

pub fn load_and_clear_placed_blocks(host: &mut dyn ServerHost, state: &mut ModState) {
    let Ok(path) = ConfigPath::new(PLACED_FILE) else {
        return;
    };
    let Ok(bytes) = host.world_data_files().read(&path) else {
        return;
    };
    let text = String::from_utf8(bytes).unwrap_or_default();
    let mut cleared = 0usize;
    state.building_world = true;
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(xs), Some(ys), Some(zs)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        if let (Ok(x), Ok(y), Ok(z)) = (xs.parse::<i32>(), ys.parse::<i32>(), zs.parse::<i32>()) {
            set_block(host, ARENA_LEVEL, [x, y, z], "minecraft:air");
            cleared += 1;
        }
    }
    state.building_world = false;
    state.placed_blocks.clear();
    let _ = host.world_data_files().delete(&path);
    if cleared > 0 {
        let _ = host.messages().console_log(
            "horizon_bedwars",
            ConsoleLevel::Info,
            &format!("cleared {cleared} leftover placed blocks from previous session"),
        );
    }
}

fn finish_arena_setup(host: &mut dyn ServerHost, state: &mut ModState) {
    if state.solid_blocks.is_empty() {
        load_solid_cache(host, state);
    }
    load_and_clear_placed_blocks(host, state);
    state.building_world = true;
    if state.map_config.build_diamond_shrines {
        let islands = state.map_config.diamond_islands.clone();
        for [dx, dy, dz] in islands {
            build_diamond_shrine(host, dx, dy - 1, dz);
        }
    }
    let enabled = state.map_config.enabled_teams();
    for team in &enabled {
        place_team_bed(host, state, *team);
        place_team_chests(host, state, *team);
    }
    state.building_world = false;
    build_waiting_box(host, state);

    let radius = state.map_config.entity_radius();
    clear_loose_arena_entities(host, radius);
    crate::ai::clear_all_bots(host, state);
    spawn_arena_npcs(host, state);
    cmd_ok(host, &format!("execute in {ARENA_LEVEL} run time set noon"));
    state.arena_built = true;

    // Safely seat any players who waited in Spectator while a map switch imported.
    if state.phase == crate::model::GamePhase::Waiting {
        let wp = state.map_config.wait_pos();
        let bw_uuids: Vec<u128> = state.players.keys().copied().collect();
        for u in bw_uuids {
            if let Some(p) = host.player(u) {
                let _ = p.entity().teleport_to_level(host, ARENA_LEVEL, wp, Some([0.0, 0.0]));
                let _ = p.set_game_mode(host, mod_api::GameMode::Adventure);
                crate::game::give_waiting_items(host, p);
            }
        }
    }
    let npc_count = enabled.len() * 2;
    let _ = host.messages().console_log(
        "horizon_bedwars",
        ConsoleLevel::Info,
        &format!(
            "BedWars arena '{}' ({}) ready! ({} teams/beds, {} diamond islands, {} emerald gens, {} shop NPCs, {} solid collision blocks)",
            state.map_config.display_name,
            state.active_map_id,
            enabled.len(),
            state.map_config.diamond_islands.len(),
            state.map_config.emerald_gens.len(),
            npc_count,
            state.solid_blocks.len(),
        ),
    );
}

pub fn clear_map_marker_for(host: &dyn ServerHost, map_id: &str) {
    if let Ok(path) = ConfigPath::new(&map_marker_name(map_id)) {
        let _ = host.world_data_files().delete(&path);
    }
}

pub fn clear_map_marker(host: &dyn ServerHost, map_id: &str) {
    clear_map_marker_for(host, map_id);
}

fn has_map_marker(host: &dyn ServerHost, map_id: &str) -> bool {
    ConfigPath::new(&map_marker_name(map_id))
        .ok()
        .and_then(|p| host.world_data_files().read(&p).ok())
        .is_some()
}

fn write_map_marker(host: &dyn ServerHost, map_id: &str) {
    if let Ok(path) = ConfigPath::new(&map_marker_name(map_id)) {
        let _ = host.world_data_files().write(&path, format!("{map_id}\n").as_bytes());
    }
}

/// Ensures chunks are force-loaded and starts (or resumes) chunked arena map import.
pub fn build_full_arena(host: &mut dyn ServerHost, state: &mut ModState) -> bool {
    if !state.map_config_loaded {
        let id = load_active_map_id(host);
        if let Some(cfg) = load_map_config_by_id(host, &id) {
            state.active_map_id = id;
            state.map_config = cfg;
        } else {
            state.active_map_id = DEFAULT_MAP_ID.to_string();
            state.map_config = MapConfig::default_map();
        }
        state.map_config_loaded = true;
    }

    let (mut cmin, mut cmax) = state.map_config.aligned_clear_bounds();
    if let Some((pmin, pmax)) = state.prev_clear_bounds {
        cmin = [cmin[0].min(pmin[0]), cmin[1].min(pmin[1]), cmin[2].min(pmin[2])];
        cmax = [cmax[0].max(pmax[0]), cmax[1].max(pmax[1]), cmax[2].max(pmax[2])];
    }
    cmd_ok(
        host,
        &format!("execute in {ARENA_LEVEL} run forceload add {} {} {} {}", cmin[0], cmin[2], cmax[0], cmax[2]),
    );
    let wait_floor = state.map_config.wait_floor_pos();
    let _ = set_block(host, ARENA_LEVEL, wait_floor, "minecraft:white_stained_glass");
    if !block_matches(host, ARENA_LEVEL, wait_floor, "minecraft:white_stained_glass") {
        if state.tick <= 5 || state.tick % 20 == 0 {
            let _ = host.messages().console_log(
                "horizon_bedwars",
                ConsoleLevel::Warn,
                &format!("waiting for arena chunks (tick {})", state.tick),
            );
        }
        return false;
    }

    // Fast path: already imported and persisted in region files!
    if has_map_marker(host, &state.active_map_id) {
        if state.tick < 12 {
            return false;
        }
        finish_arena_setup(host, state);
        return true;
    }

    // Start chunked import from custom `maps/<id>/map.rle` or embedded MIT map.
    if !state.import_active {
        let map_id = state.active_map_id.clone();
        let Some(text) = read_map_rle(host, &map_id) else {
            let _ = host.messages().console_log(
                "horizon_bedwars",
                ConsoleLevel::Error,
                &format!("missing map RLE for '{map_id}'"),
            );
            finish_arena_setup(host, state);
            return true;
        };
        let mut lines = Vec::new();
        // Wipe full union bounds (previous map + new map + waiting box) in <=30,720-block slabs.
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
        // Skip any `*_wool` lines so the arena stays completely wool-free at rest.
        lines.extend(
            text.lines()
                .filter(|l| {
                    let t = l.trim();
                    !t.is_empty() && !t.ends_with("_wool")
                })
                .map(str::to_string),
        );

        state.placed_blocks.clear();
        if let Ok(pf) = ConfigPath::new(PLACED_FILE) {
            let _ = host.world_data_files().delete(&pf);
        }
        let _ = host.messages().console_log(
            "horizon_bedwars",
            ConsoleLevel::Info,
            &format!("starting clean import of '{map_id}': {} fill runs ({FILLS_PER_TICK}/tick)...", lines.len()),
        );

        state.import_lines = lines;
        state.import_cursor = 0;
        state.import_last_pct = 0;
        state.import_active = true;
    }

    // Place one batch per tick so ServerWatchdog stays happy!
    let total = state.import_lines.len().max(1);
    let end = (state.import_cursor + FILLS_PER_TICK).min(state.import_lines.len());
    state.building_world = true;
    for i in state.import_cursor..end {
        let cmd = format!("execute in {ARENA_LEVEL} run fill {} replace", state.import_lines[i]);
        let _ = host.commands().run_command(&cmd);
    }
    state.building_world = false;
    state.import_cursor = end;

    let pct = ((end as u64 * 100) / total as u64) as u32;
    if pct / 20 > state.import_last_pct / 20 || end == total {
        state.import_last_pct = pct;
        let _ = host.messages().console_log(
            "horizon_bedwars",
            ConsoleLevel::Info,
            &format!("importing '{}': {pct}% ({end}/{total})", state.active_map_id),
        );
    }

    if end >= state.import_lines.len() {
        state.import_lines.clear();
        state.import_lines.shrink_to_fit();
        state.import_active = false;
        state.prev_clear_bounds = None;
        let id = state.active_map_id.clone();
        write_map_marker(host, &id);
        finish_arena_setup(host, state);
        true
    } else {
        false
    }
}

/// Sweeps all 4 team wool colors across the active map's battle bounds as a reset safety net.
pub fn clear_team_wool_sweep(host: &mut dyn ServerHost, state: &ModState) {
    let (cmin, cmax) = state.map_config.aligned_clear_bounds();
    let wy0 = (state.map_config.void_y as i32 + 10).max(cmin[1]);
    let wy1 = cmax[1].min(state.map_config.waiting_box.pos[1] - 2);
    for wool in [
        "minecraft:red_wool",
        "minecraft:blue_wool",
        "minecraft:green_wool",
        "minecraft:yellow_wool",
    ] {
        let mut y0 = wy0;
        while y0 <= wy1 {
            let y1 = (y0 + 29).min(wy1);
            let mut z = cmin[2];
            while z <= cmax[2] {
                let z1 = (z + 31).min(cmax[2]);
                let mut x = cmin[0];
                while x <= cmax[0] {
                    let x1 = (x + 31).min(cmax[0]);
                    let cmd = format!(
                        "execute in {ARENA_LEVEL} run fill {x} {y0} {z} {x1} {y1} {z1} minecraft:air replace {wool}"
                    );
                    let _ = host.commands().run_command(&cmd);
                    x += 32;
                }
                z += 32;
            }
            y0 += 30;
        }
    }
}

/// Fast reset between matches: clear placed blocks & team wool, restore beds & waiting box, clear loose entities/bots.
pub fn reset_arena(host: &mut dyn ServerHost, state: &mut ModState) {
    state.building_world = true;
    let to_clear: Vec<[i32; 3]> = state.placed_blocks.drain().collect();
    for pos in to_clear {
        set_block(host, ARENA_LEVEL, pos, "minecraft:air");
    }
    state.rescue_blocks.clear();
    clear_team_wool_sweep(host, state);
    save_placed_blocks(host, state);
    let enabled = state.map_config.enabled_teams();
    for team in enabled {
        place_team_bed(host, state, team);
        place_team_chests(host, state, team);
    }
    state.building_world = false;
    build_waiting_box(host, state);

    let radius = state.map_config.entity_radius();
    clear_loose_arena_entities(host, radius);
    crate::ai::clear_all_bots(host, state);
    state.bridge_eggs.clear();
    spawn_arena_npcs(host, state);
}

//! Multi-room, multi-map BedWars arena importer (3 embedded MIT maps + validated custom `maps/<id>/`),
//! waiting box, compact 3D voxel solid bitset & landscape-water caches, team wool/water sweep, reset, and shop NPCs.
use crate::keys;
use crate::model::{
    CachedMapMeta, DEFAULT_MAP_ID, GamePhase, HubState, MapConfig, NpcInfo, NpcKind, RoomState,
    SolidVoxelGrid, TeamColor, TeamState,
};
use crate::storage::find_level;
use mod_api::{ConfigPath, ConsoleLevel, GameMode, ServerHost};

const ACTIVE_MAP_FILE: &str = "active_map.txt";
const PLACED_FILE: &str = "placed_blocks.txt";
const PLACED_WATER_FILE: &str = "placed_water.txt";
const FILLS_PER_TICK: usize = 450;
const MAX_RLE_LINES: usize = 250_000;
const MAX_RLE_BOX_VOLUME: i64 = 250_000;
const MAX_BOUND_SPAN: i32 = 1024;
const MAX_CACHE_VOXELS: usize = 500_000;

pub const BUILTIN_MAPS: &[&str] = &[
    "autumn_garden_4x5",
    "twin_castle_2x4",
    "shattered_glacier_4x5",
];

pub fn fnv1a_hash(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

pub fn is_safe_facing(s: &str) -> bool {
    matches!(s, "north" | "south" | "east" | "west")
}

/// Strictly validates a block name + optional `[k=v,...]` properties for `fill`/`setblock` commands.
pub fn is_safe_rle_block(spec: &str) -> bool {
    if spec.is_empty() || spec.len() > 256 {
        return false;
    }
    if spec.contains('{') || spec.contains('}') || spec.contains('"') || spec.contains('\'') {
        return false;
    }
    let (base, rest) = match spec.split_once('[') {
        Some((b, r)) => {
            let Some(props) = r.strip_suffix(']') else {
                return false;
            };
            (b, Some(props))
        }
        None => (spec, None),
    };
    if !base
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b':'))
        || base.is_empty()
    {
        return false;
    }
    if let Some(props) = rest {
        if props.is_empty() {
            return false;
        }
        for pair in props.split(',') {
            let Some((k, v)) = pair.split_once('=') else {
                return false;
            };
            let ok_tok = |t: &str| {
                !t.is_empty()
                    && t.bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            };
            if !ok_tok(k) || !ok_tok(v) {
                return false;
            }
        }
    }
    true
}

pub fn validate_rle_line(line: &str) -> Option<([i32; 3], [i32; 3], &str)> {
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
        return None;
    };
    if parts.next().is_some() || !is_safe_rle_block(blk) {
        return None;
    }
    let (x0, y0, z0, x1, y1, z1) = (
        x0s.parse::<i32>().ok()?,
        y0s.parse::<i32>().ok()?,
        z0s.parse::<i32>().ok()?,
        x1s.parse::<i32>().ok()?,
        y1s.parse::<i32>().ok()?,
        z1s.parse::<i32>().ok()?,
    );
    let min = [x0.min(x1), y0.min(y1), z0.min(z1)];
    let max = [x0.max(x1), y0.max(y1), z0.max(z1)];
    let dx = (max[0] as i64 - min[0] as i64 + 1).max(0);
    let dy = (max[1] as i64 - min[1] as i64 + 1).max(0);
    let dz = (max[2] as i64 - min[2] as i64 + 1).max(0);
    if dx > MAX_BOUND_SPAN as i64 || dy > 512 || dz > MAX_BOUND_SPAN as i64 {
        return None;
    }
    let vol = dx.saturating_mul(dy).saturating_mul(dz);
    if vol == 0 || vol > MAX_RLE_BOX_VOLUME {
        return None;
    }
    Some((min, max, blk))
}

pub fn validate_map_config(cfg: &MapConfig) -> Result<(), String> {
    if cfg.enabled_teams().is_empty() {
        return Err("地图配置没有有效的队伍 (teams)".to_string());
    }
    let (bmin, bmax) = (
        [
            cfg.build_bounds.min[0].min(cfg.build_bounds.max[0]),
            cfg.build_bounds.min[1].min(cfg.build_bounds.max[1]),
            cfg.build_bounds.min[2].min(cfg.build_bounds.max[2]),
        ],
        [
            cfg.build_bounds.min[0].max(cfg.build_bounds.max[0]),
            cfg.build_bounds.min[1].max(cfg.build_bounds.max[1]),
            cfg.build_bounds.min[2].max(cfg.build_bounds.max[2]),
        ],
    );
    if (bmax[0] as i64 - bmin[0] as i64 + 1) > MAX_BOUND_SPAN as i64
        || (bmax[2] as i64 - bmin[2] as i64 + 1) > MAX_BOUND_SPAN as i64
        || (bmax[1] as i64 - bmin[1] as i64 + 1) > 512
    {
        return Err("地图 build_bounds 范围过大".to_string());
    }
    if !cfg.void_y.is_finite() || !cfg.island_heal_radius.is_finite() {
        return Err("地图数值字段非法 (NaN/Inf)".to_string());
    }
    for team in cfg.enabled_teams() {
        let tc = cfg.team(team).unwrap();
        if !tc.spawn.yaw.is_finite() || !tc.item_shop.yaw.is_finite() || !tc.upgrade_shop.yaw.is_finite() {
            return Err(format!("队伍 {} 存在非法 yaw", team.id()));
        }
        if cfg.void_y >= tc.spawn.pos[1] as f64 {
            return Err(format!("队伍 {} 的 void_y >= spawn.y", team.id()));
        }
        let [foot, head] = tc.bed_blocks();
        let manhattan = (foot[0] - head[0]).abs() + (foot[1] - head[1]).abs() + (foot[2] - head[2]).abs();
        if manhattan != 1 {
            return Err(format!("队伍 {} 的床头/床尾不相邻", team.id()));
        }
    }
    Ok(())
}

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
                if entry.stat.kind == mod_api::ConfigEntryKind::Folder
                    && keys::is_safe_slug(&entry.name)
                    && !ids.contains(&entry.name)
                    && load_map_config_by_id(host, &entry.name).is_some()
                {
                    ids.push(entry.name.clone());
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

pub fn cached_map_metas(host: &dyn ServerHost, hub: &mut HubState) -> Vec<CachedMapMeta> {
    if hub.cached_map_list.is_empty() || hub.tick.saturating_sub(hub.cached_map_list_tick) >= 600 {
        let mut list = Vec::new();
        let ids = list_available_maps(host);
        crate::commands::update_map_suggestions(ids.clone());
        for id in ids {
            let cfg = load_map_config_by_id(host, &id);
            let team_count = cfg.as_ref().map(|c| c.enabled_teams().len()).unwrap_or(4);
            let max_per_team = cfg.as_ref().map(|c| c.clamped_max_players()).unwrap_or(4);
            let display_name = cfg
                .as_ref()
                .map(|c| c.display_name.clone())
                .unwrap_or_else(|| id.clone());
            list.push(CachedMapMeta {
                id,
                display_name,
                team_count,
                max_per_team,
            });
        }
        hub.cached_map_list = list;
        hub.cached_map_list_tick = hub.tick;
    }
    hub.cached_map_list.clone()
}

fn embedded_map_rle(map_id: &str) -> Option<&'static str> {
    match map_id {
        "autumn_garden_4x5" => Some(crate::builtin_maps::AUTUMN_GARDEN_RLE),
        "twin_castle_2x4" => Some(crate::builtin_maps::TWIN_CASTLE_RLE),
        "shattered_glacier_4x5" => Some(crate::builtin_maps::SHATTERED_GLACIER_RLE),
        _ => None,
    }
}

fn embedded_map_config_str(map_id: &str) -> Option<&'static str> {
    match map_id {
        "autumn_garden_4x5" => Some(crate::builtin_maps::AUTUMN_GARDEN_CONFIG),
        "twin_castle_2x4" => Some(crate::builtin_maps::TWIN_CASTLE_CONFIG),
        "shattered_glacier_4x5" => Some(crate::builtin_maps::SHATTERED_GLACIER_CONFIG),
        _ => None,
    }
}

fn map_marker_name(map_id: &str) -> String {
    format!("map_{map_id}.done")
}

fn expected_map_signature(host: &dyn ServerHost, map_id: &str, cfg: &MapConfig) -> String {
    let ver = cfg.version.as_deref().unwrap_or("v1");
    let cfg_bytes = ConfigPath::new(&format!("maps/{map_id}/config.json"))
        .ok()
        .and_then(|p| host.world_data_files().read(&p).ok())
        .or_else(|| embedded_map_config_str(map_id).map(|s| s.as_bytes().to_vec()))
        .unwrap_or_default();
    let rle_bytes = read_map_rle(host, map_id).map(|s| s.into_bytes()).unwrap_or_default();
    let mut h = fnv1a_hash(&cfg_bytes);
    h ^= fnv1a_hash(&rle_bytes).rotate_left(17);
    format!("{map_id}|{ver}|{h:016x}")
}

pub fn load_active_map_id(host: &dyn ServerHost, fallback: &str) -> String {
    if let Ok(path) = ConfigPath::new(ACTIVE_MAP_FILE) {
        if let Ok(bytes) = host.world_data_files().read(&path) {
            if let Ok(s) = String::from_utf8(bytes) {
                let id = s.trim();
                if keys::is_safe_slug(id) {
                    return id.to_string();
                }
            }
        }
    }
    if keys::is_safe_slug(fallback) {
        fallback.to_string()
    } else {
        DEFAULT_MAP_ID.to_string()
    }
}

pub fn save_active_map_id(host: &dyn ServerHost, map_id: &str) {
    if !keys::is_safe_slug(map_id) {
        return;
    }
    if let Ok(path) = ConfigPath::new(ACTIVE_MAP_FILE) {
        let _ = host.world_data_files().write(&path, format!("{map_id}\n").as_bytes());
    }
}

pub fn load_map_config_by_id(host: &dyn ServerHost, map_id: &str) -> Option<MapConfig> {
    if !keys::is_safe_slug(map_id) {
        log::warn!("horizon_bedwars: rejected unsafe map_id {map_id:?}");
        return None;
    }
    let custom_cfg = format!("maps/{map_id}/config.json");
    if let Ok(path) = ConfigPath::new(&custom_cfg) {
        match host.world_data_files().read(&path) {
            Ok(bytes) => match serde_json::from_slice::<MapConfig>(&bytes) {
                Ok(cfg) => match validate_map_config(&cfg) {
                    Ok(()) => return Some(cfg),
                    Err(e) => {
                        log::error!("horizon_bedwars: invalid custom map config '{map_id}': {e}");
                        return None;
                    }
                },
                Err(e) => {
                    log::error!("horizon_bedwars: failed parsing custom map config '{map_id}': {e}");
                    return None;
                }
            },
            Err(mod_api::ConfigFileError::NotFound) => {}
            Err(e) => {
                log::warn!("horizon_bedwars: error reading custom map config '{map_id}': {e:?}");
            }
        }
    }
    let cfg = MapConfig::embedded(map_id)?;
    if let Err(e) = validate_map_config(&cfg) {
        log::error!("horizon_bedwars: invalid embedded map config '{map_id}': {e}");
        return None;
    }
    Some(cfg)
}

fn read_map_rle(host: &dyn ServerHost, map_id: &str) -> Option<String> {
    if !keys::is_safe_slug(map_id) {
        return None;
    }
    let custom_rle = format!("maps/{map_id}/map.rle");
    if let Ok(path) = ConfigPath::new(&custom_rle) {
        if let Ok(bytes) = host.world_data_files().read(&path) {
            match String::from_utf8(bytes) {
                Ok(text) => return Some(text),
                Err(e) => {
                    log::error!("horizon_bedwars: custom map.rle for '{map_id}' is not UTF-8: {e}");
                    return None;
                }
            }
        }
    }
    embedded_map_rle(map_id).map(str::to_string)
}

fn union_bounds(a: ([i32; 3], [i32; 3]), b: ([i32; 3], [i32; 3])) -> ([i32; 3], [i32; 3]) {
    (
        [a.0[0].min(b.0[0]), a.0[1].min(b.0[1]), a.0[2].min(b.0[2])],
        [a.1[0].max(b.1[0]), a.1[1].max(b.1[1]), a.1[2].max(b.1[2])],
    )
}

/// Next built-in map in rotation order (used when `auto_rotate_map = true`).
pub fn next_builtin_map(current: &str) -> &'static str {
    let idx = BUILTIN_MAPS.iter().position(|&m| m == current).unwrap_or(0);
    BUILTIN_MAPS[(idx + 1) % BUILTIN_MAPS.len()]
}

/// Single shared exclusion zone helper protecting spawns, generators, shops, beds, and chests.
pub fn is_protected_build_cell(room: &RoomState, pos: [i32; 3]) -> bool {
    for team in room.map_config.enabled_teams() {
        let Some(tc) = room.map_config.team(team) else {
            continue;
        };
        let sp = tc.spawn.pos;
        if (pos[0] - sp[0]).abs() <= 1 && (pos[2] - sp[2]).abs() <= 1 && (pos[1] - sp[1]).abs() <= 2 {
            return true;
        }
        let ig = tc.iron_gen;
        let gg = tc.gold_gen;
        if (pos[0] - ig[0]).abs() <= 1 && (pos[2] - ig[2]).abs() <= 1 && (pos[1] - ig[1]).abs() <= 2 {
            return true;
        }
        if (pos[0] - gg[0]).abs() <= 1 && (pos[2] - gg[2]).abs() <= 1 && (pos[1] - gg[1]).abs() <= 2 {
            return true;
        }
        let ishp = tc.item_shop.pos;
        let ushp = tc.upgrade_shop.pos;
        if (pos[0] - ishp[0]).abs() <= 1 && (pos[2] - ishp[2]).abs() <= 1 && (pos[1] - ishp[1]).abs() <= 2 {
            return true;
        }
        if (pos[0] - ushp[0]).abs() <= 1 && (pos[2] - ushp[2]).abs() <= 1 && (pos[1] - ushp[1]).abs() <= 2 {
            return true;
        }
        let beds = tc.bed_blocks();
        if pos == beds[0] || pos == beds[1] {
            return true;
        }
        if pos == tc.resolved_team_chest().pos || pos == tc.resolved_ender_chest().pos {
            return true;
        }
    }
    for &[dx, dy, dz] in &room.map_config.diamond_islands {
        if (pos[0] - dx).abs() <= 1 && (pos[2] - dz).abs() <= 1 && (pos[1] - dy).abs() <= 2 {
            return true;
        }
    }
    for &[ex, ey, ez] in &room.map_config.emerald_gens {
        if (pos[0] - ex).abs() <= 1 && (pos[2] - ez).abs() <= 1 && (pos[1] - ey).abs() <= 2 {
            return true;
        }
    }
    false
}

pub fn switch_map(
    host: &mut dyn ServerHost,
    hub: &mut HubState,
    room_id: &str,
    map_id: &str,
) -> Result<String, String> {
    if !keys::is_safe_slug(map_id) {
        return Err(format!("非法地图 ID '{map_id}'（仅允许小写字母、数字、_、-）"));
    }
    let Some(new_cfg) = load_map_config_by_id(host, map_id) else {
        return Err(format!("找不到有效地图 '{map_id}'（内置: {}）", BUILTIN_MAPS.join(", ")));
    };
    let bw_uuids: Vec<u128> = {
        let Some(room) = hub.rooms.get_mut(room_id) else {
            return Err(format!("找不到房间 '{room_id}'"));
        };
        let old_bounds = room.map_config.aligned_clear_bounds();
        crate::ai::clear_all_bots(host, room);
        room.arena_npcs.clear();
        room.placed_blocks.clear();
        room.placed_water_blocks.clear();
        room.original_water_blocks.clear();
        room.placed_dirty = false;
        room.clear_combat_and_timers();
        if room.is_default {
            save_placed_blocks(host, room);
            clear_map_marker_for(host, map_id);
            save_active_map_id(host, map_id);
        }

        room.prev_clear_bounds = Some(match room.prev_clear_bounds {
            Some(prev) => union_bounds(prev, old_bounds),
            None => old_bounds,
        });
        room.arena_forceload_union = Some(match room.arena_forceload_union {
            Some(prev) => union_bounds(prev, old_bounds),
            None => old_bounds,
        });
        room.active_map_id = map_id.to_string();
        room.map_config = new_cfg.clone();
        room.map_config_loaded = true;
        room.cached_map_sig = None;
        room.solid_blocks.clear();
        room.arena_built = false;
        room.arena_reset_dirty = false;
        room.import_active = false;
        room.import_lines.clear();
        room.import_cursor = 0;
        room.phase = GamePhase::Waiting;
        room.phase_ticks = 0;
        room.gen_scaling_override = None;
        room.solo_practice_mode = false;
        room.teams = [
            TeamState::new(TeamColor::Red),
            TeamState::new(TeamColor::Blue),
            TeamState::new(TeamColor::Green),
            TeamState::new(TeamColor::Yellow),
        ];

        // Reassign disabled-team players cleanly across new map's enabled teams.
        let enabled = new_cfg.enabled_teams();
        let ids: Vec<u128> = room.players.keys().copied().collect();
        for &u in &ids {
            let needs_reassign = room.players.get(&u).is_some_and(|bp| new_cfg.team(bp.team).is_none());
            let target_team = if needs_reassign {
                let mut best = enabled.first().copied().unwrap_or(TeamColor::Red);
                let mut best_c = usize::MAX;
                for &t in &enabled {
                    let c = room
                        .players
                        .values()
                        .filter(|p| p.team == t && new_cfg.team(p.team).is_some())
                        .count();
                    if c < best_c {
                        best_c = c;
                        best = t;
                    }
                }
                Some(best)
            } else {
                None
            };
            if let Some(bp) = room.players.get_mut(&u) {
                bp.eliminated = false;
                bp.participated = false;
                bp.respawn_ticks = 0;
                bp.armor_tier = 0;
                bp.has_shears = false;
                bp.kills = 0;
                bp.final_kills = 0;
                bp.beds_broken = 0;
                if let Some(nt) = target_team {
                    bp.team = nt;
                }
            }
        }
        ids
    };

    hub.cached_map_list_tick = 0;
    let wp = new_cfg.wait_pos();
    let level_id = hub.rooms.get(room_id).map(|r| r.level_id.clone()).unwrap_or_default();
    for u in bw_uuids {
        if let Some(p) = host.player(u) {
            crate::storage::clear_player_completely(host, hub, p);
            let _ = p.set_game_mode(host, GameMode::Spectator);
            let _ = p.entity().teleport_to_level(host, &level_id, wp, Some([0.0, 0.0]));
        }
    }

    Ok(format!("正在切换房间 [{room_id}] 至 {} ({map_id})...", new_cfg.display_name))
}

pub fn rebuild_current_map(host: &mut dyn ServerHost, hub: &mut HubState, room_id: &str) {
    let Some(id) = hub.rooms.get(room_id).map(|r| r.active_map_id.clone()) else {
        return;
    };
    let _ = switch_map(host, hub, room_id, &id);
}

pub fn cmd_ok(host: &mut dyn ServerHost, cmd: &str) -> bool {
    host.commands().run_command(cmd)
}

pub fn set_block(host: &mut dyn ServerHost, dim: &str, pos: [i32; 3], name: &str) -> bool {
    if !is_safe_rle_block(name) {
        log::warn!("horizon_bedwars: refused unsafe block spec {name:?}");
        return false;
    }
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
    if !is_safe_rle_block(name) {
        log::warn!("horizon_bedwars: refused unsafe fill block spec {name:?}");
        return false;
    }
    let cmd = format!("execute in {dim} run fill {x0} {y0} {z0} {x1} {y1} {z1} {name} replace");
    cmd_ok(host, &cmd)
}

pub fn block_matches(host: &mut dyn ServerHost, dim: &str, pos: [i32; 3], name: &str) -> bool {
    if !is_safe_rle_block(name) {
        return false;
    }
    let cmd = format!(
        "execute in {dim} if block {} {} {} {name}",
        pos[0], pos[1], pos[2]
    );
    cmd_ok(host, &cmd)
}

pub fn build_waiting_box(host: &mut dyn ServerHost, room: &mut RoomState) {
    let dim = room.level_id.clone();
    let [wx, wy, wz] = room.map_config.wait_floor_pos();
    room.building_world = true;
    fill(host, &dim, wx - 6, wy, wz - 6, wx + 6, wy + 6, wz + 6, "minecraft:air");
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
            set_block(host, &dim, [wx + dx, wy, wz + dz], floor_blk);
        }
    }
    fill(host, &dim, wx - 5, wy + 1, wz - 5, wx + 5, wy + 1, wz - 5, "minecraft:quartz_block");
    fill(host, &dim, wx - 5, wy + 1, wz + 5, wx + 5, wy + 1, wz + 5, "minecraft:quartz_block");
    fill(host, &dim, wx - 5, wy + 1, wz - 5, wx - 5, wy + 1, wz + 5, "minecraft:quartz_block");
    fill(host, &dim, wx + 5, wy + 1, wz - 5, wx + 5, wy + 1, wz + 5, "minecraft:quartz_block");

    fill(host, &dim, wx - 4, wy + 2, wz - 5, wx + 4, wy + 4, wz - 5, "minecraft:glass");
    fill(host, &dim, wx - 4, wy + 2, wz + 5, wx + 4, wy + 4, wz + 5, "minecraft:glass");
    fill(host, &dim, wx - 5, wy + 2, wz - 4, wx - 5, wy + 4, wz + 4, "minecraft:glass");
    fill(host, &dim, wx + 5, wy + 2, wz - 4, wx + 5, wy + 4, wz + 4, "minecraft:glass");

    for &[cx, cz] in &[[-5, -5], [5, -5], [5, 5], [-5, 5]] {
        fill(host, &dim, wx + cx, wy + 1, wz + cz, wx + cx, wy + 4, wz + cz, "minecraft:quartz_pillar");
        set_block(host, &dim, [wx + cx, wy + 5, wz + cz], "minecraft:sea_lantern");
    }
    room.building_world = false;
}

pub fn clear_waiting_box(host: &mut dyn ServerHost, room: &mut RoomState) {
    let dim = room.level_id.clone();
    let [wx, wy, wz] = room.map_config.wait_floor_pos();
    room.building_world = true;
    fill(host, &dim, wx - 6, wy, wz - 6, wx + 6, wy + 6, wz + 6, "minecraft:air");
    room.building_world = false;
}

pub fn place_team_bed(host: &mut dyn ServerHost, room: &RoomState, team: TeamColor) {
    let Some(tc) = room.map_config.team(team) else {
        return;
    };
    let [foot, head] = tc.bed_blocks();
    let facing = tc.bed_facing();
    let facing = if is_safe_facing(facing) { facing } else { "north" };
    let bed = team.bed_block();
    let dim = &room.level_id;
    let cmd_foot = format!(
        "execute in {dim} run setblock {} {} {} {bed}[facing={facing},part=foot,occupied=false] replace",
        foot[0], foot[1], foot[2]
    );
    let cmd_head = format!(
        "execute in {dim} run setblock {} {} {} {bed}[facing={facing},part=head,occupied=false] replace",
        head[0], head[1], head[2]
    );
    cmd_ok(host, &cmd_foot);
    cmd_ok(host, &cmd_head);
}

pub fn place_team_chests(host: &mut dyn ServerHost, room: &RoomState, team: TeamColor) {
    let Some(tc) = room.map_config.team(team) else {
        return;
    };
    let dim = &room.level_id;
    let team_chest = tc.resolved_team_chest();
    let ender_chest = tc.resolved_ender_chest();
    let tc_facing = if is_safe_facing(&team_chest.facing) { team_chest.facing.as_str() } else { "north" };
    let ec_facing = if is_safe_facing(&ender_chest.facing) { ender_chest.facing.as_str() } else { "north" };
    let _ = host.commands().run_command(&format!(
        "execute in {dim} run data remove block {} {} {} Items",
        team_chest.pos[0], team_chest.pos[1], team_chest.pos[2]
    ));
    let _ = set_block(host, dim, team_chest.pos, "minecraft:air");
    let _ = set_block(host, dim, team_chest.pos, &format!("minecraft:chest[facing={tc_facing},type=single]"));
    let _ = set_block(host, dim, ender_chest.pos, &format!("minecraft:ender_chest[facing={ec_facing}]"));
}

fn build_diamond_shrine(host: &mut dyn ServerHost, dim: &str, cx: i32, cy: i32, cz: i32) {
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
            set_block(host, dim, [x, cy, z], top);
            if dist <= 3 {
                set_block(host, dim, [x, cy - 1, z], "minecraft:stone_bricks");
            }
            if dist <= 2 {
                set_block(host, dim, [x, cy - 2, z], "minecraft:stone");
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
    if !keys::is_safe_slug(tag) {
        log::warn!("horizon_bedwars: refused unsafe npc tag {tag:?}");
        return false;
    }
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
    let color = if keys::is_safe_color_name(label_color) { label_color } else { "white" };
    let esc_label = keys::snbt_escape(label);
    let cmd = format!(
        "execute in {dim} run summon minecraft:villager {:.2} {:.2} {:.2} {{NoAI:1b,Invulnerable:1b,Silent:1b,PersistenceRequired:1b,Rotation:[{:.1}f,0.0f],Tags:[{tags_json}],CustomName:{{\"text\":\"{esc_label}\",\"color\":\"{color}\",\"bold\":true}},CustomNameVisible:1b}}",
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
        } else if tags.iter().any(|t| t == "bw_lobby_maps") {
            Some(NpcKind::LobbyMaps)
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

pub fn clear_old_npcs(
    host: &mut dyn ServerHost,
    dim: &str,
    origin: [f64; 3],
    radius: i32,
    list: &mut Vec<NpcInfo>,
) {
    let _ = host.commands().run_command(&format!(
        "execute in {dim} positioned {:.1} {:.1} {:.1} run kill @e[tag=bw_npc,distance=..{radius}]",
        origin[0], origin[1], origin[2]
    ));
    list.clear();
}

pub fn clear_loose_arena_entities(host: &mut dyn ServerHost, dim: &str, origin: [f64; 3], radius: i32) {
    for kind in [
        "minecraft:item",
        "minecraft:tnt",
        "minecraft:arrow",
        "minecraft:spectral_arrow",
        "minecraft:trident",
        "minecraft:fireball",
        "minecraft:small_fireball",
        "minecraft:ender_pearl",
        "minecraft:egg",
        "minecraft:snowball",
        "minecraft:splash_potion",
        "minecraft:lingering_potion",
        "minecraft:experience_bottle",
        "minecraft:area_effect_cloud",
        "minecraft:end_crystal",
        "minecraft:wind_charge",
        "minecraft:breeze_wind_charge",
        "minecraft:experience_orb",
        "minecraft:oak_boat",
        "minecraft:oak_chest_boat",
        "minecraft:minecart",
        "minecraft:tnt_minecart",
        "minecraft:chest_minecart",
        "minecraft:falling_block",
        "minecraft:armor_stand",
        "minecraft:firework_rocket",
        "minecraft:painting",
        "minecraft:item_frame",
        "minecraft:glow_item_frame",
    ] {
        let _ = host.commands().run_command(&format!(
            "execute in {dim} positioned {:.1} {:.1} {:.1} run kill @e[type={kind},distance=..{radius}]",
            origin[0], origin[1], origin[2]
        ));
    }
}

pub fn spawn_arena_npcs(host: &mut dyn ServerHost, room: &mut RoomState) {
    let radius = room.map_config.entity_radius();
    let origin = room.map_config.center_f64();
    let dim = room.level_id.clone();
    clear_old_npcs(host, &dim, origin, radius, &mut room.arena_npcs);
    for team in room.map_config.enabled_teams() {
        let Some(tc) = room.map_config.team(team) else {
            continue;
        };
        let t_id = team.id();
        let (ipos, iyaw) = tc.item_shop_pos();
        spawn_frozen_villager_tags(
            host,
            &dim,
            ipos,
            iyaw,
            &format!("\"bw_npc\",\"bw_item_shop\",\"bw_item_shop_{t_id}\""),
            "道具商店 | Shop",
            "yellow",
        );
        let (upos, uyaw) = tc.upgrade_shop_pos();
        spawn_frozen_villager_tags(
            host,
            &dim,
            upos,
            uyaw,
            &format!("\"bw_npc\",\"bw_upgrade_shop\",\"bw_upgrade_shop_{t_id}\""),
            "队伍升级 | Upgrades",
            "aqua",
        );
    }
    refresh_npc_ids(host, &dim, &mut room.arena_npcs);
}

pub fn is_passable_block_name(st: &str) -> bool {
    let base = st.split('[').next().unwrap_or(st);
    let is_passable_base = matches!(
        base,
        "minecraft:air"
            | "minecraft:cave_air"
            | "minecraft:void_air"
            | "minecraft:water"
            | "minecraft:lava"
            | "minecraft:fire"
            | "minecraft:soul_fire"
            | "minecraft:lily_pad"
            | "minecraft:short_grass"
            | "minecraft:tall_grass"
            | "minecraft:fern"
            | "minecraft:large_fern"
            | "minecraft:dead_bush"
            | "minecraft:sweet_berry_bush"
            | "minecraft:pink_petals"
            | "minecraft:glow_lichen"
            | "minecraft:sugar_cane"
            | "minecraft:seagrass"
            | "minecraft:tall_seagrass"
            | "minecraft:kelp"
            | "minecraft:kelp_plant"
            | "minecraft:poppy"
            | "minecraft:dandelion"
            | "minecraft:blue_orchid"
            | "minecraft:allium"
            | "minecraft:azure_bluet"
            | "minecraft:oxeye_daisy"
            | "minecraft:cornflower"
            | "minecraft:lily_of_the_valley"
            | "minecraft:wither_rose"
            | "minecraft:sunflower"
            | "minecraft:lilac"
            | "minecraft:rose_bush"
            | "minecraft:peony"
            | "minecraft:brown_mushroom"
            | "minecraft:red_mushroom"
            | "minecraft:wheat"
            | "minecraft:carrots"
            | "minecraft:potatoes"
            | "minecraft:beetroots"
            | "minecraft:nether_wart"
            | "minecraft:vine"
            | "minecraft:cave_vines"
            | "minecraft:cave_vines_plant"
            | "minecraft:twisting_vines"
            | "minecraft:weeping_vines"
            | "minecraft:hanging_roots"
            | "minecraft:spore_blossom"
            | "minecraft:cobweb"
            | "minecraft:ladder"
            | "minecraft:rail"
            | "minecraft:lever"
            | "minecraft:redstone_wire"
            | "minecraft:repeater"
            | "minecraft:comparator"
            | "minecraft:tripwire"
            | "minecraft:tripwire_hook"
            | "minecraft:structure_void"
            | "minecraft:light"
            | "minecraft:bamboo_sapling"
            | "minecraft:scaffolding"
            | "minecraft:snow"
            | "minecraft:red_shrub"
            | "minecraft:flower_pot"
    ) || base.ends_with("_torch")
        || base.ends_with("_tulip")
        || base.ends_with("_carpet")
        || base.ends_with("_sapling")
        || base.ends_with("_bed")
        || base.ends_with("_fence_gate")
        || base.ends_with("_sign")
        || base.ends_with("_wall_sign")
        || base.ends_with("_hanging_sign")
        || base.ends_with("_rail")
        || base.ends_with("_pressure_plate")
        || base.ends_with("_button")
        || base.starts_with("minecraft:potted_");
    if is_passable_base {
        return true;
    }
    if st.contains("waterlogged=true") {
        return false;
    }
    false
}

fn is_water_block_spec(st: &str) -> bool {
    let base = st.split('[').next().unwrap_or(st);
    base == "minecraft:water"
}

/// Loads all solid block coordinates into a compact 3D bitset (`SolidVoxelGrid`)
/// and records original landscape water coordinates.
pub fn load_solid_cache(host: &dyn ServerHost, room: &mut RoomState) {
    let (cmin, cmax) = room.map_config.aligned_clear_bounds();
    room.solid_blocks = SolidVoxelGrid::with_bounds(
        [cmin[0] - 8, cmin[1] - 4, cmin[2] - 8],
        [cmax[0] + 8, cmax[1] + 4, cmax[2] + 8],
    );
    room.original_water_blocks.clear();
    let Some(text) = read_map_rle(host, &room.active_map_id) else {
        return;
    };
    let mut count = 0usize;
    for (idx, line) in text.lines().enumerate() {
        if idx >= MAX_RLE_LINES {
            log::warn!("horizon_bedwars: map '{}' exceeded MAX_RLE_LINES", room.active_map_id);
            break;
        }
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let Some((min, max, blk)) = validate_rle_line(t) else {
            continue;
        };
        if is_water_block_spec(blk) {
            for x in min[0]..=max[0] {
                for y in min[1]..=max[1] {
                    for z in min[2]..=max[2] {
                        if room.original_water_blocks.len() < MAX_CACHE_VOXELS {
                            room.original_water_blocks.insert([x, y, z]);
                        }
                    }
                }
            }
            continue;
        }
        let base = blk.split('[').next().unwrap_or(blk);
        if is_passable_block_name(blk) || base.ends_with("_wool") {
            continue;
        }
        for x in min[0]..=max[0] {
            for y in min[1]..=max[1] {
                for z in min[2]..=max[2] {
                    if count < MAX_CACHE_VOXELS && room.solid_blocks.insert([x, y, z]) {
                        count += 1;
                    }
                }
            }
        }
    }
    if room.map_config.build_diamond_shrines {
        for &[cx, cy, cz] in &room.map_config.diamond_islands {
            for dz in -3i32..=3 {
                for dx in -3i32..=3 {
                    let dist = dx.abs() + dz.abs();
                    if dist <= 4 {
                        room.solid_blocks.insert([cx + dx, cy - 1, cz + dz]);
                    }
                    if dist <= 3 {
                        room.solid_blocks.insert([cx + dx, cy - 2, cz + dz]);
                    }
                    if dist <= 2 {
                        room.solid_blocks.insert([cx + dx, cy - 3, cz + dz]);
                    }
                }
            }
        }
    }
}

pub fn save_placed_blocks(host: &dyn ServerHost, room: &mut RoomState) {
    if !room.is_default {
        room.placed_dirty = false;
        return;
    }
    if let Ok(path) = ConfigPath::new(PLACED_FILE) {
        if room.placed_blocks.is_empty() {
            let _ = host.world_data_files().delete(&path);
        } else {
            let mut buf = String::with_capacity(room.placed_blocks.len() * 14);
            for p in &room.placed_blocks {
                use std::fmt::Write;
                let _ = writeln!(buf, "{} {} {}", p[0], p[1], p[2]);
            }
            let _ = host.world_data_files().write(&path, buf.as_bytes());
        }
    }
    if let Ok(path) = ConfigPath::new(PLACED_WATER_FILE) {
        if room.placed_water_blocks.is_empty() {
            let _ = host.world_data_files().delete(&path);
        } else {
            let mut buf = String::with_capacity(room.placed_water_blocks.len() * 14);
            for p in &room.placed_water_blocks {
                use std::fmt::Write;
                let _ = writeln!(buf, "{} {} {}", p[0], p[1], p[2]);
            }
            let _ = host.world_data_files().write(&path, buf.as_bytes());
        }
    }
    room.placed_dirty = false;
    room.last_saved_placed_nonzero = !room.placed_blocks.is_empty() || !room.placed_water_blocks.is_empty();
}

pub fn clear_placed_water(host: &mut dyn ServerHost, room: &mut RoomState) {
    if room.placed_water_blocks.is_empty() {
        return;
    }
    let dim = room.level_id.clone();
    let Some(level) = find_level(host, &dim) else {
        return;
    };
    let Some(water_key) = keys::block_key("minecraft:water") else {
        return;
    };
    let origins: Vec<[i32; 3]> = room.placed_water_blocks.drain().collect();
    let (bmin, bmax) = room.map_config.aligned_clear_bounds();
    let mut visited = std::collections::HashSet::new();
    let mut queue = std::collections::VecDeque::new();
    for origin in origins {
        if visited.insert(origin) {
            queue.push_back((origin, origin));
        }
        for d in [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1], [0, -1, 0]] {
            let np = [origin[0] + d[0], origin[1] + d[1], origin[2] + d[2]];
            if visited.insert(np) {
                queue.push_back((np, origin));
            }
        }
    }
    let mut cleared = 0usize;
    while let Some((pos, origin)) = queue.pop_front() {
        if cleared >= 4096 {
            break;
        }
        if pos[0] < bmin[0] || pos[0] > bmax[0] || pos[1] < bmin[1] || pos[1] > bmax[1] || pos[2] < bmin[2] || pos[2] > bmax[2] {
            continue;
        }
        if room.original_water_blocks.contains(&pos) {
            continue;
        }
        if (pos[0] - origin[0]).abs() > 10 || (pos[2] - origin[2]).abs() > 10 || (pos[1] - origin[1]) > 2 || (origin[1] - pos[1]) > 32 {
            continue;
        }
        if level.block(host, pos) == Some(water_key) {
            set_block(host, &dim, pos, "minecraft:air");
            cleared += 1;
            for d in [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1], [0, -1, 0], [0, 1, 0]] {
                let np = [pos[0] + d[0], pos[1] + d[1], pos[2] + d[2]];
                if visited.insert(np) {
                    queue.push_back((np, origin));
                }
            }
        }
    }
}

pub fn load_and_clear_placed_blocks(host: &mut dyn ServerHost, room: &mut RoomState) {
    if !room.is_default {
        room.placed_blocks.clear();
        room.placed_dirty = false;
        return;
    }
    let dim = room.level_id.clone();
    room.building_world = true;
    let mut cleared = 0usize;
    if let Ok(path) = ConfigPath::new(PLACED_FILE) {
        if let Ok(bytes) = host.world_data_files().read(&path) {
            let text = String::from_utf8(bytes).unwrap_or_default();
            for line in text.lines() {
                let mut parts = line.split_whitespace();
                let (Some(xs), Some(ys), Some(zs)) = (parts.next(), parts.next(), parts.next()) else {
                    continue;
                };
                if let (Ok(x), Ok(y), Ok(z)) = (xs.parse::<i32>(), ys.parse::<i32>(), zs.parse::<i32>()) {
                    set_block(host, &dim, [x, y, z], "minecraft:air");
                    cleared += 1;
                }
            }
            let _ = host.world_data_files().delete(&path);
        }
    }
    if let Ok(wpath) = ConfigPath::new(PLACED_WATER_FILE) {
        if let Ok(bytes) = host.world_data_files().read(&wpath) {
            let text = String::from_utf8(bytes).unwrap_or_default();
            for line in text.lines() {
                let mut parts = line.split_whitespace();
                let (Some(xs), Some(ys), Some(zs)) = (parts.next(), parts.next(), parts.next()) else {
                    continue;
                };
                if let (Ok(x), Ok(y), Ok(z)) = (xs.parse::<i32>(), ys.parse::<i32>(), zs.parse::<i32>()) {
                    room.placed_water_blocks.insert([x, y, z]);
                }
            }
            let _ = host.world_data_files().delete(&wpath);
        }
    }
    clear_placed_water(host, room);
    room.building_world = false;
    room.placed_blocks.clear();
    room.placed_dirty = false;
    room.last_saved_placed_nonzero = false;
    if cleared > 0 {
        let _ = host.messages().console_log(
            "horizon_bedwars",
            ConsoleLevel::Info,
            &format!("cleared {cleared} leftover placed blocks from previous session"),
        );
    }
}

fn finish_arena_setup(host: &mut dyn ServerHost, room: &mut RoomState) {
    let dim = room.level_id.clone();
    if room.solid_blocks.is_empty() {
        load_solid_cache(host, room);
    }
    load_and_clear_placed_blocks(host, room);
    room.building_world = true;
    clear_team_wool_sweep(host, room);
    if room.map_config.build_diamond_shrines {
        let islands = room.map_config.diamond_islands.clone();
        for [dx, dy, dz] in islands {
            build_diamond_shrine(host, &dim, dx, dy - 1, dz);
        }
    }
    let enabled = room.map_config.enabled_teams();
    for team in &enabled {
        place_team_bed(host, room, *team);
        place_team_chests(host, room, *team);
    }
    room.building_world = false;
    build_waiting_box(host, room);

    let radius = room.map_config.entity_radius();
    let origin = room.map_config.center_f64();
    clear_loose_arena_entities(host, &dim, origin, radius);
    crate::ai::clear_all_bots(host, room);
    spawn_arena_npcs(host, room);
    room.arena_built = true;

    if room.phase == GamePhase::Waiting {
        let wp = room.map_config.wait_pos();
        let bw_uuids: Vec<u128> = room.players.keys().copied().collect();
        for u in bw_uuids {
            if let Some(p) = host.player(u) {
                let _ = p.entity().teleport_to_level(host, &dim, wp, Some([0.0, 0.0]));
                let _ = p.set_game_mode(host, GameMode::Adventure);
                let _ = p.set_time(host, crate::model::FIXED_DAY_TICKS, false);
                let p_lang = crate::i18n::Lang::from_locale(p.locale(host).as_deref());
                crate::game::give_waiting_items(host, p, p_lang);
            }
        }
    }
    let npc_count = enabled.len() * 2;
    let _ = host.messages().console_log(
        "horizon_bedwars",
        ConsoleLevel::Info,
        &format!(
            "room '{}' [{}] map '{}' ready ({} teams, {} dia, {} em, {} NPCs, {} solid bitset, {} water)",
            room.room_id,
            room.level_id,
            room.active_map_id,
            enabled.len(),
            room.map_config.diamond_islands.len(),
            room.map_config.emerald_gens.len(),
            npc_count,
            room.solid_blocks.len(),
            room.original_water_blocks.len(),
        ),
    );
}

pub fn clear_map_marker_for(host: &dyn ServerHost, map_id: &str) {
    if !keys::is_safe_slug(map_id) {
        return;
    }
    if let Ok(path) = ConfigPath::new(&map_marker_name(map_id)) {
        let _ = host.world_data_files().delete(&path);
    }
}

fn read_map_marker(host: &dyn ServerHost, map_id: &str) -> Option<String> {
    if !keys::is_safe_slug(map_id) {
        return None;
    }
    ConfigPath::new(&map_marker_name(map_id))
        .ok()
        .and_then(|p| host.world_data_files().read(&p).ok())
        .and_then(|b| String::from_utf8(b).ok())
        .map(|s| s.trim().to_string())
}

fn write_map_marker(host: &dyn ServerHost, map_id: &str, sig: &str) {
    if !keys::is_safe_slug(map_id) {
        return;
    }
    if let Ok(path) = ConfigPath::new(&map_marker_name(map_id)) {
        let _ = host.world_data_files().write(&path, format!("{sig}\n").as_bytes());
    }
}

pub fn build_full_arena(host: &mut dyn ServerHost, room: &mut RoomState, global_default_map: &str, hub_tick: u64) -> bool {
    let dim = room.level_id.clone();
    if !room.map_config_loaded {
        let id = load_active_map_id(host, global_default_map);
        if let Some(cfg) = load_map_config_by_id(host, &id) {
            room.active_map_id = id;
            room.map_config = cfg;
        } else {
            room.active_map_id = DEFAULT_MAP_ID.to_string();
            room.map_config = MapConfig::default_map();
        }
        room.map_config_loaded = true;
    }

    let cur_bounds = room.map_config.aligned_clear_bounds();
    let (mut cmin, mut cmax) = cur_bounds;
    if let Some(prev) = room.prev_clear_bounds {
        let u = union_bounds((cmin, cmax), prev);
        cmin = u.0;
        cmax = u.1;
    }
    let desired_fl = (cmin, cmax);
    if room.arena_forceload_union != Some(desired_fl) {
        if cmd_ok(
            host,
            &format!("execute in {dim} run forceload add {} {} {} {}", cmin[0], cmin[2], cmax[0], cmax[2]),
        ) {
            room.arena_forceload_union = Some(desired_fl);
        }
    }
    let wait_floor = room.map_config.wait_floor_pos();
    let _ = set_block(host, &dim, wait_floor, "minecraft:white_stained_glass");
    if !block_matches(host, &dim, wait_floor, "minecraft:white_stained_glass") {
        if hub_tick > 0 && hub_tick % 40 == 0 {
            room.arena_forceload_union = None;
        }
        if hub_tick <= 5 || hub_tick % 20 == 0 {
            let _ = host.messages().console_log(
                "horizon_bedwars",
                ConsoleLevel::Warn,
                &format!("waiting for room '{}' chunks (tick {hub_tick})", room.room_id),
            );
        }
        return false;
    }

    let expected_sig = if let Some(ref cached) = room.cached_map_sig {
        cached.clone()
    } else {
        let sig = expected_map_signature(host, &room.active_map_id, &room.map_config);
        room.cached_map_sig = Some(sig.clone());
        sig
    };
    // Only the default room may reuse the persistent `map_<id>.done` marker!
    // Dynamic rooms always perform a clean chunked import into their fresh runtime level.
    if room.is_default
        && room.prev_clear_bounds.is_none()
        && !room.import_active
        && read_map_marker(host, &room.active_map_id).as_deref() == Some(expected_sig.as_str())
    {
        if hub_tick < 12 {
            return false;
        }
        room.arena_forceload_bounds = Some(cur_bounds);
        finish_arena_setup(host, room);
        return true;
    }

    if !room.import_active {
        let map_id = room.active_map_id.clone();
        let Some(text) = read_map_rle(host, &map_id) else {
            let _ = host.messages().console_log(
                "horizon_bedwars",
                ConsoleLevel::Error,
                &format!("missing map RLE for '{map_id}'"),
            );
            room.prev_clear_bounds = None;
            room.cached_map_sig = None;
            finish_arena_setup(host, room);
            return true;
        };
        let mut lines = Vec::new();
        // Dynamic rooms start completely empty (void generator), so skip air-clearing pass on fresh dynamic room!
        if room.is_default || room.prev_clear_bounds.is_some() {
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
        }
        let mut rejected = 0usize;
        for (idx, l) in text.lines().enumerate() {
            if idx >= MAX_RLE_LINES {
                log::warn!("horizon_bedwars: map '{map_id}' RLE truncated at MAX_RLE_LINES");
                break;
            }
            let t = l.trim();
            if t.is_empty() {
                continue;
            }
            match validate_rle_line(t) {
                Some((_, _, blk)) => {
                    let base = blk.split('[').next().unwrap_or(blk);
                    if !base.ends_with("_wool") {
                        lines.push(t.to_string());
                    }
                }
                None => rejected += 1,
            }
        }
        if rejected > 0 {
            log::warn!("horizon_bedwars: skipped {rejected} invalid/unsafe RLE lines in map '{map_id}'");
        }

        room.placed_blocks.clear();
        room.placed_water_blocks.clear();
        save_placed_blocks(host, room);
        let _ = host.messages().console_log(
            "horizon_bedwars",
            ConsoleLevel::Info,
            &format!("room '{}' importing '{map_id}': {} fill runs ({FILLS_PER_TICK}/tick)...", room.room_id, lines.len()),
        );

        room.import_lines = lines;
        room.import_cursor = 0;
        room.import_last_pct = 0;
        room.import_active = true;
    }

    let total = room.import_lines.len().max(1);
    let end = (room.import_cursor + FILLS_PER_TICK).min(room.import_lines.len());
    room.building_world = true;
    for i in room.import_cursor..end {
        let cmd = format!("execute in {dim} run fill {} replace", room.import_lines[i]);
        let _ = host.commands().run_command(&cmd);
    }
    room.building_world = false;
    room.import_cursor = end;

    let pct = ((end as u64 * 100) / total as u64) as u32;
    if pct / 25 > room.import_last_pct / 25 || end == total {
        room.import_last_pct = pct;
        let _ = host.messages().console_log(
            "horizon_bedwars",
            ConsoleLevel::Info,
            &format!("room '{}' importing '{}': {pct}% ({end}/{total})", room.room_id, room.active_map_id),
        );
    }

    if end >= room.import_lines.len() {
        room.import_lines.clear();
        room.import_lines.shrink_to_fit();
        room.import_active = false;
        if let Some((omin, omax)) = room.arena_forceload_union.take() {
            if omin != cur_bounds.0 || omax != cur_bounds.1 {
                let _ = host.commands().run_command(&format!(
                    "execute in {dim} run forceload remove {} {} {} {}",
                    omin[0], omin[2], omax[0], omax[2]
                ));
                let _ = host.commands().run_command(&format!(
                    "execute in {dim} run forceload add {} {} {} {}",
                    cur_bounds.0[0], cur_bounds.0[2], cur_bounds.1[0], cur_bounds.1[2]
                ));
            }
        }
        room.arena_forceload_bounds = Some(cur_bounds);
        room.arena_forceload_union = Some(cur_bounds);
        room.prev_clear_bounds = None;
        room.cached_map_sig = None;
        if room.is_default {
            let id = room.active_map_id.clone();
            write_map_marker(host, &id, &expected_sig);
        }
        finish_arena_setup(host, room);
        true
    } else {
        false
    }
}

pub fn clear_team_wool_sweep(host: &mut dyn ServerHost, room: &RoomState) {
    let dim = &room.level_id;
    let (cmin, cmax) = room.map_config.aligned_clear_bounds();
    let wy0 = (room.map_config.void_y as i32 + 1).max(cmin[1]);
    let wy1 = cmax[1];
    for wool in [
        "minecraft:red_wool",
        "minecraft:blue_wool",
        "minecraft:green_wool",
        "minecraft:yellow_wool",
        "minecraft:white_wool",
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
                        "execute in {dim} run fill {x} {y0} {z} {x1} {y1} {z1} minecraft:air replace {wool}"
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

pub fn clear_nether_portals_near(host: &mut dyn ServerHost, dim: &str, pos: [i32; 3]) {
    let _ = host.commands().run_command(&format!(
        "execute in {dim} run fill {} {} {} {} {} {} minecraft:air replace minecraft:nether_portal",
        pos[0] - 5, pos[1] - 5, pos[2] - 5, pos[0] + 5, pos[1] + 5, pos[2] + 5
    ));
}

pub fn clear_fire_in_box(host: &mut dyn ServerHost, dim: &str, center: [f64; 3], r: i32) {
    let cx = center[0].floor() as i32;
    let cy = center[1].floor() as i32;
    let cz = center[2].floor() as i32;
    let _ = host.commands().run_command(&format!(
        "execute in {dim} run fill {} {} {} {} {} {} minecraft:air replace minecraft:fire",
        cx - r, cy - r, cz - r, cx + r, cy + r, cz + r
    ));
    let _ = host.commands().run_command(&format!(
        "execute in {dim} run fill {} {} {} {} {} {} minecraft:air replace minecraft:soul_fire",
        cx - r, cy - r, cz - r, cx + r, cy + r, cz + r
    ));
}

pub fn reset_arena(host: &mut dyn ServerHost, room: &mut RoomState) {
    let dim = room.level_id.clone();
    room.building_world = true;
    let to_clear: Vec<[i32; 3]> = room.placed_blocks.drain().collect();
    for pos in to_clear {
        set_block(host, &dim, pos, "minecraft:air");
    }
    room.rescue_blocks.clear();
    clear_placed_water(host, room);
    clear_team_wool_sweep(host, room);
    room.placed_dirty = true;
    save_placed_blocks(host, room);
    let enabled = room.map_config.enabled_teams();
    for team in enabled {
        place_team_bed(host, room, team);
        place_team_chests(host, room, team);
    }
    room.building_world = false;
    build_waiting_box(host, room);

    let radius = room.map_config.entity_radius();
    let origin = room.map_config.center_f64();
    clear_loose_arena_entities(host, &dim, origin, radius);
    crate::ai::clear_all_bots(host, room);
    spawn_arena_npcs(host, room);
    room.arena_reset_dirty = false;
}

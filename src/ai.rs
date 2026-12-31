//! BedWars AI bots (`minecraft:mannequin`):
//! - Per-room isolated state (`RoomState`), configurable passive economy & stuck suicide timer
//! - Exact 3D Amanatides–Woo voxel DDA + sealed-face corner-pinch check + real-world `level.block()` verification
//!   (eliminates mining beds diagonally through 1-layer shells or stale caches!)
//! - Performance: native `EntityRef::teleport_to` / `LivingRef::set_hand_item` / `remove`, idle `tp` skipping,
//!   shared single entity/item snapshot, reusable `AstarScratch`, staggered repath budget, goal-delta skipping.
use crate::arena::{cmd_ok, is_passable_block_name, is_protected_build_cell, set_block};
use crate::config::ServerConfig;
use crate::game::{
    break_team_bed, broadcast_room_i18n, end_match, give_or_drop_diamonds, resolve_valid_killer,
    send_bedwars_sidebar, spawn_bridge_egg_at, spawn_rescue_platform_at, team_base_xp_per_tick,
};
use crate::i18n::{Lang, resolve_lang, tr};
use crate::keys;
use crate::model::{
    ATTACKER_MEMORY_TICKS, AstarNode, Attacker, BotRole, BotState, DeferredHostAction, GamePhase,
    HubState, PlayerZone, RoomState, TeamColor, XP_PER_EMERALD, XP_PER_GOLD, XP_PER_IRON,
};
use crate::storage::{find_level, save_player_record, update_showcase_summary};
use mod_api::{EntityRef, Hand, ItemStack, LevelRef, RemovalReason, ServerHost, SoundSource};
use std::collections::{HashMap, VecDeque};

const MAX_REPATHS_PER_BOT_TICK: usize = 3;

pub fn will_spawn_any_bot(room: &RoomState) -> bool {
    if !room.ai_enabled {
        return false;
    }
    let target = room.effective_team_size() as usize;
    for team in room.map_config.enabled_teams() {
        let humans = room.players.values().filter(|p| p.team == team).count();
        if humans > 0 && !room.fill_player_team {
            continue;
        }
        if target > humans {
            return true;
        }
    }
    false
}

#[inline]
fn passable(room: &RoomState, pos: [i32; 3]) -> bool {
    !room.is_solid(pos)
}

#[inline]
fn headroom_ok(room: &RoomState, feet: [i32; 3]) -> bool {
    passable(room, feet) && passable(room, [feet[0], feet[1] + 1, feet[2]])
}

#[inline]
fn has_ground(room: &RoomState, feet: [i32; 3]) -> bool {
    room.is_solid([feet[0], feet[1] - 1, feet[2]])
}

#[inline]
fn heuristic(a: [i32; 3], b: [i32; 3]) -> i32 {
    ((a[0] - b[0]).abs() + (a[1] - b[1]).abs() * 2 + (a[2] - b[2]).abs()) * 10
}

#[inline]
fn can_mine_through_cell(room: &RoomState, feet: [i32; 3]) -> bool {
    let head = [feet[0], feet[1] + 1, feet[2]];
    let feet_ok = !room.is_solid(feet) || room.placed_blocks.contains(&feet);
    let head_ok = !room.is_solid(head) || room.placed_blocks.contains(&head);
    feet_ok && head_ok && (room.placed_blocks.contains(&feet) || room.placed_blocks.contains(&head))
}

#[inline]
fn dist2_xz(a: [f64; 3], b: [f64; 3]) -> f64 {
    let dx = a[0] - b[0];
    let dz = a[2] - b[2];
    dx * dx + dz * dz
}

/// Checks real world block solidity (used for authoritative bed LOS verification to defeat cache desync!).
#[inline]
fn is_real_solid_block(host: &dyn ServerHost, level: Option<LevelRef>, cell: [i32; 3]) -> bool {
    let Some(lvl) = level else {
        return false;
    };
    let Some(bk) = lvl.block(host, cell) else {
        // Fail-closed: if chunk/block cannot be read while checking a bed ray, treat as blocked!
        return true;
    };
    let id = bk.id(host);
    !is_passable_block_name(&id)
}

#[inline]
fn is_cell_blocking(
    host: &dyn ServerHost,
    level: Option<LevelRef>,
    room: &RoomState,
    cell: [i32; 3],
    verify_world: bool,
) -> bool {
    if room.is_solid(cell) {
        return true;
    }
    if verify_world {
        return is_real_solid_block(host, level, cell);
    }
    false
}

/// Exact 3D Amanatides–Woo voxel DDA raycast with supercover corner-pinch checks.
/// Stops on the first solid voxel along `from -> to` (excluding `ignore_a` / `ignore_b`).
fn first_solid_along_ray_dda(
    host: &dyn ServerHost,
    level: Option<LevelRef>,
    room: &RoomState,
    from: [f64; 3],
    to: [f64; 3],
    ignore_a: Option<[i32; 3]>,
    ignore_b: Option<[i32; 3]>,
    verify_world: bool,
) -> Option<[i32; 3]> {
    let mut x = from[0].floor() as i32;
    let mut y = from[1].floor() as i32;
    let mut z = from[2].floor() as i32;
    let ex = to[0].floor() as i32;
    let ey = to[1].floor() as i32;
    let ez = to[2].floor() as i32;

    let dx = to[0] - from[0];
    let dy = to[1] - from[1];
    let dz = to[2] - from[2];

    let step_x = if dx > 0.0 { 1 } else if dx < 0.0 { -1 } else { 0 };
    let step_y = if dy > 0.0 { 1 } else if dy < 0.0 { -1 } else { 0 };
    let step_z = if dz > 0.0 { 1 } else if dz < 0.0 { -1 } else { 0 };

    let t_delta_x = if step_x != 0 { (1.0 / dx).abs() } else { f64::INFINITY };
    let t_delta_y = if step_y != 0 { (1.0 / dy).abs() } else { f64::INFINITY };
    let t_delta_z = if step_z != 0 { (1.0 / dz).abs() } else { f64::INFINITY };

    let mut t_max_x = if step_x > 0 {
        ((x + 1) as f64 - from[0]) * t_delta_x
    } else if step_x < 0 {
        (from[0] - x as f64) * t_delta_x
    } else {
        f64::INFINITY
    };
    let mut t_max_y = if step_y > 0 {
        ((y + 1) as f64 - from[1]) * t_delta_y
    } else if step_y < 0 {
        (from[1] - y as f64) * t_delta_y
    } else {
        f64::INFINITY
    };
    let mut t_max_z = if step_z > 0 {
        ((z + 1) as f64 - from[2]) * t_delta_z
    } else if step_z < 0 {
        (from[2] - z as f64) * t_delta_z
    } else {
        f64::INFINITY
    };

    let check = |cell: [i32; 3]| -> bool {
        if Some(cell) == ignore_a || Some(cell) == ignore_b {
            return false;
        }
        is_cell_blocking(host, level, room, cell, verify_world)
    };

    const EPS: f64 = 1e-4;
    for _ in 0..96 {
        if x == ex && y == ey && z == ez {
            break;
        }
        let t_min = t_max_x.min(t_max_y).min(t_max_z);
        if t_min > 1.0 + EPS {
            break;
        }
        let adv_x = step_x != 0 && (t_max_x - t_min).abs() <= EPS;
        let adv_y = step_y != 0 && (t_max_y - t_min).abs() <= EPS;
        let adv_z = step_z != 0 && (t_max_z - t_min).abs() <= EPS;

        // Corner-pinch supercover: if crossing an edge/corner between voxels, check face-adjacent neighbors!
        let (px, py, pz) = (x, y, z);
        if adv_x && adv_z {
            let side_a = [px + step_x, py, pz];
            let side_b = [px, py, pz + step_z];
            if check(side_a) {
                return Some(side_a);
            }
            if check(side_b) {
                return Some(side_b);
            }
        }
        if adv_x && adv_y {
            let side_a = [px + step_x, py, pz];
            let side_b = [px, py + step_y, pz];
            if check(side_a) {
                return Some(side_a);
            }
            if check(side_b) {
                return Some(side_b);
            }
        }
        if adv_y && adv_z {
            let side_a = [px, py + step_y, pz];
            let side_b = [px, py, pz + step_z];
            if check(side_a) {
                return Some(side_a);
            }
            if check(side_b) {
                return Some(side_b);
            }
        }

        if adv_x {
            x += step_x;
            t_max_x += t_delta_x;
        }
        if adv_y {
            y += step_y;
            t_max_y += t_delta_y;
        }
        if adv_z {
            z += step_z;
            t_max_z += t_delta_z;
        }
        let cell = [x, y, z];
        if check(cell) {
            return Some(cell);
        }
    }
    None
}

/// Strictly verifies whether a bot at `eye` has a legal, non-occluded, non-corner-pinched
/// line of sight to at least one exposed half of `bed_blocks`.
/// Returns `Ok(())` only if mining the bed is genuinely allowed; otherwise returns
/// `Err(Option<placed_block_to_mine_first>)`.
fn verify_bed_mining_los(
    host: &dyn ServerHost,
    level: Option<LevelRef>,
    room: &RoomState,
    eye: [f64; 3],
    bed_blocks: [[i32; 3]; 2],
) -> Result<(), Option<[i32; 3]>> {
    let mut best_placed_blocker: Option<(f64, [i32; 3])> = None;

    for b in bed_blocks {
        let aim = [b[0] as f64 + 0.5, b[1] as f64 + 0.4, b[2] as f64 + 0.5];
        let dx = eye[0] - aim[0];
        let dy = eye[1] - aim[1];
        let dz = eye[2] - aim[2];
        let d2 = dx * dx + dy * dy + dz * dz;
        if d2 > 4.2 * 4.2 {
            continue;
        }

        // 1. Sealed-face guard: if ALL face-adjacent cells of this bed half facing the bot are solid
        //    (e.g. a classic 1-layer BedWars shell with no corner blocks), NEVER allow diagonal corner mining!
        let mut facing_neighbors = Vec::with_capacity(3);
        let sx = if eye[0] >= (b[0] + 1) as f64 { 1 } else if eye[0] < b[0] as f64 { -1 } else { 0 };
        let sy = if eye[1] >= (b[1] + 1) as f64 { 1 } else if eye[1] < b[1] as f64 { -1 } else { 0 };
        let sz = if eye[2] >= (b[2] + 1) as f64 { 1 } else if eye[2] < b[2] as f64 { -1 } else { 0 };
        if sx != 0 {
            let n = [b[0] + sx, b[1], b[2]];
            if n != bed_blocks[0] && n != bed_blocks[1] { facing_neighbors.push(n); }
        }
        if sy != 0 {
            let n = [b[0], b[1] + sy, b[2]];
            if n != bed_blocks[0] && n != bed_blocks[1] { facing_neighbors.push(n); }
        }
        if sz != 0 {
            let n = [b[0], b[1], b[2] + sz];
            if n != bed_blocks[0] && n != bed_blocks[1] { facing_neighbors.push(n); }
        }
        if !facing_neighbors.is_empty() {
            let all_sealed = facing_neighbors
                .iter()
                .all(|&n| is_cell_blocking(host, level, room, n, true));
            if all_sealed {
                for n in facing_neighbors {
                    if room.placed_blocks.contains(&n) {
                        let nd2 = (eye[0] - (n[0] as f64 + 0.5)).powi(2)
                            + (eye[1] - (n[1] as f64 + 0.5)).powi(2)
                            + (eye[2] - (n[2] as f64 + 0.5)).powi(2);
                        if best_placed_blocker.is_none_or(|(bd, _)| nd2 < bd) {
                            best_placed_blocker = Some((nd2, n));
                        }
                    }
                }
                continue;
            }
        }

        // 2. Exact 3D Amanatides–Woo DDA + real-world block check!
        match first_solid_along_ray_dda(
            host,
            level,
            room,
            eye,
            aim,
            Some(bed_blocks[0]),
            Some(bed_blocks[1]),
            true,
        ) {
            None => return Ok(()),
            Some(blocker) => {
                if room.placed_blocks.contains(&blocker) {
                    let bd2 = (eye[0] - (blocker[0] as f64 + 0.5)).powi(2)
                        + (eye[1] - (blocker[1] as f64 + 0.5)).powi(2)
                        + (eye[2] - (blocker[2] as f64 + 0.5)).powi(2);
                    if best_placed_blocker.is_none_or(|(bd, _)| bd2 < bd) {
                        best_placed_blocker = Some((bd2, blocker));
                    }
                }
            }
        }
    }

    Err(best_placed_blocker.map(|(_, p)| p))
}

/// Fast bounded 3D A* pathfinder reusing `room.astar_scratch` (zero repeated heap/map allocations!).
fn find_path_3d(
    room: &mut RoomState,
    start: [i32; 3],
    goal: [i32; 3],
    flank_bias: usize,
    can_bridge: bool,
    mine_penalty: i32,
) -> VecDeque<[i32; 3]> {
    let mut start = start;
    if !headroom_ok(room, start)
        && !can_mine_through_cell(room, start)
        && headroom_ok(room, [start[0], start[1] + 1, start[2]])
    {
        start[1] += 1;
    }
    if !headroom_ok(room, start) && !can_mine_through_cell(room, start) {
        return VecDeque::new();
    }

    let min_x = room.map_config.build_bounds.min[0] - 8;
    let max_x = room.map_config.build_bounds.max[0] + 8;
    let min_z = room.map_config.build_bounds.min[2] - 8;
    let max_z = room.map_config.build_bounds.max[2] + 8;
    let bridge_min_y = (room.map_config.void_y as i32 + 6).max(room.map_config.build_bounds.min[1]);
    let bridge_max_y = room.map_config.build_bounds.max[1].max(room.map_config.center[1] + 24);
    let max_nodes = room.map_config.astar_max_nodes.clamp(400, 3200);

    let base_dirs = [[1i32, 0], [-1, 0], [0, 1], [0, -1]];
    let dirs = [
        base_dirs[flank_bias % 4],
        base_dirs[(flank_bias + 1) % 4],
        base_dirs[(flank_bias + 2) % 4],
        base_dirs[(flank_bias + 3) % 4],
    ];

    // Take scratch out temporarily so we can borrow `room` immutably inside the loop!
    let mut scratch = std::mem::take(&mut room.astar_scratch);
    scratch.clear();
    scratch.g_score.insert(start, 0);
    scratch.open.push(AstarNode {
        f: heuristic(start, goal),
        g: 0,
        pos: start,
    });

    let mut best_pos = start;
    let mut best_h = heuristic(start, goal);
    let mut expanded = 0usize;

    while let Some(cur) = scratch.open.pop() {
        let p = cur.pos;
        if let Some(&known) = scratch.g_score.get(&p) {
            if cur.g > known {
                continue;
            }
        }
        let h_cur = heuristic(p, goal);
        if h_cur < best_h {
            best_h = h_cur;
            best_pos = p;
        }
        if (p[0] - goal[0]).abs() <= 1 && (p[2] - goal[2]).abs() <= 1 && (p[1] - goal[1]).abs() <= 2 {
            best_pos = p;
            break;
        }
        expanded += 1;
        if expanded >= max_nodes {
            break;
        }

        for (dir_idx, &[dx, dz]) in dirs.iter().enumerate() {
            let nx = p[0] + dx;
            let nz = p[2] + dz;
            if nx < min_x || nx > max_x || nz < min_z || nz > max_z {
                continue;
            }
            let bias_cost = if (flank_bias % 3 == 1 && dir_idx == 1) || (flank_bias % 3 == 2 && dir_idx == 2) {
                0
            } else {
                1
            };

            let flat = [nx, p[1], nz];
            if headroom_ok(room, flat) {
                let grounded = has_ground(room, flat);
                let is_bed_cell = room.team_of_bed(flat).is_some();
                let step_cost = if grounded {
                    10 + bias_cost + if is_bed_cell { 18 } else { 0 }
                } else if can_bridge && p[1] >= bridge_min_y && p[1] <= bridge_max_y {
                    34
                } else {
                    9999
                };
                if step_cost < 9999 {
                    let ng = cur.g + step_cost;
                    if ng < *scratch.g_score.get(&flat).unwrap_or(&i32::MAX) {
                        scratch.g_score.insert(flat, ng);
                        scratch.came_from.insert(flat, p);
                        scratch.open.push(AstarNode { f: ng + heuristic(flat, goal), g: ng, pos: flat });
                    }
                }
            } else if can_mine_through_cell(room, flat) {
                let ng = cur.g + mine_penalty.clamp(20, 2000);
                if ng < *scratch.g_score.get(&flat).unwrap_or(&i32::MAX) {
                    scratch.g_score.insert(flat, ng);
                    scratch.came_from.insert(flat, p);
                    scratch.open.push(AstarNode { f: ng + heuristic(flat, goal), g: ng, pos: flat });
                }
            }

            let up = [nx, p[1] + 1, nz];
            if up[1] <= bridge_max_y
                && passable(room, [p[0], p[1] + 2, p[2]])
                && headroom_ok(room, up)
                && (has_ground(room, up) || (can_bridge && up[1] >= bridge_min_y))
            {
                let cost = if has_ground(room, up) { 18 } else { 44 };
                let ng = cur.g + cost;
                if ng < *scratch.g_score.get(&up).unwrap_or(&i32::MAX) {
                    scratch.g_score.insert(up, ng);
                    scratch.came_from.insert(up, p);
                    scratch.open.push(AstarNode { f: ng + heuristic(up, goal), g: ng, pos: up });
                }
            }

            if headroom_ok(room, flat) {
                for drop in 1i32..=10 {
                    let down = [nx, p[1] - drop, nz];
                    if down[1] < room.map_config.build_bounds.min[1]
                        || down[1] < room.map_config.void_y as i32 + 2
                    {
                        break;
                    }
                    if !passable(room, down) {
                        break;
                    }
                    if headroom_ok(room, down)
                        && (has_ground(room, down) || (can_bridge && drop == 1 && down[1] >= bridge_min_y))
                    {
                        let cost = if has_ground(room, down) {
                            if drop <= 2 { 14 + drop * 2 } else { 20 + drop * 5 }
                        } else {
                            40
                        };
                        let ng = cur.g + cost;
                        if ng < *scratch.g_score.get(&down).unwrap_or(&i32::MAX) {
                            scratch.g_score.insert(down, ng);
                            scratch.came_from.insert(down, p);
                            scratch.open.push(AstarNode { f: ng + heuristic(down, goal), g: ng, pos: down });
                        }
                        break;
                    }
                }
            }
        }
    }

    let result = if best_pos == start {
        VecDeque::new()
    } else {
        let mut path = Vec::new();
        let mut cur = best_pos;
        while cur != start {
            path.push(cur);
            match scratch.came_from.get(&cur) {
                Some(&prev) => cur = prev,
                None => break,
            }
        }
        path.reverse();
        VecDeque::from(path)
    };
    room.astar_scratch = scratch;
    result
}

pub fn clear_all_bots(host: &mut dyn ServerHost, room: &mut RoomState) {
    let radius = room.map_config.entity_radius();
    let origin = room.map_config.center_f64();
    let dim = &room.level_id;
    let _ = host.commands().run_command(&format!(
        "execute in {dim} positioned {:.1} {:.1} {:.1} run kill @e[tag=bw_ai,distance=..{radius}]",
        origin[0], origin[1], origin[2]
    ));
    room.bots.clear();
}

fn bot_gear_ids(tier: u8, armor_tier: u8) -> (&'static str, &'static str, &'static str, bool) {
    let sword = match tier {
        0 => "minecraft:wooden_sword",
        1 => "minecraft:stone_sword",
        2 => "minecraft:iron_sword",
        3 => "minecraft:diamond_sword",
        _ => "minecraft:netherite_sword",
    };
    let (legs, boots, dyed_legs) = match armor_tier {
        0 => ("minecraft:leather_leggings", "minecraft:leather_boots", true),
        1 => ("minecraft:chainmail_leggings", "minecraft:chainmail_boots", false),
        2 => ("minecraft:iron_leggings", "minecraft:iron_boots", false),
        3 => ("minecraft:diamond_leggings", "minecraft:diamond_boots", false),
        _ => ("minecraft:netherite_leggings", "minecraft:netherite_boots", false),
    };
    (sword, legs, boots, dyed_legs)
}

fn tool_item_id(kind: &str, tier: u8) -> Option<&'static str> {
    match (kind, tier) {
        ("pick", 1) => Some("minecraft:wooden_pickaxe"),
        ("pick", 2) => Some("minecraft:stone_pickaxe"),
        ("pick", 3) => Some("minecraft:iron_pickaxe"),
        ("pick", 4) => Some("minecraft:diamond_pickaxe"),
        ("pick", 5) => Some("minecraft:netherite_pickaxe"),
        ("axe", 1) => Some("minecraft:wooden_axe"),
        ("axe", 2) => Some("minecraft:stone_axe"),
        ("axe", 3) => Some("minecraft:iron_axe"),
        ("axe", 4) => Some("minecraft:diamond_axe"),
        ("axe", 5) => Some("minecraft:netherite_axe"),
        ("shears", 1) => Some("minecraft:shears"),
        _ => None,
    }
}

fn equip_snbt(id: &str, dyed_rgb: Option<i32>, sharp: u8, prot: u8) -> String {
    let mut comps: Vec<String> = vec!["\"minecraft:unbreakable\":{}".to_string()];
    if let Some(rgb) = dyed_rgb {
        comps.push(format!("\"minecraft:dyed_color\":{}", rgb & 0x00FF_FFFF));
    }
    let mut ench = Vec::new();
    if sharp > 0 {
        ench.push(format!("\"minecraft:sharpness\":{sharp}"));
    }
    if prot > 0 {
        ench.push(format!("\"minecraft:protection\":{prot}"));
    }
    if !ench.is_empty() {
        comps.push(format!("\"minecraft:enchantments\":{{{}}}", ench.join(",")));
    }
    format!("{{id:\"{id}\",count:1,components:{{{}}}}}", comps.join(","))
}

/// Fast native `EntityRef::teleport_to` with idle-move skipping!
fn move_bot_native(
    host: &mut dyn ServerHost,
    room: &mut RoomState,
    idx: usize,
    ent: Option<EntityRef>,
    tx: f64,
    ty: f64,
    tz: f64,
    yaw: f32,
) {
    let b = &room.bots[idx];
    let d2 = (b.last_sent_pos[0] - tx).powi(2)
        + (b.last_sent_pos[1] - ty).powi(2)
        + (b.last_sent_pos[2] - tz).powi(2);
    let dyaw = (b.last_sent_yaw - yaw).abs();
    if d2 < 0.002 && dyaw < 2.0 {
        return;
    }
    let moved = if let Some(e) = ent {
        e.teleport_to(host, [tx, ty, tz], Some([yaw, 0.0]))
    } else {
        false
    };
    if !moved {
        let dim = &room.level_id;
        let origin = room.map_config.center_f64();
        let radius = room.map_config.entity_radius();
        let tag = &room.bots[idx].tag;
        let _ = host.commands().run_command(&format!(
            "execute in {dim} positioned {:.1} {:.1} {:.1} run tp @e[tag={tag},limit=1,distance=..{radius}] {:.2} {:.2} {:.2} {:.1} 0",
            origin[0], origin[1], origin[2], tx, ty, tz, yaw
        ));
    }
    let bm = &mut room.bots[idx];
    bm.pos = [tx, ty, tz];
    bm.last_sent_pos = [tx, ty, tz];
    bm.last_sent_yaw = yaw;
}

/// Native `LivingRef::set_hand_item` avoiding string `@e[tag=...]` command parsing!
fn set_bot_mainhand(
    host: &mut dyn ServerHost,
    room: &mut RoomState,
    idx: usize,
    ent: Option<EntityRef>,
    item_id: &'static str,
    ench: &[(&str, u8)],
) {
    if room.bots[idx].last_held_item == item_id {
        return;
    }
    if let Some(e) = ent {
        if let Some(lv) = host.living(e) {
            if let Some(stack) = keys::make_equipment(host, item_id, None, ench) {
                if lv.set_hand_item(host, Hand::Main, Some(stack)).is_ok() {
                    room.bots[idx].last_held_item = item_id;
                    return;
                }
            }
        }
    }
    let dim = &room.level_id;
    let origin = room.map_config.center_f64();
    let radius = room.map_config.entity_radius();
    let tag = &room.bots[idx].tag;
    let ench_snbt = if ench.is_empty() {
        "[minecraft:unbreakable={}]".to_string()
    } else {
        let pairs: Vec<String> = ench.iter().map(|(k, v)| format!("\"{k}\":{v}")).collect();
        format!("[minecraft:unbreakable={{}},minecraft:enchantments={{{}}}]", pairs.join(","))
    };
    let _ = host.commands().run_command(&format!(
        "execute in {dim} positioned {:.1} {:.1} {:.1} run item replace entity @e[tag={tag},limit=1,distance=..{radius}] weapon.mainhand with {item_id}{ench_snbt}",
        origin[0], origin[1], origin[2]
    ));
    room.bots[idx].last_held_item = item_id;
}

pub fn spawn_bot_entity(host: &mut dyn ServerHost, room: &RoomState, bot: &BotState) -> (bool, Option<u32>) {
    let Some(tc) = room.map_config.team(bot.team) else {
        return (false, None);
    };
    let dim = &room.level_id;
    let radius = room.map_config.entity_radius();
    let origin = room.map_config.center_f64();
    let (_, [yaw, _]) = tc.spawn_pos();
    // Spawn directly at the precomputed horizontal-row position `bot.pos` (not stacked at `tc.spawn_pos()`!).
    let spawn = bot.pos;
    let rgb = keys::team_dyed_rgb(bot.team);
    let up = room.team_state(bot.team).upgrades;
    let (sword, legs, boots, dyed_legs) = bot_gear_ids(bot.tier, bot.armor_tier);
    let mainhand = equip_snbt(sword, None, up.sharpness, 0);
    let head = equip_snbt("minecraft:leather_helmet", Some(rgb), 0, up.protection);
    let chest = equip_snbt("minecraft:leather_chestplate", Some(rgb), 0, up.protection);
    let legs_s = equip_snbt(legs, dyed_legs.then_some(rgb), 0, up.protection);
    let feet_s = equip_snbt(boots, dyed_legs.then_some(rgb), 0, up.protection);
    let label = keys::snbt_escape(&bot.name);
    let color = bot.team.text_color();
    let tag = &bot.tag;
    let team_id = bot.team.id();

    let _ = host.commands().run_command(&format!(
        "execute in {dim} positioned {:.1} {:.1} {:.1} run kill @e[tag={tag},distance=..{radius}]",
        origin[0], origin[1], origin[2]
    ));
    let cmd = format!(
        "execute in {dim} run summon minecraft:mannequin {:.2} {:.2} {:.2} {{PersistenceRequired:1b,hide_description:1b,Rotation:[{:.1}f,0.0f],Tags:[\"bw_ai\",\"bw_ai_{team_id}\",\"{tag}\"],CustomName:{{\"text\":\"{label}\",\"color\":\"{color}\",\"bold\":true}},CustomNameVisible:1b,drop_chances:{{mainhand:0.0f,offhand:0.0f,head:0.0f,chest:0.0f,legs:0.0f,feet:0.0f}},equipment:{{mainhand:{mainhand},head:{head},chest:{chest},legs:{legs_s},feet:{feet_s}}}}}",
        spawn[0], spawn[1], spawn[2], yaw
    );
    crate::clear_join_buffer(dim);
    let ok = cmd_ok(host, &cmd);
    let eid = if ok {
        crate::take_last_join_id(dim, "minecraft:mannequin").or_else(|| {
            find_level(host, dim)
                .and_then(|l| l.all_entities(host))
                .and_then(|ents| {
                    ents.into_iter()
                        .find(|e| e.tags(host).is_some_and(|ts| ts.iter().any(|t| t == tag)))
                        .map(|e| e.id())
                })
        })
    } else {
        log::warn!("horizon_bedwars: failed summoning bot {tag} in {dim}");
        None
    };
    (ok, eid)
}

pub fn refresh_single_bot_gear(
    host: &mut dyn ServerHost,
    room: &mut RoomState,
    idx: usize,
    ent_opt: Option<EntityRef>,
) {
    let (team, tier, armor_tier, alive_ok) = match room.bots.get(idx) {
        Some(b) => (b.team, b.tier, b.armor_tier, !b.eliminated && b.alive_entity),
        None => return,
    };
    if !alive_ok {
        return;
    }
    let rgb = keys::team_dyed_rgb(team);
    let up = room.team_state(team).upgrades;
    let (sword, legs, boots, dyed_legs) = bot_gear_ids(tier, armor_tier);
    let sharp_e: Vec<(&str, u8)> = if up.sharpness > 0 { vec![("minecraft:sharpness", up.sharpness)] } else { vec![] };
    let prot_e: Vec<(&str, u8)> = if up.protection > 0 { vec![("minecraft:protection", up.protection)] } else { vec![] };

    if let Some(ent) = ent_opt {
        if let Some(lv) = host.living(ent) {
            if let Some(s) = keys::make_equipment(host, sword, None, &sharp_e) {
                let _ = lv.set_equipment(host, mod_api::EquipmentSlot::MainHand, Some(s));
            }
            if let Some(h) = keys::make_equipment(host, "minecraft:leather_helmet", Some(rgb), &prot_e) {
                let _ = lv.set_equipment(host, mod_api::EquipmentSlot::Head, Some(h));
            }
            if let Some(c) = keys::make_equipment(host, "minecraft:leather_chestplate", Some(rgb), &prot_e) {
                let _ = lv.set_equipment(host, mod_api::EquipmentSlot::Chest, Some(c));
            }
            if let Some(l) = keys::make_equipment(host, legs, dyed_legs.then_some(rgb), &prot_e) {
                let _ = lv.set_equipment(host, mod_api::EquipmentSlot::Legs, Some(l));
            }
            if let Some(f) = keys::make_equipment(host, boots, dyed_legs.then_some(rgb), &prot_e) {
                let _ = lv.set_equipment(host, mod_api::EquipmentSlot::Feet, Some(f));
            }
            room.bots[idx].last_held_item = sword;
            return;
        }
    }
    // Fallback via command if entity handle is unavailable on this tick.
    let dim = &room.level_id;
    let radius = room.map_config.entity_radius();
    let origin = room.map_config.center_f64();
    let tag = &room.bots[idx].tag;
    let ench_s = if up.sharpness > 0 {
        format!("[minecraft:unbreakable={{}},minecraft:enchantments={{\"minecraft:sharpness\":{}}}]", up.sharpness)
    } else {
        "[minecraft:unbreakable={}]".to_string()
    };
    let ench_p = if up.protection > 0 {
        format!("[minecraft:unbreakable={{}},minecraft:dyed_color={rgb},minecraft:enchantments={{\"minecraft:protection\":{}}}]", up.protection)
    } else {
        format!("[minecraft:unbreakable={{}},minecraft:dyed_color={rgb}]")
    };
    let ench_mp = if up.protection > 0 {
        format!("[minecraft:unbreakable={{}},minecraft:enchantments={{\"minecraft:protection\":{}}}]", up.protection)
    } else {
        "[minecraft:unbreakable={}]".to_string()
    };
    let l_comp = if dyed_legs { &ench_p } else { &ench_mp };
    let _ = host.commands().run_command(&format!(
        "execute in {dim} positioned {:.1} {:.1} {:.1} run item replace entity @e[tag={tag},limit=1,distance=..{radius}] weapon.mainhand with {sword}{ench_s}",
        origin[0], origin[1], origin[2]
    ));
    let _ = host.commands().run_command(&format!(
        "execute in {dim} positioned {:.1} {:.1} {:.1} run item replace entity @e[tag={tag},limit=1,distance=..{radius}] armor.head with minecraft:leather_helmet{ench_p}",
        origin[0], origin[1], origin[2]
    ));
    let _ = host.commands().run_command(&format!(
        "execute in {dim} positioned {:.1} {:.1} {:.1} run item replace entity @e[tag={tag},limit=1,distance=..{radius}] armor.chest with minecraft:leather_chestplate{ench_p}",
        origin[0], origin[1], origin[2]
    ));
    let _ = host.commands().run_command(&format!(
        "execute in {dim} positioned {:.1} {:.1} {:.1} run item replace entity @e[tag={tag},limit=1,distance=..{radius}] armor.legs with {legs}{l_comp}",
        origin[0], origin[1], origin[2]
    ));
    let _ = host.commands().run_command(&format!(
        "execute in {dim} positioned {:.1} {:.1} {:.1} run item replace entity @e[tag={tag},limit=1,distance=..{radius}] armor.feet with {boots}{l_comp}",
        origin[0], origin[1], origin[2]
    ));
    room.bots[idx].last_held_item = sword;
}

pub fn refresh_team_bot_gear(host: &mut dyn ServerHost, room: &RoomState, team: TeamColor) {
    let dim = &room.level_id;
    let radius = room.map_config.entity_radius();
    let origin = room.map_config.center_f64();
    let rgb = keys::team_dyed_rgb(team);
    let up = room.team_state(team).upgrades;
    for bot in room.bots.iter().filter(|b| b.team == team && !b.eliminated && b.alive_entity) {
        let (sword, legs, boots, dyed_legs) = bot_gear_ids(bot.tier, bot.armor_tier);
        let ench_s = if up.sharpness > 0 {
            format!("[minecraft:unbreakable={{}},minecraft:enchantments={{\"minecraft:sharpness\":{}}}]", up.sharpness)
        } else {
            "[minecraft:unbreakable={}]".to_string()
        };
        let ench_p = if up.protection > 0 {
            format!("[minecraft:unbreakable={{}},minecraft:dyed_color={rgb},minecraft:enchantments={{\"minecraft:protection\":{}}}]", up.protection)
        } else {
            format!("[minecraft:unbreakable={{}},minecraft:dyed_color={rgb}]")
        };
        let ench_mp = if up.protection > 0 {
            format!("[minecraft:unbreakable={{}},minecraft:enchantments={{\"minecraft:protection\":{}}}]", up.protection)
        } else {
            "[minecraft:unbreakable={}]".to_string()
        };
        let l_comp = if dyed_legs { &ench_p } else { &ench_mp };
        let _ = host.commands().run_command(&format!(
            "execute in {dim} positioned {:.1} {:.1} {:.1} run item replace entity @e[tag={},limit=1,distance=..{radius}] weapon.mainhand with {sword}{ench_s}",
            origin[0], origin[1], origin[2], bot.tag
        ));
        let _ = host.commands().run_command(&format!(
            "execute in {dim} positioned {:.1} {:.1} {:.1} run item replace entity @e[tag={},limit=1,distance=..{radius}] armor.head with minecraft:leather_helmet{ench_p}",
            origin[0], origin[1], origin[2], bot.tag
        ));
        let _ = host.commands().run_command(&format!(
            "execute in {dim} positioned {:.1} {:.1} {:.1} run item replace entity @e[tag={},limit=1,distance=..{radius}] armor.chest with minecraft:leather_chestplate{ench_p}",
            origin[0], origin[1], origin[2], bot.tag
        ));
        let _ = host.commands().run_command(&format!(
            "execute in {dim} positioned {:.1} {:.1} {:.1} run item replace entity @e[tag={},limit=1,distance=..{radius}] armor.legs with {legs}{l_comp}",
            origin[0], origin[1], origin[2], bot.tag
        ));
        let _ = host.commands().run_command(&format!(
            "execute in {dim} positioned {:.1} {:.1} {:.1} run item replace entity @e[tag={},limit=1,distance=..{radius}] armor.feet with {boots}{l_comp}",
            origin[0], origin[1], origin[2], bot.tag
        ));
    }
}

pub fn apply_team_heal_pool_to_bots(host: &mut dyn ServerHost, room: &RoomState, ents: &[EntityRef]) {
    let mut by_id = HashMap::with_capacity(ents.len());
    for &e in ents {
        by_id.insert(e.id(), e);
    }
    for bot in room.bots.iter().filter(|b| !b.eliminated && b.respawn_ticks == 0 && b.alive_entity) {
        let up = room.team_state(bot.team).upgrades;
        if !up.heal_pool {
            continue;
        }
        let near = room
            .map_config
            .team(bot.team)
            .is_some_and(|tc| tc.is_near_base(bot.pos, room.map_config.island_heal_radius));
        if near {
            if let Some(eid) = bot.entity_id {
                if let Some(&ent) = by_id.get(&eid) {
                    if let Some(lv) = host.living(ent) {
                        if let Some(eff) = keys::make_effect("minecraft:regeneration", 80, 0, false) {
                            let _ = lv.add_effect(host, &eff);
                        }
                    }
                }
            }
        }
    }
}

/// Spreads team AI bots in a neat side-by-side row perpendicular to spawn facing,
/// falling back cleanly to nearby valid ground cells and finally base spawn.
fn bot_spread_spawn(room: &RoomState, team: TeamColor, slot_idx: usize, total: usize) -> [f64; 3] {
    let Some(tc) = room.map_config.team(team) else {
        return [0.0, 65.0, 0.0];
    };
    let (base, rot) = tc.spawn_pos();
    let beds = tc.bed_blocks();
    // Orient row perpendicular to `spawn -> bed` so bots always form a true horizontal line facing the bed.
    let fwd_x = (beds[0][0] as f64 + 0.5) - base[0];
    let fwd_z = (beds[0][2] as f64 + 0.5) - base[2];
    let (right_x, right_z) = if fwd_x * fwd_x + fwd_z * fwd_z > 0.25 {
        (-fwd_z, fwd_x)
    } else {
        let yaw_rad = (rot[0] as f64).to_radians();
        (yaw_rad.cos(), yaw_rad.sin())
    };
    let (rx, rz) = if right_x.abs() >= right_z.abs() {
        (if right_x >= 0.0 { 1i32 } else { -1i32 }, 0i32)
    } else {
        (0i32, if right_z >= 0.0 { 1i32 } else { -1i32 })
    };
    let bx = base[0].floor() as i32;
    let by = base[1].floor() as i32;
    let bz = base[2].floor() as i32;
    let is_safe = |c: [i32; 3], require_bed_gap: bool| -> bool {
        if !has_ground(room, c) || !headroom_ok(room, c) || room.team_of_bed(c).is_some() {
            return false;
        }
        // Keep clear of shop/upgrade villager pedestals without skipping spawn-adjacent row cells.
        for npc in [tc.item_shop.pos, tc.upgrade_shop.pos] {
            if (c[0] - npc[0]).abs() <= 1 && (c[2] - npc[2]).abs() <= 1 && (c[1] - npc[1]).abs() <= 1 {
                return false;
            }
        }
        if require_bed_gap {
            for b in beds {
                let md = (c[0] - b[0]).abs() + (c[2] - b[2]).abs();
                if md <= 1 && (c[1] - b[1]).abs() <= 1 {
                    return false;
                }
            }
        }
        true
    };

    let center_shift = (total.saturating_sub(1) / 2) as i32;
    let primary_offset = (slot_idx % total.max(1)) as i32 - center_shift;
    // Try primary row slot first, then adjacent row offsets so bots never stack on one block.
    for require_gap in [true, false] {
        let mut try_offsets = Vec::with_capacity(7);
        try_offsets.push(primary_offset);
        for d in 1i32..=3 {
            try_offsets.push(primary_offset + d);
            try_offsets.push(primary_offset - d);
        }
        for off in try_offsets {
            let cand = [bx + rx * off, by, bz + rz * off];
            if is_safe(cand, require_gap) {
                return [cand[0] as f64 + 0.5, base[1], cand[2] as f64 + 0.5];
            }
        }
    }
    base
}

pub fn spawn_match_bots(host: &mut dyn ServerHost, room: &mut RoomState) {
    clear_all_bots(host, room);
    if !room.ai_enabled {
        return;
    }
    let target_size = room.effective_team_size() as usize;
    let mut next_id = 1u32;
    let roles = [BotRole::Rusher, BotRole::Defender, BotRole::Collector, BotRole::Balanced];

    for team in room.map_config.enabled_teams() {
        let humans = room.players.values().filter(|p| p.team == team).count();
        if humans > 0 && !room.fill_player_team {
            continue;
        }
        let needed = target_size.saturating_sub(humans);
        if needed == 0 {
            continue;
        }
        let Some(tc) = room.map_config.team(team) else {
            continue;
        };
        let _ = tc;
        for i in 0..needed {
            let spawn = bot_spread_spawn(room, team, i, needed);
            let tag = format!("bw_bot_{next_id}");
            let role = roles[((next_id - 1) as usize) % roles.len()];
            next_id += 1;
            let mut bot = BotState {
                tag,
                name: format!("{} AI-{}", team.display_zh(), i + 1),
                team,
                role,
                entity_id: None,
                last_attacker: None,
                prev_human_attacker: None,
                eliminated: false,
                respawn_ticks: 0,
                pos: spawn,
                last_sent_pos: spawn,
                last_sent_yaw: 0.0,
                bed_mine_ticks: 0,
                wall_break_ticks: 0,
                wall_target: None,
                tier: 0,
                armor_tier: 0,
                pick_tier: 0,
                axe_tier: 0,
                has_shears: false,
                xp: 8.0,
                diamonds: 0,
                wool_stock: 0,
                def_wool_stock: 0,
                def_planks_stock: 0,
                def_end_stone_stock: 0,
                has_bow: false,
                arrows: 0,
                has_kb_stick: false,
                bridge_eggs: 0,
                rescue_platforms: 0,
                alive_entity: false,
                last_warn_tick: 0,
                attack_cooldown: 0,
                bow_cooldown: 40,
                bow_windup_ticks: 0,
                egg_cooldown: 60,
                rescue_cooldown: 0,
                strafe_sign: if i % 2 == 0 { 1.0 } else { -1.0 },
                hit_count: 0,
                path: VecDeque::new(),
                last_goal_cell: None,
                path_cooldown: (i as u32 % 3) * 6, // stagger initial A* bursts!
                stuck_ticks: 0,
                stuck_anchor: spawn,
                stalled_ticks: 0,
                fallback_dir: 255,
                fallback_steps: 0,
                falling_start_y: None,
                last_held_item: "",
            };
            let (ok, eid) = spawn_bot_entity(host, room, &bot);
            bot.alive_entity = ok;
            bot.entity_id = eid;
            if ok {
                bot.last_held_item = bot_gear_ids(bot.tier, bot.armor_tier).0;
            }
            room.bots.push(bot);
        }
    }
}

pub fn tick_bot_respawn_timers(host: &mut dyn ServerHost, room: &mut RoomState) {
    let mut to_respawn = Vec::new();
    for (idx, b) in room.bots.iter_mut().enumerate() {
        if b.eliminated || b.respawn_ticks == 0 {
            continue;
        }
        b.respawn_ticks -= 1;
        if b.respawn_ticks == 0 {
            to_respawn.push(idx);
        }
    }
    for idx in to_respawn {
        let team = room.bots[idx].team;
        if room.map_config.team(team).is_none() {
            continue;
        }
        let team_total = room.bots.iter().filter(|b| b.team == team).count().max(1);
        let team_slot = room.bots.iter().take(idx).filter(|b| b.team == team).count();
        let sp = bot_spread_spawn(room, team, team_slot, team_total);
        {
            let b = &mut room.bots[idx];
            b.pos = sp;
            b.last_sent_pos = sp;
            b.last_attacker = None;
            b.prev_human_attacker = None;
            b.path.clear();
            b.last_goal_cell = None;
            b.falling_start_y = None;
            b.bed_mine_ticks = 0;
            b.wall_break_ticks = 0;
            b.wall_target = None;
            b.stuck_anchor = sp;
            b.stalled_ticks = 0;
            b.fallback_dir = 255;
            b.fallback_steps = 0;
            b.last_held_item = "";
        }
        let bot_clone = room.bots[idx].clone();
        let (ok, eid) = spawn_bot_entity(host, room, &bot_clone);
        room.bots[idx].alive_entity = ok;
        room.bots[idx].entity_id = eid;
        if ok {
            room.bots[idx].last_held_item = bot_gear_ids(bot_clone.tier, bot_clone.armor_tier).0;
        }
    }
}

pub fn resolve_bot_for_attack(
    room: &RoomState,
    entity_id: u32,
    attacker_team: Option<TeamColor>,
    attacker_pos: Option<[f64; 3]>,
) -> Option<usize> {
    if let Some(idx) = room
        .bots
        .iter()
        .position(|b| b.entity_id == Some(entity_id) && !b.eliminated && b.respawn_ticks == 0)
    {
        return Some(idx);
    }
    let apos = attacker_pos?;
    let mut best_enemy: Option<(f64, usize)> = None;
    let mut best_any: Option<(f64, usize)> = None;
    for (idx, b) in room.bots.iter().enumerate() {
        if b.eliminated || b.respawn_ticks > 0 || !b.alive_entity {
            continue;
        }
        let d2 = dist2_xz(apos, b.pos) + (apos[1] - b.pos[1]).powi(2);
        if d2 <= 36.0 {
            if attacker_team.is_some() && Some(b.team) != attacker_team {
                if best_enemy.is_none_or(|(bd, _)| d2 < bd) {
                    best_enemy = Some((d2, idx));
                }
            }
            if best_any.is_none_or(|(bd, _)| d2 < bd) {
                best_any = Some((d2, idx));
            }
        }
    }
    best_enemy.or(best_any).map(|(_, i)| i)
}

pub fn handle_bot_death(
    host: &mut dyn ServerHost,
    hub: &mut HubState,
    room_id: &str,
    bot_idx: usize,
    _pos: [f64; 3],
    _void_death: bool,
    explicit_killer: Option<Attacker>,
) {
    let cfg = match hub.rooms.get(room_id) {
        Some(r) if r.phase == GamePhase::Running => r.effective_rules(&hub.config),
        _ => return,
    };
    let tick = hub.tick;
    let (bot_name, bot_team, last_att, prev_human, victim_xp, victim_diamonds) = {
        let Some(room) = hub.rooms.get(room_id) else {
            return;
        };
        match room.bots.get(bot_idx) {
            Some(bot) if !bot.eliminated && bot.respawn_ticks == 0 => (
                bot.name.clone(),
                bot.team,
                bot.last_attacker,
                bot.prev_human_attacker,
                bot.xp.max(0.0).floor() as u32,
                bot.diamonds,
            ),
            _ => return,
        }
    };

    let killer_opt = {
        let Some(room) = hub.rooms.get(room_id) else {
            return;
        };
        explicit_killer
            .and_then(|a| resolve_valid_killer(hub, room, bot_team, Attacker::Bot(bot_idx), Some((a, tick))))
            .or_else(|| resolve_valid_killer(hub, room, bot_team, Attacker::Bot(bot_idx), last_att))
    };

    let bed_alive = hub
        .rooms
        .get(room_id)
        .is_some_and(|r| r.team_state(bot_team).bed_alive);

    let respawn_ticks = cfg.respawn_seconds.saturating_mul(20).max(20);
    if let Some(room) = hub.rooms.get_mut(room_id) {
        let Some(bot) = room.bots.get_mut(bot_idx) else {
            return;
        };
        bot.alive_entity = false;
        bot.entity_id = None;
        bot.last_attacker = None;
        bot.prev_human_attacker = None;
        bot.bed_mine_ticks = 0;
        bot.wall_break_ticks = 0;
        bot.wall_target = None;
        bot.stalled_ticks = 0;
        bot.fallback_dir = 255;
        bot.fallback_steps = 0;
        bot.path.clear();
        bot.last_goal_cell = None;
        bot.falling_start_y = None;
        bot.xp = 0.0;
        bot.diamonds = 0;
        bot.tier = 0;
        bot.pick_tier = 0;
        bot.axe_tier = 0;
        bot.wool_stock = 0;
        bot.def_wool_stock = 0;
        bot.def_planks_stock = 0;
        bot.def_end_stone_stock = 0;
        bot.has_bow = false;
        bot.arrows = 0;
        bot.has_kb_stick = false;
        bot.bridge_eggs = 0;
        bot.rescue_platforms = 0;
        if bed_alive {
            bot.respawn_ticks = respawn_ticks;
        } else {
            bot.eliminated = true;
            bot.respawn_ticks = 0;
        }
    }

    let transfer_xp = ((victim_xp as f64) * cfg.kill_xp_transfer_ratio).floor() as i32;
    let transfer_dia = if cfg.kill_diamond_transfer { victim_diamonds } else { 0 };
    let mut killer_name: Option<String> = None;

    match killer_opt {
        Some(Attacker::Player(ku)) => {
            let dim = hub.rooms.get(room_id).map(|r| r.level_id.clone()).unwrap_or_default();
            if let Some(room) = hub.rooms.get_mut(room_id) {
                if let Some(kp) = room.players.get_mut(&ku) {
                    kp.kills += 1;
                    if !bed_alive {
                        kp.final_kills += 1;
                    }
                    killer_name = Some(kp.name.clone());
                }
            }
            let updated = if let Some(rec) = hub.player_records.get_mut(&ku) {
                rec.bw_kills += 1;
                Some(rec.clone())
            } else {
                None
            };
            if let Some(rec) = updated {
                update_showcase_summary(hub, ku, &rec);
            }
            save_player_record(host, hub, ku);
            let klang = resolve_lang(host, hub.lang_pref(ku), ku);
            if let Some(killer) = host.player(ku) {
                if transfer_dia > 0 {
                    let mut stacks = Vec::new();
                    let mut rem = transfer_dia;
                    while rem > 0 {
                        let chunk = rem.min(64);
                        if let Some(dst) = keys::make_item(host, "minecraft:diamond", chunk) {
                            stacks.push(dst);
                        }
                        rem -= chunk;
                    }
                    if !stacks.is_empty() {
                        give_or_drop_diamonds(host, &dim, killer, stacks, klang);
                    }
                }
                if transfer_xp > 0 {
                    let _ = killer.give_levels(host, transfer_xp);
                }
                let _ = killer.play_sound(
                    host,
                    "minecraft:entity.experience_orb.pickup",
                    SoundSource::Players,
                    0.7,
                    1.35,
                );
                let msg = if transfer_dia > 0 {
                    match klang {
                        Lang::Zh => format!("击杀 {bot_name}！+{transfer_xp} 经验 +{transfer_dia} 钻"),
                        Lang::En => format!("Killed {bot_name}! +{transfer_xp} XP +{transfer_dia} Dia"),
                    }
                } else {
                    match klang {
                        Lang::Zh => format!("击杀 {bot_name}！+{transfer_xp} 经验"),
                        Lang::En => format!("Killed {bot_name}! +{transfer_xp} XP"),
                    }
                };
                let _ = killer.action_bar(host, keys::bold(msg, "green"));
                send_bedwars_sidebar(host, hub, room_id, killer);
            }
        }
        Some(Attacker::Bot(bi)) => {
            if let Some(room) = hub.rooms.get_mut(room_id) {
                if let Some(kb) = room.bots.get_mut(bi) {
                    kb.xp += transfer_xp as f64;
                    kb.diamonds = kb.diamonds.saturating_add(transfer_dia);
                    killer_name = Some(kb.name.clone());
                }
                if let Some((au, at)) = prev_human {
                    if tick.saturating_sub(at) <= ATTACKER_MEMORY_TICKS
                        && hub.zones.get(&au) == Some(&PlayerZone::Bedwars)
                        && room.players.get(&au).is_some_and(|p| p.team != bot_team && !p.eliminated)
                    {
                        let alang = resolve_lang(host, hub.lang_pref(au), au);
                        if let Some(ap) = host.player(au) {
                            let txt = match alang {
                                Lang::Zh => format!("助攻: {bot_name}"),
                                Lang::En => format!("Assist: {bot_name}"),
                            };
                            let _ = ap.action_bar(host, keys::colored(txt, "yellow"));
                        }
                    }
                }
            }
        }
        None => {}
    }

    let bn_c = bot_name.clone();
    let kn_c = killer_name.clone();
    broadcast_room_i18n(host, hub, room_id, move |lang| {
        let suffix = if bed_alive {
            match lang {
                Lang::Zh => format!("（{} 秒后复活）", cfg.respawn_seconds),
                Lang::En => format!(" (respawns in {}s)", cfg.respawn_seconds),
            }
        } else {
            tr(lang, " [终极击杀!]", " [FINAL KILL!]").to_string()
        };
        let msg = match (&kn_c, lang) {
            (Some(kn), Lang::Zh) => format!("{bn_c} 被 {kn} 击杀了！{suffix}"),
            (Some(kn), Lang::En) => format!("{bn_c} was killed by {kn}!{suffix}"),
            (None, Lang::Zh) => format!("{bn_c} 被击败了！{suffix}"),
            (None, Lang::En) => format!("{bn_c} died!{suffix}"),
        };
        keys::colored(msg, if bed_alive { "gray" } else { "aqua" })
    });

    if !bed_alive {
        let outcome = hub.rooms.get(room_id).map(|r| (r.check_winner(), r.alive_teams().is_empty()));
        if let Some((Some(w), _)) = outcome {
            end_match(host, hub, room_id, Some(w), None);
        } else if let Some((_, true)) = outcome {
            end_match(host, hub, room_id, None, None);
        }
    }
}

fn bot_try_buy(
    host: &mut dyn ServerHost,
    room: &mut RoomState,
    idx: usize,
    ent_opt: Option<EntityRef>,
) {
    let team = room.bots[idx].team;
    let role = room.bots[idx].role;
    let bed_alive = room.team_state(team).bed_alive;
    let mut upgraded_gear = false;

    if room.bots[idx].wool_stock < 12 && room.bots[idx].xp >= 4.0 {
        room.bots[idx].xp -= 4.0;
        room.bots[idx].wool_stock += 16;
    }

    if role == BotRole::Defender && bed_alive {
        let total_def = room.bots[idx].def_wool_stock
            + room.bots[idx].def_planks_stock
            + room.bots[idx].def_end_stone_stock;
        if total_def < 8 {
            if room.bots[idx].xp >= 24.0 && room.elapsed_ticks >= 2400 {
                room.bots[idx].xp -= 24.0;
                room.bots[idx].def_end_stone_stock += 12;
            } else if room.bots[idx].xp >= 16.0 && room.elapsed_ticks >= 900 {
                room.bots[idx].xp -= 16.0;
                room.bots[idx].def_planks_stock += 16;
            } else if room.bots[idx].xp >= 4.0 {
                room.bots[idx].xp -= 4.0;
                room.bots[idx].def_wool_stock += 16;
            }
        }
    }

    if room.bots[idx].tier == 0 && room.bots[idx].xp >= 10.0 {
        room.bots[idx].xp -= 10.0;
        room.bots[idx].tier = 1;
        upgraded_gear = true;
    }
    if room.bots[idx].rescue_platforms == 0 && room.bots[idx].xp >= 20.0 {
        room.bots[idx].xp -= 20.0;
        room.bots[idx].rescue_platforms += 1;
    }
    if room.bots[idx].armor_tier == 0 && room.bots[idx].xp >= 40.0 {
        room.bots[idx].xp -= 40.0;
        room.bots[idx].armor_tier = 1;
        upgraded_gear = true;
    }

    if room.bots[idx].tier >= 1 && room.bots[idx].armor_tier >= 1 {
        if room.bots[idx].tier == 1 && room.bots[idx].xp >= 28.0 {
            room.bots[idx].xp -= 28.0;
            room.bots[idx].tier = 2;
            upgraded_gear = true;
        }
        if room.bots[idx].armor_tier == 1 && room.bots[idx].xp >= 48.0 {
            room.bots[idx].xp -= 48.0;
            room.bots[idx].armor_tier = 2;
            upgraded_gear = true;
        }
        if !room.bots[idx].has_bow && room.bots[idx].xp >= 48.0 {
            room.bots[idx].xp -= 48.0;
            room.bots[idx].has_bow = true;
            room.bots[idx].arrows += 8;
        } else if room.bots[idx].has_bow && room.bots[idx].arrows < 4 && room.bots[idx].xp >= 8.0 {
            room.bots[idx].xp -= 8.0;
            room.bots[idx].arrows += 8;
        }
        if !room.bots[idx].has_kb_stick && role != BotRole::Defender && room.bots[idx].xp >= 20.0 {
            room.bots[idx].xp -= 20.0;
            room.bots[idx].has_kb_stick = true;
        }
        if room.bots[idx].bridge_eggs == 0 && matches!(role, BotRole::Rusher | BotRole::Balanced) && room.bots[idx].xp >= 32.0 {
            room.bots[idx].xp -= 32.0;
            room.bots[idx].bridge_eggs = 1;
        }
        if !room.bots[idx].has_shears && room.bots[idx].xp >= 20.0 {
            room.bots[idx].xp -= 20.0;
            room.bots[idx].has_shears = true;
        }
        if room.bots[idx].pick_tier == 0 && room.bots[idx].xp >= 16.0 {
            room.bots[idx].xp -= 16.0;
            room.bots[idx].pick_tier = 2;
        } else if room.bots[idx].pick_tier == 2 && room.bots[idx].xp >= 24.0 {
            room.bots[idx].xp -= 24.0;
            room.bots[idx].pick_tier = 3;
        } else if room.bots[idx].pick_tier == 3 && room.bots[idx].xp >= 48.0 {
            room.bots[idx].xp -= 48.0;
            room.bots[idx].pick_tier = 4;
        } else if room.bots[idx].pick_tier == 4 && room.bots[idx].armor_tier >= 3 && room.bots[idx].xp >= 72.0 {
            room.bots[idx].xp -= 72.0;
            room.bots[idx].pick_tier = 5;
        }
        if room.bots[idx].axe_tier == 0 && room.bots[idx].xp >= 16.0 {
            room.bots[idx].xp -= 16.0;
            room.bots[idx].axe_tier = 2;
        } else if room.bots[idx].axe_tier == 2 && room.bots[idx].xp >= 24.0 {
            room.bots[idx].xp -= 24.0;
            room.bots[idx].axe_tier = 3;
        } else if room.bots[idx].axe_tier == 3 && room.bots[idx].xp >= 48.0 {
            room.bots[idx].xp -= 48.0;
            room.bots[idx].axe_tier = 4;
        } else if room.bots[idx].axe_tier == 4 && room.bots[idx].armor_tier >= 3 && room.bots[idx].xp >= 72.0 {
            room.bots[idx].xp -= 72.0;
            room.bots[idx].axe_tier = 5;
        }
        if room.bots[idx].armor_tier >= 2 {
            if room.bots[idx].tier == 2 && room.bots[idx].xp >= 64.0 {
                room.bots[idx].xp -= 64.0;
                room.bots[idx].tier = 3;
                upgraded_gear = true;
            } else if room.bots[idx].tier == 3 && room.bots[idx].armor_tier >= 3 && room.bots[idx].xp >= 96.0 {
                room.bots[idx].xp -= 96.0;
                room.bots[idx].tier = 4;
                upgraded_gear = true;
            }
            if room.bots[idx].armor_tier == 2 && room.bots[idx].xp >= 96.0 {
                room.bots[idx].xp -= 96.0;
                room.bots[idx].armor_tier = 3;
                upgraded_gear = true;
            } else if room.bots[idx].armor_tier == 3 && room.bots[idx].xp >= 128.0 {
                room.bots[idx].xp -= 128.0;
                room.bots[idx].armor_tier = 4;
                upgraded_gear = true;
            }
        }
    }

    if upgraded_gear {
        refresh_single_bot_gear(host, room, idx, ent_opt);
    }
}

fn break_ticks_for_block(
    host: &dyn ServerHost,
    level: Option<LevelRef>,
    room: &RoomState,
    bot: &BotState,
    pos: [i32; 3],
) -> (u32, Option<&'static str>) {
    let haste = room.team_state(bot.team).upgrades.haste;
    let haste_mult = match haste {
        0 => 1.0,
        1 => 0.80,
        _ => 0.65,
    };
    let bk = level.and_then(|l| l.block(host, pos));
    let is_key = |name: &str| bk.is_some() && bk == keys::block_key(name);

    let (base_ticks, tool_id): (f64, Option<&'static str>) = if is_key("minecraft:obsidian") {
        let t = match bot.pick_tier {
            5 => 48.0,
            4 => 60.0,
            _ => 240.0,
        };
        (t, tool_item_id("pick", bot.pick_tier))
    } else if is_key("minecraft:end_stone")
        || is_key("minecraft:red_terracotta")
        || is_key("minecraft:blue_terracotta")
        || is_key("minecraft:green_terracotta")
        || is_key("minecraft:yellow_terracotta")
        || is_key("minecraft:white_terracotta")
        || is_key("minecraft:cobblestone")
    {
        let t = match bot.pick_tier {
            5 => 10.0,
            4 => 12.0,
            3 => 18.0,
            2 => 24.0,
            1 => 32.0,
            _ => 48.0,
        };
        (t, tool_item_id("pick", bot.pick_tier))
    } else if is_key("minecraft:oak_planks") || is_key("minecraft:spruce_planks") {
        let t = match bot.axe_tier {
            5 => 8.0,
            4 => 10.0,
            3 => 14.0,
            2 => 18.0,
            1 => 24.0,
            _ => 36.0,
        };
        (t, tool_item_id("axe", bot.axe_tier))
    } else if is_key("minecraft:glass")
        || is_key("minecraft:red_stained_glass")
        || is_key("minecraft:blue_stained_glass")
        || is_key("minecraft:lime_stained_glass")
        || is_key("minecraft:yellow_stained_glass")
        || is_key("minecraft:white_stained_glass")
        || is_key("minecraft:light_blue_stained_glass")
        || is_key("minecraft:black_stained_glass")
    {
        (18.0, None)
    } else {
        let t = if bot.has_shears { 6.0 } else { 18.0 };
        (t, if bot.has_shears { Some("minecraft:shears") } else { None })
    };

    (((base_ticks * haste_mult).round() as u32).max(6), tool_id)
}

fn try_wrap_own_bed(host: &mut dyn ServerHost, room: &mut RoomState, idx: usize) {
    let team = room.bots[idx].team;
    if !room.team_state(team).bed_alive {
        return;
    }
    let Some(tc) = room.map_config.team(team) else {
        return;
    };
    let [bf, bh] = tc.bed_blocks();
    let bot_pos = room.bots[idx].pos;
    let bed_f = [bf[0] as f64 + 0.5, bf[1] as f64, bf[2] as f64 + 0.5];
    if dist2_xz(bot_pos, bed_f) > 7.5 * 7.5 || (bot_pos[1] - bed_f[1]).abs() > 10.0 {
        return;
    }

    let (block_name, stock_kind): (&'static str, u8) = if room.bots[idx].def_end_stone_stock > 0 {
        ("minecraft:end_stone", 2)
    } else if room.bots[idx].def_planks_stock > 0 {
        ("minecraft:oak_planks", 1)
    } else if room.bots[idx].def_wool_stock > 0 {
        (team.wool_block(), 0)
    } else {
        return;
    };

    let mut candidates = Vec::with_capacity(10);
    for b in [bf, bh] {
        for d in [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1], [0, 1, 0]] {
            let p = [b[0] + d[0], b[1] + d[1], b[2] + d[2]];
            if p != bf && p != bh && !candidates.contains(&p) {
                candidates.push(p);
            }
        }
    }
    let bcell = [bot_pos[0].floor() as i32, bot_pos[1].floor() as i32, bot_pos[2].floor() as i32];
    let bhead = [bcell[0], bcell[1] + 1, bcell[2]];
    let min_y = room.map_config.void_y as i32 + 1;
    let max_y = room.map_config.build_bounds.max[1].max(room.map_config.waiting_box.pos[1] - 2);
    let (bmin, bmax) = (room.map_config.build_bounds.min, room.map_config.build_bounds.max);
    let dim = room.level_id.clone();

    for p in candidates {
        if p == bcell || p == bhead || room.is_solid(p) {
            continue;
        }
        if p[1] < min_y
            || p[1] > max_y
            || p[0] < bmin[0] - 8
            || p[0] > bmax[0] + 8
            || p[2] < bmin[2] - 8
            || p[2] > bmax[2] + 8
        {
            continue;
        }
        if is_protected_build_cell(room, p) {
            continue;
        }
        room.building_world = true;
        let ok = set_block(host, &dim, p, block_name);
        room.building_world = false;
        if ok {
            room.mark_placed(p);
            match stock_kind {
                2 => room.bots[idx].def_end_stone_stock = room.bots[idx].def_end_stone_stock.saturating_sub(1),
                1 => room.bots[idx].def_planks_stock = room.bots[idx].def_planks_stock.saturating_sub(1),
                _ => room.bots[idx].def_wool_stock = room.bots[idx].def_wool_stock.saturating_sub(1),
            }
            if let Some(lvl) = find_level(host, &dim) {
                let _ = lvl.play_sound(
                    host,
                    if stock_kind == 0 { "minecraft:block.wool.place" } else { "minecraft:block.stone.place" },
                    [p[0] as f64 + 0.5, p[1] as f64 + 0.5, p[2] as f64 + 0.5],
                    SoundSource::Blocks,
                    0.5,
                    1.0,
                );
            }
            break;
        }
    }
}

fn find_mid_pickup_item(
    room: &RoomState,
    bot_pos: [f64; 3],
    all_items: &[(u32, [f64; 3], &'static str, u32)],
) -> Option<(u32, [f64; 3], &'static str, u32)> {
    let mut best: Option<(f64, (u32, [f64; 3], &'static str, u32))> = None;
    for &(eid, ipos, kind, count) in all_items {
        let near_mid = room.map_config.emerald_gens.iter().any(|&[ex, ey, ez]| {
            let gp = [ex as f64 + 0.5, ey as f64, ez as f64 + 0.5];
            dist2_xz(ipos, gp) <= 5.5 * 5.5 && (ipos[1] - gp[1]).abs() <= 4.0
        });
        if !near_mid {
            continue;
        }
        let d2 = dist2_xz(bot_pos, ipos);
        if best.is_none_or(|(bd, _)| d2 < bd) {
            best = Some((d2, (eid, ipos, kind, count)));
        }
    }
    best.map(|(_, v)| v)
}

#[derive(Clone)]
enum BotTarget {
    Human(u128, [f64; 3]),
    Bot(usize, [f64; 3], String),
}

impl BotTarget {
    fn pos(&self) -> [f64; 3] {
        match self {
            Self::Human(_, p) | Self::Bot(_, p, _) => *p,
        }
    }
}

/// Runs AI logic for one room every 6 ticks (0.3s), reusing shared entity/item snapshots
/// from `level_tick_post` so zero redundant `all_entities` / `item_entities` scans happen!
pub fn tick_bots(
    host: &mut dyn ServerHost,
    hub: &mut HubState,
    room_id: &str,
    level_opt: Option<LevelRef>,
    ents: &[EntityRef],
    items: &[(EntityRef, ItemStack)],
    entity_scan_ok: bool,
) {
    let (global_cfg, hub_tick) = (hub.config.clone(), hub.tick);
    let mut to_die: Vec<(usize, [f64; 3], bool)> = Vec::new();
    let mut bed_breaks: Vec<(TeamColor, String)> = Vec::new();
    let mut warn_players: Vec<(TeamColor, String)> = Vec::new();
    let mut deferred_out: Vec<DeferredHostAction> = Vec::new();

    {
        let Some(room) = hub.rooms.get_mut(room_id) else {
            return;
        };
        if room.bots.is_empty() || room.phase != GamePhase::Running {
            return;
        }
        let eff_cfg: ServerConfig = room.effective_rules(&global_cfg);
        let dim = room.level_id.clone();

        let mut live_bot_entities: HashMap<String, (u32, EntityRef, [f64; 3])> = HashMap::new();
        let mut live_entity_by_id: HashMap<u32, EntityRef> = HashMap::with_capacity(ents.len() + items.len());
        let mut dropped_xp_items: Vec<(u32, [f64; 3], &'static str, u32)> = Vec::new();

        for &e in ents {
            let eid = e.id();
            live_entity_by_id.insert(eid, e);
            if let Some(tags) = e.tags(host) {
                if tags.iter().any(|t| t == "bw_ai") {
                    if let Some(bot_tag) = tags.iter().find(|t| t.starts_with("bw_bot_")) {
                        if let Some(p) = e.position(host) {
                            live_bot_entities.insert(bot_tag.clone(), (eid, e, p));
                        }
                    }
                }
            }
        }
        for (e, st) in items {
            let eid = e.id();
            live_entity_by_id.insert(eid, *e);
            if let Some(pos) = e.position(host) {
                let matched: Option<&'static str> = match st.item().id(host).as_str() {
                    "minecraft:iron_ingot" => Some("iron"),
                    "minecraft:gold_ingot" => Some("gold"),
                    "minecraft:emerald" => Some("emerald"),
                    _ => None,
                };
                if let Some(kind) = matched {
                    dropped_xp_items.push((eid, pos, kind, st.count()));
                }
            }
        }

        for b in &mut room.bots {
            if b.eliminated || b.respawn_ticks > 0 {
                continue;
            }
            if let Some(&(eid, _, pos)) = live_bot_entities.get(&b.tag) {
                b.entity_id = Some(eid);
                b.pos = pos;
                b.alive_entity = true;
            }
        }

        let mut human_targets: Vec<(u128, TeamColor, [f64; 3])> = Vec::new();
        for (&uuid, bp) in &room.players {
            if bp.eliminated || bp.respawn_ticks > 0 {
                continue;
            }
            if let Some(p) = host.player(uuid) {
                if p.dimension(host).map(|d| d.to_string()).as_deref() == Some(dim.as_str()) {
                    if let Some(pos) = p.entity().position(host) {
                        human_targets.push((uuid, bp.team, pos));
                    }
                }
            }
        }

        let mut bot_targets: Vec<(usize, TeamColor, [f64; 3], String)> = Vec::new();
        for (i, b) in room.bots.iter().enumerate() {
            if !b.eliminated && b.respawn_ticks == 0 && b.alive_entity {
                bot_targets.push((i, b.team, b.pos, b.tag.clone()));
            }
        }

        let enabled_teams = room.map_config.enabled_teams();
        let origin = room.map_config.center_f64();
        let radius = room.map_config.entity_radius();
        let mut repaths_used = 0usize;
        let bot_count = room.bots.len();
        let start_cursor = room.bot_repath_cursor % bot_count.max(1);

        for offset in 0..bot_count {
            let idx = (start_cursor + offset) % bot_count;
            if room.bots[idx].eliminated || room.bots[idx].respawn_ticks > 0 {
                continue;
            }
            let tag = room.bots[idx].tag.clone();
            let team = room.bots[idx].team;
            let name = room.bots[idx].name.clone();
            let role = room.bots[idx].role;

            let passive = team_base_xp_per_tick(room, &global_cfg, team) * 6.0 * eff_cfg.ai_passive_pool_ratio;
            room.bots[idx].xp += passive;

            room.bots[idx].attack_cooldown = room.bots[idx].attack_cooldown.saturating_sub(6);
            room.bots[idx].path_cooldown = room.bots[idx].path_cooldown.saturating_sub(6);
            room.bots[idx].bow_cooldown = room.bots[idx].bow_cooldown.saturating_sub(6);
            room.bots[idx].egg_cooldown = room.bots[idx].egg_cooldown.saturating_sub(6);
            room.bots[idx].rescue_cooldown = room.bots[idx].rescue_cooldown.saturating_sub(6);

            let Some(&(_, bot_ent, cur)) = live_bot_entities.get(&tag) else {
                if entity_scan_ok {
                    to_die.push((idx, room.bots[idx].pos, false));
                }
                continue;
            };
            let ent_opt = Some(bot_ent);

            if cur[1] < room.map_config.void_y {
                if !bot_ent.remove(host, RemovalReason::Killed) {
                    deferred_out.push(DeferredHostAction::RunCommand(format!(
                        "execute in {dim} positioned {:.1} {:.1} {:.1} run kill @e[tag={tag},distance=..{radius}]",
                        origin[0], origin[1], origin[2]
                    )));
                }
                to_die.push((idx, cur, true));
                continue;
            }

            bot_try_buy(host, room, idx, ent_opt);
            let near_own_base = room
                .map_config
                .team(team)
                .is_some_and(|tc| tc.is_near_base(cur, room.map_config.island_heal_radius));
            if near_own_base
                && role == BotRole::Defender
                && room.elapsed_ticks >= eff_cfg.ai_defender_start_delay_ticks
            {
                try_wrap_own_bed(host, room, idx);
            }

            let adx = cur[0] - room.bots[idx].stuck_anchor[0];
            let ady = cur[1] - room.bots[idx].stuck_anchor[1];
            let adz = cur[2] - room.bots[idx].stuck_anchor[2];
            if adx * adx + ady * ady + adz * adz > 2.5 * 2.5 {
                room.bots[idx].stuck_anchor = cur;
                room.bots[idx].stalled_ticks = 0;
            } else if !(near_own_base && role == BotRole::Defender && room.team_state(team).bed_alive && room.elapsed_ticks < 2400) {
                room.bots[idx].stalled_ticks = room.bots[idx].stalled_ticks.saturating_add(6);
            }

            let raw_cell = [cur[0].floor() as i32, cur[1].floor() as i32, cur[2].floor() as i32];
            let grounded_now = room.is_solid(raw_cell)
                || has_ground(room, raw_cell)
                || [[-0.3, -0.3], [0.3, -0.3], [-0.3, 0.3], [0.3, 0.3]].iter().any(|&[ox, oz]| {
                    has_ground(
                        room,
                        [(cur[0] + ox).floor() as i32, cur[1].floor() as i32, (cur[2] + oz).floor() as i32],
                    )
                });
            let start_cell = if !headroom_ok(room, raw_cell)
                && !can_mine_through_cell(room, raw_cell)
                && headroom_ok(room, [raw_cell[0], raw_cell[1] + 1, raw_cell[2]])
            {
                [raw_cell[0], raw_cell[1] + 1, raw_cell[2]]
            } else {
                raw_cell
            };

            if !grounded_now {
                let start_y = *room.bots[idx].falling_start_y.get_or_insert(cur[1]);
                room.bots[idx].path.clear();
                let fallen = start_y - cur[1];
                if fallen >= 4.5 && room.bots[idx].rescue_platforms > 0 && room.bots[idx].rescue_cooldown == 0 {
                    let (placed, cy) = spawn_rescue_platform_at(host, room, team, cur);
                    if placed > 0 {
                        room.bots[idx].rescue_platforms -= 1;
                        room.bots[idx].rescue_cooldown = eff_cfg.rescue_cooldown_ticks as u32;
                        room.bots[idx].falling_start_y = None;
                        let _ = bot_ent.reset_fall_distance(host);
                        let _ = bot_ent.set_velocity(host, [0.0, 0.08, 0.0]);
                        if cur[1] < cy as f64 + 0.6 {
                            let safe_y = cy as f64 + 1.05;
                            let yaw_keep = room.bots[idx].last_sent_yaw;
                            move_bot_native(host, room, idx, ent_opt, cur[0], safe_y, cur[2], yaw_keep);
                        }
                        continue;
                    }
                }
                continue;
            } else {
                room.bots[idx].falling_start_y = None;
            }

            // Target selection
            let mut goal_f = room.map_config.mid_pos();
            let aggro_range = if role == BotRole::Rusher { 22.0 } else { 18.0 };
            let mut best_dist2 = aggro_range * aggro_range;
            let mut target_enemy: Option<BotTarget> = None;
            let mut target_bed_team: Option<TeamColor> = None;

            if matches!(role, BotRole::Defender | BotRole::Balanced) && room.team_state(team).bed_alive {
                if let Some(my_tc) = room.map_config.team(team) {
                    let bf = my_tc.bed_blocks()[0];
                    let bed_f = [bf[0] as f64 + 0.5, bf[1] as f64, bf[2] as f64 + 0.5];
                    let mut best_int_d2 = 18.0 * 18.0;
                    for &(huuid, ht, hpos) in &human_targets {
                        if ht != team && (hpos[1] - bed_f[1]).abs() <= 12.0 {
                            let d2 = dist2_xz(bed_f, hpos);
                            if d2 <= best_int_d2 {
                                best_int_d2 = d2;
                                goal_f = hpos;
                                target_enemy = Some(BotTarget::Human(huuid, hpos));
                            }
                        }
                    }
                    for &(oi, bt, bpos, ref btag) in &bot_targets {
                        if oi != idx && bt != team && (bpos[1] - bed_f[1]).abs() <= 12.0 {
                            let d2 = dist2_xz(bed_f, bpos);
                            if d2 <= best_int_d2 {
                                best_int_d2 = d2;
                                goal_f = bpos;
                                target_enemy = Some(BotTarget::Bot(oi, bpos, btag.clone()));
                            }
                        }
                    }
                }
            }

            if target_enemy.is_none() {
                for &(huuid, ht, hpos) in &human_targets {
                    if ht == team || (hpos[1] - cur[1]).abs() > 14.0 {
                        continue;
                    }
                    let d2 = dist2_xz(cur, hpos);
                    if d2 <= best_dist2 {
                        best_dist2 = d2;
                        goal_f = hpos;
                        target_enemy = Some(BotTarget::Human(huuid, hpos));
                    }
                }
                for &(other_idx, bt, bpos, ref btag) in &bot_targets {
                    if other_idx == idx || bt == team || (bpos[1] - cur[1]).abs() > 14.0 {
                        continue;
                    }
                    let d2 = dist2_xz(cur, bpos);
                    if d2 <= best_dist2 {
                        best_dist2 = d2;
                        goal_f = bpos;
                        target_enemy = Some(BotTarget::Bot(other_idx, bpos, btag.clone()));
                    }
                }
            }

            if target_enemy.is_none() {
                let defender_patrol = role == BotRole::Defender && room.team_state(team).bed_alive && room.elapsed_ticks < 2400;
                if defender_patrol {
                    if let Some(tc) = room.map_config.team(team) {
                        let [bf, _] = tc.bed_blocks();
                        let cx = room.map_config.center[0] as f64 - bf[0] as f64;
                        let cz = room.map_config.center[2] as f64 - bf[2] as f64;
                        let len = (cx * cx + cz * cz).sqrt().max(1.0);
                        let nx = cx / len;
                        let nz = cz / len;
                        let sway = ((hub_tick / 80 + idx as u64) % 3) as f64 - 1.0;
                        goal_f = [
                            bf[0] as f64 + 0.5 + nx * 3.0 + (-nz) * (sway * 2.0),
                            bf[1] as f64,
                            bf[2] as f64 + 0.5 + nz * 3.0 + nx * (sway * 2.0),
                        ];
                    }
                } else if room.elapsed_ticks >= 180 {
                    if let Some(enemy_team) = enabled_teams
                        .iter()
                        .copied()
                        .filter(|&t| t != team && room.team_state(t).bed_alive)
                        .filter(|&t| {
                            room.players.values().any(|p| p.team == t && !p.eliminated)
                                || room.bots.iter().any(|b| b.team == t && !b.eliminated)
                        })
                        .min_by(|a, b| {
                            let fa = room.map_config.team(*a).map(|c| c.bed_blocks()[0]).unwrap_or([0, 65, 0]);
                            let fb = room.map_config.team(*b).map(|c| c.bed_blocks()[0]).unwrap_or([0, 65, 0]);
                            let pa = [fa[0] as f64 + 0.5, fa[1] as f64, fa[2] as f64 + 0.5];
                            let pb = [fb[0] as f64 + 0.5, fb[1] as f64, fb[2] as f64 + 0.5];
                            dist2_xz(cur, pa).total_cmp(&dist2_xz(cur, pb))
                        })
                    {
                        if let Some(tc) = room.map_config.team(enemy_team) {
                            let bed = tc.bed_blocks()[0];
                            goal_f = [bed[0] as f64 + 0.5, bed[1] as f64, bed[2] as f64 + 0.5];
                            target_bed_team = Some(enemy_team);
                        }
                    } else {
                        let mut hunt_best: Option<(f64, BotTarget)> = None;
                        for &(huuid, ht, hpos) in &human_targets {
                            if ht != team {
                                let d2 = dist2_xz(cur, hpos);
                                if hunt_best.as_ref().is_none_or(|(bd, _)| d2 < *bd) {
                                    hunt_best = Some((d2, BotTarget::Human(huuid, hpos)));
                                }
                            }
                        }
                        for &(oi, bt, bpos, ref btag) in &bot_targets {
                            if oi != idx && bt != team {
                                let d2 = dist2_xz(cur, bpos);
                                if hunt_best.as_ref().is_none_or(|(bd, _)| d2 < *bd) {
                                    hunt_best = Some((d2, BotTarget::Bot(oi, bpos, btag.clone())));
                                }
                            }
                        }
                        if let Some((_, ht)) = hunt_best {
                            goal_f = ht.pos();
                            target_enemy = Some(ht);
                        }
                    }
                }

                let can_idle_loot = target_enemy.is_none()
                    && !defender_patrol
                    && (target_bed_team.is_none()
                        || (role == BotRole::Collector && room.bots[idx].xp < 40.0));
                if can_idle_loot {
                    if let Some((item_eid, ipos, kind, count)) = find_mid_pickup_item(room, cur, &dropped_xp_items) {
                        goal_f = ipos;
                        target_bed_team = None;
                        if dist2_xz(cur, ipos) <= 2.3 * 2.3 && (ipos[1] - cur[1]).abs() <= 2.5 {
                            if let Some(ent) = live_entity_by_id.get(&item_eid) {
                                if ent.discard(host) {
                                    let gain = match kind {
                                        "iron" => count * XP_PER_IRON,
                                        "gold" => count * XP_PER_GOLD,
                                        _ => count * XP_PER_EMERALD,
                                    };
                                    room.bots[idx].xp += gain as f64;
                                    dropped_xp_items.retain(|&(id, _, _, _)| id != item_eid);
                                }
                            }
                        }
                    }
                }
            }

            let dx = goal_f[0] - cur[0];
            let dz = goal_f[2] - cur[2];
            let dist = (dx * dx + dz * dz).sqrt();
            let yaw = (-dx).atan2(dz).to_degrees() as f32;
            let tier = room.bots[idx].tier;
            let sharp = room.team_state(team).upgrades.sharpness;
            let base_dmg = 2.6 + (tier as f32) * 0.9 + (sharp as f32) * 1.1;
            let sharp_ench: [(&str, u8); 1] = [("minecraft:sharpness", sharp)];
            let active_sharp: &[(&str, u8)] = if sharp > 0 { &sharp_ench } else { &[] };

            let actively_mining_bed = target_bed_team.is_some()
                && dist <= 3.6
                && (goal_f[1] - cur[1]).abs() <= 2.5;
            if !actively_mining_bed {
                room.bots[idx].bed_mine_ticks = 0;
            }

            // Upgraded Bow harassment using exact DDA LOS check
            if let Some(ref enemy) = target_enemy {
                let epos = enemy.pos();
                if room.bots[idx].has_bow
                    && room.bots[idx].arrows > 0
                    && dist >= 6.5
                    && dist <= 22.0
                    && (epos[1] - cur[1]).abs() <= 8.0
                    && room.bots[idx].bow_cooldown == 0
                {
                    let eye = [cur[0], cur[1] + 1.5, cur[2]];
                    let aim = [epos[0], epos[1] + 1.15, epos[2]];
                    if first_solid_along_ray_dda(host, level_opt, room, eye, aim, None, None, false).is_none() {
                        room.bots[idx].wall_break_ticks = 0;
                        room.bots[idx].wall_target = None;
                        room.bots[idx].stalled_ticks = 0;
                        move_bot_native(host, room, idx, ent_opt, cur[0], cur[1], cur[2], yaw);
                        if room.bots[idx].bow_windup_ticks == 0 {
                            room.bots[idx].bow_windup_ticks = 12;
                            set_bot_mainhand(host, room, idx, ent_opt, "minecraft:bow", &[]);
                            continue;
                        }
                        room.bots[idx].bow_windup_ticks = room.bots[idx].bow_windup_ticks.saturating_sub(6);
                        if room.bots[idx].bow_windup_ticks == 0 {
                            room.bots[idx].bow_cooldown = 72 + (idx as u32 % 3) * 12;
                            room.bots[idx].arrows -= 1;
                            let adx = aim[0] - eye[0];
                            let adz = aim[2] - eye[2];
                            let horiz = (adx * adx + adz * adz).sqrt().max(0.1);
                            let speed = 2.05;
                            let flight_t = horiz / speed;
                            let ady = (aim[1] - eye[1]) + 0.025 * flight_t * flight_t * 1.15;
                            let len = (adx * adx + ady * ady + adz * adz).sqrt().max(0.01);
                            let seq = room.next_proj_seq;
                            room.next_proj_seq = room.next_proj_seq.wrapping_add(1);
                            let ptag = format!("bw_ar_{seq}");
                            let arrow_cmd = format!(
                                "execute in {dim} run summon minecraft:arrow {:.2} {:.2} {:.2} {{Tags:[\"bw_ar\",\"{ptag}\"],Motion:[{:.3},{:.3},{:.3}],damage:2.2d,pickup:0b,life:1100s}}",
                                eye[0] + adx / len * 0.9,
                                eye[1],
                                eye[2] + adz / len * 0.9,
                                adx / len * speed,
                                ady / len * speed,
                                adz / len * speed,
                            );
                            crate::clear_join_buffer(&dim);
                            if host.commands().run_command(&arrow_cmd) {
                                if let Some(eid) = crate::take_last_join_id(&dim, "minecraft:arrow") {
                                    room.projectile_owner.insert(eid, (Attacker::Bot(idx), hub_tick));
                                } else {
                                    room.pending_arrow_spawns.push((ptag, Attacker::Bot(idx), hub_tick));
                                }
                            }
                            if let Some(lvl) = level_opt {
                                let _ = lvl.play_sound(host, "minecraft:entity.arrow.shoot", eye, SoundSource::Players, 0.7, 1.0);
                            }
                            let (sword, _, _, _) = bot_gear_ids(tier, room.bots[idx].armor_tier);
                            set_bot_mainhand(host, room, idx, ent_opt, sword, active_sharp);
                        }
                        continue;
                    }
                }
            }
            room.bots[idx].bow_windup_ticks = 0;

            // Melee combat
            let mut fighting_close = false;
            if let Some(ref enemy) = target_enemy {
                let epos = enemy.pos();
                if dist <= 3.1 && (epos[1] - cur[1]).abs() <= 2.3 {
                    room.bots[idx].wall_break_ticks = 0;
                    room.bots[idx].wall_target = None;
                    if room.bots[idx].attack_cooldown == 0 {
                        room.bots[idx].attack_cooldown = 18;
                        room.bots[idx].hit_count += 1;
                        let is_crit = room.bots[idx].hit_count % 3 == 0;
                        let ecell = [epos[0].floor() as i32, epos[1].floor() as i32, epos[2].floor() as i32];
                        let near_void_edge = [[1, 0], [-1, 0], [0, 1], [0, -1]]
                            .iter()
                            .any(|&[ox, oz]| !has_ground(room, [ecell[0] + ox * 2, ecell[1], ecell[2] + oz * 2]));
                        let use_kb = room.bots[idx].has_kb_stick && near_void_edge;
                        let (dmg, kb_str, kb_y) = if use_kb {
                            set_bot_mainhand(host, room, idx, ent_opt, "minecraft:stick", &[("minecraft:knockback", 1)]);
                            (1.5, 0.95, 0.42)
                        } else {
                            let (sword, _, _, _) = bot_gear_ids(tier, room.bots[idx].armor_tier);
                            set_bot_mainhand(host, room, idx, ent_opt, sword, active_sharp);
                            (if is_crit { base_dmg * 1.35 } else { base_dmg }, 0.38, if is_crit { 0.34 } else { 0.25 })
                        };

                        match enemy {
                            BotTarget::Human(huuid, _) => {
                                let aeid = room.bots[idx].entity_id;
                                deferred_out.push(DeferredHostAction::HurtPlayer {
                                    room_id: room_id.to_string(),
                                    victim: *huuid,
                                    attacker_tag: tag.clone(),
                                    attacker_entity_id: aeid,
                                    attacker_pos: cur,
                                    dmg,
                                    is_crit,
                                    kb_strength: kb_str,
                                    kb_y,
                                });
                            }
                            BotTarget::Bot(tidx, tpos, ttag) => {
                                let teid = room.bots.get(*tidx).and_then(|b| b.entity_id);
                                deferred_out.push(DeferredHostAction::DamageBot {
                                    room_id: room_id.to_string(),
                                    attacker_tag: tag.clone(),
                                    target_tag: ttag.clone(),
                                    target_entity_id: teid,
                                    attacker_idx: idx,
                                    target_idx: *tidx,
                                    attacker_pos: cur,
                                    target_pos: *tpos,
                                    dmg,
                                    kb_strength: kb_str,
                                    kb_y,
                                });
                            }
                        }
                        room.bots[idx].strafe_sign = -room.bots[idx].strafe_sign;
                    }
                    if dist <= 2.4 {
                        fighting_close = true;
                    }
                }
            }
            if fighting_close {
                room.bots[idx].stalled_ticks = 0;
                room.bots[idx].path.clear();
                room.bots[idx].wall_break_ticks = 0;
                room.bots[idx].wall_target = None;
                room.bots[idx].fallback_dir = 255;
                room.bots[idx].fallback_steps = 0;
                let perp_x = if dist > 0.1 { -dz / dist } else { 1.0 };
                let perp_z = if dist > 0.1 { dx / dist } else { 0.0 };
                let ssign = room.bots[idx].strafe_sign;
                let sx = cur[0] + perp_x * 0.45 * ssign;
                let sz = cur[2] + perp_z * 0.45 * ssign;
                let scell = [sx.floor() as i32, cur[1].floor() as i32, sz.floor() as i32];
                let (tx, tz) = if headroom_ok(room, scell) && has_ground(room, scell) {
                    (sx, sz)
                } else {
                    (cur[0], cur[2])
                };
                move_bot_native(host, room, idx, ent_opt, tx, cur[1], tz, yaw);
                continue;
            }

            // Bed mining with EXACT 3D DDA + sealed-face corner-pinch + real-world `level.block()` check!
            if let Some(bt) = target_bed_team {
                if actively_mining_bed {
                    let bed_blocks = room.map_config.team(bt).map(|c| c.bed_blocks()).unwrap_or([[0, 0, 0]; 2]);
                    let eye = [cur[0], cur[1] + 1.5, cur[2]];
                    match verify_bed_mining_los(host, level_opt, room, eye, bed_blocks) {
                        Err(Some(blocker)) => {
                            room.bots[idx].bed_mine_ticks = 0;
                            mine_player_block(host, level_opt, room, idx, ent_opt, blocker);
                            continue;
                        }
                        Err(None) => {
                            // Blocked by solid map terrain / unbreakable shell — NEVER mine through it!
                            room.bots[idx].bed_mine_ticks = 0;
                            continue;
                        }
                        Ok(()) => {
                            let haste = room.team_state(team).upgrades.haste;
                            let req = match haste {
                                0 => 84u32,
                                1 => 66u32,
                                _ => 54u32,
                            };
                            room.bots[idx].stalled_ticks = 0;
                            room.bots[idx].bed_mine_ticks += 6;
                            if hub_tick.saturating_sub(room.bots[idx].last_warn_tick) >= 40 {
                                room.bots[idx].last_warn_tick = hub_tick;
                                warn_players.push((bt, name.clone()));
                            }
                            if room.bots[idx].bed_mine_ticks >= req {
                                // Final authoritative re-check at commit tick!
                                if verify_bed_mining_los(host, level_opt, room, eye, bed_blocks).is_ok() {
                                    room.bots[idx].bed_mine_ticks = 0;
                                    bed_breaks.push((bt, name.clone()));
                                } else {
                                    room.bots[idx].bed_mine_ticks = 0;
                                }
                            }
                            continue;
                        }
                    }
                }
            }

            // Bridge Egg deployment
            if room.bots[idx].bridge_eggs > 0
                && room.bots[idx].egg_cooldown == 0
                && dist >= 10.0
                && dist <= 28.0
                && (goal_f[1] - cur[1]).abs() <= 4.0
            {
                let ahead_x = (cur[0] + dx / dist * 2.5).floor() as i32;
                let ahead_z = (cur[2] + dz / dist * 2.5).floor() as i32;
                let ahead_ground = has_ground(room, [ahead_x, cur[1].floor() as i32, ahead_z]);
                if !ahead_ground {
                    let dir = [dx / dist, ((goal_f[1] - cur[1]) / dist).clamp(-0.1, 0.2), dz / dist];
                    if spawn_bridge_egg_at(host, room, team, cur, dir) {
                        room.bots[idx].bridge_eggs -= 1;
                        room.bots[idx].egg_cooldown = 120;
                        room.bots[idx].path.clear();
                        continue;
                    }
                }
            }

            if let Some(&first) = room.bots[idx].path.front() {
                let fpos = [first[0] as f64 + 0.5, first[1] as f64, first[2] as f64 + 0.5];
                if dist2_xz(cur, fpos) > 2.5 * 2.5 || (cur[1] - fpos[1]).abs() > 2.5 {
                    room.bots[idx].path.clear();
                    room.bots[idx].path_cooldown = 0;
                }
            }

            let goal_cell = [goal_f[0].floor() as i32, goal_f[1].floor() as i32, goal_f[2].floor() as i32];
            let goal_moved = room.bots[idx].last_goal_cell.is_none_or(|prev| {
                (prev[0] - goal_cell[0]).abs()
                    + (prev[1] - goal_cell[1]).abs()
                    + (prev[2] - goal_cell[2]).abs()
                    > 2
            });
            let path_front_clear = room
                .bots[idx]
                .path
                .iter()
                .take(2)
                .all(|&c| headroom_ok(room, c) || can_mine_through_cell(room, c));
            let need_repath = room.bots[idx].path.is_empty()
                || (room.bots[idx].path_cooldown == 0 && (goal_moved || !path_front_clear));

            if need_repath && room.bots[idx].path_cooldown == 0 && repaths_used < MAX_REPATHS_PER_BOT_TICK {
                repaths_used += 1;
                let new_path = find_path_3d(room, start_cell, goal_cell, idx, true, eff_cfg.ai_mine_path_penalty);
                room.bots[idx].last_goal_cell = Some(goal_cell);
                if new_path.is_empty() {
                    room.bots[idx].stuck_ticks = room.bots[idx].stuck_ticks.saturating_add(12).min(90);
                    room.bots[idx].path_cooldown = 36 + room.bots[idx].stuck_ticks;
                } else {
                    room.bots[idx].path = new_path;
                    room.bots[idx].path_cooldown = 36 + (idx as u32 % 3) * 6;
                }
            }

            let next_opt = room.bots[idx].path.front().copied();
            if let Some(next_cell) = next_opt {
                if next_cell[1] > start_cell[1] && !passable(room, [start_cell[0], start_cell[1] + 2, start_cell[2]]) {
                    let ceil_cell = [start_cell[0], start_cell[1] + 2, start_cell[2]];
                    if room.placed_blocks.contains(&ceil_cell) {
                        mine_player_block(host, level_opt, room, idx, ent_opt, ceil_cell);
                        continue;
                    }
                    room.bots[idx].path.clear();
                    room.bots[idx].stuck_ticks = room.bots[idx].stuck_ticks.saturating_add(12).min(90);
                    room.bots[idx].path_cooldown = 24 + room.bots[idx].stuck_ticks;
                    continue;
                }
                if !headroom_ok(room, next_cell) {
                    let head_cell = [next_cell[0], next_cell[1] + 1, next_cell[2]];
                    let blocker = if room.placed_blocks.contains(&next_cell) {
                        Some(next_cell)
                    } else if room.placed_blocks.contains(&head_cell) {
                        Some(head_cell)
                    } else {
                        None
                    };
                    if let Some(bp) = blocker {
                        mine_player_block(host, level_opt, room, idx, ent_opt, bp);
                        continue;
                    }
                    room.bots[idx].path.clear();
                    room.bots[idx].stuck_ticks = room.bots[idx].stuck_ticks.saturating_add(12).min(90);
                    room.bots[idx].path_cooldown = 24 + room.bots[idx].stuck_ticks;
                    continue;
                }
                room.bots[idx].wall_break_ticks = 0;
                room.bots[idx].wall_target = None;
                room.bots[idx].fallback_dir = 255;
                room.bots[idx].fallback_steps = 0;

                let below = [next_cell[0], next_cell[1] - 1, next_cell[2]];
                let below2 = [next_cell[0], next_cell[1] - 2, next_cell[2]];
                if !room.is_solid(below) && !room.is_solid(below2) {
                    if is_protected_build_cell(room, below) {
                        room.bots[idx].path.clear();
                        room.bots[idx].path_cooldown = 24;
                        continue;
                    }
                    if room.bots[idx].wool_stock > 0 {
                        room.bots[idx].wool_stock -= 1;
                    } else {
                        room.bots[idx].xp = (room.bots[idx].xp - 0.25).max(-8.0);
                    }
                    room.building_world = true;
                    set_block(host, &dim, below, team.wool_block());
                    room.building_world = false;
                    room.mark_placed(below);
                }

                room.bots[idx].path.pop_front();
                room.bots[idx].stuck_ticks = 0;

                let tx = next_cell[0] as f64 + 0.5;
                let tz = next_cell[2] as f64 + 0.5;
                let is_drop = next_cell[1] <= start_cell[1] - 2;
                let ty = if is_drop { cur[1].max(start_cell[1] as f64) } else { next_cell[1] as f64 };
                if is_drop {
                    room.bots[idx].path.clear();
                    room.bots[idx].path_cooldown = 0;
                }
                let step_yaw = (-(tx - cur[0])).atan2(tz - cur[2]).to_degrees() as f32;
                move_bot_native(host, room, idx, ent_opt, tx, ty, tz, step_yaw);
            } else {
                let arrived = dist <= 2.2 && (goal_f[1] - cur[1]).abs() <= 1.5;
                let should_wander = !arrived && (room.bots[idx].fallback_steps > 0 || room.bots[idx].stuck_ticks >= 12);
                if arrived {
                    room.bots[idx].fallback_dir = 255;
                    room.bots[idx].fallback_steps = 0;
                    room.bots[idx].stalled_ticks = 0;
                }
                if !arrived
                    && eff_cfg.ai_stuck_suicide_ticks > 0
                    && room.team_state(team).bed_alive
                    && room.bots[idx].stalled_ticks >= eff_cfg.ai_stuck_suicide_ticks
                {
                    room.bots[idx].stalled_ticks = 0;
                    room.bots[idx].fallback_dir = 255;
                    room.bots[idx].fallback_steps = 0;
                    if !bot_ent.remove(host, RemovalReason::Killed) {
                        deferred_out.push(DeferredHostAction::RunCommand(format!(
                            "execute in {dim} positioned {:.1} {:.1} {:.1} run kill @e[tag={tag},distance=..{radius}]",
                            origin[0], origin[1], origin[2]
                        )));
                    }
                    to_die.push((idx, cur, true));
                    continue;
                }
                let preferred_dir = if should_wander {
                    if room.bots[idx].fallback_steps > 0 && room.bots[idx].fallback_dir < 4 {
                        room.bots[idx].fallback_dir
                    } else {
                        // Prefer the cardinal direction moving closer to `goal_f` so bots escape 2x2 junctions!
                        let dgx = goal_f[0] - cur[0];
                        let dgz = goal_f[2] - cur[2];
                        let goal_dir: u8 = if dgx.abs() >= dgz.abs() {
                            if dgx >= 0.0 { 0 } else { 2 }
                        } else if dgz >= 0.0 {
                            1
                        } else {
                            3
                        };
                        let alt_seed = ((hub_tick / 12).wrapping_add(idx as u64)) % 2;
                        let d = if room.bots[idx].stuck_ticks >= 36 && alt_seed == 1 {
                            (goal_dir + 1 + ((hub_tick as u8) % 2) * 2) % 4
                        } else {
                            goal_dir
                        };
                        room.bots[idx].fallback_dir = d;
                        room.bots[idx].fallback_steps = 5;
                        d
                    }
                } else {
                    255
                };
                let fallback = if should_wander && preferred_dir < 4 {
                    pick_fallback_walk_step(room, start_cell, preferred_dir as usize, goal_f)
                } else {
                    None
                };
                if let Some((fb_cell, chosen_dir, is_drop)) = fallback {
                    let tx = fb_cell[0] as f64 + 0.5;
                    let tz = fb_cell[2] as f64 + 0.5;
                    let ty = if is_drop { cur[1].max(start_cell[1] as f64) } else { fb_cell[1] as f64 };
                    let step_yaw = (-(tx - cur[0])).atan2(tz - cur[2]).to_degrees() as f32;
                    move_bot_native(host, room, idx, ent_opt, tx, ty, tz, step_yaw);
                    room.bots[idx].fallback_dir = chosen_dir;
                    room.bots[idx].fallback_steps = room.bots[idx].fallback_steps.saturating_sub(1);
                    if room.bots[idx].fallback_steps == 0 {
                        room.bots[idx].fallback_dir = 255;
                        room.bots[idx].path_cooldown = 0;
                        // Keep `stuck_ticks` intact (cleared only by real >2.5-block displacement or arrival)
                        // so 2x2 junction loops cannot reset stall detection forever!
                    } else {
                        room.bots[idx].path_cooldown = room.bots[idx].path_cooldown.max(6);
                    }
                } else {
                    room.bots[idx].fallback_dir = 255;
                    room.bots[idx].fallback_steps = 0;
                    move_bot_native(host, room, idx, ent_opt, cur[0], cur[1], cur[2], yaw);
                }
            }
        }
        room.bot_repath_cursor = (start_cursor + MAX_REPATHS_PER_BOT_TICK) % bot_count.max(1);
    }

    if !deferred_out.is_empty() {
        hub.deferred_host_actions.extend(deferred_out);
    }

    for (idx, pos, is_void) in to_die {
        handle_bot_death(host, hub, room_id, idx, pos, is_void, None);
        if hub.rooms.get(room_id).is_none_or(|r| r.phase != GamePhase::Running) {
            return;
        }
    }
    if let Some(room) = hub.rooms.get(room_id) {
        let targets: Vec<(u128, TeamColor)> = room
            .players
            .iter()
            .filter(|(_, bp)| !bp.eliminated)
            .map(|(&u, bp)| (u, bp.team))
            .collect();
        for (bt, bname) in warn_players {
            for &(uuid, pteam) in &targets {
                if pteam == bt {
                    let lang = resolve_lang(host, hub.lang_pref(uuid), uuid);
                    if let Some(p) = host.player(uuid) {
                        let txt = match lang {
                            Lang::Zh => format!("⚠ 你的床正在被 {bname} 攻击！"),
                            Lang::En => format!("⚠ Your bed is being attacked by {bname}!"),
                        };
                        let _ = p.action_bar(host, keys::bold(txt, "red"));
                        let _ = p.play_sound(host, "minecraft:block.note_block.pling", SoundSource::Players, 0.9, 0.6);
                    }
                }
            }
        }
    }
    for (bt, bname) in bed_breaks {
        let _ = break_team_bed(host, hub, room_id, bt, None, Some(&bname));
    }
}

fn mine_player_block(
    host: &mut dyn ServerHost,
    level: Option<LevelRef>,
    room: &mut RoomState,
    idx: usize,
    ent_opt: Option<EntityRef>,
    bp: [i32; 3],
) {
    if room.bots[idx].wall_target != Some(bp) {
        room.bots[idx].wall_target = Some(bp);
        room.bots[idx].wall_break_ticks = 0;
    }
    room.bots[idx].stalled_ticks = 0;
    let (req_ticks, tool_opt) = break_ticks_for_block(host, level, room, &room.bots[idx], bp);
    if let Some(tid) = tool_opt {
        set_bot_mainhand(host, room, idx, ent_opt, tid, &[]);
    }
    room.bots[idx].wall_break_ticks += 6;
    if room.bots[idx].wall_break_ticks >= req_ticks {
        room.bots[idx].wall_break_ticks = 0;
        room.bots[idx].wall_target = None;
        room.unmark_placed(&bp);
        let dim = room.level_id.clone();
        room.building_world = true;
        set_block(host, &dim, bp, "minecraft:air");
        room.building_world = false;
        if let Some(lvl) = level {
            let _ = lvl.play_sound(
                host,
                "minecraft:block.stone.break",
                [bp[0] as f64 + 0.5, bp[1] as f64 + 0.5, bp[2] as f64 + 0.5],
                SoundSource::Blocks,
                0.7,
                1.0,
            );
        }
    }
}

fn pick_fallback_walk_step(
    room: &RoomState,
    start: [i32; 3],
    preferred_dir: usize,
    goal_f: [f64; 3],
) -> Option<([i32; 3], u8, bool)> {
    let base_dirs = [[1i32, 0], [0, 1], [-1, 0], [0, -1]];
    // Sort candidate directions by: (1) don't immediately reverse `preferred_dir`, (2) closer to `goal_f`.
    let rev = (preferred_dir + 2) % 4;
    let mut order: [usize; 4] = [0, 1, 2, 3];
    order.sort_by(|&a, &b| {
        let score = |d: usize| -> (u8, i64) {
            let nx = (start[0] + base_dirs[d][0]) as f64 + 0.5;
            let nz = (start[2] + base_dirs[d][1]) as f64 + 0.5;
            let d2 = ((nx - goal_f[0]).powi(2) + (nz - goal_f[2]).powi(2)) * 100.0;
            let pen = if d == preferred_dir { 0 } else if d == rev { 2 } else { 1 };
            (pen, d2 as i64)
        };
        score(a).cmp(&score(b))
    });
    let min_x = room.map_config.build_bounds.min[0] - 8;
    let max_x = room.map_config.build_bounds.max[0] + 8;
    let min_z = room.map_config.build_bounds.min[2] - 8;
    let max_z = room.map_config.build_bounds.max[2] + 8;
    let min_y = room.map_config.void_y as i32 + 2;
    let max_y = room.map_config.build_bounds.max[1].max(room.map_config.center[1] + 24);

    for d_idx in order {
        let [dx, dz] = base_dirs[d_idx];
        let nx = start[0] + dx;
        let nz = start[2] + dz;
        if nx < min_x || nx > max_x || nz < min_z || nz > max_z {
            continue;
        }
        let flat = [nx, start[1], nz];
        if flat[1] >= min_y && headroom_ok(room, flat) && has_ground(room, flat) {
            return Some((flat, d_idx as u8, false));
        }
        let up = [nx, start[1] + 1, nz];
        if up[1] <= max_y
            && passable(room, [start[0], start[1] + 2, start[2]])
            && headroom_ok(room, up)
            && has_ground(room, up)
        {
            return Some((up, d_idx as u8, false));
        }
        let down1 = [nx, start[1] - 1, nz];
        if down1[1] >= min_y && headroom_ok(room, flat) && headroom_ok(room, down1) && has_ground(room, down1) {
            return Some((down1, d_idx as u8, false));
        }
    }

    for d_idx in order {
        let [dx, dz] = base_dirs[d_idx];
        let nx = start[0] + dx;
        let nz = start[2] + dz;
        if nx < min_x || nx > max_x || nz < min_z || nz > max_z {
            continue;
        }
        let flat = [nx, start[1], nz];
        if !headroom_ok(room, flat) {
            continue;
        }
        for drop in 2i32..=10 {
            let down = [nx, start[1] - drop, nz];
            if down[1] < min_y || !passable(room, down) {
                break;
            }
            if headroom_ok(room, down) && has_ground(room, down) {
                return Some((down, d_idx as u8, true));
            }
        }
    }
    None
}

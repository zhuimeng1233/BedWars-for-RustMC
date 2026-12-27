//! BedWars AI enemy bots using `minecraft:mannequin` (default Steve player model)
//! with zero-IPC 3D A* pathfinding against the in-memory arena collision grid!
//! Bots NEVER phase through walls: they route through doorways/stairs and only bridge wool over void.
use crate::arena::{cmd_ok, set_block};
use crate::game::{break_team_bed, broadcast_arena, end_match};
use crate::keys;
use crate::model::{ARENA_LEVEL, BotState, ModState, RESPAWN_TICKS, TeamColor};
use mod_api::{Hand, ServerHost, SoundSource};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

fn dyed_rgb(team: TeamColor) -> i32 {
    match team {
        TeamColor::Red => 0xD93838,
        TeamColor::Blue => 0x3A6EE8,
        TeamColor::Green => 0x4BBF3E,
        TeamColor::Yellow => 0xE8C82E,
    }
}

#[derive(Copy, Clone, Eq, PartialEq)]
struct Node {
    f: i32,
    g: i32,
    pos: [i32; 3],
}

impl Ord for Node {
    fn cmp(&self, other: &Self) -> Ordering {
        other.f.cmp(&self.f).then_with(|| other.g.cmp(&self.g))
    }
}

impl PartialOrd for Node {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[inline]
fn passable(state: &ModState, pos: [i32; 3]) -> bool {
    !state.is_solid(pos)
}

#[inline]
fn headroom_ok(state: &ModState, feet: [i32; 3]) -> bool {
    passable(state, feet) && passable(state, [feet[0], feet[1] + 1, feet[2]])
}

#[inline]
fn has_ground(state: &ModState, feet: [i32; 3]) -> bool {
    state.is_solid([feet[0], feet[1] - 1, feet[2]])
}

fn heuristic(a: [i32; 3], b: [i32; 3]) -> i32 {
    ((a[0] - b[0]).abs() + (a[1] - b[1]).abs() * 2 + (a[2] - b[2]).abs()) * 10
}

/// Fast bounded 3D A* pathfinder. Prefers existing floors/stairs/doorways (cost 10-18)
/// and only plans wool bridges over void (cost 34) when no walkable route is nearby.
fn find_path_3d(state: &ModState, start: [i32; 3], goal: [i32; 3]) -> Vec<[i32; 3]> {
    if !headroom_ok(state, start) {
        // Find nearest open column within 2 blocks so bot pops out safely if spawned near a wall.
        for dy in [0i32, 1, -1, 2] {
            for r in 1i32..=2 {
                for dz in -r..=r {
                    for dx in -r..=r {
                        let cand = [start[0] + dx, start[1] + dy, start[2] + dz];
                        if headroom_ok(state, cand) && has_ground(state, cand) {
                            return vec![cand];
                        }
                    }
                }
            }
        }
        return Vec::new();
    }

    let mut open = BinaryHeap::new();
    let mut g_score: HashMap<[i32; 3], i32> = HashMap::new();
    let mut came_from: HashMap<[i32; 3], [i32; 3]> = HashMap::new();

    g_score.insert(start, 0);
    open.push(Node {
        f: heuristic(start, goal),
        g: 0,
        pos: start,
    });

    let mut best_pos = start;
    let mut best_h = heuristic(start, goal);
    let mut expanded = 0usize;

    let min_x = state.map_config.build_bounds.min[0] - 8;
    let max_x = state.map_config.build_bounds.max[0] + 8;
    let min_z = state.map_config.build_bounds.min[2] - 8;
    let max_z = state.map_config.build_bounds.max[2] + 8;
    let bridge_min_y = state.map_config.center[1] - 4;
    let bridge_max_y = state.map_config.center[1] + 10;
    let max_nodes = state.map_config.astar_max_nodes;

    while let Some(cur) = open.pop() {
        let p = cur.pos;
        if let Some(&known) = g_score.get(&p) {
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

        // 4 cardinal directions (prevents diagonal corner wall clipping!)
        for &[dx, dz] in &[[1i32, 0], [-1, 0], [0, 1], [0, -1]] {
            let nx = p[0] + dx;
            let nz = p[2] + dz;
            if nx < min_x || nx > max_x || nz < min_z || nz > max_z {
                continue;
            }

            // 1) Walk flat on solid ground OR bridge across air (higher cost)
            let flat = [nx, p[1], nz];
            if headroom_ok(state, flat) {
                let grounded = has_ground(state, flat);
                let step_cost = if grounded {
                    10
                } else {
                    // Only allow bridging within reasonable arena Y band so AI never builds sky pillars.
                    if p[1] >= bridge_min_y && p[1] <= bridge_max_y { 34 } else { 9999 }
                };
                if step_cost < 9999 {
                    let ng = cur.g + step_cost;
                    if ng < *g_score.get(&flat).unwrap_or(&i32::MAX) {
                        g_score.insert(flat, ng);
                        came_from.insert(flat, p);
                        open.push(Node { f: ng + heuristic(flat, goal), g: ng, pos: flat });
                    }
                }
            }

            // 2) Step UP 1 block (stairs/hills) — requires overhead clearance at current pos too!
            let up = [nx, p[1] + 1, nz];
            if up[1] <= state.map_config.build_bounds.max[1]
                && passable(state, [p[0], p[1] + 2, p[2]])
                && headroom_ok(state, up)
                && has_ground(state, up)
            {
                let ng = cur.g + 18;
                if ng < *g_score.get(&up).unwrap_or(&i32::MAX) {
                    g_score.insert(up, ng);
                    came_from.insert(up, p);
                    open.push(Node { f: ng + heuristic(up, goal), g: ng, pos: up });
                }
            }

            // 3) Step DOWN 1 or 2 blocks (stairs/ledges)
            if headroom_ok(state, flat) {
                for drop in [1i32, 2] {
                    let down = [nx, p[1] - drop, nz];
                    if down[1] >= state.map_config.build_bounds.min[1] && headroom_ok(state, down) && has_ground(state, down) {
                        let ng = cur.g + 14 + drop * 2;
                        if ng < *g_score.get(&down).unwrap_or(&i32::MAX) {
                            g_score.insert(down, ng);
                            came_from.insert(down, p);
                            open.push(Node { f: ng + heuristic(down, goal), g: ng, pos: down });
                        }
                        break;
                    }
                }
            }
        }
    }

    if best_pos == start {
        return Vec::new();
    }
    let mut path = Vec::new();
    let mut cur = best_pos;
    while cur != start {
        path.push(cur);
        match came_from.get(&cur) {
            Some(&prev) => cur = prev,
            None => break,
        }
    }
    path.reverse();
    path
}

pub fn clear_all_bots(host: &mut dyn ServerHost, state: &mut ModState) {
    let radius = state.map_config.entity_radius();
    let _ = host.commands().run_console_command(&format!(
        "execute in {ARENA_LEVEL} positioned 0 72 0 run kill @e[tag=bw_ai,distance=..{radius}]"
    ));
    state.bots.clear();
}

pub fn spawn_bot_entity(host: &mut dyn ServerHost, state: &ModState, bot: &BotState) {
    let Some(tc) = state.map_config.team(bot.team) else {
        return;
    };
    let radius = state.map_config.entity_radius();
    let (spawn, [yaw, _]) = tc.spawn_pos();
    let rgb = dyed_rgb(bot.team);
    let label = &bot.name;
    let color = bot.team.text_color();
    let tag = &bot.tag;
    let team_id = bot.team.id();
    let sword = match bot.tier {
        0 => "minecraft:stone_sword",
        _ => "minecraft:iron_sword",
    };
    let _ = host.commands().run_console_command(&format!(
        "execute in {ARENA_LEVEL} positioned 0 72 0 run kill @e[tag={tag},distance=..{radius}]"
    ));
    let cmd = format!(
        "execute in {ARENA_LEVEL} run summon minecraft:mannequin {:.2} {:.2} {:.2} {{PersistenceRequired:1b,hide_description:1b,Rotation:[{:.1}f,0.0f],Tags:[\"bw_ai\",\"bw_ai_{team_id}\",\"{tag}\"],CustomName:{{\"text\":\"{label}\",\"color\":\"{color}\",\"bold\":true}},CustomNameVisible:1b,equipment:{{mainhand:{{id:\"{sword}\",count:1}},chest:{{id:\"minecraft:leather_chestplate\",count:1,components:{{\"minecraft:dyed_color\":{rgb}}}}},legs:{{id:\"minecraft:leather_leggings\",count:1,components:{{\"minecraft:dyed_color\":{rgb}}}}},feet:{{id:\"minecraft:leather_boots\",count:1,components:{{\"minecraft:dyed_color\":{rgb}}}}}}}}}",
        spawn[0], spawn[1], spawn[2], yaw
    );
    cmd_ok(host, &cmd);
}

pub fn spawn_match_bots(host: &mut dyn ServerHost, state: &mut ModState) {
    clear_all_bots(host, state);
    if !state.ai_enabled || state.bots_per_team == 0 {
        return;
    }
    let human_teams: Vec<TeamColor> = state.players.values().map(|p| p.team).collect();
    let mut next_id = 1u32;
    for team in state.map_config.enabled_teams() {
        if human_teams.contains(&team) && !state.ai_teammates {
            continue;
        }
        let Some(tc) = state.map_config.team(team) else {
            continue;
        };
        let (spawn, _) = tc.spawn_pos();
        for i in 0..state.bots_per_team {
            let tag = format!("bw_bot_{next_id}");
            next_id += 1;
            let bot = BotState {
                tag,
                name: format!("{} AI-{}", team.display_zh(), i + 1),
                team,
                eliminated: false,
                respawn_ticks: 0,
                pos: spawn,
                bed_mine_ticks: 0,
                tier: 0,
                alive_entity: true,
                last_warn_tick: 0,
                attack_cooldown: 0,
                path: Vec::new(),
                path_cooldown: 0,
                stuck_ticks: 0,
            };
            spawn_bot_entity(host, state, &bot);
            state.bots.push(bot);
        }
    }
}

pub fn handle_bot_death(
    host: &mut dyn ServerHost,
    state: &mut ModState,
    bot_idx: usize,
    pos: [f64; 3],
    void_death: bool,
) {
    let (bot_name, bot_team) = match state.bots.get(bot_idx) {
        Some(bot) if !bot.eliminated && bot.respawn_ticks == 0 => (bot.name.clone(), bot.team),
        _ => return,
    };
    let bed_alive = state.team_state(bot_team).bed_alive;
    let Some(bot) = state.bots.get_mut(bot_idx) else {
        return;
    };
    bot.alive_entity = false;
    bot.bed_mine_ticks = 0;
    bot.path.clear();
    if bed_alive {
        bot.respawn_ticks = RESPAWN_TICKS;
    } else {
        bot.eliminated = true;
        bot.respawn_ticks = 0;
    }

    if !void_death {
        let cmd_iron = format!(
            "execute in {ARENA_LEVEL} run summon minecraft:item {:.2} {:.2} {:.2} {{Item:{{id:\"minecraft:iron_ingot\",count:3}}}}",
            pos[0], pos[1] + 0.5, pos[2]
        );
        let cmd_gold = format!(
            "execute in {ARENA_LEVEL} run summon minecraft:item {:.2} {:.2} {:.2} {{Item:{{id:\"minecraft:gold_ingot\",count:1}}}}",
            pos[0], pos[1] + 0.5, pos[2]
        );
        let _ = host.commands().run_console_command(&cmd_iron);
        let _ = host.commands().run_console_command(&cmd_gold);
    }

    if bed_alive {
        broadcast_arena(
            host,
            state,
            keys::colored(format!("{bot_name} 被击败了！（5 秒后复活）"), "gray"),
        );
    } else {
        broadcast_arena(
            host,
            state,
            keys::bold(format!("{bot_name} 已被淘汰！[终极击杀!]"), "aqua"),
        );
        if let Some(w) = state.check_winner() {
            end_match(host, state, Some(w));
        }
    }
}

#[derive(Clone)]
enum BotTarget {
    Human(u128, [f64; 3]),
    Bot(usize, [f64; 3], String),
}

/// Called every 6 ticks (0.3s) during `GamePhase::Running`.
pub fn tick_bots(host: &mut dyn ServerHost, state: &mut ModState) {
    if state.bots.is_empty() {
        return;
    }

    let mut human_targets: Vec<(u128, TeamColor, [f64; 3])> = Vec::new();
    for (&uuid, bp) in &state.players {
        if bp.eliminated || bp.respawn_ticks > 0 {
            continue;
        }
        if let Some(p) = host.player(uuid) {
            if let Some(pos) = p.entity().position(host) {
                human_targets.push((uuid, bp.team, pos));
            }
        }
    }

    // Snapshot all living AI bots so bots fight EACH OTHER instead of all 3v1ing the human!
    let mut bot_targets: Vec<(usize, TeamColor, [f64; 3], String)> = Vec::new();
    for (i, b) in state.bots.iter().enumerate() {
        if !b.eliminated && b.respawn_ticks == 0 && b.alive_entity {
            bot_targets.push((i, b.team, b.pos, b.tag.clone()));
        }
    }

    let mut to_respawn = Vec::new();
    let mut to_die: Vec<(usize, [f64; 3], bool)> = Vec::new();
    let mut bed_breaks: Vec<(TeamColor, String)> = Vec::new();
    let mut warn_players: Vec<(TeamColor, String)> = Vec::new();
    let mut melee_hits: Vec<(u128, String, [f64; 3])> = Vec::new();
    let mut bot_melee_hits: Vec<(String, String, [f64; 3], [f64; 3])> = Vec::new();

    for idx in 0..state.bots.len() {
        if state.bots[idx].eliminated {
            continue;
        }
        if state.bots[idx].respawn_ticks > 0 {
            state.bots[idx].respawn_ticks = state.bots[idx].respawn_ticks.saturating_sub(6);
            if state.bots[idx].respawn_ticks == 0 {
                to_respawn.push(idx);
            }
            continue;
        }
        state.bots[idx].attack_cooldown = state.bots[idx].attack_cooldown.saturating_sub(6);
        state.bots[idx].path_cooldown = state.bots[idx].path_cooldown.saturating_sub(6);

        let tag = state.bots[idx].tag.clone();
        let team = state.bots[idx].team;
        let name = state.bots[idx].name.clone();

        let radius = state.map_config.entity_radius();
        let exists = cmd_ok(
            host,
            &format!("execute in {ARENA_LEVEL} positioned 0 72 0 if entity @e[tag={tag},distance=..{radius}]"),
        );
        if !exists {
            to_die.push((idx, state.bots[idx].pos, false));
            continue;
        }

        let mut cur = state.bots[idx].pos;
        if let Some(lvl) = crate::storage::find_level(host, ARENA_LEVEL) {
            if let Some(ents) = lvl.all_entities(host) {
                for e in ents {
                    if e.tags(host).is_some_and(|ts| ts.iter().any(|t| t == &tag)) {
                        if let Some(p) = e.position(host) {
                            cur = p;
                            state.bots[idx].pos = p;
                        }
                        break;
                    }
                }
            }
        }
        if cur[1] < state.map_config.void_y {
            let _ = host.commands().run_console_command(&format!(
                "execute in {ARENA_LEVEL} positioned 0 72 0 run kill @e[tag={tag},distance=..{radius}]"
            ));
            to_die.push((idx, cur, true));
            continue;
        }

        // Choose nearest enemy (human OR enemy AI bot!) within 18 blocks.
        let mut goal_f = state.map_config.mid_pos();
        let mut best_dist2 = 18.0 * 18.0;
        let mut target_enemy: Option<BotTarget> = None;
        let mut target_bed_team: Option<TeamColor> = None;

        for &(huuid, ht, hpos) in &human_targets {
            if ht == team {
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
            if other_idx == idx || bt == team {
                continue;
            }
            let d2 = dist2_xz(cur, bpos);
            if d2 <= best_dist2 {
                best_dist2 = d2;
                goal_f = bpos;
                target_enemy = Some(BotTarget::Bot(other_idx, bpos, btag.clone()));
            }
        }

        if target_enemy.is_none() && state.elapsed_ticks >= 240 {
            if let Some(enemy_team) = state
                .map_config
                .enabled_teams()
                .into_iter()
                .filter(|&t| t != team && state.team_state(t).bed_alive)
                .filter(|&t| {
                    state.players.values().any(|p| p.team == t)
                        || state.bots.iter().any(|b| b.team == t && !b.eliminated)
                })
                .min_by(|a, b| {
                    let fa = state.map_config.team(*a).map(|c| c.bed_blocks()[0]).unwrap_or([0, 65, 0]);
                    let fb = state.map_config.team(*b).map(|c| c.bed_blocks()[0]).unwrap_or([0, 65, 0]);
                    let pa = [fa[0] as f64 + 0.5, fa[1] as f64, fa[2] as f64 + 0.5];
                    let pb = [fb[0] as f64 + 0.5, fb[1] as f64, fb[2] as f64 + 0.5];
                    dist2_xz(cur, pa).total_cmp(&dist2_xz(cur, pb))
                })
            {
                if let Some(tc) = state.map_config.team(enemy_team) {
                    let bed = tc.bed_blocks()[0];
                    goal_f = [bed[0] as f64 + 0.5, bed[1] as f64, bed[2] as f64 + 0.5];
                    target_bed_team = Some(enemy_team);
                }
            }
        }

        let dx = goal_f[0] - cur[0];
        let dz = goal_f[2] - cur[2];
        let dist = (dx * dx + dz * dz).sqrt();
        let yaw = (-dx).atan2(dz).to_degrees();

        // Melee attack nearest enemy (human OR enemy AI bot) if close and roughly same height (no hitting through floors/walls!)
        let mut fighting_close = false;
        if let Some(ref enemy) = target_enemy {
            match enemy {
                BotTarget::Human(huuid, hpos) => {
                    if dist <= 3.0 && (hpos[1] - cur[1]).abs() <= 2.2 {
                        if state.bots[idx].attack_cooldown == 0 {
                            state.bots[idx].attack_cooldown = 20;
                            melee_hits.push((*huuid, tag.clone(), cur));
                        }
                        if dist <= 2.0 {
                            fighting_close = true;
                        }
                    }
                }
                BotTarget::Bot(_, bpos, btag) => {
                    if dist <= 3.0 && (bpos[1] - cur[1]).abs() <= 2.2 {
                        if state.bots[idx].attack_cooldown == 0 {
                            state.bots[idx].attack_cooldown = 20;
                            bot_melee_hits.push((tag.clone(), btag.clone(), cur, *bpos));
                        }
                        if dist <= 2.2 {
                            fighting_close = true;
                        }
                    }
                }
            }
        }
        if fighting_close {
            let _ = host.commands().run_console_command(&format!(
                "execute in {ARENA_LEVEL} positioned 0 72 0 run tp @e[tag={tag},limit=1,distance=..{radius}] {:.2} {:.2} {:.2} {:.1} 0",
                cur[0], cur[1], cur[2], yaw
            ));
            continue;
        }

        // Bed mining (requires close XZ and Y proximity!)
        if let Some(bt) = target_bed_team {
            if dist <= 3.6 && (goal_f[1] - cur[1]).abs() <= 2.5 {
                state.bots[idx].bed_mine_ticks += 6;
                if state.tick.saturating_sub(state.bots[idx].last_warn_tick) >= 40 {
                    state.bots[idx].last_warn_tick = state.tick;
                    warn_players.push((bt, name.clone()));
                }
                if state.bots[idx].bed_mine_ticks >= 84 {
                    state.bots[idx].bed_mine_ticks = 0;
                    bed_breaks.push((bt, name.clone()));
                }
                continue;
            }
        }

        // Recompute 3D A* path if empty or timer elapsed.
        let start_cell = [cur[0].floor() as i32, cur[1].floor() as i32, cur[2].floor() as i32];
        let goal_cell = [goal_f[0].floor() as i32, goal_f[1].floor() as i32, goal_f[2].floor() as i32];
        if state.bots[idx].path.is_empty() || state.bots[idx].path_cooldown == 0 {
            let new_path = find_path_3d(state, start_cell, goal_cell);
            state.bots[idx].path = new_path;
            state.bots[idx].path_cooldown = 40; // re-plan every 2s
        }

        // Pop next collision-verified waypoint!
        let next_opt = state.bots[idx].path.first().copied();
        if let Some(next_cell) = next_opt {
            if !headroom_ok(state, next_cell) {
                // Dynamically blocked (e.g. player placed wool wall) — clear & replan next tick, NEVER phase through!
                state.bots[idx].path.clear();
                state.bots[idx].path_cooldown = 0;
                state.bots[idx].stuck_ticks += 6;
                continue;
            }
            state.bots[idx].path.remove(0);
            state.bots[idx].stuck_ticks = 0;

            // Only place a wool bridge block under `next_cell` if both `next_cell - 1` and `next_cell - 2` are air (real void gap!).
            let below = [next_cell[0], next_cell[1] - 1, next_cell[2]];
            let below2 = [next_cell[0], next_cell[1] - 2, next_cell[2]];
            if !state.is_solid(below) && !state.is_solid(below2) {
                state.building_world = true;
                set_block(host, ARENA_LEVEL, below, team.wool_block());
                state.building_world = false;
                state.placed_blocks.insert(below);
            }

            let tx = next_cell[0] as f64 + 0.5;
            let ty = next_cell[1] as f64;
            let tz = next_cell[2] as f64 + 0.5;
            let step_yaw = (-(tx - cur[0])).atan2(tz - cur[2]).to_degrees();
            let _ = host.commands().run_console_command(&format!(
                "execute in {ARENA_LEVEL} positioned 0 72 0 run tp @e[tag={tag},limit=1,distance=..{radius}] {:.2} {:.2} {:.2} {:.1} 0",
                tx, ty, tz, step_yaw
            ));
            state.bots[idx].pos = [tx, ty, tz];
        } else {
            // Keep facing target smoothly while waiting for replan.
            let _ = host.commands().run_console_command(&format!(
                "execute in {ARENA_LEVEL} positioned 0 72 0 run tp @e[tag={tag},limit=1,distance=..{radius}] {:.2} {:.2} {:.2} {:.1} 0",
                cur[0], cur[1], cur[2], yaw
            ));
        }
    }

    for (huuid, tag, bpos) in melee_hits {
        if let Some(p) = host.player(huuid) {
            let _ = p.entity().hurt(host, "minecraft:mob_attack", 3.5, None, None);
            if let Some(hpos) = p.entity().position(host) {
                let kx = hpos[0] - bpos[0];
                let kz = hpos[2] - bpos[2];
                let kl = (kx * kx + kz * kz).sqrt().max(0.01);
                let _ = p.set_velocity(host, [kx / kl * 0.35, 0.25, kz / kl * 0.35]);
            }
            let _ = p.play_sound(host, "minecraft:entity.player.hurt", SoundSource::Players, 0.8, 1.0);
        }
        if let Some(lvl) = crate::storage::find_level(host, ARENA_LEVEL) {
            if let Some(ents) = lvl.all_entities(host) {
                for e in ents {
                    if e.tags(host).is_some_and(|ts| ts.iter().any(|t| t == &tag)) {
                        if let Some(lv) = host.living(e) {
                            let _ = lv.swing(host, Hand::Main, true);
                        }
                        break;
                    }
                }
            }
        }
    }

    // Bot-vs-bot melee combat via console `/damage` so cross-dimension runtime levels always apply hits
    // reliably (real damage, red hurt flash, native knockback, hurt sound, and death -> respawn/elimination!).
    if !bot_melee_hits.is_empty() {
        let radius = state.map_config.entity_radius();
        for (att_tag, tgt_tag, _att_pos, tgt_pos) in bot_melee_hits {
            let dmg_cmd = format!(
                "execute in {ARENA_LEVEL} positioned 0 72 0 run damage @e[tag={tgt_tag},limit=1,distance=..{radius}] 3.5 minecraft:mob_attack by @e[tag={att_tag},limit=1,distance=..{radius}]"
            );
            let _ = host.commands().run_console_command(&dmg_cmd);
            let snd_cmd = format!(
                "execute in {ARENA_LEVEL} positioned {:.2} {:.2} {:.2} run playsound minecraft:entity.player.hurt player @a ~ ~ ~ 0.7 1.0",
                tgt_pos[0], tgt_pos[1], tgt_pos[2]
            );
            let _ = host.commands().run_console_command(&snd_cmd);
            // Best-effort arm swing if `all_entities` exposes the runtime mannequin.
            if let Some(lvl) = crate::storage::find_level(host, ARENA_LEVEL) {
                if let Some(ents) = lvl.all_entities(host) {
                    for e in ents {
                        if e.tags(host).is_some_and(|ts| ts.iter().any(|t| t == &att_tag)) {
                            if let Some(lv) = host.living(e) {
                                let _ = lv.swing(host, Hand::Main, true);
                            }
                            break;
                        }
                    }
                }
            }
        }
    }

    for (idx, pos, is_void) in to_die {
        handle_bot_death(host, state, idx, pos, is_void);
    }
    for idx in to_respawn {
        let team = state.bots[idx].team;
        let Some(tc) = state.map_config.team(team) else {
            continue;
        };
        let (sp, _) = tc.spawn_pos();
        state.bots[idx].pos = sp;
        state.bots[idx].alive_entity = true;
        state.bots[idx].path.clear();
        let bot_clone = state.bots[idx].clone();
        spawn_bot_entity(host, state, &bot_clone);
    }
    for (bt, bname) in warn_players {
        for (uuid, bp) in &state.players {
            if bp.team == bt {
                if let Some(p) = host.player(*uuid) {
                    let _ = p.action_bar(host, keys::bold(format!("⚠ 你的床正在被 {bname} 攻击！"), "red"));
                    let _ = p.play_sound(host, "minecraft:block.note_block.pling", SoundSource::Players, 0.9, 0.6);
                }
            }
        }
    }
    for (bt, bname) in bed_breaks {
        break_team_bed(host, state, bt, None);
        broadcast_arena(
            host,
            state,
            keys::bold(format!("({bname} 挖掉了 {} 的床！)", bt.display_zh()), "red"),
        );
    }
}

fn dist2_xz(a: [f64; 3], b: [f64; 3]) -> f64 {
    let dx = a[0] - b[0];
    let dz = a[2] - b[2];
    dx * dx + dz * dz
}

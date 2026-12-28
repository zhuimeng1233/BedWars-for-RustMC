//! BedWars AI bots using `minecraft:mannequin` (default Steve player model)
//! with zero-IPC 3D A* pathfinding, team-size filling, zero equipment drops,
//! full kill credit, synced team enchantments, roles, wall breaking, strafing,
//! jump-crits, bow shots, and progressive gear upgrades!
use crate::arena::{cmd_ok, set_block};
use crate::game::{break_team_bed, broadcast_arena, end_match, send_bedwars_sidebar};
use crate::keys;
use crate::model::{
    ARENA_LEVEL, ATTACKER_MEMORY_TICKS, BotRole, BotState, ModState, RESPAWN_TICKS, TeamColor,
};
use crate::storage::save_player_record;
use mod_api::{Hand, ServerHost, SoundSource};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

const BOT_KILL_XP_REWARD: i32 = 7; // 3 iron (3) + 1 gold (4)

/// Returns whether the current configuration will spawn at least one AI bot when a match starts.
pub fn will_spawn_any_bot(state: &ModState) -> bool {
    if !state.ai_enabled {
        return false;
    }
    let target = state.effective_team_size() as usize;
    for team in state.map_config.enabled_teams() {
        let humans = state.players.values().filter(|p| p.team == team).count();
        if humans > 0 && !state.fill_player_team {
            continue;
        }
        if target > humans {
            return true;
        }
    }
    false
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

/// Fast bounded 3D A* pathfinder with gentle per-bot lane bias so teammates fan out
/// instead of marching single-file. Prefers walkable terrain and bridges over void only when needed.
fn find_path_3d(state: &ModState, start: [i32; 3], goal: [i32; 3], flank_bias: usize) -> Vec<[i32; 3]> {
    if !headroom_ok(state, start) {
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

    // Rotate cardinal expansion order per bot index so bots take diverse lanes/flanks!
    let base_dirs = [[1i32, 0], [-1, 0], [0, 1], [0, -1]];
    let dirs = [
        base_dirs[flank_bias % 4],
        base_dirs[(flank_bias + 1) % 4],
        base_dirs[(flank_bias + 2) % 4],
        base_dirs[(flank_bias + 3) % 4],
    ];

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

        for (dir_idx, &[dx, dz]) in dirs.iter().enumerate() {
            let nx = p[0] + dx;
            let nz = p[2] + dz;
            if nx < min_x || nx > max_x || nz < min_z || nz > max_z {
                continue;
            }
            // Subtle tie-breaker bias encouraging flanked routes.
            let bias_cost = if flank_bias % 3 == 1 && dir_idx == 1 {
                -1
            } else if flank_bias % 3 == 2 && dir_idx == 2 {
                -1
            } else {
                0
            };

            let flat = [nx, p[1], nz];
            if headroom_ok(state, flat) {
                let grounded = has_ground(state, flat);
                let is_bed_cell = state.team_of_bed(flat).is_some();
                let step_cost = if grounded {
                    10 + bias_cost + if is_bed_cell { 18 } else { 0 }
                } else if p[1] >= bridge_min_y && p[1] <= bridge_max_y {
                    34
                } else {
                    9999
                };
                if step_cost < 9999 {
                    let ng = cur.g + step_cost;
                    if ng < *g_score.get(&flat).unwrap_or(&i32::MAX) {
                        g_score.insert(flat, ng);
                        came_from.insert(flat, p);
                        open.push(Node { f: ng + heuristic(flat, goal), g: ng, pos: flat });
                    }
                }
            } else if state.placed_blocks.contains(&flat) || state.placed_blocks.contains(&[nx, p[1] + 1, nz]) {
                // Allow routing through player-placed wool/walls at higher cost so bots break through!
                let ng = cur.g + 42;
                if ng < *g_score.get(&flat).unwrap_or(&i32::MAX) {
                    g_score.insert(flat, ng);
                    came_from.insert(flat, p);
                    open.push(Node { f: ng + heuristic(flat, goal), g: ng, pos: flat });
                }
            }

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

            if headroom_ok(state, flat) {
                for drop in [1i32, 2] {
                    let down = [nx, p[1] - drop, nz];
                    if down[1] >= state.map_config.build_bounds.min[1]
                        && headroom_ok(state, down)
                        && has_ground(state, down)
                    {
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
    let _ = host.commands().run_command(&format!(
        "execute in {ARENA_LEVEL} positioned 0 72 0 run kill @e[tag=bw_ai,distance=..{radius}]"
    ));
    state.bots.clear();
}

fn bot_gear_ids(tier: u8, armor_tier: u8) -> (&'static str, &'static str, &'static str, bool) {
    let sword = match tier {
        0 => "minecraft:stone_sword",
        1 => "minecraft:iron_sword",
        _ => "minecraft:diamond_sword",
    };
    let (legs, boots, dyed_legs) = match armor_tier {
        0 => ("minecraft:leather_leggings", "minecraft:leather_boots", true),
        1 => ("minecraft:chainmail_leggings", "minecraft:chainmail_boots", false),
        _ => ("minecraft:iron_leggings", "minecraft:iron_boots", false),
    };
    (sword, legs, boots, dyed_legs)
}

fn equip_snbt(id: &str, dyed_rgb: Option<i32>, sharp: u8, prot: u8) -> String {
    let mut comps: Vec<String> = vec!["\"minecraft:unbreakable\":{}".to_string()];
    if let Some(rgb) = dyed_rgb {
        comps.push(format!("\"minecraft:dyed_color\":{rgb}"));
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

pub fn spawn_bot_entity(host: &mut dyn ServerHost, state: &ModState, bot: &BotState) {
    let Some(tc) = state.map_config.team(bot.team) else {
        return;
    };
    let radius = state.map_config.entity_radius();
    let (spawn, [yaw, _]) = tc.spawn_pos();
    let rgb = keys::team_dyed_rgb(bot.team);
    let up = state.team_state(bot.team).upgrades;
    let (sword, legs, boots, dyed_legs) = bot_gear_ids(bot.tier, bot.armor_tier);
    let mainhand = equip_snbt(sword, None, up.sharpness, 0);
    let head = equip_snbt("minecraft:leather_helmet", Some(rgb), 0, up.protection);
    let chest = equip_snbt("minecraft:leather_chestplate", Some(rgb), 0, up.protection);
    let legs_s = equip_snbt(legs, dyed_legs.then_some(rgb), 0, up.protection);
    let feet_s = equip_snbt(boots, dyed_legs.then_some(rgb), 0, up.protection);
    let label = &bot.name;
    let color = bot.team.text_color();
    let tag = &bot.tag;
    let team_id = bot.team.id();

    let _ = host.commands().run_command(&format!(
        "execute in {ARENA_LEVEL} positioned 0 72 0 run kill @e[tag={tag},distance=..{radius}]"
    ));
    let cmd = format!(
        "execute in {ARENA_LEVEL} run summon minecraft:mannequin {:.2} {:.2} {:.2} {{PersistenceRequired:1b,hide_description:1b,Rotation:[{:.1}f,0.0f],Tags:[\"bw_ai\",\"bw_ai_{team_id}\",\"{tag}\"],CustomName:{{\"text\":\"{label}\",\"color\":\"{color}\",\"bold\":true}},CustomNameVisible:1b,drop_chances:{{mainhand:0.0f,offhand:0.0f,head:0.0f,chest:0.0f,legs:0.0f,feet:0.0f}},equipment:{{mainhand:{mainhand},head:{head},chest:{chest},legs:{legs_s},feet:{feet_s}}}}}",
        spawn[0], spawn[1], spawn[2], yaw
    );
    cmd_ok(host, &cmd);
}

/// Refreshes equipment & team enchantments on all living AI bots belonging to `team`.
pub fn refresh_team_bot_gear(host: &mut dyn ServerHost, state: &ModState, team: TeamColor) {
    let radius = state.map_config.entity_radius();
    let rgb = keys::team_dyed_rgb(team);
    let up = state.team_state(team).upgrades;
    for bot in state.bots.iter().filter(|b| b.team == team && !b.eliminated && b.alive_entity) {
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
        let ench_metal_p = if up.protection > 0 {
            format!("[minecraft:unbreakable={{}},minecraft:enchantments={{\"minecraft:protection\":{}}}]", up.protection)
        } else {
            "[minecraft:unbreakable={}]".to_string()
        };
        let _ = host.commands().run_command(&format!(
            "execute in {ARENA_LEVEL} positioned 0 72 0 run item replace entity @e[tag={},limit=1,distance=..{radius}] weapon.mainhand with {sword}{ench_s}",
            bot.tag
        ));
        let _ = host.commands().run_command(&format!(
            "execute in {ARENA_LEVEL} positioned 0 72 0 run item replace entity @e[tag={},limit=1,distance=..{radius}] armor.head with minecraft:leather_helmet{ench_p}",
            bot.tag
        ));
        let _ = host.commands().run_command(&format!(
            "execute in {ARENA_LEVEL} positioned 0 72 0 run item replace entity @e[tag={},limit=1,distance=..{radius}] armor.chest with minecraft:leather_chestplate{ench_p}",
            bot.tag
        ));
        let l_comp = if dyed_legs { &ench_p } else { &ench_metal_p };
        let _ = host.commands().run_command(&format!(
            "execute in {ARENA_LEVEL} positioned 0 72 0 run item replace entity @e[tag={},limit=1,distance=..{radius}] armor.legs with {legs}{l_comp}",
            bot.tag
        ));
        let _ = host.commands().run_command(&format!(
            "execute in {ARENA_LEVEL} positioned 0 72 0 run item replace entity @e[tag={},limit=1,distance=..{radius}] armor.feet with {boots}{l_comp}",
            bot.tag
        ));
    }
}

/// Spawns AI bots to fill each team up to `state.effective_team_size()`.
/// Example: `team_size = 2`, 1 human on Red with `fill_player_team = true` -> spawns **1** Red AI (total 2),
/// and **2** AIs on every empty enemy team (total 2 each).
pub fn spawn_match_bots(host: &mut dyn ServerHost, state: &mut ModState) {
    clear_all_bots(host, state);
    if !state.ai_enabled {
        return;
    }
    let target_size = state.effective_team_size() as usize;
    let mut next_id = 1u32;
    let roles = [BotRole::Rusher, BotRole::Defender, BotRole::Collector, BotRole::Balanced];

    for team in state.map_config.enabled_teams() {
        let humans = state.players.values().filter(|p| p.team == team).count();
        if humans > 0 && !state.fill_player_team {
            continue;
        }
        let needed = target_size.saturating_sub(humans);
        if needed == 0 {
            continue;
        }
        let Some(tc) = state.map_config.team(team) else {
            continue;
        };
        let (spawn, _) = tc.spawn_pos();
        for i in 0..needed {
            let tag = format!("bw_bot_{next_id}");
            let role = roles[(next_id as usize) % roles.len()];
            next_id += 1;
            let bot = BotState {
                tag,
                name: format!("{} AI-{}", team.display_zh(), i + 1),
                team,
                role,
                entity_id: None,
                last_attacker: None,
                eliminated: false,
                respawn_ticks: 0,
                pos: spawn,
                bed_mine_ticks: 0,
                wall_break_ticks: 0,
                tier: 0,
                armor_tier: 0,
                alive_entity: true,
                last_warn_tick: 0,
                attack_cooldown: 0,
                bow_cooldown: 40,
                strafe_sign: if i % 2 == 0 { 1.0 } else { -1.0 },
                hit_count: 0,
                path: Vec::new(),
                path_cooldown: 0,
                stuck_ticks: 0,
            };
            spawn_bot_entity(host, state, &bot);
            state.bots.push(bot);
        }
    }
}

/// Finds the best matching living bot index when a player attacks a mannequin in `ARENA_LEVEL`.
pub fn resolve_bot_for_attack(
    host: &dyn ServerHost,
    state: &ModState,
    entity_id: u32,
    attacker_pos: Option<[f64; 3]>,
) -> Option<usize> {
    if let Some(idx) = state
        .bots
        .iter()
        .position(|b| b.entity_id == Some(entity_id) && !b.eliminated && b.respawn_ticks == 0)
    {
        return Some(idx);
    }
    let apos = attacker_pos?;
    let mut best: Option<(f64, usize)> = None;
    for (idx, b) in state.bots.iter().enumerate() {
        if b.eliminated || b.respawn_ticks > 0 || !b.alive_entity {
            continue;
        }
        let d2 = dist2_xz(apos, b.pos) + (apos[1] - b.pos[1]).powi(2);
        if d2 <= 42.25 && best.is_none_or(|(bd, _)| d2 < bd) {
            best = Some((d2, idx));
        }
    }
    let _ = host;
    best.map(|(_, i)| i)
}

pub fn handle_bot_death(
    host: &mut dyn ServerHost,
    state: &mut ModState,
    bot_idx: usize,
    _pos: [f64; 3],
    _void_death: bool,
    explicit_killer: Option<u128>,
) {
    let (bot_name, bot_team, last_att) = match state.bots.get(bot_idx) {
        Some(bot) if !bot.eliminated && bot.respawn_ticks == 0 => {
            (bot.name.clone(), bot.team, bot.last_attacker)
        }
        _ => return,
    };
    let killer_uuid = explicit_killer.or_else(|| {
        last_att.and_then(|(k, t)| {
            (state.tick.saturating_sub(t) <= ATTACKER_MEMORY_TICKS).then_some(k)
        })
    });

    let bed_alive = state.team_state(bot_team).bed_alive;
    let Some(bot) = state.bots.get_mut(bot_idx) else {
        return;
    };
    bot.alive_entity = false;
    bot.entity_id = None;
    bot.last_attacker = None;
    bot.bed_mine_ticks = 0;
    bot.wall_break_ticks = 0;
    bot.path.clear();
    if bed_alive {
        bot.respawn_ticks = RESPAWN_TICKS;
    } else {
        bot.eliminated = true;
        bot.respawn_ticks = 0;
    }

    // Credit human killer immediately (XP bonus directly — zero dropped equipment or clutter!).
    let killer_name = killer_uuid.and_then(|ku| state.players.get(&ku).map(|p| p.name.clone()));
    if let Some(ku) = killer_uuid {
        if let Some(kp) = state.players.get_mut(&ku) {
            kp.kills += 1;
            if !bed_alive {
                kp.final_kills += 1;
            }
        }
        if let Some(rec) = state.player_records.get_mut(&ku) {
            rec.bw_kills += 1;
        }
        save_player_record(host, state, ku);
        if let Some(killer) = host.player(ku) {
            let _ = killer.give_levels(host, BOT_KILL_XP_REWARD);
            let _ = killer.play_sound(
                host,
                "minecraft:entity.experience_orb.pickup",
                SoundSource::Players,
                0.7,
                1.35,
            );
            let _ = killer.action_bar(
                host,
                keys::bold(format!("击杀 {bot_name}！+{BOT_KILL_XP_REWARD} 经验"), "green"),
            );
            send_bedwars_sidebar(host, state, killer);
        }
    }

    let suffix = if bed_alive { "（5 秒后复活）" } else { " [终极击杀!]" };
    let msg = match killer_name {
        Some(kn) => format!("{bot_name} 被 {kn} 击杀了！{suffix}"),
        None => format!("{bot_name} 被击败了！{suffix}"),
    };
    broadcast_arena(host, state, keys::colored(msg, if bed_alive { "gray" } else { "aqua" }));

    if !bed_alive {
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

    // Progressive gear upgrades over match time (tier 1 at 3:00, tier 2 at 8:00).
    let target_sword_tier: u8 = if state.elapsed_ticks >= 9600 {
        2
    } else if state.elapsed_ticks >= 3600 {
        1
    } else {
        0
    };
    let target_armor_tier: u8 = if state.elapsed_ticks >= 9600 {
        2
    } else if state.elapsed_ticks >= 4800 {
        1
    } else {
        0
    };
    let mut upgraded_teams: Vec<TeamColor> = Vec::new();
    for b in state.bots.iter_mut() {
        if !b.eliminated && (b.tier < target_sword_tier || b.armor_tier < target_armor_tier) {
            b.tier = b.tier.max(target_sword_tier);
            b.armor_tier = b.armor_tier.max(target_armor_tier);
            if !upgraded_teams.contains(&b.team) {
                upgraded_teams.push(b.team);
            }
        }
    }
    for t in upgraded_teams {
        refresh_team_bot_gear(host, state, t);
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

    // Refresh entity_id & position cache from runtime level where available.
    if let Some(lvl) = crate::storage::find_level(host, ARENA_LEVEL) {
        if let Some(ents) = lvl.all_entities(host) {
            for e in ents {
                let Some(tags) = e.tags(host) else {
                    continue;
                };
                if !tags.iter().any(|t| t == "bw_ai") {
                    continue;
                }
                if let Some(bot_tag) = tags.iter().find(|t| t.starts_with("bw_bot_")) {
                    if let Some(b) = state.bots.iter_mut().find(|b| &b.tag == bot_tag) {
                        b.entity_id = Some(e.id());
                        if let Some(p) = e.position(host) {
                            b.pos = p;
                        }
                    }
                }
            }
        }
    }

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
    let mut melee_hits: Vec<(u128, String, [f64; 3], f32, bool)> = Vec::new();
    let mut bot_melee_hits: Vec<(String, String, [f64; 3], [f64; 3], f32)> = Vec::new();
    let mut bow_shots: Vec<(String, [f64; 3], [f64; 3])> = Vec::new();

    let radius = state.map_config.entity_radius();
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
        state.bots[idx].bow_cooldown = state.bots[idx].bow_cooldown.saturating_sub(6);

        let tag = state.bots[idx].tag.clone();
        let team = state.bots[idx].team;
        let name = state.bots[idx].name.clone();
        let role = state.bots[idx].role;
        let tier = state.bots[idx].tier;
        let sharp = state.team_state(team).upgrades.sharpness;
        let base_dmg = 3.2 + (tier as f32) * 0.9 + (sharp as f32) * 1.1;

        let exists = cmd_ok(
            host,
            &format!("execute in {ARENA_LEVEL} positioned 0 72 0 if entity @e[tag={tag},distance=..{radius}]"),
        );
        if !exists {
            to_die.push((idx, state.bots[idx].pos, false));
            continue;
        }

        let cur = state.bots[idx].pos;
        if cur[1] < state.map_config.void_y {
            let _ = host.commands().run_command(&format!(
                "execute in {ARENA_LEVEL} positioned 0 72 0 run kill @e[tag={tag},distance=..{radius}]"
            ));
            to_die.push((idx, cur, true));
            continue;
        }

        // Dynamic target selection based on role:
        // - Check own bed defense first if Defender/Balanced and enemy is close to our base!
        let mut goal_f = state.map_config.mid_pos();
        let aggro_range = if role == BotRole::Rusher { 22.0 } else { 18.0 };
        let mut best_dist2 = aggro_range * aggro_range;
        let mut target_enemy: Option<BotTarget> = None;
        let mut target_bed_team: Option<TeamColor> = None;

        if matches!(role, BotRole::Defender | BotRole::Balanced) && state.team_state(team).bed_alive {
            if let Some(my_tc) = state.map_config.team(team) {
                let bed = my_tc.island_center;
                let bed_f = [bed[0] as f64 + 0.5, bed[1] as f64, bed[2] as f64 + 0.5];
                for &(huuid, ht, hpos) in &human_targets {
                    if ht != team && dist2_xz(bed_f, hpos) <= 18.0 * 18.0 {
                        goal_f = hpos;
                        best_dist2 = dist2_xz(cur, hpos);
                        target_enemy = Some(BotTarget::Human(huuid, hpos));
                        break;
                    }
                }
                if target_enemy.is_none() {
                    for &(oi, bt, bpos, ref btag) in &bot_targets {
                        if oi != idx && bt != team && dist2_xz(bed_f, bpos) <= 18.0 * 18.0 {
                            goal_f = bpos;
                            best_dist2 = dist2_xz(cur, bpos);
                            target_enemy = Some(BotTarget::Bot(oi, bpos, btag.clone()));
                            break;
                        }
                    }
                }
            }
        }

        if target_enemy.is_none() {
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
        }

        if target_enemy.is_none() {
            match role {
                BotRole::Defender if state.team_state(team).bed_alive && state.elapsed_ticks < 2400 => {
                    if let Some(tc) = state.map_config.team(team) {
                        let [bf, _] = tc.bed_blocks();
                        let cx = state.map_config.center[0] as f64 - bf[0] as f64;
                        let cz = state.map_config.center[2] as f64 - bf[2] as f64;
                        let len = (cx * cx + cz * cz).sqrt().max(1.0);
                        let nx = cx / len;
                        let nz = cz / len;
                        // Patrol 3 blocks in front of the bed toward mid (never stand inside the bed block!).
                        let sway = ((state.tick / 80 + idx as u64) % 3) as f64 - 1.0;
                        let px = bf[0] as f64 + 0.5 + nx * 3.0 + (-nz) * (sway * 2.0);
                        let pz = bf[2] as f64 + 0.5 + nz * 3.0 + nx * (sway * 2.0);
                        goal_f = [px, bf[1] as f64, pz];
                    }
                }
                BotRole::Collector if state.elapsed_ticks % 1200 < 600 && !state.map_config.diamond_islands.is_empty() => {
                    let pick = state.map_config.diamond_islands[idx % state.map_config.diamond_islands.len()];
                    goal_f = [pick[0] as f64 + 0.5, pick[1] as f64, pick[2] as f64 + 0.5];
                }
                _ if state.elapsed_ticks >= 180 => {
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
                _ => {}
            }
        }

        let dx = goal_f[0] - cur[0];
        let dz = goal_f[2] - cur[2];
        let dist = (dx * dx + dz * dz).sqrt();
        let yaw = (-dx).atan2(dz).to_degrees();

        // Mid-range bow shot harassment (6..16 blocks, cooldown 66 ticks)!
        if let Some(ref enemy) = target_enemy {
            let epos = match enemy {
                BotTarget::Human(_, p) => *p,
                BotTarget::Bot(_, p, _) => *p,
            };
            if dist >= 6.5 && dist <= 16.0 && (epos[1] - cur[1]).abs() <= 4.0 && state.bots[idx].bow_cooldown == 0 {
                state.bots[idx].bow_cooldown = 66 + (idx as u32 % 3) * 12;
                bow_shots.push((tag.clone(), [cur[0], cur[1] + 1.5, cur[2]], [epos[0], epos[1] + 1.1, epos[2]]));
            }
        }

        // Melee combat with alternating strafe & jump-crit every 3rd hit!
        let mut fighting_close = false;
        if let Some(ref enemy) = target_enemy {
            match enemy {
                BotTarget::Human(huuid, hpos) => {
                    if dist <= 3.1 && (hpos[1] - cur[1]).abs() <= 2.3 {
                        if state.bots[idx].attack_cooldown == 0 {
                            state.bots[idx].attack_cooldown = 18;
                            state.bots[idx].hit_count += 1;
                            let is_crit = state.bots[idx].hit_count % 3 == 0;
                            let dmg = if is_crit { base_dmg * 1.35 } else { base_dmg };
                            melee_hits.push((*huuid, tag.clone(), cur, dmg, is_crit));
                            state.bots[idx].strafe_sign = -state.bots[idx].strafe_sign;
                        }
                        if dist <= 2.3 {
                            fighting_close = true;
                        }
                    }
                }
                BotTarget::Bot(_, bpos, btag) => {
                    if dist <= 3.1 && (bpos[1] - cur[1]).abs() <= 2.3 {
                        if state.bots[idx].attack_cooldown == 0 {
                            state.bots[idx].attack_cooldown = 18;
                            state.bots[idx].hit_count += 1;
                            let is_crit = state.bots[idx].hit_count % 3 == 0;
                            let dmg = if is_crit { base_dmg * 1.35 } else { base_dmg };
                            bot_melee_hits.push((tag.clone(), btag.clone(), cur, *bpos, dmg));
                            state.bots[idx].strafe_sign = -state.bots[idx].strafe_sign;
                        }
                        if dist <= 2.3 {
                            fighting_close = true;
                        }
                    }
                }
            }
        }
        if fighting_close {
            // Subtle side-step strafe if adjacent ground is open (feels way more alive than a turret!).
            let perp_x = if dist > 0.1 { -dz / dist } else { 1.0 };
            let perp_z = if dist > 0.1 { dx / dist } else { 0.0 };
            let ssign = state.bots[idx].strafe_sign;
            let sx = cur[0] + perp_x * 0.45 * ssign;
            let sz = cur[2] + perp_z * 0.45 * ssign;
            let scell = [sx.floor() as i32, cur[1].floor() as i32, sz.floor() as i32];
            let (tx, tz) = if headroom_ok(state, scell) && has_ground(state, scell) {
                (sx, sz)
            } else {
                (cur[0], cur[2])
            };
            let _ = host.commands().run_command(&format!(
                "execute in {ARENA_LEVEL} positioned 0 72 0 run tp @e[tag={tag},limit=1,distance=..{radius}] {:.2} {:.2} {:.2} {:.1} 0",
                tx, cur[1], tz, yaw
            ));
            state.bots[idx].pos = [tx, cur[1], tz];
            continue;
        }

        // Bed mining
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

        let start_cell = [cur[0].floor() as i32, cur[1].floor() as i32, cur[2].floor() as i32];
        let goal_cell = [goal_f[0].floor() as i32, goal_f[1].floor() as i32, goal_f[2].floor() as i32];
        if state.bots[idx].path.is_empty() || state.bots[idx].path_cooldown == 0 {
            let new_path = find_path_3d(state, start_cell, goal_cell, idx);
            state.bots[idx].path = new_path;
            state.bots[idx].path_cooldown = 36;
        }

        let next_opt = state.bots[idx].path.first().copied();
        if let Some(next_cell) = next_opt {
            if !headroom_ok(state, next_cell) {
                // If blocked by a player-placed wool/block wall, chip it open instead of staring at it!
                let head_cell = [next_cell[0], next_cell[1] + 1, next_cell[2]];
                let blocker = if state.placed_blocks.contains(&next_cell) {
                    Some(next_cell)
                } else if state.placed_blocks.contains(&head_cell) {
                    Some(head_cell)
                } else {
                    None
                };
                if let Some(bp) = blocker {
                    state.bots[idx].wall_break_ticks += 6;
                    if state.bots[idx].wall_break_ticks >= 18 {
                        state.bots[idx].wall_break_ticks = 0;
                        state.placed_blocks.remove(&bp);
                        state.building_world = true;
                        set_block(host, ARENA_LEVEL, bp, "minecraft:air");
                        state.building_world = false;
                        let _ = host.commands().run_command(&format!(
                            "execute in {ARENA_LEVEL} positioned {} {} {} run playsound minecraft:block.wool.break block @a ~ ~ ~ 0.7 1.0",
                            bp[0], bp[1], bp[2]
                        ));
                    }
                    continue;
                }
                state.bots[idx].path.clear();
                state.bots[idx].path_cooldown = 0;
                state.bots[idx].stuck_ticks += 6;
                continue;
            }
            state.bots[idx].wall_break_ticks = 0;
            state.bots[idx].path.remove(0);
            state.bots[idx].stuck_ticks = 0;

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
            let _ = host.commands().run_command(&format!(
                "execute in {ARENA_LEVEL} positioned 0 72 0 run tp @e[tag={tag},limit=1,distance=..{radius}] {:.2} {:.2} {:.2} {:.1} 0",
                tx, ty, tz, step_yaw
            ));
            state.bots[idx].pos = [tx, ty, tz];
        } else {
            let _ = host.commands().run_command(&format!(
                "execute in {ARENA_LEVEL} positioned 0 72 0 run tp @e[tag={tag},limit=1,distance=..{radius}] {:.2} {:.2} {:.2} {:.1} 0",
                cur[0], cur[1], cur[2], yaw
            ));
        }
    }

    for (huuid, tag, bpos, dmg, is_crit) in melee_hits {
        if let Some(p) = host.player(huuid) {
            let _ = p.entity().hurt(host, "minecraft:mob_attack", dmg, None, None);
            if let Some(hpos) = p.entity().position(host) {
                let kx = hpos[0] - bpos[0];
                let kz = hpos[2] - bpos[2];
                let kl = (kx * kx + kz * kz).sqrt().max(0.01);
                let kb_y = if is_crit { 0.34 } else { 0.25 };
                let _ = p.set_velocity(host, [kx / kl * 0.38, kb_y, kz / kl * 0.38]);
            }
            let snd = if is_crit {
                "minecraft:entity.player.attack.crit"
            } else {
                "minecraft:entity.player.hurt"
            };
            let _ = p.play_sound(host, snd, SoundSource::Players, 0.85, 1.0);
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

    if !bot_melee_hits.is_empty() {
        for (att_tag, tgt_tag, _att_pos, tgt_pos, dmg) in bot_melee_hits {
            let dmg_cmd = format!(
                "execute in {ARENA_LEVEL} positioned 0 72 0 run damage @e[tag={tgt_tag},limit=1,distance=..{radius}] {dmg:.1} minecraft:mob_attack by @e[tag={att_tag},limit=1,distance=..{radius}]"
            );
            let _ = host.commands().run_command(&dmg_cmd);
            let snd_cmd = format!(
                "execute in {ARENA_LEVEL} positioned {:.2} {:.2} {:.2} run playsound minecraft:entity.player.hurt player @a ~ ~ ~ 0.7 1.0",
                tgt_pos[0], tgt_pos[1], tgt_pos[2]
            );
            let _ = host.commands().run_command(&snd_cmd);
        }
    }

    for (_tag, origin, target) in bow_shots {
        let dx = target[0] - origin[0];
        let dy = target[1] - origin[1] + 0.08 * (dx * dx + (target[2] - origin[2]).powi(2)).sqrt();
        let dz = target[2] - origin[2];
        let len = (dx * dx + dy * dy + dz * dz).sqrt().max(0.01);
        let speed = 1.45;
        let arrow_cmd = format!(
            "execute in {ARENA_LEVEL} run summon minecraft:arrow {:.2} {:.2} {:.2} {{Motion:[{:.3},{:.3},{:.3}],damage:1.8d,pickup:0b,life:1100s}}",
            origin[0] + dx / len * 0.9,
            origin[1],
            origin[2] + dz / len * 0.9,
            dx / len * speed,
            dy / len * speed,
            dz / len * speed,
        );
        let _ = host.commands().run_command(&arrow_cmd);
        let _ = host.commands().run_command(&format!(
            "execute in {ARENA_LEVEL} positioned {:.2} {:.2} {:.2} run playsound minecraft:entity.arrow.shoot player @a ~ ~ ~ 0.7 1.0",
            origin[0], origin[1], origin[2]
        ));
    }

    for (idx, pos, is_void) in to_die {
        handle_bot_death(host, state, idx, pos, is_void, None);
    }
    for idx in to_respawn {
        let team = state.bots[idx].team;
        let Some(tc) = state.map_config.team(team) else {
            continue;
        };
        let (sp, _) = tc.spawn_pos();
        state.bots[idx].pos = sp;
        state.bots[idx].alive_entity = true;
        state.bots[idx].entity_id = None;
        state.bots[idx].last_attacker = None;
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

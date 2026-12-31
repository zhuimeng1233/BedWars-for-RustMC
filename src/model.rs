//! Core constants, compact 3D voxel bitset, arena geometry, enums, and multi-room state structs
//! (`HubState` + `RoomState`) for Horizon BedWars & Hub `v0.4.0`.
use crate::config::{RoomRuleOverrides, ServerConfig};
use crate::i18n::LangPref;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet, VecDeque};

pub const LOBBY_LEVEL: &str = "horizon_bedwars:lobby";
pub const DEFAULT_ARENA_LEVEL: &str = "horizon_bedwars:arena";
pub const DEFAULT_ROOM_ID: &str = "default";
/// Backwards-compatible alias for default room dimension.
#[allow(dead_code)]
pub const ARENA_LEVEL: &str = DEFAULT_ARENA_LEVEL;

pub const OVERWORLD: &str = "minecraft:overworld";
pub const NETHER: &str = "minecraft:the_nether";
pub const END: &str = "minecraft:the_end";

pub const DEFAULT_HUB_ID: &str = "default_hub";
pub const ATTACKER_MEMORY_TICKS: u64 = 200; // 10 seconds void/kill attribution
pub const FIXED_DAY_TICKS: i64 = 6000; // Crisp noon sky for players in Lobby & BedWars

/// Built-in default BedWars map ID (3 MIT maps embedded directly in the mod!).
pub const DEFAULT_MAP_ID: &str = "autumn_garden_4x5";

/// Time-based base generator escalation config (multiplies WITH diamond Forge upgrades!).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct GenScaleConfig {
    pub start_ticks: u64,
    pub step_ticks: u64,
    pub max_ticks: u64,
    pub step_bonus: f64,
}

impl Default for GenScaleConfig {
    fn default() -> Self {
        Self {
            start_ticks: 12_000, // 10 min
            step_ticks: 6_000,   // 5 min
            max_ticks: 24_000,   // 20 min
            step_bonus: 0.5,
        }
    }
}

impl GenScaleConfig {
    pub fn safe_from_minutes(start_min: u64, step_min: u64, max_min: u64, step_bonus: f64) -> Option<Self> {
        if !(1..=600).contains(&start_min) || !(1..=600).contains(&step_min) || !(1..=600).contains(&max_min) {
            return None;
        }
        let max_clamped = max_min.max(start_min);
        let bonus = if step_bonus.is_finite() { step_bonus.max(0.0).min(10.0) } else { 0.5 };
        Some(Self {
            start_ticks: start_min.checked_mul(1200)?,
            step_ticks: step_min.checked_mul(1200)?,
            max_ticks: max_clamped.checked_mul(1200)?,
            step_bonus: bonus,
        })
    }

    pub fn from_server_config(cfg: &ServerConfig) -> Self {
        Self::safe_from_minutes(cfg.gen_scale_start_min, cfg.gen_scale_step_min, cfg.gen_scale_max_min, 0.5)
            .unwrap_or_default()
    }

    pub fn tier(&self, elapsed_ticks: u64) -> u32 {
        if self.step_ticks == 0 || elapsed_ticks < self.start_ticks {
            return 0;
        }
        let capped = elapsed_ticks.min(self.max_ticks.max(self.start_ticks));
        let steps = (capped.saturating_sub(self.start_ticks)) / self.step_ticks;
        steps.saturating_add(1).min(u32::MAX as u64) as u32
    }

    pub fn multiplier(&self, elapsed_ticks: u64) -> f64 {
        let bonus = if self.step_bonus.is_finite() {
            self.step_bonus.clamp(0.0, 10.0)
        } else {
            0.0
        };
        let m = 1.0 + (self.tier(elapsed_ticks) as f64) * bonus;
        if m.is_finite() { m.clamp(1.0, 100.0) } else { 1.0 }
    }

    pub fn max_tier(&self) -> u32 {
        if self.step_ticks == 0 || self.max_ticks < self.start_ticks {
            return 0;
        }
        let steps = (self.max_ticks.saturating_sub(self.start_ticks)) / self.step_ticks;
        steps.saturating_add(1).min(u32::MAX as u64) as u32
    }
}

/// Compact 3D bitset for static map solid voxels (O(1) shift+mask lookup, ~10× smaller than `HashSet`).
/// Rare out-of-bounds voxels fall back into `extra`.
#[derive(Clone, Debug, Default)]
pub struct SolidVoxelGrid {
    min: [i32; 3],
    dims: [usize; 3],
    bits: Vec<u64>,
    extra: HashSet<[i32; 3]>,
    count: usize,
}

impl SolidVoxelGrid {
    pub fn with_bounds(min: [i32; 3], max: [i32; 3]) -> Self {
        let nmin = [min[0].min(max[0]), min[1].min(max[1]), min[2].min(max[2])];
        let nmax = [min[0].max(max[0]), min[1].max(max[1]), min[2].max(max[2])];
        let dx = (nmax[0] as i64 - nmin[0] as i64 + 1).clamp(1, 512) as usize;
        let dy = (nmax[1] as i64 - nmin[1] as i64 + 1).clamp(1, 256) as usize;
        let dz = (nmax[2] as i64 - nmin[2] as i64 + 1).clamp(1, 512) as usize;
        let total = dx.saturating_mul(dy).saturating_mul(dz);
        if total > 16_777_216 {
            // Guard against excessive allocation on malformed custom maps; rely on `extra`.
            return Self::default();
        }
        let words = (total + 63) / 64;
        Self {
            min: nmin,
            dims: [dx, dy, dz],
            bits: vec![0u64; words],
            extra: HashSet::new(),
            count: 0,
        }
    }

    #[inline]
    fn index(&self, pos: [i32; 3]) -> Option<usize> {
        if self.bits.is_empty() {
            return None;
        }
        let rx = pos[0].checked_sub(self.min[0])?;
        let ry = pos[1].checked_sub(self.min[1])?;
        let rz = pos[2].checked_sub(self.min[2])?;
        if rx < 0 || ry < 0 || rz < 0 {
            return None;
        }
        let (ux, uy, uz) = (rx as usize, ry as usize, rz as usize);
        if ux >= self.dims[0] || uy >= self.dims[1] || uz >= self.dims[2] {
            return None;
        }
        Some((uy * self.dims[2] + uz) * self.dims[0] + ux)
    }

    #[inline]
    pub fn contains(&self, pos: &[i32; 3]) -> bool {
        if let Some(idx) = self.index(*pos) {
            (self.bits[idx >> 6] & (1u64 << (idx & 63))) != 0
        } else {
            self.extra.contains(pos)
        }
    }

    #[inline]
    pub fn insert(&mut self, pos: [i32; 3]) -> bool {
        if let Some(idx) = self.index(pos) {
            let word = &mut self.bits[idx >> 6];
            let mask = 1u64 << (idx & 63);
            if (*word & mask) == 0 {
                *word |= mask;
                self.count += 1;
                true
            } else {
                false
            }
        } else if self.extra.insert(pos) {
            self.count += 1;
            true
        } else {
            false
        }
    }

    pub fn clear(&mut self) {
        self.bits.clear();
        self.dims = [0, 0, 0];
        self.extra.clear();
        self.count = 0;
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.count
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
}

/// Reusable A* heap/maps stored per room to avoid repeated allocations every bot repath.
#[derive(Copy, Clone, Eq, PartialEq)]
pub struct AstarNode {
    pub f: i32,
    pub g: i32,
    pub pos: [i32; 3],
}

impl Ord for AstarNode {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other.f.cmp(&self.f).then_with(|| other.g.cmp(&self.g))
    }
}

impl PartialOrd for AstarNode {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Default)]
pub struct AstarScratch {
    pub open: BinaryHeap<AstarNode>,
    pub g_score: HashMap<[i32; 3], i32>,
    pub came_from: HashMap<[i32; 3], [i32; 3]>,
}

impl AstarScratch {
    pub fn clear(&mut self) {
        self.open.clear();
        self.g_score.clear();
        self.came_from.clear();
    }
}

fn normalize_bounds(min: [i32; 3], max: [i32; 3]) -> ([i32; 3], [i32; 3]) {
    (
        [min[0].min(max[0]), min[1].min(max[1]), min[2].min(max[2])],
        [min[0].max(max[0]), min[1].max(max[1]), min[2].max(max[2])],
    )
}

fn floor_to_32(v: i32) -> i32 {
    v.div_euclid(32).saturating_mul(32)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChestCfg {
    pub pos: [i32; 3],
    #[serde(default = "default_north")]
    pub facing: String,
}

fn default_north() -> String {
    "north".to_string()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HubSpawnCfg {
    pub pos: [f64; 3],
    #[serde(default)]
    pub yaw: f32,
    #[serde(default)]
    pub pitch: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HubNpcCfg {
    pub kind: String, // "bedwars" | "survival" | "maps"
    pub tag: String,
    pub pos: [f64; 3],
    #[serde(default)]
    pub yaw: f32,
    pub label: String,
    #[serde(default = "default_white")]
    pub color: String,
}

fn default_white() -> String {
    "white".to_string()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HubShowcaseSlot {
    pub stat: String, // "wins" | "kills" | "beds"
    pub title: String,
    #[serde(default = "default_gold")]
    pub color: String,
    pub pos: [f64; 3],
    #[serde(default)]
    pub yaw: f32,
    pub board_pos: [f64; 3],
}

fn default_gold() -> String {
    "gold".to_string()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HubConfig {
    pub hub_id: String,
    pub display_name: String,
    #[serde(default)]
    pub version: Option<String>,
    pub spawn: HubSpawnCfg,
    #[serde(default = "default_hub_void_y")]
    pub void_y: f64,
    pub build_bounds: BoundsCfg,
    #[serde(default)]
    pub npcs: Vec<HubNpcCfg>,
    #[serde(default)]
    pub showcase_slots: Vec<HubShowcaseSlot>,
}

fn default_hub_void_y() -> f64 {
    42.0
}

impl HubConfig {
    pub fn embedded(hub_id: &str) -> Option<Self> {
        let raw = match hub_id {
            DEFAULT_HUB_ID => crate::builtin_hub::DEFAULT_HUB_CONFIG,
            _ => return None,
        };
        serde_json::from_str(raw).ok()
    }

    pub fn default_hub() -> Self {
        Self::embedded(DEFAULT_HUB_ID).expect("valid embedded default_hub config.json")
    }

    pub fn spawn_pos(&self) -> ([f64; 3], [f32; 2]) {
        (self.spawn.pos, [self.spawn.yaw, self.spawn.pitch])
    }

    pub fn aligned_clear_bounds(&self) -> ([i32; 3], [i32; 3]) {
        let (bmin, bmax) = normalize_bounds(self.build_bounds.min, self.build_bounds.max);
        let min_x = floor_to_32(bmin[0]);
        let min_z = floor_to_32(bmin[2]);
        let max_x = floor_to_32(bmax[0].saturating_add(32)).saturating_sub(1);
        let max_z = floor_to_32(bmax[2].saturating_add(32)).saturating_sub(1);
        ([min_x, bmin[1], min_z], [max_x.max(min_x), bmax[1], max_z.max(min_z)])
    }

    pub fn entity_radius(&self) -> i32 {
        let (bmin, bmax) = normalize_bounds(self.build_bounds.min, self.build_bounds.max);
        let cx = self.spawn.pos[0];
        let cy = self.spawn.pos[1];
        let cz = self.spawn.pos[2];
        let dx = (bmin[0] as f64 - cx).abs().max((bmax[0] as f64 - cx).abs());
        let dy = (bmin[1] as f64 - cy).abs().max((bmax[1] as f64 - cy).abs());
        let dz = (bmin[2] as f64 - cz).abs().max((bmax[2] as f64 - cz).abs());
        let r = (dx * dx + dy * dy + dz * dz).sqrt().ceil();
        (if r.is_finite() { r.min(2048.0) as i32 } else { 256 }).saturating_add(64)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PosOnly {
    pub pos: [i32; 3],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PosYaw {
    pub pos: [i32; 3],
    #[serde(default)]
    pub yaw: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BedBlockCfg {
    pub pos: [i32; 3],
    pub facing: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BoundsCfg {
    pub min: [i32; 3],
    pub max: [i32; 3],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TeamMapConfig {
    pub spawn: PosYaw,
    pub bed_foot: BedBlockCfg,
    pub bed_head: BedBlockCfg,
    pub iron_gen: [i32; 3],
    pub gold_gen: [i32; 3],
    pub item_shop: PosYaw,
    pub upgrade_shop: PosYaw,
    pub island_center: [i32; 3],
    #[serde(default)]
    pub team_chest: Option<ChestCfg>,
    #[serde(default)]
    pub ender_chest: Option<ChestCfg>,
}

impl TeamMapConfig {
    pub fn spawn_pos(&self) -> ([f64; 3], [f32; 2]) {
        (
            [
                self.spawn.pos[0] as f64 + 0.5,
                self.spawn.pos[1] as f64,
                self.spawn.pos[2] as f64 + 0.5,
            ],
            [self.spawn.yaw, 0.0],
        )
    }

    pub fn bed_blocks(&self) -> [[i32; 3]; 2] {
        [self.bed_foot.pos, self.bed_head.pos]
    }

    pub fn bed_facing(&self) -> &str {
        let foot = self.bed_foot.facing.trim();
        if matches!(foot, "north" | "south" | "east" | "west") {
            return foot;
        }
        let head = self.bed_head.facing.trim();
        if matches!(head, "north" | "south" | "east" | "west") {
            return head;
        }
        "north"
    }

    pub fn item_shop_pos(&self) -> ([f64; 3], f32) {
        (
            [
                self.item_shop.pos[0] as f64 + 0.5,
                self.item_shop.pos[1] as f64,
                self.item_shop.pos[2] as f64 + 0.5,
            ],
            self.item_shop.yaw,
        )
    }

    pub fn upgrade_shop_pos(&self) -> ([f64; 3], f32) {
        (
            [
                self.upgrade_shop.pos[0] as f64 + 0.5,
                self.upgrade_shop.pos[1] as f64,
                self.upgrade_shop.pos[2] as f64 + 0.5,
            ],
            self.upgrade_shop.yaw,
        )
    }

    pub fn is_near_base(&self, pos: [f64; 3], radius: f64) -> bool {
        if !radius.is_finite() || radius <= 0.0 {
            return false;
        }
        let dx = pos[0] - (self.island_center[0] as f64 + 0.5);
        let dz = pos[2] - (self.island_center[2] as f64 + 0.5);
        dx * dx + dz * dz <= radius * radius && (pos[1] - self.island_center[1] as f64).abs() < 16.0
    }

    pub fn resolved_team_chest(&self) -> ChestCfg {
        self.team_chest.clone().unwrap_or_else(|| ChestCfg {
            pos: [self.item_shop.pos[0], self.item_shop.pos[1], self.item_shop.pos[2] + 1],
            facing: "north".to_string(),
        })
    }

    pub fn resolved_ender_chest(&self) -> ChestCfg {
        self.ender_chest.clone().unwrap_or_else(|| ChestCfg {
            pos: [self.upgrade_shop.pos[0], self.upgrade_shop.pos[1], self.upgrade_shop.pos[2] + 1],
            facing: "north".to_string(),
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MapConfig {
    pub map_id: String,
    pub display_name: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default = "default_max_players")]
    pub max_players_per_team: u8,
    pub center: [i32; 3],
    pub void_y: f64,
    pub waiting_box: PosOnly,
    pub spectator_pos: PosYaw,
    pub build_bounds: BoundsCfg,
    #[serde(default = "default_heal_radius")]
    pub island_heal_radius: f64,
    #[serde(default)]
    pub build_diamond_shrines: bool,
    #[serde(default = "default_astar_nodes")]
    pub astar_max_nodes: usize,
    #[serde(default)]
    pub gen_scaling: GenScaleConfig,
    pub teams: HashMap<String, TeamMapConfig>,
    #[serde(default)]
    pub emerald_gens: Vec<[i32; 3]>,
    #[serde(default)]
    pub diamond_islands: Vec<[i32; 3]>,
}

fn default_max_players() -> u8 {
    4
}

fn default_heal_radius() -> f64 {
    18.0
}

fn default_astar_nodes() -> usize {
    1600
}

impl MapConfig {
    pub fn embedded(map_id: &str) -> Option<Self> {
        let raw = match map_id {
            "autumn_garden_4x5" => crate::builtin_maps::AUTUMN_GARDEN_CONFIG,
            "twin_castle_2x4" => crate::builtin_maps::TWIN_CASTLE_CONFIG,
            "shattered_glacier_4x5" => crate::builtin_maps::SHATTERED_GLACIER_CONFIG,
            _ => return None,
        };
        serde_json::from_str(raw).ok()
    }

    pub fn default_map() -> Self {
        Self::embedded(DEFAULT_MAP_ID).expect("valid embedded autumn_garden_4x5 config.json")
    }

    pub fn wait_pos(&self) -> [f64; 3] {
        [
            self.waiting_box.pos[0] as f64 + 0.5,
            self.waiting_box.pos[1] as f64,
            self.waiting_box.pos[2] as f64 + 0.5,
        ]
    }

    pub fn wait_floor_pos(&self) -> [i32; 3] {
        [
            self.waiting_box.pos[0],
            self.waiting_box.pos[1] - 1,
            self.waiting_box.pos[2],
        ]
    }

    pub fn spectator_pos(&self) -> [f64; 3] {
        [
            self.spectator_pos.pos[0] as f64 + 0.5,
            self.spectator_pos.pos[1] as f64,
            self.spectator_pos.pos[2] as f64 + 0.5,
        ]
    }

    pub fn mid_pos(&self) -> [f64; 3] {
        [
            self.center[0] as f64 + 0.5,
            (self.center[1] + 1) as f64,
            self.center[2] as f64 + 0.5,
        ]
    }

    pub fn center_f64(&self) -> [f64; 3] {
        [
            self.center[0] as f64 + 0.5,
            self.center[1] as f64 + 8.0,
            self.center[2] as f64 + 0.5,
        ]
    }

    pub fn entity_radius(&self) -> i32 {
        let (bmin, bmax) = normalize_bounds(self.build_bounds.min, self.build_bounds.max);
        let cx = self.center[0] as f64;
        let cy = self.center[1] as f64;
        let cz = self.center[2] as f64;
        let dx = (bmin[0] as f64 - cx).abs().max((bmax[0] as f64 - cx).abs());
        let dy = (bmin[1] as f64 - cy)
            .abs()
            .max((bmax[1] as f64 - cy).abs())
            .max((self.waiting_box.pos[1] as f64 - cy).abs());
        let dz = (bmin[2] as f64 - cz).abs().max((bmax[2] as f64 - cz).abs());
        let r = (dx * dx + dy * dy + dz * dz).sqrt().ceil();
        (if r.is_finite() { r.min(2048.0) as i32 } else { 256 }).saturating_add(64)
    }

    pub fn enabled_teams(&self) -> Vec<TeamColor> {
        TeamColor::ALL
            .into_iter()
            .filter(|t| self.team(*t).is_some())
            .collect()
    }

    pub fn team(&self, team: TeamColor) -> Option<&TeamMapConfig> {
        let id = team.id();
        if let Some(cfg) = self.teams.get(id) {
            return Some(cfg);
        }
        self.teams
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(id))
            .map(|(_, v)| v)
    }

    pub fn clamped_max_players(&self) -> u8 {
        self.max_players_per_team.clamp(1, 5)
    }

    pub fn aligned_clear_bounds(&self) -> ([i32; 3], [i32; 3]) {
        let (bmin, bmax) = normalize_bounds(self.build_bounds.min, self.build_bounds.max);
        let min_x = floor_to_32(bmin[0].min(self.waiting_box.pos[0].saturating_sub(8)));
        let min_z = floor_to_32(bmin[2].min(self.waiting_box.pos[2].saturating_sub(8)));
        let max_x = floor_to_32(bmax[0].max(self.waiting_box.pos[0].saturating_add(8)).saturating_add(32))
            .saturating_sub(1);
        let max_z = floor_to_32(bmax[2].max(self.waiting_box.pos[2].saturating_add(8)).saturating_add(32))
            .saturating_sub(1);
        let min_y = bmin[1].min(44);
        let max_y = bmax[1].max(self.waiting_box.pos[1].saturating_add(6));
        ([min_x, min_y, min_z], [max_x.max(min_x), max_y.max(min_y), max_z.max(min_z)])
    }
}

pub const HUB_ITEM_MENU: usize = 0;
pub const HUB_ITEM_BEDWARS: usize = 4;
pub const HUB_ITEM_SURVIVAL: usize = 8;

pub const XP_PER_IRON: u32 = 1;
pub const XP_PER_GOLD: u32 = 4;
pub const XP_PER_EMERALD: u32 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlayerZone {
    Lobby,
    Survival,
    Bedwars,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Attacker {
    Player(u128),
    Bot(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TeamColor {
    Red = 0,
    Blue = 1,
    Green = 2,
    Yellow = 3,
}

impl TeamColor {
    pub const ALL: [TeamColor; 4] = [
        TeamColor::Red,
        TeamColor::Blue,
        TeamColor::Green,
        TeamColor::Yellow,
    ];

    pub fn from_name(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "red" | "r" | "红" | "红队" => Some(Self::Red),
            "blue" | "b" | "蓝" | "蓝队" => Some(Self::Blue),
            "green" | "lime" | "g" | "绿" | "绿队" => Some(Self::Green),
            "yellow" | "y" | "黄" | "黄队" => Some(Self::Yellow),
            _ => None,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Red => "red",
            Self::Blue => "blue",
            Self::Green => "green",
            Self::Yellow => "yellow",
        }
    }

    pub fn display_zh(self) -> &'static str {
        match self {
            Self::Red => "红队",
            Self::Blue => "蓝队",
            Self::Green => "绿队",
            Self::Yellow => "黄队",
        }
    }

    pub fn display_en(self) -> &'static str {
        match self {
            Self::Red => "Red Team",
            Self::Blue => "Blue Team",
            Self::Green => "Green Team",
            Self::Yellow => "Yellow Team",
        }
    }

    pub fn text_color(self) -> &'static str {
        match self {
            Self::Red => "red",
            Self::Blue => "blue",
            Self::Green => "green",
            Self::Yellow => "yellow",
        }
    }

    pub fn wool_block(self) -> &'static str {
        match self {
            Self::Red => "minecraft:red_wool",
            Self::Blue => "minecraft:blue_wool",
            Self::Green => "minecraft:green_wool",
            Self::Yellow => "minecraft:yellow_wool",
        }
    }

    pub fn terracotta_block(self) -> &'static str {
        match self {
            Self::Red => "minecraft:red_terracotta",
            Self::Blue => "minecraft:blue_terracotta",
            Self::Green => "minecraft:green_terracotta",
            Self::Yellow => "minecraft:yellow_terracotta",
        }
    }

    pub fn glass_block(self) -> &'static str {
        match self {
            Self::Red => "minecraft:red_stained_glass",
            Self::Blue => "minecraft:blue_stained_glass",
            Self::Green => "minecraft:lime_stained_glass",
            Self::Yellow => "minecraft:yellow_stained_glass",
        }
    }

    pub fn bed_block(self) -> &'static str {
        match self {
            Self::Red => "minecraft:red_bed",
            Self::Blue => "minecraft:blue_bed",
            Self::Green => "minecraft:green_bed",
            Self::Yellow => "minecraft:yellow_bed",
        }
    }

    pub fn bed_item(self) -> &'static str {
        self.bed_block()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GamePhase {
    Waiting,
    Countdown,
    Running,
    Ending,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrapKind {
    Blindness,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TeamUpgrades {
    pub sharpness: u8,
    pub protection: u8,
    pub haste: u8,
    pub forge: u8,
    pub heal_pool: bool,
}

#[derive(Clone, Debug)]
pub struct TeamState {
    #[allow(dead_code)]
    pub color: TeamColor,
    pub bed_alive: bool,
    pub upgrades: TeamUpgrades,
    pub iron_timer: u32,
    pub gold_timer: u32,
    pub emerald_timer: u32,
}

impl TeamState {
    pub fn new(color: TeamColor) -> Self {
        Self {
            color,
            bed_alive: true,
            upgrades: TeamUpgrades::default(),
            iron_timer: 0,
            gold_timer: 0,
            emerald_timer: 0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct BedwarsPlayer {
    pub uuid: u128,
    pub name: String,
    pub team: TeamColor,
    pub eliminated: bool,
    pub participated: bool,
    pub respawn_ticks: u32,
    pub armor_tier: u8,
    pub has_shears: bool,
    pub kills: u32,
    pub final_kills: u32,
    pub beds_broken: u32,
}

impl BedwarsPlayer {
    pub fn new(uuid: u128, name: String, team: TeamColor) -> Self {
        Self {
            uuid,
            name,
            team,
            eliminated: false,
            participated: false,
            respawn_ticks: 0,
            armor_tier: 0,
            has_shears: false,
            kills: 0,
            final_kills: 0,
            beds_broken: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BotRole {
    Balanced,
    Rusher,
    Defender,
    Collector,
}

#[derive(Clone, Debug)]
pub struct BotState {
    pub tag: String,
    pub name: String,
    pub team: TeamColor,
    pub role: BotRole,
    pub entity_id: Option<u32>,
    pub last_attacker: Option<(Attacker, u64)>,
    pub prev_human_attacker: Option<(u128, u64)>,
    pub eliminated: bool,
    pub respawn_ticks: u32,
    pub pos: [f64; 3],
    pub last_sent_pos: [f64; 3],
    pub last_sent_yaw: f32,
    pub bed_mine_ticks: u32,
    pub wall_break_ticks: u32,
    pub wall_target: Option<[i32; 3]>,
    pub tier: u8,
    pub armor_tier: u8,
    pub pick_tier: u8,
    pub axe_tier: u8,
    pub has_shears: bool,
    pub xp: f64,
    pub diamonds: u32,
    pub wool_stock: u32,
    pub def_wool_stock: u32,
    pub def_planks_stock: u32,
    pub def_end_stone_stock: u32,
    pub has_bow: bool,
    pub arrows: u32,
    pub has_kb_stick: bool,
    pub bridge_eggs: u32,
    pub rescue_platforms: u32,
    pub alive_entity: bool,
    pub last_warn_tick: u64,
    pub attack_cooldown: u32,
    pub bow_cooldown: u32,
    pub bow_windup_ticks: u32,
    pub egg_cooldown: u32,
    pub rescue_cooldown: u32,
    pub strafe_sign: f64,
    pub hit_count: u32,
    pub path: VecDeque<[i32; 3]>,
    pub last_goal_cell: Option<[i32; 3]>,
    pub path_cooldown: u32,
    pub stuck_ticks: u32,
    pub stuck_anchor: [f64; 3],
    pub stalled_ticks: u32,
    pub fallback_dir: u8,
    pub fallback_steps: u8,
    pub falling_start_y: Option<f64>,
    pub last_held_item: &'static str,
}

#[derive(Clone, Debug)]
pub struct BridgeEgg {
    pub team: TeamColor,
    pub pos: [f64; 3],
    pub vel: [f64; 3],
    pub age: u32,
    pub max_age: u32,
    pub left_launch: bool,
    pub launcher_cell: [i32; 3],
}

#[derive(Clone, Debug)]
pub struct NpcInfo {
    pub entity_id: u32,
    pub kind: NpcKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NpcKind {
    LobbyBedwars,
    LobbySurvival,
    LobbyMaps,
    BwItemShop,
    BwUpgradeShop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKind {
    HubSelector,
    BedwarsMapSelector,
    RoomSelector,
    TeamSelector,
    ItemShop(ShopTab),
    UpgradeShop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShopTab {
    Blocks = 0,
    Melee = 1,
    Armor = 2,
    Tools = 3,
    Ranged = 4,
    Utility = 5,
    Potions = 6,
}

#[derive(Clone, Debug)]
pub struct OpenMenu {
    pub window: i32,
    pub kind: MenuKind,
}

#[derive(Clone, Debug)]
pub enum PendingAction {
    OpenMenu(u128, MenuKind),
    GoToHub(u128),
    GoToSurvival(u128),
    StartMatch(u128),
    UseFireball(u128),
    UseBridgeEgg(u128),
    UseRescuePlatform(u128),
    UseReturnScroll(u128),
    SpawnTnt(String, [i32; 3], Attacker),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedSurvivalState {
    pub dimension: String,
    pub position: [f64; 3],
    pub rotation: [f32; 2],
    pub game_mode: String,
    pub health: f32,
    pub food_level: i32,
    pub saturation: f32,
    pub exhaustion: f32,
    pub exp_level: i32,
    pub exp_points: i32,
    pub exp_progress: Option<f32>,
    pub selected_slot: usize,
    pub inventory_snbt: Vec<(u32, String)>,
    pub ender_chest_snbt: Vec<(u32, String)>,
    pub respawn_dimension: Option<String>,
    pub respawn_pos: Option<[i32; 3]>,
    pub respawn_yaw: f32,
    pub respawn_forced: bool,
    pub effects: Vec<(String, i32, i32)>,
    pub fire_ticks: Option<i32>,
    pub fall_distance: Option<f64>,
    pub velocity: Option<[f64; 3]>,
}

impl Default for SavedSurvivalState {
    fn default() -> Self {
        Self {
            dimension: OVERWORLD.to_string(),
            position: [0.5, 80.0, 0.5],
            rotation: [0.0, 0.0],
            game_mode: "survival".to_string(),
            health: 20.0,
            food_level: 20,
            saturation: 5.0,
            exhaustion: 0.0,
            exp_level: 0,
            exp_points: 0,
            exp_progress: None,
            selected_slot: 0,
            inventory_snbt: Vec::new(),
            ender_chest_snbt: Vec::new(),
            respawn_dimension: None,
            respawn_pos: None,
            respawn_yaw: 0.0,
            respawn_forced: false,
            effects: Vec::new(),
            fire_ticks: None,
            fall_distance: None,
            velocity: None,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PlayerRecord {
    pub name: String,
    pub last_zone: Option<PlayerZone>,
    pub survival: Option<SavedSurvivalState>,
    pub bw_wins: u32,
    pub bw_kills: u32,
    pub bw_beds: u32,
    pub profile_textures_value: Option<String>,
    pub profile_textures_signature: Option<String>,
    pub lang_pref: LangPref,
}

#[derive(Clone, Debug)]
pub struct CachedMapMeta {
    pub id: String,
    pub display_name: String,
    pub team_count: usize,
    pub max_per_team: u8,
}

#[derive(Clone, Debug)]
pub struct ShowcaseSummary {
    pub uuid: u128,
    pub name: String,
    pub bw_wins: u32,
    pub bw_kills: u32,
    pub bw_beds: u32,
    pub textures_value: Option<String>,
    pub textures_signature: Option<String>,
}

#[derive(Clone, Debug)]
pub enum DeferredHostAction {
    HurtPlayer {
        room_id: String,
        victim: u128,
        attacker_tag: String,
        attacker_entity_id: Option<u32>,
        attacker_pos: [f64; 3],
        dmg: f32,
        is_crit: bool,
        kb_strength: f64,
        kb_y: f64,
    },
    DamageBot {
        room_id: String,
        attacker_tag: String,
        target_tag: String,
        target_entity_id: Option<u32>,
        attacker_idx: usize,
        target_idx: usize,
        attacker_pos: [f64; 3],
        target_pos: [f64; 3],
        dmg: f32,
        kb_strength: f64,
        kb_y: f64,
    },
    RunCommand(String),
}

/// Completely isolated per-room BedWars state (`horizon_bedwars:arena` or `horizon_bedwars:arena/r{n}`).
pub struct RoomState {
    pub room_id: String,
    pub level_id: String,
    pub is_default: bool,
    pub arena_open: bool,
    pub arena_built: bool,
    pub building_world: bool,

    pub rule_overrides: RoomRuleOverrides,
    pub map_config: MapConfig,
    pub active_map_id: String,
    pub prev_clear_bounds: Option<([i32; 3], [i32; 3])>,
    pub arena_forceload_bounds: Option<([i32; 3], [i32; 3])>,
    pub arena_forceload_union: Option<([i32; 3], [i32; 3])>,
    pub cached_map_sig: Option<String>,
    pub map_config_loaded: bool,

    pub import_lines: Vec<String>,
    pub import_cursor: usize,
    pub import_active: bool,
    pub import_last_pct: u32,

    pub phase: GamePhase,
    pub phase_ticks: u32,
    pub elapsed_ticks: u64,
    pub solo_practice_mode: bool,
    pub winner: Option<TeamColor>,
    pub auto_bed_broken: bool,
    pub empty_ticks: u32,

    pub diamond_timer: u32,
    pub emerald_timer: u32,
    pub last_gen_tier: u32,
    pub gen_scaling_override: Option<GenScaleConfig>,
    pub heal_pool_timer: u32,
    pub trap_check_timer: u32,
    pub xp_timer: u32,
    pub fireball_cooldown: HashMap<u128, u64>,
    pub egg_cooldown: HashMap<u128, u64>,
    pub rescue_cooldown: HashMap<u128, u64>,
    pub return_scroll_cooldown: HashMap<u128, u64>,
    pub start_vote_cooldown: HashMap<u128, u64>,
    pub active_recalls: HashMap<u128, ([f64; 3], u32, bool)>,

    pub players: HashMap<u128, BedwarsPlayer>,
    pub ready_players: HashSet<u128>,
    pub teams: [TeamState; 4],
    pub trap_queues: [Vec<TrapKind>; 4],
    pub trap_last_trigger_tick: [Option<u64>; 4],

    pub placed_blocks: HashSet<[i32; 3]>,
    pub placed_water_blocks: HashSet<[i32; 3]>,
    pub original_water_blocks: HashSet<[i32; 3]>,
    pub solid_blocks: SolidVoxelGrid,
    pub placed_dirty: bool,
    pub last_saved_placed_nonzero: bool,

    pub last_attacker: HashMap<u128, (Attacker, u64)>,
    pub last_human_assist: HashMap<u128, (u128, u64)>,
    pub projectile_owner: HashMap<u32, (Attacker, u64)>,
    pub active_fireballs: HashMap<u32, (Attacker, [f64; 3], u64)>,
    pub recent_fireball_blasts: Vec<([f64; 3], u64)>,
    pub pending_fire_clears: Vec<([f64; 3], i32)>,
    pub active_tnt: Vec<([f64; 3], Attacker, u64)>,
    pub next_proj_seq: u64,
    pub pending_fireball_spawns: Vec<(String, Attacker, u64)>,
    pub pending_arrow_spawns: Vec<(String, Attacker, u64)>,

    pub arena_npcs: Vec<NpcInfo>,
    pub bots: Vec<BotState>,
    pub team_size: u8,
    pub ai_enabled: bool,
    pub fill_player_team: bool,
    pub bot_timer: u32,
    pub bot_repath_cursor: usize,
    pub bot_tick_pending: bool,
    pub bot_heal_pending: bool,
    pub npc_snap_pending_arena: bool,
    pub bridge_eggs: Vec<BridgeEgg>,
    pub rescue_blocks: Vec<([i32; 3], &'static str, u64)>,
    pub arena_reset_dirty: bool,

    pub astar_scratch: AstarScratch,
    pub sidebar_sig_cache: HashMap<u128, u64>,
}

impl RoomState {
    pub fn new(
        room_id: String,
        level_id: String,
        is_default: bool,
        map_id: String,
        map_config: MapConfig,
        global_cfg: &ServerConfig,
    ) -> Self {
        Self {
            room_id,
            level_id,
            is_default,
            arena_open: false,
            arena_built: false,
            building_world: false,
            rule_overrides: RoomRuleOverrides::default(),
            map_config,
            active_map_id: map_id,
            prev_clear_bounds: None,
            arena_forceload_bounds: None,
            arena_forceload_union: None,
            cached_map_sig: None,
            map_config_loaded: !is_default,
            import_lines: Vec::new(),
            import_cursor: 0,
            import_active: false,
            import_last_pct: 0,
            phase: GamePhase::Waiting,
            phase_ticks: 0,
            elapsed_ticks: 0,
            solo_practice_mode: false,
            winner: None,
            auto_bed_broken: false,
            empty_ticks: 0,
            diamond_timer: 0,
            emerald_timer: 0,
            last_gen_tier: 0,
            gen_scaling_override: None,
            heal_pool_timer: 0,
            trap_check_timer: 0,
            xp_timer: 0,
            fireball_cooldown: HashMap::new(),
            egg_cooldown: HashMap::new(),
            rescue_cooldown: HashMap::new(),
            return_scroll_cooldown: HashMap::new(),
            start_vote_cooldown: HashMap::new(),
            active_recalls: HashMap::new(),
            players: HashMap::new(),
            ready_players: HashSet::new(),
            teams: [
                TeamState::new(TeamColor::Red),
                TeamState::new(TeamColor::Blue),
                TeamState::new(TeamColor::Green),
                TeamState::new(TeamColor::Yellow),
            ],
            trap_queues: [Vec::new(), Vec::new(), Vec::new(), Vec::new()],
            trap_last_trigger_tick: [None; 4],
            placed_blocks: HashSet::new(),
            placed_water_blocks: HashSet::new(),
            original_water_blocks: HashSet::new(),
            solid_blocks: SolidVoxelGrid::default(),
            placed_dirty: false,
            last_saved_placed_nonzero: is_default,
            last_attacker: HashMap::new(),
            last_human_assist: HashMap::new(),
            projectile_owner: HashMap::new(),
            active_fireballs: HashMap::new(),
            recent_fireball_blasts: Vec::new(),
            pending_fire_clears: Vec::new(),
            active_tnt: Vec::new(),
            next_proj_seq: 1,
            pending_fireball_spawns: Vec::new(),
            pending_arrow_spawns: Vec::new(),
            arena_npcs: Vec::new(),
            bots: Vec::new(),
            team_size: global_cfg.ai_default_team_size,
            ai_enabled: global_cfg.ai_enabled,
            fill_player_team: global_cfg.ai_fill_player_team,
            bot_timer: 0,
            bot_repath_cursor: 0,
            bot_tick_pending: false,
            bot_heal_pending: false,
            npc_snap_pending_arena: false,
            bridge_eggs: Vec::new(),
            rescue_blocks: Vec::new(),
            arena_reset_dirty: false,
            astar_scratch: AstarScratch::default(),
            sidebar_sig_cache: HashMap::new(),
        }
    }

    pub fn effective_rules(&self, global: &ServerConfig) -> ServerConfig {
        self.rule_overrides.resolve(global)
    }

    pub fn team_state(&self, team: TeamColor) -> &TeamState {
        &self.teams[team as usize]
    }

    pub fn team_state_mut(&mut self, team: TeamColor) -> &mut TeamState {
        &mut self.teams[team as usize]
    }

    pub fn active_teams(&self) -> Vec<TeamColor> {
        let mut set = Vec::new();
        for t in TeamColor::ALL {
            if self.players.values().any(|p| p.team == t) {
                set.push(t);
            }
        }
        set
    }

    pub fn alive_teams(&self) -> Vec<TeamColor> {
        let mut set = Vec::new();
        for t in TeamColor::ALL {
            let human_alive = self.players.values().any(|p| p.team == t && !p.eliminated);
            let bot_alive = self.bots.iter().any(|b| b.team == t && !b.eliminated);
            if human_alive || bot_alive {
                set.push(t);
            }
        }
        set
    }

    #[inline]
    pub fn is_solid(&self, pos: [i32; 3]) -> bool {
        self.solid_blocks.contains(&pos) || self.placed_blocks.contains(&pos)
    }

    pub fn mark_placed(&mut self, pos: [i32; 3]) {
        if self.placed_blocks.insert(pos) {
            self.placed_dirty = true;
        }
    }

    pub fn unmark_placed(&mut self, pos: &[i32; 3]) -> bool {
        let removed = self.placed_blocks.remove(pos);
        if removed {
            self.placed_dirty = true;
        }
        removed
    }

    pub fn team_of_bed(&self, pos: [i32; 3]) -> Option<TeamColor> {
        for t in self.map_config.enabled_teams() {
            if let Some(tc) = self.map_config.team(t) {
                let beds = tc.bed_blocks();
                if beds[0] == pos || beds[1] == pos {
                    return Some(t);
                }
            }
        }
        None
    }

    pub fn smallest_team(&self) -> TeamColor {
        let teams = self.map_config.enabled_teams();
        let mut best = teams.first().copied().unwrap_or(TeamColor::Red);
        let mut best_count = usize::MAX;
        for t in teams {
            let c = self.players.values().filter(|p| p.team == t).count();
            if c < best_count {
                best = t;
                best_count = c;
            }
        }
        best
    }

    pub fn active_gen_scaling(&self, global: &ServerConfig) -> GenScaleConfig {
        self.gen_scaling_override
            .clone()
            .unwrap_or_else(|| GenScaleConfig::from_server_config(global))
    }

    pub fn gen_base_tier(&self, global: &ServerConfig) -> u32 {
        self.active_gen_scaling(global).tier(self.elapsed_ticks)
    }

    pub fn gen_base_multiplier(&self, global: &ServerConfig) -> f64 {
        self.active_gen_scaling(global).multiplier(self.elapsed_ticks)
    }

    pub fn diamond_interval_ticks(&self, global: &ServerConfig) -> u32 {
        let base = self.rule_overrides.diamond_base_ticks.unwrap_or(global.diamond_base_ticks) as f64;
        ((base / self.gen_base_multiplier(global)).round() as u32).max(40)
    }

    pub fn emerald_interval_ticks(&self, global: &ServerConfig) -> u32 {
        let base = self.rule_overrides.emerald_base_ticks.unwrap_or(global.emerald_base_ticks) as f64;
        ((base / self.gen_base_multiplier(global)).round() as u32).max(40)
    }

    pub fn max_team_size(&self) -> u8 {
        self.map_config.clamped_max_players()
    }

    pub fn effective_team_size(&self) -> u8 {
        self.team_size.clamp(1, self.max_team_size())
    }

    pub fn max_room_players(&self) -> usize {
        self.map_config.enabled_teams().len() * self.max_team_size() as usize
    }

    pub fn check_winner(&self) -> Option<TeamColor> {
        if self.solo_practice_mode {
            return None;
        }
        let alive = self.alive_teams();
        if alive.len() == 1 {
            Some(alive[0])
        } else {
            None
        }
    }

    pub fn clear_attackers_for_player(&mut self, uuid: u128) {
        self.last_attacker.retain(|k, (a, _)| *k != uuid && *a != Attacker::Player(uuid));
        self.last_human_assist.retain(|k, (u, _)| *k != uuid && *u != uuid);
        for bot in &mut self.bots {
            if bot.last_attacker.is_some_and(|(a, _)| a == Attacker::Player(uuid)) {
                bot.last_attacker = None;
            }
            if bot.prev_human_attacker.is_some_and(|(u, _)| u == uuid) {
                bot.prev_human_attacker = None;
            }
        }
    }

    pub fn npc_kind(&self, entity_id: u32) -> Option<NpcKind> {
        self.arena_npcs
            .iter()
            .find(|n| n.entity_id == entity_id)
            .map(|n| n.kind)
    }

    pub fn team_of_chest(&self, pos: [i32; 3]) -> Option<TeamColor> {
        for t in self.map_config.enabled_teams() {
            if let Some(tc) = self.map_config.team(t) {
                if tc.resolved_team_chest().pos == pos {
                    return Some(t);
                }
            }
        }
        None
    }

    pub fn clear_combat_and_timers(&mut self) {
        self.elapsed_ticks = 0;
        self.diamond_timer = 0;
        self.emerald_timer = 0;
        self.last_gen_tier = 0;
        self.heal_pool_timer = 0;
        self.trap_check_timer = 0;
        self.xp_timer = 0;
        self.bot_timer = 0;
        self.bot_repath_cursor = 0;
        self.bot_tick_pending = false;
        self.bot_heal_pending = false;
        self.auto_bed_broken = false;
        self.winner = None;
        self.trap_queues = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        self.trap_last_trigger_tick = [None; 4];
        self.last_attacker.clear();
        self.last_human_assist.clear();
        self.projectile_owner.clear();
        self.active_fireballs.clear();
        self.recent_fireball_blasts.clear();
        self.pending_fire_clears.clear();
        self.active_tnt.clear();
        self.pending_fireball_spawns.clear();
        self.pending_arrow_spawns.clear();
        self.bridge_eggs.clear();
        self.rescue_blocks.clear();
        self.fireball_cooldown.clear();
        self.egg_cooldown.clear();
        self.rescue_cooldown.clear();
        self.return_scroll_cooldown.clear();
        self.start_vote_cooldown.clear();
        self.active_recalls.clear();
        self.ready_players.clear();
        self.sidebar_sig_cache.clear();
    }
}

/// Global singleton holding Hub/Lobby, ServerConfig, player records, and multi-room routing tables.
pub struct HubState {
    pub lobby_open: bool,
    pub lobby_built: bool,
    pub hub_config: HubConfig,
    pub active_hub_id: String,
    pub hub_config_loaded: bool,
    pub hub_prev_clear_bounds: Option<([i32; 3], [i32; 3])>,
    pub hub_forceload_bounds: Option<([i32; 3], [i32; 3])>,
    pub hub_forceload_union: Option<([i32; 3], [i32; 3])>,
    pub cached_hub_sig: Option<String>,
    pub hub_import_lines: Vec<String>,
    pub hub_import_cursor: usize,
    pub hub_import_active: bool,
    pub hub_import_last_pct: u32,
    pub lobby_npcs: Vec<NpcInfo>,
    pub showcase_entity_ids: HashSet<u32>,
    pub showcase_refresh_needed: bool,
    pub npc_snap_pending_lobby: bool,

    pub config: ServerConfig,
    pub config_loaded: bool,
    pub config_corrupt: bool,

    pub tick: u64,
    pub sidebar_timer: u32,
    pub npc_drift_timer: u32,

    pub zones: HashMap<u128, PlayerZone>,
    pub player_room: HashMap<u128, String>,
    pub arena_dim_to_room: HashMap<String, String>,
    pub rooms: BTreeMap<String, RoomState>,
    pub next_room_seq: u32,

    pub entity_id_to_uuid: HashMap<u32, u128>,
    pub open_menus: HashMap<u128, OpenMenu>,
    pub lobby_sidebar_sig_cache: HashMap<u128, u64>,
    pub pending_actions: Vec<PendingAction>,
    pub deferred_host_actions: Vec<DeferredHostAction>,
    pub player_records: HashMap<u128, PlayerRecord>,
    pub corrupt_records: HashSet<u128>,
    pub corrupt_backed_up: HashSet<u128>,
    pub cached_map_list: Vec<CachedMapMeta>,
    pub cached_map_list_tick: u64,
    pub cached_showcase_summaries: Vec<ShowcaseSummary>,
    pub cached_showcase_loaded: bool,
}

impl Default for HubState {
    fn default() -> Self {
        let config = ServerConfig::default();
        let default_map = MapConfig::default_map();
        let default_room = RoomState::new(
            DEFAULT_ROOM_ID.to_string(),
            DEFAULT_ARENA_LEVEL.to_string(),
            true,
            DEFAULT_MAP_ID.to_string(),
            default_map,
            &config,
        );
        let mut rooms = BTreeMap::new();
        rooms.insert(DEFAULT_ROOM_ID.to_string(), default_room);
        let mut arena_dim_to_room = HashMap::new();
        arena_dim_to_room.insert(DEFAULT_ARENA_LEVEL.to_string(), DEFAULT_ROOM_ID.to_string());
        Self {
            lobby_open: false,
            lobby_built: false,
            hub_config: HubConfig::default_hub(),
            active_hub_id: DEFAULT_HUB_ID.to_string(),
            hub_config_loaded: false,
            hub_prev_clear_bounds: None,
            hub_forceload_bounds: None,
            hub_forceload_union: None,
            cached_hub_sig: None,
            hub_import_lines: Vec::new(),
            hub_import_cursor: 0,
            hub_import_active: false,
            hub_import_last_pct: 0,
            lobby_npcs: Vec::new(),
            showcase_entity_ids: HashSet::new(),
            showcase_refresh_needed: true,
            npc_snap_pending_lobby: false,
            config,
            config_loaded: false,
            config_corrupt: false,
            tick: 0,
            sidebar_timer: 0,
            npc_drift_timer: 0,
            zones: HashMap::new(),
            player_room: HashMap::new(),
            arena_dim_to_room,
            rooms,
            next_room_seq: 2,
            entity_id_to_uuid: HashMap::new(),
            open_menus: HashMap::new(),
            lobby_sidebar_sig_cache: HashMap::new(),
            pending_actions: Vec::new(),
            deferred_host_actions: Vec::new(),
            player_records: HashMap::new(),
            corrupt_records: HashSet::new(),
            corrupt_backed_up: HashSet::new(),
            cached_map_list: Vec::new(),
            cached_map_list_tick: 0,
            cached_showcase_summaries: Vec::new(),
            cached_showcase_loaded: false,
        }
    }
}

impl HubState {
    pub fn reset_for_server_start(&mut self) {
        *self = Self::default();
    }

    pub fn count_in_zone(&self, zone: PlayerZone) -> usize {
        self.zones.values().filter(|&&z| z == zone).count()
    }

    pub fn room_id_for_dim(&self, dim: &str) -> Option<&str> {
        self.arena_dim_to_room.get(dim).map(String::as_str)
    }

    pub fn room_id_for_player(&self, uuid: u128) -> Option<&str> {
        self.player_room.get(&uuid).map(String::as_str)
    }

    pub fn default_room_mut(&mut self) -> &mut RoomState {
        self.rooms
            .get_mut(DEFAULT_ROOM_ID)
            .expect("default room always exists")
    }

    pub fn lobby_npc_kind(&self, entity_id: u32) -> Option<NpcKind> {
        self.lobby_npcs
            .iter()
            .find(|n| n.entity_id == entity_id)
            .map(|n| n.kind)
    }

    pub fn room_ids(&self) -> Vec<String> {
        self.rooms.keys().cloned().collect()
    }

    pub fn lang_pref(&self, uuid: u128) -> LangPref {
        self.player_records
            .get(&uuid)
            .map(|r| r.lang_pref)
            .unwrap_or(LangPref::Auto)
    }
}

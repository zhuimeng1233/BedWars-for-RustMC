//! Core constants, arena geometry, enums, and state structs for Horizon BedWars & Hub.
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[allow(dead_code)]
pub const MOD_ID: &str = "horizon_bedwars";
pub const LOBBY_LEVEL: &str = "horizon_bedwars:lobby";
pub const ARENA_LEVEL: &str = "horizon_bedwars:arena";

pub const OVERWORLD: &str = "minecraft:overworld";
pub const NETHER: &str = "minecraft:the_nether";
pub const END: &str = "minecraft:the_end";

pub const LOBBY_SPAWN: [f64; 3] = [0.5, 65.0, 0.5];
pub const LOBBY_SPAWN_ROT: [f32; 2] = [180.0, 0.0]; // face North toward BedWars gate
pub const LOBBY_VOID_Y: f64 = 42.0;

pub const RESPAWN_TICKS: u32 = 100; // 5 seconds
pub const COUNTDOWN_TICKS: u32 = 100; // 5 seconds countdown once started
pub const END_TICKS: u32 = 140; // 7 seconds victory celebration
pub const ATTACKER_MEMORY_TICKS: u64 = 200; // 10 seconds void/kill attribution

/// Hub NPC positions in `horizon_bedwars:lobby`.
pub const LOBBY_NPC_BEDWARS: [f64; 3] = [0.5, 65.0, -7.5];
pub const LOBBY_NPC_SURVIVAL: [f64; 3] = [0.5, 65.0, 8.5];

/// Built-in default BedWars map ID (both MIT maps are embedded directly in the mod!).
pub const DEFAULT_MAP_ID: &str = "autumn_garden_4x5";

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
        &self.bed_foot.facing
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
        let dx = pos[0] - (self.island_center[0] as f64 + 0.5);
        let dz = pos[2] - (self.island_center[2] as f64 + 0.5);
        dx * dx + dz * dz <= radius * radius && (pos[1] - self.island_center[1] as f64).abs() < 16.0
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MapConfig {
    pub map_id: String,
    pub display_name: String,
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
    pub teams: HashMap<String, TeamMapConfig>,
    #[serde(default)]
    pub emerald_gens: Vec<[i32; 3]>,
    #[serde(default)]
    pub diamond_islands: Vec<[i32; 3]>,
}

fn default_heal_radius() -> f64 {
    18.0
}

fn default_astar_nodes() -> usize {
    1000
}

impl MapConfig {
    pub fn embedded(map_id: &str) -> Option<Self> {
        let raw = match map_id {
            "autumn_garden_4x5" => crate::builtin_maps::AUTUMN_GARDEN_CONFIG,
            "twin_castle_2x4" => crate::builtin_maps::TWIN_CASTLE_CONFIG,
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

    pub fn entity_radius(&self) -> i32 {
        let dx = self.build_bounds.min[0].abs().max(self.build_bounds.max[0].abs()) as f64;
        let dy = (self.build_bounds.min[1] - self.center[1])
            .abs()
            .max((self.build_bounds.max[1] - self.center[1]).abs())
            .max((self.waiting_box.pos[1] - self.center[1]).abs()) as f64;
        let dz = self.build_bounds.min[2].abs().max(self.build_bounds.max[2].abs()) as f64;
        ((dx * dx + dy * dy + dz * dz).sqrt().ceil() as i32) + 64
    }

    pub fn enabled_teams(&self) -> Vec<TeamColor> {
        TeamColor::ALL
            .into_iter()
            .filter(|t| self.teams.contains_key(t.id()))
            .collect()
    }

    pub fn team(&self, team: TeamColor) -> Option<&TeamMapConfig> {
        self.teams.get(team.id())
    }

    pub fn aligned_clear_bounds(&self) -> ([i32; 3], [i32; 3]) {
        let floor_to_32 = |v: i32| v.div_euclid(32) * 32;
        let min_x = floor_to_32(self.build_bounds.min[0].min(self.waiting_box.pos[0] - 8));
        let min_z = floor_to_32(self.build_bounds.min[2].min(self.waiting_box.pos[2] - 8));
        let max_x = floor_to_32(self.build_bounds.max[0].max(self.waiting_box.pos[0] + 8) + 31) - 1;
        let max_z = floor_to_32(self.build_bounds.max[2].max(self.waiting_box.pos[2] + 8) + 31) - 1;
        let min_y = self.build_bounds.min[1].min(44);
        let max_y = self.build_bounds.max[1].max(self.waiting_box.pos[1] + 6);
        ([min_x, min_y, min_z], [max_x, max_y, max_z])
    }
}

/// Hotbar slots for lobby jump items.
pub const HUB_ITEM_MENU: usize = 0;
pub const HUB_ITEM_BEDWARS: usize = 4;
pub const HUB_ITEM_SURVIVAL: usize = 8;

/// XP currency conversion rates (auto-converted on pickup into `exp_level`).
pub const XP_PER_IRON: u32 = 1;
pub const XP_PER_GOLD: u32 = 4;
pub const XP_PER_EMERALD: u32 = 16;

/// Which zone a player currently belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlayerZone {
    Lobby,
    Survival,
    Bedwars,
}

/// The 4 BedWars teams placed symmetrically around `(0, 0)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TeamColor {
    Red = 0,    // East (+X)
    Blue = 1,   // South (+Z)
    Green = 2,  // West (-X)
    Yellow = 3, // North (-Z)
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

    #[allow(dead_code)]
    pub fn short_zh(self) -> &'static str {
        match self {
            Self::Red => "红",
            Self::Blue => "蓝",
            Self::Green => "绿",
            Self::Yellow => "黄",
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

    #[allow(dead_code)]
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
    pub respawn_ticks: u32,
    pub armor_tier: u8,
    pub pickaxe_tier: u8,
    pub axe_tier: u8,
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
            respawn_ticks: 0,
            armor_tier: 0,
            pickaxe_tier: 0,
            axe_tier: 0,
            has_shears: false,
            kills: 0,
            final_kills: 0,
            beds_broken: 0,
        }
    }

    pub fn downgrade_tools(&mut self) {
        if self.pickaxe_tier > 1 {
            self.pickaxe_tier -= 1;
        }
        if self.axe_tier > 1 {
            self.axe_tier -= 1;
        }
    }
}

#[derive(Clone, Debug)]
pub struct BotState {
    pub tag: String,
    pub name: String,
    pub team: TeamColor,
    pub eliminated: bool,
    pub respawn_ticks: u32,
    pub pos: [f64; 3],
    pub bed_mine_ticks: u32,
    pub tier: u8,
    pub alive_entity: bool,
    pub last_warn_tick: u64,
    pub attack_cooldown: u32,
    pub path: Vec<[i32; 3]>,
    pub path_cooldown: u32,
    pub stuck_ticks: u32,
}

/// Active flying Bridge Egg laying a 2-wide team wool bridge behind it.
#[derive(Clone, Debug)]
pub struct BridgeEgg {
    pub team: TeamColor,
    pub pos: [f64; 3],
    pub vel: [f64; 3],
    pub age: u32,
    pub max_age: u32,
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
    BwItemShop,
    BwUpgradeShop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKind {
    HubSelector,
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
    GoToBedwars(u128),
    StartMatch(u128),
    UseFireball(u128),
    UseBridgeEgg(u128),
    UseRescuePlatform(u128),
    SpawnTnt([i32; 3], u128),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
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
    pub selected_slot: usize,
    pub inventory_snbt: Vec<(u32, String)>,
    pub ender_chest_snbt: Vec<(u32, String)>,
    pub respawn_dimension: Option<String>,
    pub respawn_pos: Option<[i32; 3]>,
    pub respawn_yaw: f32,
    pub respawn_forced: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PlayerRecord {
    pub name: String,
    pub last_zone: Option<PlayerZone>,
    pub survival: Option<SavedSurvivalState>,
    pub bw_wins: u32,
    pub bw_kills: u32,
    pub bw_beds: u32,
}

pub struct ModState {
    pub lobby_open: bool,
    pub lobby_built: bool,
    pub arena_open: bool,
    pub arena_built: bool,
    pub building_world: bool,
    pub map_config: MapConfig,
    pub active_map_id: String,
    pub prev_clear_bounds: Option<([i32; 3], [i32; 3])>,
    pub map_config_loaded: bool,

    // Chunked arena map import state
    pub import_lines: Vec<String>,
    pub import_cursor: usize,
    pub import_active: bool,
    pub import_last_pct: u32,

    pub tick: u64,
    pub phase: GamePhase,
    pub phase_ticks: u32,
    pub elapsed_ticks: u64,
    pub solo_practice_mode: bool,
    pub winner: Option<TeamColor>,

    pub diamond_timer: u32,
    pub emerald_timer: u32,
    pub heal_pool_timer: u32,
    pub sidebar_timer: u32,
    pub xp_timer: u32,
    pub fireball_cooldown: HashMap<u128, u64>,
    pub egg_cooldown: HashMap<u128, u64>,
    pub rescue_cooldown: HashMap<u128, u64>,

    pub zones: HashMap<u128, PlayerZone>,
    pub players: HashMap<u128, BedwarsPlayer>,
    pub teams: [TeamState; 4],
    pub placed_blocks: HashSet<[i32; 3]>,
    pub solid_blocks: HashSet<[i32; 3]>,
    pub last_attacker: HashMap<u128, (u128, u64)>,
    pub entity_id_to_uuid: HashMap<u32, u128>,

    pub lobby_npcs: Vec<NpcInfo>,
    pub arena_npcs: Vec<NpcInfo>,

    pub open_menus: HashMap<u128, OpenMenu>,
    pub pending_actions: Vec<PendingAction>,
    pub player_records: HashMap<u128, PlayerRecord>,
    pub bots: Vec<BotState>,
    pub bots_per_team: u8,
    pub ai_enabled: bool,
    pub ai_teammates: bool,
    pub bot_timer: u32,
    pub bridge_eggs: Vec<BridgeEgg>,
    pub rescue_blocks: Vec<([i32; 3], u64)>,
}

impl Default for ModState {
    fn default() -> Self {
        Self {
            lobby_open: false,
            lobby_built: false,
            arena_open: false,
            arena_built: false,
            building_world: false,
            map_config: MapConfig::default_map(),
            active_map_id: DEFAULT_MAP_ID.to_string(),
            prev_clear_bounds: None,
            map_config_loaded: false,
            import_lines: Vec::new(),
            import_cursor: 0,
            import_active: false,
            import_last_pct: 0,
            tick: 0,
            phase: GamePhase::Waiting,
            phase_ticks: 0,
            elapsed_ticks: 0,
            solo_practice_mode: false,
            winner: None,
            diamond_timer: 0,
            emerald_timer: 0,
            heal_pool_timer: 0,
            sidebar_timer: 0,
            xp_timer: 0,
            fireball_cooldown: HashMap::new(),
            egg_cooldown: HashMap::new(),
            rescue_cooldown: HashMap::new(),
            zones: HashMap::new(),
            players: HashMap::new(),
            teams: [
                TeamState::new(TeamColor::Red),
                TeamState::new(TeamColor::Blue),
                TeamState::new(TeamColor::Green),
                TeamState::new(TeamColor::Yellow),
            ],
            placed_blocks: HashSet::new(),
            solid_blocks: HashSet::new(),
            last_attacker: HashMap::new(),
            entity_id_to_uuid: HashMap::new(),
            lobby_npcs: Vec::new(),
            arena_npcs: Vec::new(),
            open_menus: HashMap::new(),
            pending_actions: Vec::new(),
            player_records: HashMap::new(),
            bots: Vec::new(),
            bots_per_team: 1,
            ai_enabled: true,
            ai_teammates: false,
            bot_timer: 0,
            bridge_eggs: Vec::new(),
            rescue_blocks: Vec::new(),
        }
    }
}

impl ModState {
    pub fn reset_for_server_start(&mut self) {
        *self = Self::default();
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

    pub fn count_in_zone(&self, zone: PlayerZone) -> usize {
        self.zones.values().filter(|&&z| z == zone).count()
    }

    pub fn is_solid(&self, pos: [i32; 3]) -> bool {
        self.solid_blocks.contains(&pos) || self.placed_blocks.contains(&pos)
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

    pub fn diamond_interval_ticks(&self) -> u32 {
        if self.elapsed_ticks >= 9600 {
            240
        } else if self.elapsed_ticks >= 4800 {
            360
        } else {
            500
        }
    }

    pub fn emerald_interval_ticks(&self) -> u32 {
        if self.elapsed_ticks >= 9600 {
            400
        } else if self.elapsed_ticks >= 4800 {
            560
        } else {
            800
        }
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

    pub fn npc_kind(&self, entity_id: u32) -> Option<NpcKind> {
        self.lobby_npcs
            .iter()
            .chain(self.arena_npcs.iter())
            .find(|n| n.entity_id == entity_id)
            .map(|n| n.kind)
    }
}

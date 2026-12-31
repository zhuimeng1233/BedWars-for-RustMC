//! Persistent server configuration (`server_config.json`), per-room rule overrides,
//! safe corrupt-file backup, range validation, and hardcoded mod attribution constants.
use crate::i18n::{Lang, tr};
use crate::keys;
use mod_api::{ConfigFileError, ConfigPath, ServerHost};
use serde::{Deserialize, Serialize};

pub const CONFIG_FILE: &str = "server_config.json";

/// Hardcoded non-configurable attribution & issue tracker constants (cannot be overridden by config).
pub const MOD_VERSION: &str = "0.4.0";
pub const HORIZON_SDK_TAG: &str = "nightly-2026-12-31-b7fad5b";
pub const MOD_AUTHOR: &str = "zhuimeng1233";
pub const MOD_ISSUES_URL: &str = "https://github.com/zhuimeng1233/BedWars-for-RustMC/issues";

pub fn is_safe_http_url(url: &str) -> bool {
    let t = url.trim();
    if t.is_empty() || t.len() > 256 {
        return false;
    }
    if t.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    t.starts_with("https://") || t.starts_with("http://")
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    // Match pacing
    pub draw_timeout_minutes: u32,
    pub auto_bed_break_enabled: bool,
    pub auto_bed_break_minutes: u32,
    pub countdown_seconds: u32,
    pub countdown_lock_seconds: u32,
    pub ending_seconds: u32,
    pub respawn_seconds: u32,
    pub always_noon: bool,

    // Combat & items
    pub fireball_ignite: bool,
    pub fireball_cooldown_ticks: u64,
    pub fireball_damage_mult: f32,
    pub fireball_damage_cap: f32,
    pub fireball_knockback_mult: f32,
    pub rescue_cooldown_ticks: u64,
    pub return_scroll_enabled: bool,
    pub return_scroll_cooldown_ticks: u64,
    pub return_scroll_channel_ticks: u32,
    pub explosive_friendly_fire: bool,
    pub arrow_friendly_fire: bool,
    pub melee_friendly_fire: bool,
    pub lava_bucket_allowed: bool,
    pub water_bucket_allowed: bool,

    // Economy
    pub emerald_base_ticks: u32,
    pub diamond_base_ticks: u32,
    pub kill_xp_transfer_ratio: f64,
    pub kill_diamond_transfer: bool,
    pub gen_scale_start_min: u64,
    pub gen_scale_step_min: u64,
    pub gen_scale_max_min: u64,

    // Potions & traps
    pub potions_enabled: bool,
    pub potion_speed_cost: u32,
    pub potion_speed_seconds: i32,
    pub potion_jump_cost: u32,
    pub potion_jump_seconds: i32,
    pub potion_strength_cost: u32,
    pub potion_strength_seconds: i32,
    pub traps_enabled: bool,
    pub trap_blindness_seconds: i32,
    pub trap_slowness_seconds: i32,
    pub trap_cooldown_seconds: u32,
    pub trap_trigger_radius: i32,
    pub trap_max_queue: usize,
    pub trap_costs: [u32; 3],

    // AI & multi-room
    pub max_rooms: usize,
    pub empty_room_reclaim_seconds: u32,
    pub auto_rotate_map: bool,
    pub default_map_id: String,
    pub start_vote_require_all: bool,
    pub chat_isolation: bool,
    pub chat_op_bypass: bool,
    pub ai_enabled: bool,
    pub ai_default_team_size: u8,
    pub ai_fill_player_team: bool,
    pub ai_passive_pool_ratio: f64,
    pub ai_stuck_suicide_ticks: u32,
    pub ai_mine_path_penalty: i32,
    pub ai_defender_start_delay_ticks: u64,

    // Optional server-owner feedback info (empty = hidden automatically)
    pub server_owner_contact: String,
    pub server_social_url: String,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            draw_timeout_minutes: 60,
            auto_bed_break_enabled: false,
            auto_bed_break_minutes: 30,
            countdown_seconds: 6,
            countdown_lock_seconds: 3,
            ending_seconds: 7,
            respawn_seconds: 5,
            always_noon: true,

            fireball_ignite: false,
            fireball_cooldown_ticks: 10,
            fireball_damage_mult: 0.38,
            fireball_damage_cap: 5.0,
            fireball_knockback_mult: 1.0,
            rescue_cooldown_ticks: 600,
            return_scroll_enabled: true,
            return_scroll_cooldown_ticks: 1200,
            return_scroll_channel_ticks: 100,
            explosive_friendly_fire: true,
            arrow_friendly_fire: false,
            melee_friendly_fire: false,
            lava_bucket_allowed: false,
            water_bucket_allowed: true,

            emerald_base_ticks: 200,
            diamond_base_ticks: 500,
            kill_xp_transfer_ratio: 0.7,
            kill_diamond_transfer: true,
            gen_scale_start_min: 10,
            gen_scale_step_min: 5,
            gen_scale_max_min: 20,

            potions_enabled: true,
            potion_speed_cost: 16,
            potion_speed_seconds: 45,
            potion_jump_cost: 16,
            potion_jump_seconds: 45,
            potion_strength_cost: 32,
            potion_strength_seconds: 30,
            traps_enabled: true,
            trap_blindness_seconds: 8,
            trap_slowness_seconds: 8,
            trap_cooldown_seconds: 60,
            trap_trigger_radius: 10,
            trap_max_queue: 3,
            trap_costs: [1, 2, 4],

            max_rooms: 4,
            empty_room_reclaim_seconds: 60,
            auto_rotate_map: false,
            default_map_id: "autumn_garden_4x5".to_string(),
            start_vote_require_all: true,
            chat_isolation: true,
            chat_op_bypass: true,
            ai_enabled: true,
            ai_default_team_size: 4,
            ai_fill_player_team: false,
            ai_passive_pool_ratio: 0.25,
            ai_stuck_suicide_ticks: 160,
            ai_mine_path_penalty: 260,
            ai_defender_start_delay_ticks: 80,

            server_owner_contact: String::new(),
            server_social_url: String::new(),
        }
    }
}

impl ServerConfig {
    pub fn sanitize(&mut self) {
        self.draw_timeout_minutes = self.draw_timeout_minutes.min(240);
        self.auto_bed_break_minutes = self.auto_bed_break_minutes.clamp(1, 180);
        self.countdown_seconds = self.countdown_seconds.clamp(3, 60);
        self.countdown_lock_seconds = self.countdown_lock_seconds.min(30);
        self.ending_seconds = self.ending_seconds.clamp(3, 30);
        self.respawn_seconds = self.respawn_seconds.clamp(1, 15);

        self.fireball_cooldown_ticks = self.fireball_cooldown_ticks.min(200);
        self.fireball_damage_mult = sanitize_f32(self.fireball_damage_mult, 0.38, 0.0, 2.0);
        self.fireball_damage_cap = sanitize_f32(self.fireball_damage_cap, 5.0, 0.0, 40.0);
        self.fireball_knockback_mult = sanitize_f32(self.fireball_knockback_mult, 1.0, 0.0, 3.0);
        self.rescue_cooldown_ticks = self.rescue_cooldown_ticks.min(2400);
        self.return_scroll_cooldown_ticks = self.return_scroll_cooldown_ticks.min(6000);
        self.return_scroll_channel_ticks = self.return_scroll_channel_ticks.clamp(20, 200);

        self.emerald_base_ticks = self.emerald_base_ticks.clamp(40, 2400);
        self.diamond_base_ticks = self.diamond_base_ticks.clamp(60, 2400);
        self.kill_xp_transfer_ratio = sanitize_f64(self.kill_xp_transfer_ratio, 0.7, 0.0, 1.0);
        self.gen_scale_start_min = self.gen_scale_start_min.clamp(1, 600);
        self.gen_scale_step_min = self.gen_scale_step_min.clamp(1, 600);
        self.gen_scale_max_min = self.gen_scale_max_min.clamp(1, 600);

        self.potion_speed_cost = self.potion_speed_cost.clamp(1, 512);
        self.potion_speed_seconds = self.potion_speed_seconds.clamp(5, 300);
        self.potion_jump_cost = self.potion_jump_cost.clamp(1, 512);
        self.potion_jump_seconds = self.potion_jump_seconds.clamp(5, 300);
        self.potion_strength_cost = self.potion_strength_cost.clamp(1, 512);
        self.potion_strength_seconds = self.potion_strength_seconds.clamp(5, 180);
        self.trap_blindness_seconds = self.trap_blindness_seconds.clamp(1, 30);
        self.trap_slowness_seconds = self.trap_slowness_seconds.clamp(0, 30);
        self.trap_cooldown_seconds = self.trap_cooldown_seconds.min(300);
        self.trap_trigger_radius = self.trap_trigger_radius.clamp(4, 24);
        self.trap_max_queue = self.trap_max_queue.clamp(1, 5);
        for c in &mut self.trap_costs {
            *c = (*c).clamp(1, 64);
        }

        self.max_rooms = self.max_rooms.clamp(1, 16);
        self.empty_room_reclaim_seconds = self.empty_room_reclaim_seconds.min(3600);
        if !keys::is_safe_slug(&self.default_map_id) {
            self.default_map_id = "autumn_garden_4x5".to_string();
        }
        self.ai_default_team_size = self.ai_default_team_size.clamp(1, 8);
        self.ai_passive_pool_ratio = sanitize_f64(self.ai_passive_pool_ratio, 0.25, 0.0, 1.0);
        self.ai_stuck_suicide_ticks = self.ai_stuck_suicide_ticks.min(1200);
        self.ai_mine_path_penalty = self.ai_mine_path_penalty.clamp(20, 2000);
        self.ai_defender_start_delay_ticks = self.ai_defender_start_delay_ticks.min(600);

        self.server_owner_contact = self
            .server_owner_contact
            .chars()
            .filter(|c| !c.is_control())
            .take(128)
            .collect::<String>()
            .trim()
            .to_string();
        let trimmed_url = self.server_social_url.trim().to_string();
        if !trimmed_url.is_empty() && !is_safe_http_url(&trimmed_url) {
            log::warn!("horizon_bedwars: cleared invalid server_social_url '{trimmed_url}' (must be http/https)");
            self.server_social_url.clear();
        } else {
            self.server_social_url = trimmed_url;
        }
    }

    pub fn trap_cost_for_index(&self, queue_len: usize) -> u32 {
        match queue_len {
            0 => self.trap_costs[0],
            1 => self.trap_costs[1],
            2 => self.trap_costs[2],
            n => self.trap_costs[2].saturating_mul(1u32 << ((n - 2).min(3) as u32)).min(64),
        }
    }
}

fn sanitize_f32(v: f32, default: f32, min: f32, max: f32) -> f32 {
    if v.is_finite() { v.clamp(min, max) } else { default }
}

fn sanitize_f64(v: f64, default: f64, min: f64, max: f64) -> f64 {
    if v.is_finite() { v.clamp(min, max) } else { default }
}

/// Optional per-room overrides applied on top of `HubState::config` (`override.or(global)`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RoomRuleOverrides {
    pub draw_timeout_minutes: Option<u32>,
    pub auto_bed_break_enabled: Option<bool>,
    pub auto_bed_break_minutes: Option<u32>,
    pub countdown_seconds: Option<u32>,
    pub countdown_lock_seconds: Option<u32>,
    pub ending_seconds: Option<u32>,
    pub respawn_seconds: Option<u32>,
    pub always_noon: Option<bool>,

    pub fireball_ignite: Option<bool>,
    pub fireball_cooldown_ticks: Option<u64>,
    pub fireball_damage_mult: Option<f32>,
    pub fireball_damage_cap: Option<f32>,
    pub fireball_knockback_mult: Option<f32>,
    pub rescue_cooldown_ticks: Option<u64>,
    pub return_scroll_enabled: Option<bool>,
    pub return_scroll_cooldown_ticks: Option<u64>,
    pub return_scroll_channel_ticks: Option<u32>,
    pub explosive_friendly_fire: Option<bool>,
    pub arrow_friendly_fire: Option<bool>,
    pub melee_friendly_fire: Option<bool>,
    pub lava_bucket_allowed: Option<bool>,
    pub water_bucket_allowed: Option<bool>,

    pub emerald_base_ticks: Option<u32>,
    pub diamond_base_ticks: Option<u32>,
    pub kill_xp_transfer_ratio: Option<f64>,
    pub kill_diamond_transfer: Option<bool>,

    pub potions_enabled: Option<bool>,
    pub potion_speed_cost: Option<u32>,
    pub potion_speed_seconds: Option<i32>,
    pub potion_jump_cost: Option<u32>,
    pub potion_jump_seconds: Option<i32>,
    pub potion_strength_cost: Option<u32>,
    pub potion_strength_seconds: Option<i32>,
    pub traps_enabled: Option<bool>,
    pub trap_blindness_seconds: Option<i32>,
    pub trap_slowness_seconds: Option<i32>,
    pub trap_cooldown_seconds: Option<u32>,
    pub trap_trigger_radius: Option<i32>,
    pub trap_max_queue: Option<usize>,

    pub auto_rotate_map: Option<bool>,
    pub start_vote_require_all: Option<bool>,
    pub ai_passive_pool_ratio: Option<f64>,
    pub ai_stuck_suicide_ticks: Option<u32>,
    pub ai_mine_path_penalty: Option<i32>,
    pub ai_defender_start_delay_ticks: Option<u64>,
}

impl RoomRuleOverrides {
    pub fn resolve(&self, g: &ServerConfig) -> ServerConfig {
        let mut c = g.clone();
        if let Some(v) = self.draw_timeout_minutes { c.draw_timeout_minutes = v; }
        if let Some(v) = self.auto_bed_break_enabled { c.auto_bed_break_enabled = v; }
        if let Some(v) = self.auto_bed_break_minutes { c.auto_bed_break_minutes = v; }
        if let Some(v) = self.countdown_seconds { c.countdown_seconds = v; }
        if let Some(v) = self.countdown_lock_seconds { c.countdown_lock_seconds = v; }
        if let Some(v) = self.ending_seconds { c.ending_seconds = v; }
        if let Some(v) = self.respawn_seconds { c.respawn_seconds = v; }
        if let Some(v) = self.always_noon { c.always_noon = v; }

        if let Some(v) = self.fireball_ignite { c.fireball_ignite = v; }
        if let Some(v) = self.fireball_cooldown_ticks { c.fireball_cooldown_ticks = v; }
        if let Some(v) = self.fireball_damage_mult { c.fireball_damage_mult = v; }
        if let Some(v) = self.fireball_damage_cap { c.fireball_damage_cap = v; }
        if let Some(v) = self.fireball_knockback_mult { c.fireball_knockback_mult = v; }
        if let Some(v) = self.rescue_cooldown_ticks { c.rescue_cooldown_ticks = v; }
        if let Some(v) = self.return_scroll_enabled { c.return_scroll_enabled = v; }
        if let Some(v) = self.return_scroll_cooldown_ticks { c.return_scroll_cooldown_ticks = v; }
        if let Some(v) = self.return_scroll_channel_ticks { c.return_scroll_channel_ticks = v; }
        if let Some(v) = self.explosive_friendly_fire { c.explosive_friendly_fire = v; }
        if let Some(v) = self.arrow_friendly_fire { c.arrow_friendly_fire = v; }
        if let Some(v) = self.melee_friendly_fire { c.melee_friendly_fire = v; }
        if let Some(v) = self.lava_bucket_allowed { c.lava_bucket_allowed = v; }
        if let Some(v) = self.water_bucket_allowed { c.water_bucket_allowed = v; }

        if let Some(v) = self.emerald_base_ticks { c.emerald_base_ticks = v; }
        if let Some(v) = self.diamond_base_ticks { c.diamond_base_ticks = v; }
        if let Some(v) = self.kill_xp_transfer_ratio { c.kill_xp_transfer_ratio = v; }
        if let Some(v) = self.kill_diamond_transfer { c.kill_diamond_transfer = v; }

        if let Some(v) = self.potions_enabled { c.potions_enabled = v; }
        if let Some(v) = self.potion_speed_cost { c.potion_speed_cost = v; }
        if let Some(v) = self.potion_speed_seconds { c.potion_speed_seconds = v; }
        if let Some(v) = self.potion_jump_cost { c.potion_jump_cost = v; }
        if let Some(v) = self.potion_jump_seconds { c.potion_jump_seconds = v; }
        if let Some(v) = self.potion_strength_cost { c.potion_strength_cost = v; }
        if let Some(v) = self.potion_strength_seconds { c.potion_strength_seconds = v; }
        if let Some(v) = self.traps_enabled { c.traps_enabled = v; }
        if let Some(v) = self.trap_blindness_seconds { c.trap_blindness_seconds = v; }
        if let Some(v) = self.trap_slowness_seconds { c.trap_slowness_seconds = v; }
        if let Some(v) = self.trap_cooldown_seconds { c.trap_cooldown_seconds = v; }
        if let Some(v) = self.trap_trigger_radius { c.trap_trigger_radius = v; }
        if let Some(v) = self.trap_max_queue { c.trap_max_queue = v; }

        if let Some(v) = self.auto_rotate_map { c.auto_rotate_map = v; }
        if let Some(v) = self.start_vote_require_all { c.start_vote_require_all = v; }
        if let Some(v) = self.ai_passive_pool_ratio { c.ai_passive_pool_ratio = v; }
        if let Some(v) = self.ai_stuck_suicide_ticks { c.ai_stuck_suicide_ticks = v; }
        if let Some(v) = self.ai_mine_path_penalty { c.ai_mine_path_penalty = v; }
        if let Some(v) = self.ai_defender_start_delay_ticks { c.ai_defender_start_delay_ticks = v; }
        c.sanitize();
        c
    }

    pub fn is_overridden(&self, key: &str) -> bool {
        match key {
            "draw_timeout_minutes" => self.draw_timeout_minutes.is_some(),
            "auto_bed_break_enabled" => self.auto_bed_break_enabled.is_some(),
            "auto_bed_break_minutes" => self.auto_bed_break_minutes.is_some(),
            "countdown_seconds" => self.countdown_seconds.is_some(),
            "countdown_lock_seconds" => self.countdown_lock_seconds.is_some(),
            "ending_seconds" => self.ending_seconds.is_some(),
            "respawn_seconds" => self.respawn_seconds.is_some(),
            "always_noon" => self.always_noon.is_some(),
            "fireball_ignite" => self.fireball_ignite.is_some(),
            "fireball_cooldown_ticks" => self.fireball_cooldown_ticks.is_some(),
            "fireball_damage_mult" => self.fireball_damage_mult.is_some(),
            "fireball_damage_cap" => self.fireball_damage_cap.is_some(),
            "fireball_knockback_mult" => self.fireball_knockback_mult.is_some(),
            "rescue_cooldown_ticks" => self.rescue_cooldown_ticks.is_some(),
            "return_scroll_enabled" => self.return_scroll_enabled.is_some(),
            "return_scroll_cooldown_ticks" => self.return_scroll_cooldown_ticks.is_some(),
            "return_scroll_channel_ticks" => self.return_scroll_channel_ticks.is_some(),
            "explosive_friendly_fire" => self.explosive_friendly_fire.is_some(),
            "arrow_friendly_fire" => self.arrow_friendly_fire.is_some(),
            "melee_friendly_fire" => self.melee_friendly_fire.is_some(),
            "lava_bucket_allowed" => self.lava_bucket_allowed.is_some(),
            "water_bucket_allowed" => self.water_bucket_allowed.is_some(),
            "emerald_base_ticks" => self.emerald_base_ticks.is_some(),
            "diamond_base_ticks" => self.diamond_base_ticks.is_some(),
            "kill_xp_transfer_ratio" => self.kill_xp_transfer_ratio.is_some(),
            "kill_diamond_transfer" => self.kill_diamond_transfer.is_some(),
            "potions_enabled" => self.potions_enabled.is_some(),
            "potion_speed_cost" => self.potion_speed_cost.is_some(),
            "potion_speed_seconds" => self.potion_speed_seconds.is_some(),
            "potion_jump_cost" => self.potion_jump_cost.is_some(),
            "potion_jump_seconds" => self.potion_jump_seconds.is_some(),
            "potion_strength_cost" => self.potion_strength_cost.is_some(),
            "potion_strength_seconds" => self.potion_strength_seconds.is_some(),
            "traps_enabled" => self.traps_enabled.is_some(),
            "trap_blindness_seconds" => self.trap_blindness_seconds.is_some(),
            "trap_slowness_seconds" => self.trap_slowness_seconds.is_some(),
            "trap_cooldown_seconds" => self.trap_cooldown_seconds.is_some(),
            "trap_trigger_radius" => self.trap_trigger_radius.is_some(),
            "trap_max_queue" => self.trap_max_queue.is_some(),
            "auto_rotate_map" => self.auto_rotate_map.is_some(),
            "start_vote_require_all" => self.start_vote_require_all.is_some(),
            "ai_passive_pool_ratio" => self.ai_passive_pool_ratio.is_some(),
            "ai_stuck_suicide_ticks" => self.ai_stuck_suicide_ticks.is_some(),
            "ai_mine_path_penalty" => self.ai_mine_path_penalty.is_some(),
            "ai_defender_start_delay_ticks" => self.ai_defender_start_delay_ticks.is_some(),
            _ => false,
        }
    }

    pub fn clear_key(&mut self, key: &str) -> bool {
        match key {
            "draw_timeout_minutes" => self.draw_timeout_minutes = None,
            "auto_bed_break_enabled" => self.auto_bed_break_enabled = None,
            "auto_bed_break_minutes" => self.auto_bed_break_minutes = None,
            "countdown_seconds" => self.countdown_seconds = None,
            "countdown_lock_seconds" => self.countdown_lock_seconds = None,
            "ending_seconds" => self.ending_seconds = None,
            "respawn_seconds" => self.respawn_seconds = None,
            "always_noon" => self.always_noon = None,
            "fireball_ignite" => self.fireball_ignite = None,
            "fireball_cooldown_ticks" => self.fireball_cooldown_ticks = None,
            "fireball_damage_mult" => self.fireball_damage_mult = None,
            "fireball_damage_cap" => self.fireball_damage_cap = None,
            "fireball_knockback_mult" => self.fireball_knockback_mult = None,
            "rescue_cooldown_ticks" => self.rescue_cooldown_ticks = None,
            "return_scroll_enabled" => self.return_scroll_enabled = None,
            "return_scroll_cooldown_ticks" => self.return_scroll_cooldown_ticks = None,
            "return_scroll_channel_ticks" => self.return_scroll_channel_ticks = None,
            "explosive_friendly_fire" => self.explosive_friendly_fire = None,
            "arrow_friendly_fire" => self.arrow_friendly_fire = None,
            "melee_friendly_fire" => self.melee_friendly_fire = None,
            "lava_bucket_allowed" => self.lava_bucket_allowed = None,
            "water_bucket_allowed" => self.water_bucket_allowed = None,
            "emerald_base_ticks" => self.emerald_base_ticks = None,
            "diamond_base_ticks" => self.diamond_base_ticks = None,
            "kill_xp_transfer_ratio" => self.kill_xp_transfer_ratio = None,
            "kill_diamond_transfer" => self.kill_diamond_transfer = None,
            "potions_enabled" => self.potions_enabled = None,
            "potion_speed_cost" => self.potion_speed_cost = None,
            "potion_speed_seconds" => self.potion_speed_seconds = None,
            "potion_jump_cost" => self.potion_jump_cost = None,
            "potion_jump_seconds" => self.potion_jump_seconds = None,
            "potion_strength_cost" => self.potion_strength_cost = None,
            "potion_strength_seconds" => self.potion_strength_seconds = None,
            "traps_enabled" => self.traps_enabled = None,
            "trap_blindness_seconds" => self.trap_blindness_seconds = None,
            "trap_slowness_seconds" => self.trap_slowness_seconds = None,
            "trap_cooldown_seconds" => self.trap_cooldown_seconds = None,
            "trap_trigger_radius" => self.trap_trigger_radius = None,
            "trap_max_queue" => self.trap_max_queue = None,
            "auto_rotate_map" => self.auto_rotate_map = None,
            "start_vote_require_all" => self.start_vote_require_all = None,
            "ai_passive_pool_ratio" => self.ai_passive_pool_ratio = None,
            "ai_stuck_suicide_ticks" => self.ai_stuck_suicide_ticks = None,
            "ai_mine_path_penalty" => self.ai_mine_path_penalty = None,
            "ai_defender_start_delay_ticks" => self.ai_defender_start_delay_ticks = None,
            _ => return false,
        }
        true
    }
}

/// Loads `server_config.json`; returns `(config, corrupt_flag)`.
/// On parse/IO error, backs up once to `server_config.corrupt.<tick>.bak` and never overwrites the original.
pub fn load_server_config(host: &dyn ServerHost, tick: u64) -> (ServerConfig, bool) {
    let Ok(path) = ConfigPath::new(CONFIG_FILE) else {
        return (ServerConfig::default(), false);
    };
    match host.world_data_files().read(&path) {
        Ok(bytes) => match serde_json::from_slice::<ServerConfig>(&bytes) {
            Ok(mut cfg) => {
                cfg.sanitize();
                (cfg, false)
            }
            Err(e) => {
                log::error!("horizon_bedwars: corrupt {CONFIG_FILE} ({e}); backing up and locking read-only");
                let bak_name = format!("server_config.corrupt.{tick}.bak");
                if let Ok(bak_path) = ConfigPath::new(&bak_name) {
                    if let Err(we) = host.world_data_files().write(&bak_path, &bytes) {
                        log::error!("horizon_bedwars: failed writing {bak_name}: {we:?}");
                    }
                }
                (ServerConfig::default(), true)
            }
        },
        Err(ConfigFileError::NotFound) => {
            let cfg = ServerConfig::default();
            let _ = save_server_config(host, &cfg, false);
            (cfg, false)
        }
        Err(e) => {
            log::error!("horizon_bedwars: failed reading {CONFIG_FILE}: {e:?}; locking read-only");
            (ServerConfig::default(), true)
        }
    }
}

pub fn save_server_config(host: &dyn ServerHost, cfg: &ServerConfig, is_corrupt: bool) -> bool {
    if is_corrupt {
        log::warn!("horizon_bedwars: refusing to overwrite corrupt {CONFIG_FILE}");
        return false;
    }
    let Ok(path) = ConfigPath::new(CONFIG_FILE) else {
        return false;
    };
    match serde_json::to_vec_pretty(cfg) {
        Ok(bytes) => match host.world_data_files().write(&path, &bytes) {
            Ok(()) => true,
            Err(e) => {
                log::warn!("horizon_bedwars: failed writing {CONFIG_FILE}: {e:?}");
                false
            }
        },
        Err(e) => {
            log::warn!("horizon_bedwars: failed serializing {CONFIG_FILE}: {e}");
            false
        }
    }
}

pub struct RuleSpec {
    pub key: &'static str,
    pub category: &'static str,
    pub desc_zh: &'static str,
    pub desc_en: &'static str,
    pub range_hint: &'static str,
    pub room_overridable: bool,
}

pub const RULE_SPECS: &[RuleSpec] = &[
    RuleSpec { key: "draw_timeout_minutes", category: "match", desc_zh: "强制平局分钟数（0=关闭）", desc_en: "Forced draw timeout in minutes (0=off)", range_hint: "0..=240", room_overridable: true },
    RuleSpec { key: "auto_bed_break_enabled", category: "match", desc_zh: "自动破床开关", desc_en: "Auto bed break enabled", range_hint: "true|false", room_overridable: true },
    RuleSpec { key: "auto_bed_break_minutes", category: "match", desc_zh: "自动破床分钟数", desc_en: "Auto bed break time (min)", range_hint: "1..=180", room_overridable: true },
    RuleSpec { key: "countdown_seconds", category: "match", desc_zh: "开局倒计时秒数", desc_en: "Match countdown (s)", range_hint: "3..=60", room_overridable: true },
    RuleSpec { key: "countdown_lock_seconds", category: "match", desc_zh: "开局倒计时最后锁定秒数(不可取消)", desc_en: "Final locked countdown seconds (no cancel)", range_hint: "0..=30", room_overridable: true },
    RuleSpec { key: "ending_seconds", category: "match", desc_zh: "结算停留秒数", desc_en: "Match ending pause (s)", range_hint: "3..=30", room_overridable: true },
    RuleSpec { key: "respawn_seconds", category: "match", desc_zh: "玩家与AI重生秒数", desc_en: "Respawn delay (s)", range_hint: "1..=15", room_overridable: true },
    RuleSpec { key: "always_noon", category: "match", desc_zh: "竞技场按玩家常驻正午", desc_en: "Per-player fixed noon in arena", range_hint: "true|false", room_overridable: true },

    RuleSpec { key: "fireball_ignite", category: "combat", desc_zh: "烈焰弹是否点燃方块", desc_en: "Fireball ignites blocks", range_hint: "true|false", room_overridable: true },
    RuleSpec { key: "fireball_cooldown_ticks", category: "combat", desc_zh: "烈焰弹冷却(tick)", desc_en: "Fireball cooldown (ticks)", range_hint: "0..=200", room_overridable: true },
    RuleSpec { key: "fireball_damage_mult", category: "combat", desc_zh: "烈焰弹直伤倍率", desc_en: "Fireball direct damage mult", range_hint: "0.0..=2.0", room_overridable: true },
    RuleSpec { key: "fireball_damage_cap", category: "combat", desc_zh: "烈焰弹直伤上限", desc_en: "Fireball direct damage cap", range_hint: "0.0..=40.0", room_overridable: true },
    RuleSpec { key: "fireball_knockback_mult", category: "combat", desc_zh: "烈焰弹击退倍率", desc_en: "Fireball knockback mult", range_hint: "0.0..=3.0", room_overridable: true },
    RuleSpec { key: "rescue_cooldown_ticks", category: "combat", desc_zh: "自救平台冷却(tick)", desc_en: "Rescue platform CD (ticks)", range_hint: "0..=2400", room_overridable: true },
    RuleSpec { key: "return_scroll_enabled", category: "combat", desc_zh: "回城卷轴开关", desc_en: "Return scroll enabled", range_hint: "true|false", room_overridable: true },
    RuleSpec { key: "return_scroll_cooldown_ticks", category: "combat", desc_zh: "回城卷轴冷却(tick)", desc_en: "Return scroll CD (ticks)", range_hint: "0..=6000", room_overridable: true },
    RuleSpec { key: "return_scroll_channel_ticks", category: "combat", desc_zh: "回城卷轴吟唱(tick)", desc_en: "Return scroll channel (ticks)", range_hint: "20..=200", room_overridable: true },
    RuleSpec { key: "explosive_friendly_fire", category: "combat", desc_zh: "爆炸物友伤与炸飞队友", desc_en: "Explosive friendly fire", range_hint: "true|false", room_overridable: true },
    RuleSpec { key: "arrow_friendly_fire", category: "combat", desc_zh: "弓箭友伤", desc_en: "Arrow friendly fire", range_hint: "true|false", room_overridable: true },
    RuleSpec { key: "melee_friendly_fire", category: "combat", desc_zh: "近战友伤", desc_en: "Melee friendly fire", range_hint: "true|false", room_overridable: true },
    RuleSpec { key: "lava_bucket_allowed", category: "combat", desc_zh: "允许竞技场倒岩浆桶", desc_en: "Allow lava buckets", range_hint: "true|false", room_overridable: true },
    RuleSpec { key: "water_bucket_allowed", category: "combat", desc_zh: "允许竞技场倒水桶", desc_en: "Allow water buckets", range_hint: "true|false", room_overridable: true },

    RuleSpec { key: "emerald_base_ticks", category: "economy", desc_zh: "绿宝石基础刷新(tick)", desc_en: "Emerald base interval (ticks)", range_hint: "40..=2400", room_overridable: true },
    RuleSpec { key: "diamond_base_ticks", category: "economy", desc_zh: "钻石基础刷新(tick)", desc_en: "Diamond base interval (ticks)", range_hint: "60..=2400", room_overridable: true },
    RuleSpec { key: "kill_xp_transfer_ratio", category: "economy", desc_zh: "击杀XP转移比例", desc_en: "Kill XP transfer ratio", range_hint: "0.0..=1.0", room_overridable: true },
    RuleSpec { key: "kill_diamond_transfer", category: "economy", desc_zh: "击杀转移全部钻石", desc_en: "Transfer 100% diamonds on kill", range_hint: "true|false", room_overridable: true },
    RuleSpec { key: "gen_scale_start_min", category: "economy", desc_zh: "时间增产起始分钟", desc_en: "Gen scaling start (min)", range_hint: "1..=600", room_overridable: false },
    RuleSpec { key: "gen_scale_step_min", category: "economy", desc_zh: "时间增产间隔分钟", desc_en: "Gen scaling step (min)", range_hint: "1..=600", room_overridable: false },
    RuleSpec { key: "gen_scale_max_min", category: "economy", desc_zh: "时间增产封顶分钟", desc_en: "Gen scaling cap (min)", range_hint: "1..=600", room_overridable: false },

    RuleSpec { key: "potions_enabled", category: "potion_trap", desc_zh: "商店药水标签开关", desc_en: "Shop potions tab enabled", range_hint: "true|false", room_overridable: true },
    RuleSpec { key: "potion_speed_cost", category: "potion_trap", desc_zh: "速度II药水价格(XP)", desc_en: "Speed II potion cost (XP)", range_hint: "1..=512", room_overridable: true },
    RuleSpec { key: "potion_speed_seconds", category: "potion_trap", desc_zh: "速度II持续秒数", desc_en: "Speed II duration (s)", range_hint: "5..=300", room_overridable: true },
    RuleSpec { key: "potion_jump_cost", category: "potion_trap", desc_zh: "跳跃V药水价格(XP)", desc_en: "Jump Boost V cost (XP)", range_hint: "1..=512", room_overridable: true },
    RuleSpec { key: "potion_jump_seconds", category: "potion_trap", desc_zh: "跳跃V持续秒数", desc_en: "Jump Boost V duration (s)", range_hint: "5..=300", room_overridable: true },
    RuleSpec { key: "potion_strength_cost", category: "potion_trap", desc_zh: "力量I药水价格(XP)", desc_en: "Strength I cost (XP)", range_hint: "1..=512", room_overridable: true },
    RuleSpec { key: "potion_strength_seconds", category: "potion_trap", desc_zh: "力量I持续秒数", desc_en: "Strength I duration (s)", range_hint: "5..=180", room_overridable: true },
    RuleSpec { key: "traps_enabled", category: "potion_trap", desc_zh: "失明陷阱开关", desc_en: "Blindness trap enabled", range_hint: "true|false", room_overridable: true },
    RuleSpec { key: "trap_blindness_seconds", category: "potion_trap", desc_zh: "陷阱失明秒数", desc_en: "Trap blindness duration (s)", range_hint: "1..=30", room_overridable: true },
    RuleSpec { key: "trap_slowness_seconds", category: "potion_trap", desc_zh: "陷阱缓慢秒数(0关)", desc_en: "Trap slowness duration (s)", range_hint: "0..=30", room_overridable: true },
    RuleSpec { key: "trap_cooldown_seconds", category: "potion_trap", desc_zh: "本队陷阱全局冷却(s)", desc_en: "Per-team trap cooldown (s)", range_hint: "0..=300", room_overridable: true },
    RuleSpec { key: "trap_trigger_radius", category: "potion_trap", desc_zh: "陷阱触发半径(格)", desc_en: "Trap trigger radius (blocks)", range_hint: "4..=24", room_overridable: true },
    RuleSpec { key: "trap_max_queue", category: "potion_trap", desc_zh: "陷阱排队上限", desc_en: "Max queued traps", range_hint: "1..=5", room_overridable: true },

    RuleSpec { key: "max_rooms", category: "room_ai", desc_zh: "最大并发房间数", desc_en: "Max concurrent rooms", range_hint: "1..=16", room_overridable: false },
    RuleSpec { key: "empty_room_reclaim_seconds", category: "room_ai", desc_zh: "空动态房自动回收秒数(0关)", desc_en: "Empty dynamic room reclaim (s, 0=off)", range_hint: "0..=3600", room_overridable: false },
    RuleSpec { key: "auto_rotate_map", category: "room_ai", desc_zh: "结算后自动轮换内置地图", desc_en: "Auto-rotate built-in maps", range_hint: "true|false", room_overridable: true },
    RuleSpec { key: "default_map_id", category: "room_ai", desc_zh: "新开房间默认地图ID", desc_en: "Default map id for new rooms", range_hint: "slug", room_overridable: false },
    RuleSpec { key: "start_vote_require_all", category: "room_ai", desc_zh: "多人须全员准备才开始", desc_en: "Require all players ready to start", range_hint: "true|false", room_overridable: true },
    RuleSpec { key: "chat_isolation", category: "room_ai", desc_zh: "按分区/房间隔离聊天并加前缀", desc_en: "Isolate chat by zone/room with prefix", range_hint: "true|false", room_overridable: false },
    RuleSpec { key: "chat_op_bypass", category: "room_ai", desc_zh: "OP4跨房间收发聊天豁免", desc_en: "OP4 bypasses chat isolation", range_hint: "true|false", room_overridable: false },
    RuleSpec { key: "ai_enabled", category: "room_ai", desc_zh: "默认AI补位开关", desc_en: "Default AI fill enabled", range_hint: "true|false", room_overridable: false },
    RuleSpec { key: "ai_default_team_size", category: "room_ai", desc_zh: "默认每队目标人数", desc_en: "Default target team size", range_hint: "1..=8", room_overridable: false },
    RuleSpec { key: "ai_fill_player_team", category: "room_ai", desc_zh: "默认己方队伍补AI", desc_en: "Default fill own team with AI", range_hint: "true|false", room_overridable: false },
    RuleSpec { key: "ai_passive_pool_ratio", category: "room_ai", desc_zh: "AI被动经验池比例", desc_en: "AI passive pool ratio", range_hint: "0.0..=1.0", room_overridable: true },
    RuleSpec { key: "ai_stuck_suicide_ticks", category: "room_ai", desc_zh: "AI卡死自杀tick(0关)", desc_en: "AI stuck suicide ticks (0=off)", range_hint: "0..=1200", room_overridable: true },
    RuleSpec { key: "ai_mine_path_penalty", category: "room_ai", desc_zh: "AI寻路拆方块代价(越高越爱绕路)", desc_en: "AI path mining penalty (higher=detour)", range_hint: "20..=2000", room_overridable: true },
    RuleSpec { key: "ai_defender_start_delay_ticks", category: "room_ai", desc_zh: "守家AI开局延迟包床tick(0关)", desc_en: "Defender AI initial wrap delay (ticks, 0=off)", range_hint: "0..=600", room_overridable: true },

    RuleSpec { key: "server_owner_contact", category: "feedback", desc_zh: "服主联系方式(空则隐藏)", desc_en: "Server owner contact (empty=hidden)", range_hint: "text", room_overridable: false },
    RuleSpec { key: "server_social_url", category: "feedback", desc_zh: "服主/社区链接(空则隐藏)", desc_en: "Server social URL (empty=hidden)", range_hint: "http(s)://...", room_overridable: false },
];

pub fn find_rule_spec(key: &str) -> Option<&'static RuleSpec> {
    RULE_SPECS.iter().find(|r| r.key == key)
}

pub fn get_rule_value(cfg: &ServerConfig, key: &str) -> Option<String> {
    Some(match key {
        "draw_timeout_minutes" => cfg.draw_timeout_minutes.to_string(),
        "auto_bed_break_enabled" => cfg.auto_bed_break_enabled.to_string(),
        "auto_bed_break_minutes" => cfg.auto_bed_break_minutes.to_string(),
        "countdown_seconds" => cfg.countdown_seconds.to_string(),
        "countdown_lock_seconds" => cfg.countdown_lock_seconds.to_string(),
        "ending_seconds" => cfg.ending_seconds.to_string(),
        "respawn_seconds" => cfg.respawn_seconds.to_string(),
        "always_noon" => cfg.always_noon.to_string(),

        "fireball_ignite" => cfg.fireball_ignite.to_string(),
        "fireball_cooldown_ticks" => cfg.fireball_cooldown_ticks.to_string(),
        "fireball_damage_mult" => format!("{:.2}", cfg.fireball_damage_mult),
        "fireball_damage_cap" => format!("{:.1}", cfg.fireball_damage_cap),
        "fireball_knockback_mult" => format!("{:.2}", cfg.fireball_knockback_mult),
        "rescue_cooldown_ticks" => cfg.rescue_cooldown_ticks.to_string(),
        "return_scroll_enabled" => cfg.return_scroll_enabled.to_string(),
        "return_scroll_cooldown_ticks" => cfg.return_scroll_cooldown_ticks.to_string(),
        "return_scroll_channel_ticks" => cfg.return_scroll_channel_ticks.to_string(),
        "explosive_friendly_fire" => cfg.explosive_friendly_fire.to_string(),
        "arrow_friendly_fire" => cfg.arrow_friendly_fire.to_string(),
        "melee_friendly_fire" => cfg.melee_friendly_fire.to_string(),
        "lava_bucket_allowed" => cfg.lava_bucket_allowed.to_string(),
        "water_bucket_allowed" => cfg.water_bucket_allowed.to_string(),

        "emerald_base_ticks" => cfg.emerald_base_ticks.to_string(),
        "diamond_base_ticks" => cfg.diamond_base_ticks.to_string(),
        "kill_xp_transfer_ratio" => format!("{:.2}", cfg.kill_xp_transfer_ratio),
        "kill_diamond_transfer" => cfg.kill_diamond_transfer.to_string(),
        "gen_scale_start_min" => cfg.gen_scale_start_min.to_string(),
        "gen_scale_step_min" => cfg.gen_scale_step_min.to_string(),
        "gen_scale_max_min" => cfg.gen_scale_max_min.to_string(),

        "potions_enabled" => cfg.potions_enabled.to_string(),
        "potion_speed_cost" => cfg.potion_speed_cost.to_string(),
        "potion_speed_seconds" => cfg.potion_speed_seconds.to_string(),
        "potion_jump_cost" => cfg.potion_jump_cost.to_string(),
        "potion_jump_seconds" => cfg.potion_jump_seconds.to_string(),
        "potion_strength_cost" => cfg.potion_strength_cost.to_string(),
        "potion_strength_seconds" => cfg.potion_strength_seconds.to_string(),
        "traps_enabled" => cfg.traps_enabled.to_string(),
        "trap_blindness_seconds" => cfg.trap_blindness_seconds.to_string(),
        "trap_slowness_seconds" => cfg.trap_slowness_seconds.to_string(),
        "trap_cooldown_seconds" => cfg.trap_cooldown_seconds.to_string(),
        "trap_trigger_radius" => cfg.trap_trigger_radius.to_string(),
        "trap_max_queue" => cfg.trap_max_queue.to_string(),

        "max_rooms" => cfg.max_rooms.to_string(),
        "empty_room_reclaim_seconds" => cfg.empty_room_reclaim_seconds.to_string(),
        "auto_rotate_map" => cfg.auto_rotate_map.to_string(),
        "default_map_id" => cfg.default_map_id.clone(),
        "start_vote_require_all" => cfg.start_vote_require_all.to_string(),
        "chat_isolation" => cfg.chat_isolation.to_string(),
        "chat_op_bypass" => cfg.chat_op_bypass.to_string(),
        "ai_enabled" => cfg.ai_enabled.to_string(),
        "ai_default_team_size" => cfg.ai_default_team_size.to_string(),
        "ai_fill_player_team" => cfg.ai_fill_player_team.to_string(),
        "ai_passive_pool_ratio" => format!("{:.2}", cfg.ai_passive_pool_ratio),
        "ai_stuck_suicide_ticks" => cfg.ai_stuck_suicide_ticks.to_string(),
        "ai_mine_path_penalty" => cfg.ai_mine_path_penalty.to_string(),
        "ai_defender_start_delay_ticks" => cfg.ai_defender_start_delay_ticks.to_string(),

        "server_owner_contact" => cfg.server_owner_contact.clone(),
        "server_social_url" => cfg.server_social_url.clone(),
        _ => return None,
    })
}

fn parse_bool(raw: &str) -> Result<bool, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "on" | "1" | "yes" | "开" => Ok(true),
        "false" | "off" | "0" | "no" | "关" => Ok(false),
        _ => Err(format!("invalid boolean '{raw}' (use true|false)")),
    }
}

fn parse_u32_range(raw: &str, min: u32, max: u32) -> Result<u32, String> {
    let v = raw.trim().parse::<u32>().map_err(|_| format!("invalid integer '{raw}'"))?;
    if (min..=max).contains(&v) { Ok(v) } else { Err(format!("{v} out of range {min}..={max}")) }
}

fn parse_u64_range(raw: &str, min: u64, max: u64) -> Result<u64, String> {
    let v = raw.trim().parse::<u64>().map_err(|_| format!("invalid integer '{raw}'"))?;
    if (min..=max).contains(&v) { Ok(v) } else { Err(format!("{v} out of range {min}..={max}")) }
}

fn parse_i32_range(raw: &str, min: i32, max: i32) -> Result<i32, String> {
    let v = raw.trim().parse::<i32>().map_err(|_| format!("invalid integer '{raw}'"))?;
    if (min..=max).contains(&v) { Ok(v) } else { Err(format!("{v} out of range {min}..={max}")) }
}

fn parse_f32_range(raw: &str, min: f32, max: f32) -> Result<f32, String> {
    let v = raw.trim().parse::<f32>().map_err(|_| format!("invalid float '{raw}'"))?;
    if v.is_finite() && (min..=max).contains(&v) { Ok(v) } else { Err(format!("{raw} out of range {min}..={max}")) }
}

fn parse_f64_range(raw: &str, min: f64, max: f64) -> Result<f64, String> {
    let v = raw.trim().parse::<f64>().map_err(|_| format!("invalid float '{raw}'"))?;
    if v.is_finite() && (min..=max).contains(&v) { Ok(v) } else { Err(format!("{raw} out of range {min}..={max}")) }
}

pub fn apply_rule_to_global(cfg: &mut ServerConfig, key: &str, raw: &str) -> Result<String, String> {
    match key {
        "draw_timeout_minutes" => cfg.draw_timeout_minutes = parse_u32_range(raw, 0, 240)?,
        "auto_bed_break_enabled" => cfg.auto_bed_break_enabled = parse_bool(raw)?,
        "auto_bed_break_minutes" => cfg.auto_bed_break_minutes = parse_u32_range(raw, 1, 180)?,
        "countdown_seconds" => cfg.countdown_seconds = parse_u32_range(raw, 3, 60)?,
        "countdown_lock_seconds" => cfg.countdown_lock_seconds = parse_u32_range(raw, 0, 30)?,
        "ending_seconds" => cfg.ending_seconds = parse_u32_range(raw, 3, 30)?,
        "respawn_seconds" => cfg.respawn_seconds = parse_u32_range(raw, 1, 15)?,
        "always_noon" => cfg.always_noon = parse_bool(raw)?,

        "fireball_ignite" => cfg.fireball_ignite = parse_bool(raw)?,
        "fireball_cooldown_ticks" => cfg.fireball_cooldown_ticks = parse_u64_range(raw, 0, 200)?,
        "fireball_damage_mult" => cfg.fireball_damage_mult = parse_f32_range(raw, 0.0, 2.0)?,
        "fireball_damage_cap" => cfg.fireball_damage_cap = parse_f32_range(raw, 0.0, 40.0)?,
        "fireball_knockback_mult" => cfg.fireball_knockback_mult = parse_f32_range(raw, 0.0, 3.0)?,
        "rescue_cooldown_ticks" => cfg.rescue_cooldown_ticks = parse_u64_range(raw, 0, 2400)?,
        "return_scroll_enabled" => cfg.return_scroll_enabled = parse_bool(raw)?,
        "return_scroll_cooldown_ticks" => cfg.return_scroll_cooldown_ticks = parse_u64_range(raw, 0, 6000)?,
        "return_scroll_channel_ticks" => cfg.return_scroll_channel_ticks = parse_u32_range(raw, 20, 200)?,
        "explosive_friendly_fire" => cfg.explosive_friendly_fire = parse_bool(raw)?,
        "arrow_friendly_fire" => cfg.arrow_friendly_fire = parse_bool(raw)?,
        "melee_friendly_fire" => cfg.melee_friendly_fire = parse_bool(raw)?,
        "lava_bucket_allowed" => cfg.lava_bucket_allowed = parse_bool(raw)?,
        "water_bucket_allowed" => cfg.water_bucket_allowed = parse_bool(raw)?,

        "emerald_base_ticks" => cfg.emerald_base_ticks = parse_u32_range(raw, 40, 2400)?,
        "diamond_base_ticks" => cfg.diamond_base_ticks = parse_u32_range(raw, 60, 2400)?,
        "kill_xp_transfer_ratio" => cfg.kill_xp_transfer_ratio = parse_f64_range(raw, 0.0, 1.0)?,
        "kill_diamond_transfer" => cfg.kill_diamond_transfer = parse_bool(raw)?,
        "gen_scale_start_min" => cfg.gen_scale_start_min = parse_u64_range(raw, 1, 600)?,
        "gen_scale_step_min" => cfg.gen_scale_step_min = parse_u64_range(raw, 1, 600)?,
        "gen_scale_max_min" => cfg.gen_scale_max_min = parse_u64_range(raw, 1, 600)?,

        "potions_enabled" => cfg.potions_enabled = parse_bool(raw)?,
        "potion_speed_cost" => cfg.potion_speed_cost = parse_u32_range(raw, 1, 512)?,
        "potion_speed_seconds" => cfg.potion_speed_seconds = parse_i32_range(raw, 5, 300)?,
        "potion_jump_cost" => cfg.potion_jump_cost = parse_u32_range(raw, 1, 512)?,
        "potion_jump_seconds" => cfg.potion_jump_seconds = parse_i32_range(raw, 5, 300)?,
        "potion_strength_cost" => cfg.potion_strength_cost = parse_u32_range(raw, 1, 512)?,
        "potion_strength_seconds" => cfg.potion_strength_seconds = parse_i32_range(raw, 5, 180)?,
        "traps_enabled" => cfg.traps_enabled = parse_bool(raw)?,
        "trap_blindness_seconds" => cfg.trap_blindness_seconds = parse_i32_range(raw, 1, 30)?,
        "trap_slowness_seconds" => cfg.trap_slowness_seconds = parse_i32_range(raw, 0, 30)?,
        "trap_cooldown_seconds" => cfg.trap_cooldown_seconds = parse_u32_range(raw, 0, 300)?,
        "trap_trigger_radius" => cfg.trap_trigger_radius = parse_i32_range(raw, 4, 24)?,
        "trap_max_queue" => cfg.trap_max_queue = parse_u32_range(raw, 1, 5)? as usize,

        "max_rooms" => cfg.max_rooms = parse_u32_range(raw, 1, 16)? as usize,
        "empty_room_reclaim_seconds" => cfg.empty_room_reclaim_seconds = parse_u32_range(raw, 0, 3600)?,
        "auto_rotate_map" => cfg.auto_rotate_map = parse_bool(raw)?,
        "default_map_id" => {
            let s = raw.trim();
            if !keys::is_safe_slug(s) {
                return Err(format!("invalid map slug '{s}'"));
            }
            cfg.default_map_id = s.to_string();
        }
        "start_vote_require_all" => cfg.start_vote_require_all = parse_bool(raw)?,
        "chat_isolation" => cfg.chat_isolation = parse_bool(raw)?,
        "chat_op_bypass" => cfg.chat_op_bypass = parse_bool(raw)?,
        "ai_enabled" => cfg.ai_enabled = parse_bool(raw)?,
        "ai_default_team_size" => cfg.ai_default_team_size = parse_u32_range(raw, 1, 8)? as u8,
        "ai_fill_player_team" => cfg.ai_fill_player_team = parse_bool(raw)?,
        "ai_passive_pool_ratio" => cfg.ai_passive_pool_ratio = parse_f64_range(raw, 0.0, 1.0)?,
        "ai_stuck_suicide_ticks" => cfg.ai_stuck_suicide_ticks = parse_u32_range(raw, 0, 1200)?,
        "ai_mine_path_penalty" => cfg.ai_mine_path_penalty = parse_i32_range(raw, 20, 2000)?,
        "ai_defender_start_delay_ticks" => cfg.ai_defender_start_delay_ticks = parse_u64_range(raw, 0, 600)?,

        "server_owner_contact" => {
            let v = raw.trim();
            cfg.server_owner_contact = if matches!(v, "-" | "none" | "clear" | "\"\"") {
                String::new()
            } else {
                v.chars().filter(|c| !c.is_control()).take(128).collect()
            };
        }
        "server_social_url" => {
            let v = raw.trim();
            if matches!(v, "-" | "none" | "clear" | "\"\"") {
                cfg.server_social_url.clear();
            } else if is_safe_http_url(v) {
                cfg.server_social_url = v.to_string();
            } else {
                return Err("URL must start with https:// or http:// (or 'clear')".to_string());
            }
        }
        _ => return Err(format!("unknown rule '{key}'")),
    }
    Ok(get_rule_value(cfg, key).unwrap_or_default())
}

pub fn apply_rule_to_room(ov: &mut RoomRuleOverrides, key: &str, raw: &str) -> Result<String, String> {
    let spec = find_rule_spec(key).ok_or_else(|| format!("unknown rule '{key}'"))?;
    if !spec.room_overridable {
        return Err(format!("rule '{key}' is global-only"));
    }
    match key {
        "draw_timeout_minutes" => ov.draw_timeout_minutes = Some(parse_u32_range(raw, 0, 240)?),
        "auto_bed_break_enabled" => ov.auto_bed_break_enabled = Some(parse_bool(raw)?),
        "auto_bed_break_minutes" => ov.auto_bed_break_minutes = Some(parse_u32_range(raw, 1, 180)?),
        "countdown_seconds" => ov.countdown_seconds = Some(parse_u32_range(raw, 3, 60)?),
        "countdown_lock_seconds" => ov.countdown_lock_seconds = Some(parse_u32_range(raw, 0, 30)?),
        "ending_seconds" => ov.ending_seconds = Some(parse_u32_range(raw, 3, 30)?),
        "respawn_seconds" => ov.respawn_seconds = Some(parse_u32_range(raw, 1, 15)?),
        "always_noon" => ov.always_noon = Some(parse_bool(raw)?),
        "fireball_ignite" => ov.fireball_ignite = Some(parse_bool(raw)?),
        "fireball_cooldown_ticks" => ov.fireball_cooldown_ticks = Some(parse_u64_range(raw, 0, 200)?),
        "fireball_damage_mult" => ov.fireball_damage_mult = Some(parse_f32_range(raw, 0.0, 2.0)?),
        "fireball_damage_cap" => ov.fireball_damage_cap = Some(parse_f32_range(raw, 0.0, 40.0)?),
        "fireball_knockback_mult" => ov.fireball_knockback_mult = Some(parse_f32_range(raw, 0.0, 3.0)?),
        "rescue_cooldown_ticks" => ov.rescue_cooldown_ticks = Some(parse_u64_range(raw, 0, 2400)?),
        "return_scroll_enabled" => ov.return_scroll_enabled = Some(parse_bool(raw)?),
        "return_scroll_cooldown_ticks" => ov.return_scroll_cooldown_ticks = Some(parse_u64_range(raw, 0, 6000)?),
        "return_scroll_channel_ticks" => ov.return_scroll_channel_ticks = Some(parse_u32_range(raw, 20, 200)?),
        "explosive_friendly_fire" => ov.explosive_friendly_fire = Some(parse_bool(raw)?),
        "arrow_friendly_fire" => ov.arrow_friendly_fire = Some(parse_bool(raw)?),
        "melee_friendly_fire" => ov.melee_friendly_fire = Some(parse_bool(raw)?),
        "lava_bucket_allowed" => ov.lava_bucket_allowed = Some(parse_bool(raw)?),
        "water_bucket_allowed" => ov.water_bucket_allowed = Some(parse_bool(raw)?),
        "emerald_base_ticks" => ov.emerald_base_ticks = Some(parse_u32_range(raw, 40, 2400)?),
        "diamond_base_ticks" => ov.diamond_base_ticks = Some(parse_u32_range(raw, 60, 2400)?),
        "kill_xp_transfer_ratio" => ov.kill_xp_transfer_ratio = Some(parse_f64_range(raw, 0.0, 1.0)?),
        "kill_diamond_transfer" => ov.kill_diamond_transfer = Some(parse_bool(raw)?),
        "potions_enabled" => ov.potions_enabled = Some(parse_bool(raw)?),
        "potion_speed_cost" => ov.potion_speed_cost = Some(parse_u32_range(raw, 1, 512)?),
        "potion_speed_seconds" => ov.potion_speed_seconds = Some(parse_i32_range(raw, 5, 300)?),
        "potion_jump_cost" => ov.potion_jump_cost = Some(parse_u32_range(raw, 1, 512)?),
        "potion_jump_seconds" => ov.potion_jump_seconds = Some(parse_i32_range(raw, 5, 300)?),
        "potion_strength_cost" => ov.potion_strength_cost = Some(parse_u32_range(raw, 1, 512)?),
        "potion_strength_seconds" => ov.potion_strength_seconds = Some(parse_i32_range(raw, 5, 180)?),
        "traps_enabled" => ov.traps_enabled = Some(parse_bool(raw)?),
        "trap_blindness_seconds" => ov.trap_blindness_seconds = Some(parse_i32_range(raw, 1, 30)?),
        "trap_slowness_seconds" => ov.trap_slowness_seconds = Some(parse_i32_range(raw, 0, 30)?),
        "trap_cooldown_seconds" => ov.trap_cooldown_seconds = Some(parse_u32_range(raw, 0, 300)?),
        "trap_trigger_radius" => ov.trap_trigger_radius = Some(parse_i32_range(raw, 4, 24)?),
        "trap_max_queue" => ov.trap_max_queue = Some(parse_u32_range(raw, 1, 5)? as usize),
        "auto_rotate_map" => ov.auto_rotate_map = Some(parse_bool(raw)?),
        "start_vote_require_all" => ov.start_vote_require_all = Some(parse_bool(raw)?),
        "ai_passive_pool_ratio" => ov.ai_passive_pool_ratio = Some(parse_f64_range(raw, 0.0, 1.0)?),
        "ai_stuck_suicide_ticks" => ov.ai_stuck_suicide_ticks = Some(parse_u32_range(raw, 0, 1200)?),
        "ai_mine_path_penalty" => ov.ai_mine_path_penalty = Some(parse_i32_range(raw, 20, 2000)?),
        "ai_defender_start_delay_ticks" => ov.ai_defender_start_delay_ticks = Some(parse_u64_range(raw, 0, 600)?),
        _ => return Err(format!("unknown room rule '{key}'")),
    }
    let tmp = ov.resolve(&ServerConfig::default());
    Ok(get_rule_value(&tmp, key).unwrap_or_default())
}

pub fn reset_rule_global(cfg: &mut ServerConfig, key: Option<&str>) -> Result<(), String> {
    let def = ServerConfig::default();
    match key {
        None => {
            *cfg = def;
            Ok(())
        }
        Some(k) => {
            let val = get_rule_value(&def, k).ok_or_else(|| format!("unknown rule '{k}'"))?;
            if k == "server_owner_contact" || k == "server_social_url" {
                let _ = apply_rule_to_global(cfg, k, "clear")?;
            } else {
                let _ = apply_rule_to_global(cfg, k, &val)?;
            }
            Ok(())
        }
    }
}

pub fn rule_desc(spec: &RuleSpec, lang: Lang) -> &'static str {
    tr(lang, spec.desc_zh, spec.desc_en)
}

pub fn format_rule_category(cat: &str, lang: Lang) -> &'static str {
    match cat {
        "match" => tr(lang, "对局节奏", "Match Pacing"),
        "combat" => tr(lang, "战斗与道具", "Combat & Items"),
        "economy" => tr(lang, "经济倍率", "Economy"),
        "potion_trap" => tr(lang, "药水与陷阱", "Potions & Traps"),
        "room_ai" => tr(lang, "AI与多房间", "AI & Rooms"),
        "feedback" => tr(lang, "反馈与社区", "Feedback"),
        _ => tr(lang, "其他", "Other"),
    }
}

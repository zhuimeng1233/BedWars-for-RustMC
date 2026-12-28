//! Per-player Survival state snapshot/restore and BedWars stats persistence.
use crate::model::{
    END, ModState, NETHER, OVERWORLD, PlayerRecord, PlayerZone, SavedSurvivalState,
};
use mod_api::{
    BlockPos, ConfigEntryKind, ConfigFileError, ConfigPath, GameMode, GlobalPos, Identifier,
    ItemStack, LevelRef, PlayerRef, PlayerRespawnConfig, ServerHost,
};

fn player_file_path(uuid: u128) -> Option<ConfigPath> {
    ConfigPath::new(&format!("player_{uuid:032x}.json")).ok()
}

pub fn load_player_record(host: &dyn ServerHost, state: &mut ModState, uuid: u128, name: &str) {
    let record = if let Some(path) = player_file_path(uuid) {
        match host.world_data_files().read(&path) {
            Ok(bytes) => serde_json::from_slice::<PlayerRecord>(&bytes).unwrap_or_default(),
            Err(ConfigFileError::NotFound) => PlayerRecord::default(),
            Err(e) => {
                log::warn!("horizon_bedwars: failed reading player record {uuid:032x}: {e:?}");
                PlayerRecord::default()
            }
        }
    } else {
        PlayerRecord::default()
    };
    let mut record = record;
    record.name = name.to_string();
    state.player_records.insert(uuid, record);
}

pub fn save_player_record(host: &dyn ServerHost, state: &ModState, uuid: u128) {
    let Some(record) = state.player_records.get(&uuid) else {
        return;
    };
    let Some(path) = player_file_path(uuid) else {
        return;
    };
    match serde_json::to_vec_pretty(record) {
        Ok(bytes) => {
            if let Err(e) = host.world_data_files().write(&path, &bytes) {
                log::warn!("horizon_bedwars: failed writing player record {uuid:032x}: {e:?}");
            }
        }
        Err(e) => {
            log::warn!("horizon_bedwars: failed serializing player record {uuid:032x}: {e}");
        }
    }
}

pub fn game_mode_to_str(mode: GameMode) -> &'static str {
    match mode {
        GameMode::Survival => "survival",
        GameMode::Creative => "creative",
        GameMode::Adventure => "adventure",
        GameMode::Spectator => "spectator",
    }
}

pub fn str_to_game_mode(s: &str) -> GameMode {
    match s {
        "creative" => GameMode::Creative,
        "adventure" => GameMode::Adventure,
        "spectator" => GameMode::Spectator,
        _ => GameMode::Survival,
    }
}

pub fn is_survival_dimension(dim: &str) -> bool {
    matches!(dim, OVERWORLD | NETHER | END)
}

pub fn find_level(host: &dyn ServerHost, id: &str) -> Option<LevelRef> {
    host.levels()
        .list_levels()
        .into_iter()
        .find(|lvl| lvl.dimension().id(host).as_deref() == Some(id))
}

pub fn clear_player_completely(host: &mut dyn ServerHost, player: PlayerRef) {
    let _ = player.take_inventory(host);
    for slot in 0..27u32 {
        let _ = player.set_ender_chest_slot(host, slot, None);
    }
    let living = player.entity();
    let _ = living.clear_fire(host);
    let _ = living.reset_fall_distance(host);
    let _ = living.set_velocity(host, [0.0, 0.0, 0.0]);
    let _ = player.set_experience_levels(host, 0);
    let _ = player.set_experience_points(host, 0);
    if let Some(lv) = host.living(player.entity()) {
        let _ = lv.set_health(host, 20.0);
    }
    let _ = player.set_food_level(host, 20);
    let _ = player.set_saturation(host, 5.0);
    let _ = player.set_exhaustion(host, 0.0);
    let _ = player.set_selected_slot(host, 0);
    if let Some(lv) = host.living(player.entity()) {
        let _ = lv.remove_all_effects(host);
    }
}

/// Captures the player's entire Survival state (inventory, armor, offhand, ender chest, stats, position)
/// and clears their runtime inventory so Lobby/BedWars items never mix with Survival.
pub fn snapshot_and_clear_survival(
    host: &mut dyn ServerHost,
    state: &mut ModState,
    player: PlayerRef,
) {
    let uuid = player.uuid();
    let name = player.name(host).unwrap_or_else(|| format!("{uuid:032x}"));
    let dim = player
        .dimension(host)
        .map(|d| d.to_string())
        .unwrap_or_else(|| OVERWORLD.to_string());

    // Safety guard: never overwrite Survival snapshot from a non-survival dimension.
    if !is_survival_dimension(&dim) {
        clear_player_completely(host, player);
        return;
    }

    let pos = player.entity().position(host).unwrap_or([0.5, 80.0, 0.5]);
    let rot = player.entity().rotation(host).unwrap_or([0.0, 0.0]);
    let gm = player.game_mode(host).unwrap_or(GameMode::Survival);
    let health = host
        .living(player.entity())
        .and_then(|lv| lv.health(host))
        .unwrap_or(20.0);
    let food = player.food(host);
    let exp = player.experience(host);
    let selected = player.selected_slot(host).unwrap_or(0);

    // Read & clear ender chest (0..27).
    let mut ender_chest_snbt = Vec::new();
    if let Some(slots) = player.ender_chest(host) {
        for (slot, stack) in slots {
            if let Some(snbt) = host.item_to_snbt(&stack) {
                ender_chest_snbt.push((slot, snbt));
            }
        }
    }
    for slot in 0..27u32 {
        let _ = player.set_ender_chest_slot(host, slot, None);
    }

    // Atomically take all 43 inventory slots (0..35 main, 36..39 armor, 40 offhand, 41 body, 42 saddle).
    let mut inventory_snbt = Vec::new();
    if let Ok(slots) = player.take_inventory(host) {
        for (slot, stack) in slots {
            if let Some(snbt) = host.item_to_snbt(&stack) {
                inventory_snbt.push((slot, snbt));
            } else {
                log::warn!(
                    "horizon_bedwars: could not serialize survival slot {slot} for {name} (item={})",
                    stack.item().id(host)
                );
            }
        }
    }

    let (respawn_dimension, respawn_pos, respawn_yaw, respawn_forced) =
        match player.respawn_config(host).flatten() {
            Some(cfg) => {
                let bp = cfg.position.pos();
                (
                    Some(cfg.position.dimension().to_string()),
                    Some([bp.x, bp.y, bp.z]),
                    cfg.yaw,
                    cfg.forced,
                )
            }
            None => (None, None, 0.0, false),
        };

    let saved = SavedSurvivalState {
        dimension: dim,
        position: pos,
        rotation: rot,
        game_mode: game_mode_to_str(gm).to_string(),
        health,
        food_level: food.as_ref().map(|f| f.level).unwrap_or(20),
        saturation: food.as_ref().map(|f| f.saturation).unwrap_or(5.0),
        exhaustion: food.as_ref().map(|f| f.exhaustion).unwrap_or(0.0),
        exp_level: exp.as_ref().map(|e| e.level).unwrap_or(0),
        exp_points: exp.as_ref().map(|e| e.total).unwrap_or(0),
        selected_slot: selected,
        inventory_snbt,
        ender_chest_snbt,
        respawn_dimension,
        respawn_pos,
        respawn_yaw,
        respawn_forced,
    };

    let rec = state.player_records.entry(uuid).or_insert_with(|| PlayerRecord {
        name: name.clone(),
        ..Default::default()
    });
    rec.name = name;
    rec.survival = Some(saved);
    save_player_record(host, state, uuid);

    // Clean effects & vitals after snapshotting.
    if let Some(lv) = host.living(player.entity()) {
        let _ = lv.remove_all_effects(host);
    }
    let _ = player.entity().clear_fire(host);
    let _ = player.entity().reset_fall_distance(host);
    if let Some(lv) = host.living(player.entity()) {
        let _ = lv.set_health(host, 20.0);
    }
    let _ = player.set_food_level(host, 20);
    let _ = player.set_saturation(host, 5.0);
    let _ = player.set_exhaustion(host, 0.0);
    let _ = player.set_experience_levels(host, 0);
    let _ = player.set_experience_points(host, 0);
}

/// Restores a player back into Survival mode and their saved Survival state (or Overworld spawn if first time).
pub fn restore_survival(host: &mut dyn ServerHost, state: &mut ModState, player: PlayerRef) {
    let uuid = player.uuid();
    let saved_opt = state
        .player_records
        .get(&uuid)
        .and_then(|r| r.survival.clone());

    clear_player_completely(host, player);
    let _ = player.set_sidebar(host, None);

    match saved_opt {
        Some(saved) => {
            let target_dim = if is_survival_dimension(&saved.dimension) {
                saved.dimension.as_str()
            } else {
                OVERWORLD
            };
            let _ = player
                .entity()
                .teleport_to_level(host, target_dim, saved.position, Some(saved.rotation));
            let _ = player.set_game_mode(host, str_to_game_mode(&saved.game_mode));

            for (slot, snbt) in &saved.inventory_snbt {
                if let Some(stack) = host.item_from_snbt(snbt) {
                    let _ = player.set_inventory_slot(host, *slot, Some(stack));
                }
            }
            for (slot, snbt) in &saved.ender_chest_snbt {
                if let Some(stack) = host.item_from_snbt(snbt) {
                    let _ = player.set_ender_chest_slot(host, *slot, Some(stack));
                }
            }
            let _ = player.set_selected_slot(host, saved.selected_slot);
            if let Some(lv) = host.living(player.entity()) {
                let _ = lv.set_health(host, saved.health.clamp(1.0, 20.0));
            }
            let _ = player.set_food_level(host, saved.food_level.clamp(0, 20));
            let _ = player.set_saturation(host, saved.saturation.clamp(0.0, 20.0));
            let _ = player.set_exhaustion(host, saved.exhaustion.max(0.0));
            let _ = player.set_experience_levels(host, saved.exp_level.max(0));
            let _ = player.set_experience_points(host, saved.exp_points.max(0));

            if let (Some(rdim), Some(rpos)) = (&saved.respawn_dimension, saved.respawn_pos) {
                if let Ok(ident) = Identifier::parse(rdim) {
                    let cfg = PlayerRespawnConfig {
                        position: GlobalPos::new(
                            ident,
                            BlockPos {
                                x: rpos[0],
                                y: rpos[1],
                                z: rpos[2],
                            },
                        ),
                        yaw: saved.respawn_yaw,
                        forced: saved.respawn_forced,
                    };
                    let _ = player.set_respawn_config(host, Some(cfg));
                }
            }
        }
        None => {
            // First time entering Survival: place cleanly at Overworld spawn.
            let spawn = find_level(host, OVERWORLD)
                .and_then(|l| l.respawn_data(host))
                .map(|r| {
                    (
                        [r.pos[0] as f64 + 0.5, r.pos[1] as f64 + 1.0, r.pos[2] as f64 + 0.5],
                        [r.yaw, r.pitch],
                    )
                })
                .unwrap_or(([0.5, 80.0, 0.5], [0.0, 0.0]));
            let _ = player
                .entity()
                .teleport_to_level(host, OVERWORLD, spawn.0, Some(spawn.1));
            let _ = player.set_game_mode(host, GameMode::Survival);
            if let Some(lv) = host.living(player.entity()) {
                let _ = lv.set_health(host, 20.0);
            }
            let _ = player.set_food_level(host, 20);
        }
    }

    state.zones.insert(uuid, PlayerZone::Survival);
    if let Some(rec) = state.player_records.get_mut(&uuid) {
        rec.last_zone = Some(PlayerZone::Survival);
    }
    save_player_record(host, state, uuid);
}

/// Scans all `player_*.json` records inside the mod's world data root (including offline players)
/// so the Lobby Showcase leaderboards always stay complete across restarts.
pub fn load_all_player_records(host: &dyn ServerHost, state: &ModState) -> Vec<PlayerRecord> {
    let mut by_name: std::collections::HashMap<String, PlayerRecord> = std::collections::HashMap::new();
    let root = ConfigPath::root();
    let mut after: Option<String> = None;
    loop {
        let Ok(entries) = host.world_data_files().list(&root, after.as_deref(), 256) else {
            break;
        };
        if entries.is_empty() {
            break;
        }
        for entry in &entries {
            if entry.stat.kind != ConfigEntryKind::File {
                continue;
            }
            if !entry.name.starts_with("player_") || !entry.name.ends_with(".json") {
                continue;
            }
            if let Ok(path) = ConfigPath::new(&entry.name) {
                if let Ok(bytes) = host.world_data_files().read(&path) {
                    if let Ok(rec) = serde_json::from_slice::<PlayerRecord>(&bytes) {
                        if !rec.name.is_empty() {
                            by_name.insert(rec.name.clone(), rec);
                        }
                    }
                }
            }
        }
        after = entries.last().map(|e| e.name.clone());
        if entries.len() < 256 {
            break;
        }
    }
    // Overlay fresh in-memory records for currently online players.
    for rec in state.player_records.values() {
        if !rec.name.is_empty() {
            by_name.insert(rec.name.clone(), rec.clone());
        }
    }
    by_name.into_values().collect()
}

pub fn set_player_slot(
    host: &mut dyn ServerHost,
    player: PlayerRef,
    slot: u32,
    stack: Option<ItemStack>,
) {
    let _ = player.set_inventory_slot(host, slot, stack);
}

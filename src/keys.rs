//! Cached registry keys (`BlockKey`, `ItemKey`, `EffectKey`) and `Text` formatting helpers.
use mod_api::{
    ActiveEffect, BlockKey, BlockState, EffectKey, ItemKey, ItemStack, Registrar, ServerHost, Text,
    text::TextStyle,
};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};

/// All vanilla block/item/effect keys registered once during `Hooks::register`.
#[derive(Clone, Default)]
pub struct Keys {
    pub blocks: HashMap<&'static str, BlockKey>,
    pub items: HashMap<&'static str, ItemKey>,
    pub effects: HashMap<&'static str, EffectKey>,
}

static KEYS: OnceLock<Mutex<Keys>> = OnceLock::new();

pub const BLOCK_NAMES: &[&str] = &[
    "minecraft:air",
    "minecraft:stone",
    "minecraft:smooth_stone",
    "minecraft:smooth_stone_slab",
    "minecraft:stone_bricks",
    "minecraft:mossy_stone_bricks",
    "minecraft:quartz_block",
    "minecraft:chiseled_quartz_block",
    "minecraft:quartz_pillar",
    "minecraft:sea_lantern",
    "minecraft:glowstone",
    "minecraft:lantern",
    "minecraft:glass",
    "minecraft:light_blue_stained_glass",
    "minecraft:red_stained_glass",
    "minecraft:blue_stained_glass",
    "minecraft:lime_stained_glass",
    "minecraft:yellow_stained_glass",
    "minecraft:white_stained_glass",
    "minecraft:black_stained_glass",
    "minecraft:grass_block",
    "minecraft:moss_block",
    "minecraft:oak_planks",
    "minecraft:oak_log",
    "minecraft:oak_fence",
    "minecraft:white_wool",
    "minecraft:red_wool",
    "minecraft:blue_wool",
    "minecraft:green_wool",
    "minecraft:lime_wool",
    "minecraft:yellow_wool",
    "minecraft:red_terracotta",
    "minecraft:blue_terracotta",
    "minecraft:green_terracotta",
    "minecraft:lime_terracotta",
    "minecraft:yellow_terracotta",
    "minecraft:white_terracotta",
    "minecraft:gray_terracotta",
    "minecraft:red_concrete",
    "minecraft:blue_concrete",
    "minecraft:green_concrete",
    "minecraft:lime_concrete",
    "minecraft:yellow_concrete",
    "minecraft:light_blue_concrete",
    "minecraft:emerald_block",
    "minecraft:diamond_block",
    "minecraft:gold_block",
    "minecraft:iron_block",
    "minecraft:end_stone",
    "minecraft:sandstone",
    "minecraft:obsidian",
    "minecraft:chest",
    "minecraft:ender_chest",
    "minecraft:crafting_table",
    "minecraft:red_bed",
    "minecraft:blue_bed",
    "minecraft:green_bed",
    "minecraft:lime_bed",
    "minecraft:yellow_bed",
    "minecraft:ladder",
    "minecraft:tnt",
    "minecraft:slime_block",
    "minecraft:beacon",
    "minecraft:spruce_planks",
    "minecraft:dark_oak_fence",
];

pub const ITEM_NAMES: &[&str] = &[
    // Hub items
    "minecraft:compass",
    "minecraft:grass_block",
    "minecraft:red_bed",
    "minecraft:blue_bed",
    "minecraft:green_bed",
    "minecraft:lime_bed",
    "minecraft:yellow_bed",
    "minecraft:barrier",
    "minecraft:nether_star",
    "minecraft:emerald",
    "minecraft:diamond",
    "minecraft:gold_ingot",
    "minecraft:iron_ingot",
    "minecraft:paper",
    "minecraft:book",
    "minecraft:clock",
    "minecraft:gray_stained_glass_pane",
    "minecraft:black_stained_glass_pane",
    "minecraft:red_stained_glass_pane",
    "minecraft:blue_stained_glass_pane",
    "minecraft:lime_stained_glass_pane",
    "minecraft:yellow_stained_glass_pane",
    // Blocks
    "minecraft:white_wool",
    "minecraft:red_wool",
    "minecraft:blue_wool",
    "minecraft:green_wool",
    "minecraft:lime_wool",
    "minecraft:yellow_wool",
    "minecraft:red_terracotta",
    "minecraft:blue_terracotta",
    "minecraft:green_terracotta",
    "minecraft:lime_terracotta",
    "minecraft:yellow_terracotta",
    "minecraft:white_terracotta",
    "minecraft:glass",
    "minecraft:end_stone",
    "minecraft:oak_planks",
    "minecraft:ladder",
    "minecraft:obsidian",
    // Weapons
    "minecraft:wooden_sword",
    "minecraft:stone_sword",
    "minecraft:iron_sword",
    "minecraft:diamond_sword",
    "minecraft:netherite_sword",
    "minecraft:stick",
    // Armor
    "minecraft:leather_helmet",
    "minecraft:leather_chestplate",
    "minecraft:leather_leggings",
    "minecraft:leather_boots",
    "minecraft:chainmail_leggings",
    "minecraft:chainmail_boots",
    "minecraft:iron_leggings",
    "minecraft:iron_boots",
    "minecraft:diamond_leggings",
    "minecraft:diamond_boots",
    "minecraft:netherite_leggings",
    "minecraft:netherite_boots",
    "minecraft:diamond_chestplate",
    "minecraft:netherite_chestplate",
    // Tools
    "minecraft:shears",
    "minecraft:wooden_pickaxe",
    "minecraft:stone_pickaxe",
    "minecraft:iron_pickaxe",
    "minecraft:diamond_pickaxe",
    "minecraft:wooden_axe",
    "minecraft:stone_axe",
    "minecraft:iron_axe",
    "minecraft:diamond_axe",
    // Ranged
    "minecraft:bow",
    "minecraft:arrow",
    // Utility
    "minecraft:golden_apple",
    "minecraft:fire_charge",
    "minecraft:tnt",
    "minecraft:ender_pearl",
    "minecraft:water_bucket",
    "minecraft:egg",
    "minecraft:blaze_rod",
    "minecraft:sugar",
    "minecraft:rabbit_foot",
    "minecraft:feather",
    // Upgrades icons
    "minecraft:anvil",
    "minecraft:enchanted_book",
    "minecraft:furnace",
    "minecraft:beacon",
    "minecraft:golden_pickaxe",
    "minecraft:iron_chestplate",
    "minecraft:experience_bottle",
    "minecraft:red_dye",
    "minecraft:blue_dye",
    "minecraft:lime_dye",
    "minecraft:yellow_dye",
    "minecraft:gray_dye",
];

pub const EFFECT_NAMES: &[&str] = &[
    "minecraft:haste",
    "minecraft:regeneration",
    "minecraft:speed",
    "minecraft:jump_boost",
    "minecraft:resistance",
];

pub fn register_all(registrar: &mut dyn Registrar) {
    let mut keys = Keys::default();
    for &name in BLOCK_NAMES {
        keys.blocks.insert(name, registrar.block_key(name));
    }
    for &name in ITEM_NAMES {
        keys.items.insert(name, registrar.item_key(name));
    }
    for &name in EFFECT_NAMES {
        keys.effects.insert(name, registrar.effect_key(name));
    }
    if let Some(slot) = KEYS.get() {
        *slot.lock().unwrap_or_else(PoisonError::into_inner) = keys;
    } else {
        let _ = KEYS.set(Mutex::new(keys));
    }
}

pub fn block_key(name: &str) -> Option<BlockKey> {
    KEYS.get()?.lock().unwrap_or_else(PoisonError::into_inner).blocks.get(name).copied()
}

pub fn item_key(name: &str) -> Option<ItemKey> {
    KEYS.get()?.lock().unwrap_or_else(PoisonError::into_inner).items.get(name).copied()
}

pub fn effect_key(name: &str) -> Option<EffectKey> {
    KEYS.get()?.lock().unwrap_or_else(PoisonError::into_inner).effects.get(name).copied()
}

pub fn block_state(host: &dyn ServerHost, name: &str) -> Option<BlockState> {
    let key = block_key(name)?;
    host.block_state_default(key)
}

pub fn make_item(_host: &dyn ServerHost, id: &str, count: u32) -> Option<ItemStack> {
    let key = item_key(id)?;
    ItemStack::new(key, count)
}

pub fn team_dyed_rgb(team: crate::model::TeamColor) -> i32 {
    match team {
        crate::model::TeamColor::Red => 0xD93838,
        crate::model::TeamColor::Blue => 0x3A6EE8,
        crate::model::TeamColor::Green => 0x4BBF3E,
        crate::model::TeamColor::Yellow => 0xE8C82E,
    }
}

/// Builds an unbreakable BedWars weapon/armor/tool stack using Minecraft 26.4.1 SNBT data components,
/// optionally dyed (`minecraft:dyed_color`) and enchanted (`minecraft:enchantments`).
/// Falls back cleanly to a plain item if SNBT parsing rejects anything, logging a warning.
pub fn make_equipment(
    host: &dyn ServerHost,
    id: &str,
    dyed_rgb: Option<i32>,
    enchants: &[(&str, u8)],
) -> Option<ItemStack> {
    let mut comps: Vec<String> = vec!["\"minecraft:unbreakable\":{}".to_string()];
    if let Some(rgb) = dyed_rgb {
        comps.push(format!("\"minecraft:dyed_color\":{rgb}"));
    }
    let active_enchants: Vec<String> = enchants
        .iter()
        .filter(|(_, lvl)| *lvl > 0)
        .map(|(eid, lvl)| format!("\"{eid}\":{lvl}"))
        .collect();
    if !active_enchants.is_empty() {
        comps.push(format!("\"minecraft:enchantments\":{{{}}}", active_enchants.join(",")));
    }
    let snbt = format!("{{id:\"{id}\",count:1,components:{{{}}}}}", comps.join(","));
    if let Some(stack) = host.item_from_snbt(&snbt) {
        return Some(stack);
    }
    log::warn!("horizon_bedwars: item_from_snbt failed for {snbt}, falling back to plain {id}");
    make_item(host, id, 1)
}

pub fn make_display_item(
    host: &dyn ServerHost,
    id: &str,
    count: u32,
    name: Text,
    lore: &[Text],
) -> Option<ItemStack> {
    let mut stack = make_item(host, id, count)?;
    let _ = stack.set_display(host, Some(&name), lore);
    Some(stack)
}

pub fn make_effect(id: &str, duration: i32, amplifier: i32, visible: bool) -> Option<ActiveEffect> {
    let key = effect_key(id)?;
    Some(ActiveEffect::new(key, duration, amplifier, false, visible, true))
}

pub fn styled(text: impl Into<String>, color: &str, bold: bool) -> Text {
    let mut style = TextStyle::default();
    style.color = Some(color.to_string());
    if bold {
        style.bold = Some(true);
    }
    style.italic = Some(false);
    Text::literal(text).with_style(style)
}

pub fn colored(text: impl Into<String>, color: &str) -> Text {
    styled(text, color, false)
}

pub fn bold(text: impl Into<String>, color: &str) -> Text {
    styled(text, color, true)
}

pub fn plain(text: impl Into<String>) -> Text {
    let mut style = TextStyle::default();
    style.italic = Some(false);
    Text::literal(text).with_style(style)
}

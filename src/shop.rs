//! Chest GUI menus: Hub selector (+ Bug Report button), Map selector, Multi-Room selector,
//! Team selector, XP Item Shop (+ dedicated Potions tab, no invisibility), and Team Upgrades (+ Blindness Trap).
use crate::config::ServerConfig;
use crate::game::{give_armor_set, make_sword_for_team, refresh_team_gear};
use crate::i18n::{Lang, phase_label, resolve_lang, team_name, tr};
use crate::keys;
use crate::model::{
    DEFAULT_ROOM_ID, GamePhase, HubState, MenuKind, OpenMenu, PlayerZone, ShopTab, TrapKind,
};
use mod_api::{ItemStack, MenuReplace, PlayerRef, ServerHost, SoundSource, Text};

fn player_xp(host: &dyn ServerHost, player: PlayerRef) -> i32 {
    player.experience(host).map(|e| e.level).unwrap_or(0).max(0)
}

fn consume_xp(host: &mut dyn ServerHost, player: PlayerRef, amount: u32) -> bool {
    let cur = player_xp(host, player);
    if cur < amount as i32 {
        return false;
    }
    player.set_experience_levels(host, cur - amount as i32)
}

fn refund_xp(host: &mut dyn ServerHost, player: PlayerRef, amount: u32) {
    if amount > 0 {
        let cur = player_xp(host, player);
        let _ = player.set_experience_levels(host, cur.saturating_add(amount as i32));
    }
}

fn count_item(host: &dyn ServerHost, player: PlayerRef, item_id: &str) -> u32 {
    let Some(slots) = player.inventory_slots(host) else { return 0 };
    let mut total = 0u32;
    for (_, stack) in slots {
        if stack.item().id(host) == item_id {
            total = total.saturating_add(stack.count());
        }
    }
    total
}

fn consume_item(host: &mut dyn ServerHost, player: PlayerRef, item_id: &str, amount: u32) -> bool {
    if count_item(host, player, item_id) < amount {
        return false;
    }
    let Some(slots) = player.inventory_slots(host) else { return false };
    let mut remain = amount;
    let mut backups: Vec<(u32, ItemStack)> = Vec::new();
    for (slot, mut stack) in slots {
        if remain == 0 { break; }
        if stack.item().id(host) != item_id { continue; }
        let orig = stack.clone();
        let c = stack.count();
        let ok = if c <= remain {
            remain -= c;
            player.set_inventory_slot(host, slot, None).is_ok()
        } else {
            let _ = stack.set_count(c - remain);
            remain = 0;
            player.set_inventory_slot(host, slot, Some(stack)).is_ok()
        };
        if !ok {
            for (bs, bst) in backups { let _ = player.set_inventory_slot(host, bs, Some(bst)); }
            return false;
        }
        backups.push((slot, orig));
    }
    if remain > 0 {
        for (bs, bst) in backups { let _ = player.set_inventory_slot(host, bs, Some(bst)); }
        return false;
    }
    true
}

fn has_inventory_space_for(
    host: &dyn ServerHost,
    player: PlayerRef,
    item_id: &str,
    count: u32,
    custom_tag: Option<&str>,
) -> bool {
    let Some(slots) = player.inventory_slots(host) else { return false };
    let mut occupied = std::collections::HashSet::new();
    let max_stack = if matches!(
        item_id,
        "minecraft:wooden_sword"
            | "minecraft:stone_sword"
            | "minecraft:iron_sword"
            | "minecraft:diamond_sword"
            | "minecraft:netherite_sword"
            | "minecraft:wooden_pickaxe"
            | "minecraft:stone_pickaxe"
            | "minecraft:iron_pickaxe"
            | "minecraft:diamond_pickaxe"
            | "minecraft:netherite_pickaxe"
            | "minecraft:wooden_axe"
            | "minecraft:stone_axe"
            | "minecraft:iron_axe"
            | "minecraft:diamond_axe"
            | "minecraft:netherite_axe"
            | "minecraft:shears"
            | "minecraft:bow"
            | "minecraft:water_bucket"
            | "minecraft:stick"
            | "minecraft:blaze_rod"
            | "minecraft:potion"
    ) {
        1u32
    } else if matches!(item_id, "minecraft:egg" | "minecraft:ender_pearl") {
        16u32
    } else {
        64u32
    };
    let mut avail_merge = 0u32;
    for (slot, stack) in slots {
        if slot < 36 {
            occupied.insert(slot);
            if max_stack > 1 && stack.item().id(host) == item_id {
                let compatible = match custom_tag {
                    None => stack.components().is_none(),
                    Some(tag) => keys::has_custom_tag(host, &stack, tag),
                };
                if compatible {
                    avail_merge = avail_merge.saturating_add(max_stack.saturating_sub(stack.count()));
                }
            }
        }
    }
    occupied.len() < 36 || avail_merge >= count
}

fn give_or_notify(host: &mut dyn ServerHost, player: PlayerRef, stack: ItemStack, lang: Lang) -> bool {
    match player.give_stack(host, stack) {
        Ok(()) => true,
        Err(e) => {
            log::warn!("horizon_bedwars: give_stack failed: {e:?}");
            let _ = player.tell(host, keys::colored(tr(lang, "背包已满，无法发放物品！", "Inventory full!"), "red"));
            false
        }
    }
}

fn play_buy_ok(host: &mut dyn ServerHost, player: PlayerRef) {
    let _ = player.play_sound(host, "minecraft:entity.experience_orb.pickup", SoundSource::Players, 0.8, 1.3);
}

fn play_buy_fail(host: &mut dyn ServerHost, player: PlayerRef) {
    let _ = player.play_sound(host, "minecraft:block.note_block.bass", SoundSource::Players, 0.8, 0.7);
}

fn fill_bg(host: &dyn ServerHost, items: &mut [Option<ItemStack>]) {
    let pane = keys::make_display_item(host, "minecraft:gray_stained_glass_pane", 1, keys::plain(" "), &[]);
    for slot in items.iter_mut() {
        if slot.is_none() { *slot = pane.clone(); }
    }
}

#[derive(Clone, Copy)]
enum PotionKind {
    Speed,
    Jump,
    Strength,
}

#[derive(Clone, Copy)]
struct ShopEntry {
    slot: usize,
    icon: &'static str,
    count: u32,
    title_zh: &'static str,
    title_en: &'static str,
    base_cost_xp: u32,
    action: ShopAction,
}

#[derive(Clone, Copy)]
enum ShopAction {
    TeamWool,
    TeamTerracotta,
    Give(&'static str),
    KnockbackStick,
    BridgeEgg,
    RescuePlatform,
    ReturnScroll,
    Sword(&'static str),
    Tool(&'static str),
    Armor(u8),
    Shears,
    Potion(PotionKind),
}

fn entry_cost(entry: ShopEntry, cfg: &ServerConfig) -> u32 {
    match entry.action {
        ShopAction::Potion(PotionKind::Speed) => cfg.potion_speed_cost,
        ShopAction::Potion(PotionKind::Jump) => cfg.potion_jump_cost,
        ShopAction::Potion(PotionKind::Strength) => cfg.potion_strength_cost,
        _ => entry.base_cost_xp,
    }
}

fn shop_entries(tab: ShopTab) -> &'static [ShopEntry] {
    match tab {
        ShopTab::Blocks => &[
            ShopEntry { slot: 19, icon: "minecraft:white_wool", count: 16, title_zh: "队伍羊毛 x16", title_en: "Team Wool x16", base_cost_xp: 4, action: ShopAction::TeamWool },
            ShopEntry { slot: 20, icon: "minecraft:white_terracotta", count: 16, title_zh: "队伍陶瓦 x16", title_en: "Team Terracotta x16", base_cost_xp: 12, action: ShopAction::TeamTerracotta },
            ShopEntry { slot: 21, icon: "minecraft:glass", count: 4, title_zh: "防爆玻璃 x4", title_en: "Blast Glass x4", base_cost_xp: 12, action: ShopAction::Give("minecraft:glass") },
            ShopEntry { slot: 22, icon: "minecraft:end_stone", count: 12, title_zh: "末地石 x12", title_en: "End Stone x12", base_cost_xp: 24, action: ShopAction::Give("minecraft:end_stone") },
            ShopEntry { slot: 23, icon: "minecraft:oak_planks", count: 16, title_zh: "橡木板 x16", title_en: "Oak Planks x16", base_cost_xp: 16, action: ShopAction::Give("minecraft:oak_planks") },
            ShopEntry { slot: 24, icon: "minecraft:ladder", count: 8, title_zh: "梯子 x8", title_en: "Ladder x8", base_cost_xp: 4, action: ShopAction::Give("minecraft:ladder") },
            ShopEntry { slot: 25, icon: "minecraft:obsidian", count: 4, title_zh: "黑曜石 x4", title_en: "Obsidian x4", base_cost_xp: 64, action: ShopAction::Give("minecraft:obsidian") },
        ],
        ShopTab::Melee => &[
            ShopEntry { slot: 19, icon: "minecraft:stone_sword", count: 1, title_zh: "石剑（额外发放）", title_en: "Stone Sword (extra)", base_cost_xp: 10, action: ShopAction::Sword("minecraft:stone_sword") },
            ShopEntry { slot: 20, icon: "minecraft:iron_sword", count: 1, title_zh: "铁剑（额外发放）", title_en: "Iron Sword (extra)", base_cost_xp: 28, action: ShopAction::Sword("minecraft:iron_sword") },
            ShopEntry { slot: 21, icon: "minecraft:diamond_sword", count: 1, title_zh: "钻石剑（额外发放）", title_en: "Diamond Sword (extra)", base_cost_xp: 64, action: ShopAction::Sword("minecraft:diamond_sword") },
            ShopEntry { slot: 22, icon: "minecraft:netherite_sword", count: 1, title_zh: "下界合金剑（额外发放）", title_en: "Netherite Sword (extra)", base_cost_xp: 96, action: ShopAction::Sword("minecraft:netherite_sword") },
            ShopEntry { slot: 24, icon: "minecraft:stick", count: 1, title_zh: "击退棒 (击退 I)", title_en: "Knockback Stick (KB I)", base_cost_xp: 20, action: ShopAction::KnockbackStick },
        ],
        ShopTab::Armor => &[
            ShopEntry { slot: 19, icon: "minecraft:chainmail_boots", count: 1, title_zh: "永久锁链护甲", title_en: "Permanent Chainmail", base_cost_xp: 40, action: ShopAction::Armor(1) },
            ShopEntry { slot: 21, icon: "minecraft:iron_boots", count: 1, title_zh: "永久铁护甲", title_en: "Permanent Iron Armor", base_cost_xp: 48, action: ShopAction::Armor(2) },
            ShopEntry { slot: 23, icon: "minecraft:diamond_boots", count: 1, title_zh: "永久钻石护甲", title_en: "Permanent Diamond Armor", base_cost_xp: 96, action: ShopAction::Armor(3) },
            ShopEntry { slot: 25, icon: "minecraft:netherite_boots", count: 1, title_zh: "永久下界合金护甲", title_en: "Permanent Netherite", base_cost_xp: 128, action: ShopAction::Armor(4) },
        ],
        ShopTab::Tools => &[
            ShopEntry { slot: 19, icon: "minecraft:wooden_pickaxe", count: 1, title_zh: "木镐 (死亡掉落)", title_en: "Wood Pickaxe (drop)", base_cost_xp: 10, action: ShopAction::Tool("minecraft:wooden_pickaxe") },
            ShopEntry { slot: 20, icon: "minecraft:stone_pickaxe", count: 1, title_zh: "石镐 (死亡掉落)", title_en: "Stone Pickaxe (drop)", base_cost_xp: 16, action: ShopAction::Tool("minecraft:stone_pickaxe") },
            ShopEntry { slot: 21, icon: "minecraft:iron_pickaxe", count: 1, title_zh: "铁镐 (死亡掉落)", title_en: "Iron Pickaxe (drop)", base_cost_xp: 24, action: ShopAction::Tool("minecraft:iron_pickaxe") },
            ShopEntry { slot: 22, icon: "minecraft:diamond_pickaxe", count: 1, title_zh: "钻石镐 (死亡掉落)", title_en: "Diamond Pickaxe (drop)", base_cost_xp: 48, action: ShopAction::Tool("minecraft:diamond_pickaxe") },
            ShopEntry { slot: 23, icon: "minecraft:netherite_pickaxe", count: 1, title_zh: "下界合金镐 (死亡掉落)", title_en: "Netherite Pickaxe (drop)", base_cost_xp: 72, action: ShopAction::Tool("minecraft:netherite_pickaxe") },
            ShopEntry { slot: 25, icon: "minecraft:shears", count: 1, title_zh: "永久剪刀", title_en: "Permanent Shears", base_cost_xp: 20, action: ShopAction::Shears },
            ShopEntry { slot: 28, icon: "minecraft:wooden_axe", count: 1, title_zh: "木斧 (死亡掉落)", title_en: "Wood Axe (drop)", base_cost_xp: 10, action: ShopAction::Tool("minecraft:wooden_axe") },
            ShopEntry { slot: 29, icon: "minecraft:stone_axe", count: 1, title_zh: "石斧 (死亡掉落)", title_en: "Stone Axe (drop)", base_cost_xp: 16, action: ShopAction::Tool("minecraft:stone_axe") },
            ShopEntry { slot: 30, icon: "minecraft:iron_axe", count: 1, title_zh: "铁斧 (死亡掉落)", title_en: "Iron Axe (drop)", base_cost_xp: 24, action: ShopAction::Tool("minecraft:iron_axe") },
            ShopEntry { slot: 31, icon: "minecraft:diamond_axe", count: 1, title_zh: "钻石斧 (死亡掉落)", title_en: "Diamond Axe (drop)", base_cost_xp: 48, action: ShopAction::Tool("minecraft:diamond_axe") },
            ShopEntry { slot: 32, icon: "minecraft:netherite_axe", count: 1, title_zh: "下界合金斧 (死亡掉落)", title_en: "Netherite Axe (drop)", base_cost_xp: 72, action: ShopAction::Tool("minecraft:netherite_axe") },
        ],
        ShopTab::Ranged => &[
            ShopEntry { slot: 21, icon: "minecraft:bow", count: 1, title_zh: "弓", title_en: "Bow", base_cost_xp: 48, action: ShopAction::Give("minecraft:bow") },
            ShopEntry { slot: 23, icon: "minecraft:arrow", count: 8, title_zh: "箭 x8", title_en: "Arrows x8", base_cost_xp: 8, action: ShopAction::Give("minecraft:arrow") },
        ],
        ShopTab::Utility => &[
            ShopEntry { slot: 19, icon: "minecraft:golden_apple", count: 1, title_zh: "金苹果", title_en: "Golden Apple", base_cost_xp: 12, action: ShopAction::Give("minecraft:golden_apple") },
            ShopEntry { slot: 20, icon: "minecraft:fire_charge", count: 1, title_zh: "烈焰弹 [右键发射]", title_en: "Fireball [RC]", base_cost_xp: 40, action: ShopAction::Give("minecraft:fire_charge") },
            ShopEntry { slot: 21, icon: "minecraft:tnt", count: 1, title_zh: "TNT [放置自动点燃]", title_en: "TNT [Auto-ignite]", base_cost_xp: 16, action: ShopAction::Give("minecraft:tnt") },
            ShopEntry { slot: 22, icon: "minecraft:ender_pearl", count: 1, title_zh: "末影珍珠", title_en: "Ender Pearl", base_cost_xp: 64, action: ShopAction::Give("minecraft:ender_pearl") },
            ShopEntry { slot: 23, icon: "minecraft:water_bucket", count: 1, title_zh: "水桶", title_en: "Water Bucket", base_cost_xp: 12, action: ShopAction::Give("minecraft:water_bucket") },
            ShopEntry { slot: 24, icon: "minecraft:egg", count: 1, title_zh: "搭桥蛋 [右键自动铺桥]", title_en: "Bridge Egg [RC]", base_cost_xp: 32, action: ShopAction::BridgeEgg },
            ShopEntry { slot: 25, icon: "minecraft:blaze_rod", count: 1, title_zh: "自救平台 [右键生成]", title_en: "Rescue Platform [RC]", base_cost_xp: 20, action: ShopAction::RescuePlatform },
            ShopEntry { slot: 28, icon: "minecraft:paper", count: 1, title_zh: "回城卷轴 [静止回基地]", title_en: "Return Scroll [RC]", base_cost_xp: 20, action: ShopAction::ReturnScroll },
        ],
        ShopTab::Potions => &[
            ShopEntry { slot: 20, icon: "minecraft:potion", count: 1, title_zh: "速度 II 药水", title_en: "Speed II Potion", base_cost_xp: 16, action: ShopAction::Potion(PotionKind::Speed) },
            ShopEntry { slot: 22, icon: "minecraft:potion", count: 1, title_zh: "跳跃提升 V 药水", title_en: "Jump Boost V Potion", base_cost_xp: 16, action: ShopAction::Potion(PotionKind::Jump) },
            ShopEntry { slot: 24, icon: "minecraft:potion", count: 1, title_zh: "力量 I 药水", title_en: "Strength I Potion", base_cost_xp: 32, action: ShopAction::Potion(PotionKind::Strength) },
        ],
    }
}

fn bulk_buy_spec(entry: ShopEntry, cfg: &ServerConfig) -> Option<(u32, u32, u32)> {
    let max_stack = match entry.action {
        ShopAction::TeamWool | ShopAction::TeamTerracotta => 64,
        ShopAction::Give(id) => match id {
            "minecraft:glass"
            | "minecraft:end_stone"
            | "minecraft:oak_planks"
            | "minecraft:ladder"
            | "minecraft:obsidian"
            | "minecraft:arrow"
            | "minecraft:golden_apple"
            | "minecraft:fire_charge"
            | "minecraft:tnt" => 64,
            "minecraft:ender_pearl" => 16,
            _ => return None,
        },
        ShopAction::BridgeEgg => 16,
        _ => return None,
    };
    let packs = max_stack / entry.count;
    if packs <= 1 { return None; }
    let unit_cost = entry_cost(entry, cfg);
    Some((packs, packs * entry.count, packs * unit_cost))
}

fn menu_rows(kind: MenuKind) -> u8 {
    match kind {
        MenuKind::ItemShop(_) => 5,
        _ => 3,
    }
}

fn can_open_menu_kind(hub: &HubState, uuid: u128, kind: MenuKind) -> bool {
    let zone = hub.zones.get(&uuid).copied();
    match kind {
        MenuKind::HubSelector | MenuKind::BedwarsMapSelector | MenuKind::RoomSelector => {
            zone == Some(PlayerZone::Lobby)
        }
        MenuKind::TeamSelector => {
            let Some(rid) = hub.room_id_for_player(uuid) else { return false };
            zone == Some(PlayerZone::Bedwars)
                && hub.rooms.get(rid).is_some_and(|r| r.phase == GamePhase::Waiting)
        }
        MenuKind::ItemShop(_) | MenuKind::UpgradeShop => {
            let Some(rid) = hub.room_id_for_player(uuid) else { return false };
            zone == Some(PlayerZone::Bedwars)
                && hub.rooms.get(rid).is_some_and(|r| {
                    r.phase == GamePhase::Running
                        && r.players.get(&uuid).is_some_and(|bp| !bp.eliminated && bp.respawn_ticks == 0)
                })
        }
    }
}

pub fn close_player_menu(host: &mut dyn ServerHost, hub: &mut HubState, uuid: u128) {
    if hub.open_menus.remove(&uuid).is_some() {
        host.close_menu(uuid);
    }
}

pub fn open_menu(host: &mut dyn ServerHost, hub: &mut HubState, uuid: u128, kind: MenuKind) {
    if !can_open_menu_kind(hub, uuid, kind) {
        close_player_menu(host, hub, uuid);
        if let Some(p) = host.player(uuid) {
            if matches!(kind, MenuKind::ItemShop(_) | MenuKind::UpgradeShop) {
                let lang = resolve_lang(host, hub.lang_pref(uuid), uuid);
                let _ = p.tell(
                    host,
                    keys::colored(
                        tr(lang, "仅在对局进行中且存活时才能打开商店！", "Only alive players during a match can open the shop!"),
                        "yellow",
                    ),
                );
            }
        }
        return;
    }
    let lang = resolve_lang(host, hub.lang_pref(uuid), uuid);
    let room_id_opt = hub.player_room.get(&uuid).cloned();
    let (rows, title, items) = match kind {
        MenuKind::HubSelector => build_hub_selector(host, hub, lang),
        MenuKind::BedwarsMapSelector => build_bedwars_map_selector(host, hub, lang),
        MenuKind::RoomSelector => build_room_selector(host, hub, lang),
        MenuKind::TeamSelector => build_team_selector(host, hub, room_id_opt.as_deref().unwrap_or(DEFAULT_ROOM_ID), lang),
        MenuKind::ItemShop(tab) => build_item_shop(host, hub, room_id_opt.as_deref().unwrap_or(DEFAULT_ROOM_ID), uuid, tab, lang),
        MenuKind::UpgradeShop => build_upgrade_shop(host, hub, room_id_opt.as_deref().unwrap_or(DEFAULT_ROOM_ID), uuid, lang),
    };
    let replace = match hub.open_menus.get(&uuid) {
        Some(prev) if menu_rows(prev.kind) == rows => MenuReplace::InPlace,
        _ => MenuReplace::CloseFirst,
    };
    match host.open_menu(uuid, rows, title, items, replace) {
        Ok(Some(window)) => {
            hub.open_menus.insert(uuid, OpenMenu { window, kind });
        }
        _ => {
            hub.open_menus.remove(&uuid);
        }
    }
}

fn team_selector_slots(count: usize) -> &'static [usize] {
    match count {
        0 => &[],
        1 => &[13],
        2 => &[11, 15],
        3 => &[11, 13, 15],
        _ => &[10, 12, 14, 16],
    }
}

fn build_hub_selector(host: &dyn ServerHost, hub: &HubState, lang: Lang) -> (u8, Text, Vec<Option<ItemStack>>) {
    let mut items = vec![None; 27];
    let bw_online = hub.count_in_zone(PlayerZone::Bedwars);
    items[11] = keys::make_display_item(
        host,
        "minecraft:grass_block",
        1,
        keys::bold(tr(lang, "正常生存", "Survival"), "green"),
        &[
            keys::colored(tr(lang, "原汁原味的持久生存世界", "Persistent Survival world"), "gray"),
            keys::colored(tr(lang, "背包/末影箱/坐标自动独立保存", "Inventory & Ender Chest isolated"), "gray"),
            keys::colored(format!("{}: {}", tr(lang, "当前在线", "Online"), hub.count_in_zone(PlayerZone::Survival)), "yellow"),
        ],
    );
    items[15] = keys::make_display_item(
        host,
        "minecraft:red_bed",
        1,
        keys::bold(tr(lang, "起床战争", "BedWars"), "red"),
        &[
            keys::colored(tr(lang, "点击选择地图与房间", "Pick a map or join a room"), "gold"),
            keys::colored(format!("{}: {bw_online} · {}: {}/{}", tr(lang, "在线", "Online"), tr(lang, "房间", "Rooms"), hub.rooms.len(), hub.config.max_rooms), "aqua"),
        ],
    );
    items[22] = keys::make_display_item(
        host,
        "minecraft:writable_book",
        1,
        keys::bold(tr(lang, "Bug 反馈 / 关于", "Bug Report / About"), "yellow"),
        &[
            keys::colored(tr(lang, "点击在聊天栏查看反馈地址与诊断信息", "Prints issue URL & diagnostics in chat"), "gray"),
            keys::colored(tr(lang, "作者: zhuimeng1233", "Author: zhuimeng1233"), "aqua"),
        ],
    );
    fill_bg(host, &mut items);
    (3, keys::bold(tr(lang, "大厅模式选择", "Hub Mode Selector"), "gold"), items)
}

fn map_selector_slots(count: usize) -> &'static [usize] {
    match count {
        0 => &[],
        1 => &[13],
        2 => &[11, 15],
        3 => &[11, 13, 15],
        _ => &[10, 12, 14, 16, 19, 21, 23, 25],
    }
}

fn build_bedwars_map_selector(host: &dyn ServerHost, hub: &mut HubState, lang: Lang) -> (u8, Text, Vec<Option<ItemStack>>) {
    let mut items = vec![None; 27];
    let maps = crate::arena::cached_map_metas(host, hub);
    let slots = map_selector_slots(maps.len());
    for (i, meta) in maps.iter().enumerate() {
        let Some(&slot) = slots.get(i) else { break };
        let icon = match meta.id.as_str() {
            "autumn_garden_4x5" => "minecraft:red_bed",
            "twin_castle_2x4" => "minecraft:blue_bed",
            "shattered_glacier_4x5" => "minecraft:lime_bed",
            _ if meta.team_count <= 2 => "minecraft:yellow_bed",
            _ => "minecraft:lime_bed",
        };
        let rooms_for_map: Vec<_> = hub.rooms.values().filter(|r| r.active_map_id == meta.id).collect();
        let players_on_map: usize = rooms_for_map.iter().map(|r| r.players.len()).sum();
        let status_line = match lang {
            Lang::Zh => format!("运行房间: {} · 在线: {players_on_map}（点击自动匹配/开新房）", rooms_for_map.len()),
            Lang::En => format!("Rooms: {} · Online: {players_on_map} (Click: match/create)", rooms_for_map.len()),
        };
        items[slot] = keys::make_display_item(
            host,
            icon,
            1,
            keys::bold(
                format!("{}x{} · {}", meta.team_count, meta.max_per_team, meta.display_name),
                if meta.team_count <= 2 { "blue" } else if meta.id == "shattered_glacier_4x5" { "aqua" } else { "red" },
            ),
            &[
                keys::colored(format!("ID: {}", meta.id), "gray"),
                keys::colored(status_line, "aqua"),
            ],
        );
    }
    items[22] = keys::make_display_item(
        host,
        "minecraft:clock",
        1,
        keys::bold(tr(lang, "浏览全部房间", "Browse All Rooms"), "gold"),
        &[
            keys::colored(format!("{}: {}/{}", tr(lang, "活跃房间", "Active Rooms"), hub.rooms.len(), hub.config.max_rooms), "yellow"),
        ],
    );
    items[26] = keys::make_display_item(
        host,
        "minecraft:compass",
        1,
        keys::bold(tr(lang, "返回上一级", "Back"), "white"),
        &[],
    );
    fill_bg(host, &mut items);
    (3, keys::bold(tr(lang, "选择起床战争地图", "Select BedWars Map"), "red"), items)
}

fn build_room_selector(host: &dyn ServerHost, hub: &HubState, lang: Lang) -> (u8, Text, Vec<Option<ItemStack>>) {
    let mut items = vec![None; 27];
    let room_slots = [10, 11, 12, 13, 14, 15, 16, 19, 20, 21, 23, 24, 25];
    for (i, room) in hub.rooms.values().enumerate() {
        let Some(&slot) = room_slots.get(i) else { break };
        let icon = match room.phase {
            GamePhase::Waiting => "minecraft:lime_wool",
            GamePhase::Countdown => "minecraft:yellow_wool",
            GamePhase::Running => "minecraft:red_wool",
            GamePhase::Ending => "minecraft:white_wool",
        };
        let label = format!("[{}] {} ({}/{})", room.room_id, room.active_map_id, room.players.len(), room.max_room_players());
        items[slot] = keys::make_display_item(
            host,
            icon,
            room.players.len().clamp(1, 64) as u32,
            keys::bold(label, if room.phase == GamePhase::Waiting { "green" } else { "yellow" }),
            &[
                keys::colored(format!("{}: {}", tr(lang, "状态", "Phase"), phase_label(lang, room.phase)), "aqua"),
                keys::colored(tr(lang, "点击加入此房间", "Click to join room"), "gray"),
            ],
        );
    }
    items[22] = keys::make_display_item(
        host,
        "minecraft:nether_star",
        1,
        keys::bold(tr(lang, "创建新房间（默认图）", "Create New Room"), "gold"),
        &[keys::colored(format!("{}/{}", hub.rooms.len(), hub.config.max_rooms), "yellow")],
    );
    items[26] = keys::make_display_item(
        host,
        "minecraft:compass",
        1,
        keys::bold(tr(lang, "返回选图", "Back to Maps"), "white"),
        &[],
    );
    fill_bg(host, &mut items);
    (3, keys::bold(tr(lang, "房间列表", "Room Browser"), "gold"), items)
}

fn build_team_selector(host: &dyn ServerHost, hub: &HubState, room_id: &str, lang: Lang) -> (u8, Text, Vec<Option<ItemStack>>) {
    let mut items = vec![None; 27];
    let Some(room) = hub.rooms.get(room_id) else {
        fill_bg(host, &mut items);
        return (3, keys::bold("Room", "red"), items);
    };
    let teams = room.map_config.enabled_teams();
    let slots = team_selector_slots(teams.len());
    for (i, team) in teams.iter().enumerate() {
        let Some(&slot) = slots.get(i) else { break };
        let count = room.players.values().filter(|p| p.team == *team).count();
        items[slot] = keys::make_display_item(
            host,
            team.bed_item(),
            1,
            keys::bold(team_name(lang, *team), team.text_color()),
            &[keys::colored(format!("{}: {count}/{}", tr(lang, "玩家", "Players"), room.max_team_size()), "gray")],
        );
    }
    let eff_size = room.effective_team_size();
    let max_size = room.max_team_size();
    items[18] = keys::make_display_item(
        host,
        if room.ai_enabled { "minecraft:lime_dye" } else { "minecraft:gray_dye" },
        1,
        keys::bold(
            format!("{}: {}", tr(lang, "AI 补位", "AI Fill"), if room.ai_enabled { tr(lang, "开", "ON") } else { tr(lang, "关", "OFF") }),
            if room.ai_enabled { "green" } else { "gray" },
        ),
        &[keys::colored(tr(lang, "需 OP 4 修改", "Requires OP 4"), "red")],
    );
    items[19] = keys::make_display_item(
        host,
        "minecraft:iron_sword",
        eff_size as u32,
        keys::bold(format!("{}: {eff_size}/{max_size}", tr(lang, "队伍人数", "Team Size")), "yellow"),
        &[keys::colored(tr(lang, "需 OP 4 修改", "Requires OP 4"), "red")],
    );
    items[20] = keys::make_display_item(
        host,
        if room.fill_player_team { "minecraft:blue_dye" } else { "minecraft:gray_dye" },
        1,
        keys::bold(
            format!("{}: {}", tr(lang, "己方补 AI", "Fill Own Team"), if room.fill_player_team { tr(lang, "开", "ON") } else { tr(lang, "关", "OFF") }),
            if room.fill_player_team { "aqua" } else { "gray" },
        ),
        &[keys::colored(tr(lang, "需 OP 4 修改", "Requires OP 4"), "red")],
    );
    items[22] = keys::make_display_item(
        host,
        "minecraft:nether_star",
        1,
        keys::bold(tr(lang, "开始游戏", "Start Match"), "gold"),
        &[keys::colored(format!("[{room_id}] {}", room.active_map_id), "yellow")],
    );
    items[26] = keys::make_display_item(
        host,
        "minecraft:compass",
        1,
        keys::bold(tr(lang, "返回大厅", "Back to Hub"), "white"),
        &[],
    );
    fill_bg(host, &mut items);
    (3, keys::bold(format!("{} [{room_id}]", tr(lang, "选择队伍", "Select Team")), "red"), items)
}

fn build_item_shop(
    host: &dyn ServerHost,
    hub: &HubState,
    room_id: &str,
    uuid: u128,
    tab: ShopTab,
    lang: Lang,
) -> (u8, Text, Vec<Option<ItemStack>>) {
    let mut items = vec![None; 45];
    let eff = hub
        .rooms
        .get(room_id)
        .map(|r| r.effective_rules(&hub.config))
        .unwrap_or_else(|| hub.config.clone());
    let cur_xp = host.player(uuid).map(|p| player_xp(host, p)).unwrap_or(0);
    let mut tabs = vec![
        (0, ShopTab::Blocks, "minecraft:white_wool", tr(lang, "方块", "Blocks")),
        (1, ShopTab::Melee, "minecraft:iron_sword", tr(lang, "近战", "Melee")),
        (2, ShopTab::Armor, "minecraft:iron_chestplate", tr(lang, "护甲", "Armor")),
        (3, ShopTab::Tools, "minecraft:golden_pickaxe", tr(lang, "工具", "Tools")),
        (4, ShopTab::Ranged, "minecraft:bow", tr(lang, "弓箭", "Ranged")),
        (5, ShopTab::Utility, "minecraft:egg", tr(lang, "道具", "Utility")),
    ];
    if eff.potions_enabled {
        tabs.push((6, ShopTab::Potions, "minecraft:potion", tr(lang, "药水", "Potions")));
    }
    for (slot, t, icon, label) in tabs {
        let color = if t == tab { "gold" } else { "white" };
        items[slot] = keys::make_display_item(
            host,
            icon,
            1,
            keys::bold(label, color),
            &[keys::colored(if t == tab { tr(lang, "当前", "Active") } else { tr(lang, "点击切换", "Click") }, "gray")],
        );
    }
    items[7] = keys::make_display_item(
        host,
        "minecraft:experience_bottle",
        1,
        keys::bold(format!("{}: {cur_xp} XP", tr(lang, "余额", "Balance")), "green"),
        &[keys::colored(tr(lang, "铁=1 | 金=4 | 绿宝石=16", "Iron=1 | Gold=4 | Em=16"), "gray")],
    );
    items[8] = keys::make_display_item(host, "minecraft:barrier", 1, keys::bold(tr(lang, "关闭", "Close"), "red"), &[]);

    for entry in shop_entries(tab) {
        let cost = entry_cost(*entry, &eff);
        let price_color = if cur_xp >= cost as i32 { "green" } else { "red" };
        let title = tr(lang, entry.title_zh, entry.title_en);
        let mut lore = if let Some((_, total_count, _)) = bulk_buy_spec(*entry, &eff) {
            let bulk_color = if cur_xp >= cost as i32 { "aqua" } else { "gray" };
            vec![
                keys::colored(format!("{}: x{} ({cost} XP)", tr(lang, "左/右键", "L/R Click"), entry.count), price_color),
                keys::colored(format!("{}: x{total_count}", tr(lang, "Shift+点击最多一组", "Shift+Click up to stack")), bulk_color),
            ]
        } else {
            vec![keys::colored(format!("{}: {cost} XP", tr(lang, "价格", "Cost")), price_color)]
        };
        let stack = match entry.action {
            ShopAction::Potion(PotionKind::Speed) => {
                lore.push(keys::colored(format!("{}s · Speed II", eff.potion_speed_seconds), "aqua"));
                keys::make_potion_item(host, "minecraft:speed", eff.potion_speed_seconds * 20, 1, 0x33EBFF, keys::TAG_POTION_SPEED, keys::bold(title, "yellow"), &lore)
            }
            ShopAction::Potion(PotionKind::Jump) => {
                lore.push(keys::colored(format!("{}s · Jump Boost V", eff.potion_jump_seconds), "green"));
                keys::make_potion_item(host, "minecraft:jump_boost", eff.potion_jump_seconds * 20, 4, 0x78FF4C, keys::TAG_POTION_JUMP, keys::bold(title, "yellow"), &lore)
            }
            ShopAction::Potion(PotionKind::Strength) => {
                lore.push(keys::colored(format!("{}s · Strength I (+3)", eff.potion_strength_seconds), "red"));
                keys::make_potion_item(host, "minecraft:strength", eff.potion_strength_seconds * 20, 0, 0xFF5533, keys::TAG_POTION_STRENGTH, keys::bold(title, "yellow"), &lore)
            }
            _ => keys::make_display_item(host, entry.icon, entry.count, keys::bold(title, "yellow"), &lore),
        };
        items[entry.slot] = stack;
    }
    fill_bg(host, &mut items);
    (5, keys::bold(format!("{} · {cur_xp} XP", tr(lang, "道具商店", "Item Shop")), "gold"), items)
}

fn build_upgrade_shop(
    host: &dyn ServerHost,
    hub: &HubState,
    room_id: &str,
    uuid: u128,
    lang: Lang,
) -> (u8, Text, Vec<Option<ItemStack>>) {
    let mut items = vec![None; 27];
    let eff = hub
        .rooms
        .get(room_id)
        .map(|r| r.effective_rules(&hub.config))
        .unwrap_or_else(|| hub.config.clone());
    let (up, trap_q, trap_cd_rem) = hub
        .rooms
        .get(room_id)
        .and_then(|r| {
            let team = r.players.get(&uuid)?.team;
            let ti = team as usize;
            let q = r.trap_queues[ti].len();
            let cd = r.trap_last_trigger_tick[ti]
                .map(|lt| ((eff.trap_cooldown_seconds as u64) * 20).saturating_sub(hub.tick.saturating_sub(lt)))
                .unwrap_or(0);
            Some((r.team_state(team).upgrades, q, cd))
        })
        .unwrap_or_default();

    let dia = tr(lang, "钻石", "Diamonds");
    let maxed = tr(lang, "已满级", "MAX");

    let sharp_costs = [4, 8];
    let sharp_cost = if (up.sharpness as usize) < sharp_costs.len() { format!("{} {dia}", sharp_costs[up.sharpness as usize]) } else { maxed.into() };
    items[10] = keys::make_display_item(host, "minecraft:iron_sword", 1, keys::bold(format!("{} ({}/2)", tr(lang, "锋利附魔", "Sharpness"), up.sharpness), "aqua"), &[
        keys::colored(tr(lang, "全队武器真实附魔锋利（保留其他附魔）", "Team swords gain Sharpness (keeps other enchants)"), "gray"),
        keys::colored(format!("{}: {sharp_cost}", tr(lang, "价格", "Cost")), "aqua"),
    ]);

    let prot_costs = [2, 4, 8, 16];
    let prot_cost = if (up.protection as usize) < prot_costs.len() { format!("{} {dia}", prot_costs[up.protection as usize]) } else { maxed.into() };
    items[11] = keys::make_display_item(host, "minecraft:iron_chestplate", 1, keys::bold(format!("{} ({}/4)", tr(lang, "保护附魔", "Protection"), up.protection), "aqua"), &[
        keys::colored(tr(lang, "全队护甲真实附魔保护 I-IV", "Team armor gains Protection I-IV"), "gray"),
        keys::colored(format!("{}: {prot_cost}", tr(lang, "价格", "Cost")), "aqua"),
    ]);

    let haste_costs = [2, 4];
    let haste_cost = if (up.haste as usize) < haste_costs.len() { format!("{} {dia}", haste_costs[up.haste as usize]) } else { maxed.into() };
    items[12] = keys::make_display_item(host, "minecraft:golden_pickaxe", 1, keys::bold(format!("{} ({}/2)", tr(lang, "急迫挖掘", "Haste"), up.haste), "aqua"), &[
        keys::colored(tr(lang, "全队永久急迫（同步 AI）", "Permanent Haste (syncs AI)"), "gray"),
        keys::colored(format!("{}: {haste_cost}", tr(lang, "价格", "Cost")), "aqua"),
    ]);

    if eff.traps_enabled {
        let mut lore = vec![
            keys::colored(
                match lang {
                    Lang::Zh => format!("敌人闯入床 {} 格内：失明 {}s + 缓慢 {}s", eff.trap_trigger_radius, eff.trap_blindness_seconds, eff.trap_slowness_seconds),
                    Lang::En => format!("Intruder within {}m: Blindness {}s + Slowness {}s", eff.trap_trigger_radius, eff.trap_blindness_seconds, eff.trap_slowness_seconds),
                },
                "gray",
            ),
            keys::colored(
                if trap_q < eff.trap_max_queue {
                    format!("{}: {} {dia}", tr(lang, "下一个价格", "Next Cost"), eff.trap_cost_for_index(trap_q))
                } else {
                    maxed.to_string()
                },
                "aqua",
            ),
        ];
        if trap_cd_rem > 0 {
            let s = (trap_cd_rem + 19) / 20;
            lore.push(keys::colored(format!("{}: {s}s", tr(lang, "触发冷却中", "Trap Cooldown")), "yellow"));
        } else {
            lore.push(keys::colored(format!("{}: {}s", tr(lang, "陷阱间冷却", "Cooldown"), eff.trap_cooldown_seconds), "gray"));
        }
        items[13] = keys::make_display_item(
            host,
            "minecraft:tripwire_hook",
            (trap_q.max(1)) as u32,
            keys::bold(format!("{} ({trap_q}/{})", tr(lang, "失明陷阱", "Blindness Trap"), eff.trap_max_queue), "light_purple"),
            &lore,
        );
    }

    let forge_costs = [2, 4, 6, 8];
    let forge_cost = if (up.forge as usize) < forge_costs.len() { format!("{} {dia}", forge_costs[up.forge as usize]) } else { maxed.into() };
    items[14] = keys::make_display_item(host, "minecraft:furnace", 1, keys::bold(format!("{} ({}/4)", tr(lang, "熔炉加速", "Iron Forge"), up.forge), "aqua"), &[
        keys::colored(tr(lang, "加速资源机产出，III级产绿宝石", "Faster base gen; III spawns emeralds"), "gray"),
        keys::colored(format!("{}: {forge_cost}", tr(lang, "价格", "Cost")), "aqua"),
    ]);

    let heal_cost = if up.heal_pool { tr(lang, "已解锁", "Unlocked").into() } else { format!("1 {dia}") };
    items[16] = keys::make_display_item(host, "minecraft:beacon", 1, keys::bold(if up.heal_pool { tr(lang, "治愈光环 (已解锁)", "Heal Pool (Unlocked)") } else { tr(lang, "治愈光环 (0/1)", "Heal Pool (0/1)") }, "green"), &[
        keys::colored(tr(lang, "自家基地范围获得生命恢复（同步 AI）", "Regeneration near own base (syncs AI)"), "gray"),
        keys::colored(format!("{}: {heal_cost}", tr(lang, "价格", "Cost")), "aqua"),
    ]);

    items[26] = keys::make_display_item(host, "minecraft:barrier", 1, keys::bold(tr(lang, "关闭", "Close"), "red"), &[]);
    fill_bg(host, &mut items);
    (3, keys::bold(tr(lang, "队伍升级 (消耗钻石)", "Team Upgrades (Diamonds)"), "aqua"), items)
}

pub fn handle_menu_click(
    host: &mut dyn ServerHost,
    hub: &mut HubState,
    uuid: u128,
    window: i32,
    slot: i32,
    button: i32,
    mode: i32,
) {
    let Some(open) = hub.open_menus.get(&uuid).cloned() else { return };
    if open.window != window { return; }
    let max_slot = (menu_rows(open.kind) as i32) * 9;
    let is_left_click = mode == 0 && button == 0;
    let is_single_shop_click = mode == 0 && (button == 0 || button == 1);
    let is_shift_click = mode == 1 && (button == 0 || button == 1);
    let in_item_shop = matches!(open.kind, MenuKind::ItemShop(_));
    let valid_click = if in_item_shop { is_single_shop_click || is_shift_click } else { is_left_click };
    if !valid_click || slot < 0 || slot >= max_slot { return; }
    if !can_open_menu_kind(hub, uuid, open.kind) {
        close_player_menu(host, hub, uuid);
        return;
    }
    let Some(player) = host.player(uuid) else {
        hub.open_menus.remove(&uuid);
        return;
    };
    let slot = slot as usize;

    match open.kind {
        MenuKind::HubSelector => match slot {
            11 => {
                close_player_menu(host, hub, uuid);
                crate::hub::send_to_survival(host, hub, player);
            }
            15 => open_menu(host, hub, uuid, MenuKind::BedwarsMapSelector),
            22 => {
                close_player_menu(host, hub, uuid);
                crate::send_bug_report(host, hub, player);
            }
            _ => {}
        },
        MenuKind::BedwarsMapSelector => {
            if slot == 22 {
                open_menu(host, hub, uuid, MenuKind::RoomSelector);
                return;
            }
            if slot == 26 {
                open_menu(host, hub, uuid, MenuKind::HubSelector);
                return;
            }
            let maps = crate::arena::cached_map_metas(host, hub);
            let slots = map_selector_slots(maps.len());
            if let Some(pos) = slots.iter().position(|&s| s == slot) {
                if let Some(meta) = maps.get(pos) {
                    let target_id = meta.id.clone();
                    close_player_menu(host, hub, uuid);
                    crate::game::join_bedwars_map(host, hub, player, &target_id);
                }
            }
        }
        MenuKind::RoomSelector => {
            if slot == 26 {
                open_menu(host, hub, uuid, MenuKind::BedwarsMapSelector);
                return;
            }
            if slot == 22 {
                let def_map = hub.config.default_map_id.clone();
                match crate::game::create_room(host, hub, &def_map) {
                    Ok(rid) => {
                        close_player_menu(host, hub, uuid);
                        crate::game::join_room(host, hub, player, &rid);
                    }
                    Err(err) => {
                        play_buy_fail(host, player);
                        let _ = player.tell(host, keys::colored(err, "red"));
                    }
                }
                return;
            }
            let room_slots = [10, 11, 12, 13, 14, 15, 16, 19, 20, 21, 23, 24, 25];
            if let Some(pos) = room_slots.iter().position(|&s| s == slot) {
                let ids = hub.room_ids();
                if let Some(rid) = ids.get(pos) {
                    let rid_c = rid.clone();
                    close_player_menu(host, hub, uuid);
                    crate::game::join_room(host, hub, player, &rid_c);
                }
            }
        }
        MenuKind::TeamSelector => {
            let Some(room_id) = hub.player_room.get(&uuid).cloned() else { return };
            if matches!(slot, 18 | 19 | 20) {
                if !crate::game::is_op4(host, player) {
                    play_buy_fail(host, player);
                    let lang = resolve_lang(host, hub.lang_pref(uuid), uuid);
                    let _ = player.tell(host, keys::colored(tr(lang, "需要 OP 4 级权限！", "Requires OP level 4!"), "red"));
                    return;
                }
                if let Some(room) = hub.rooms.get_mut(&room_id) {
                    match slot {
                        18 => { room.ai_enabled = !room.ai_enabled; play_buy_ok(host, player); }
                        19 => {
                            let max_sz = room.max_team_size();
                            room.team_size = if room.team_size >= max_sz { 1 } else { room.team_size + 1 };
                            play_buy_ok(host, player);
                        }
                        20 => { room.fill_player_team = !room.fill_player_team; play_buy_ok(host, player); }
                        _ => {}
                    }
                }
                open_menu(host, hub, uuid, MenuKind::TeamSelector);
                return;
            }
            if slot == 22 {
                close_player_menu(host, hub, uuid);
                crate::game::try_start_match(host, hub, &room_id, Some(uuid));
                return;
            }
            if slot == 26 {
                close_player_menu(host, hub, uuid);
                crate::hub::send_to_lobby(host, hub, player);
                return;
            }
            let team_opt = hub.rooms.get(&room_id).and_then(|r| {
                let teams = r.map_config.enabled_teams();
                let slots = team_selector_slots(teams.len());
                let pos = slots.iter().position(|&s| s == slot)?;
                teams.get(pos).copied()
            });
            if let Some(team) = team_opt {
                crate::game::set_team(host, hub, &room_id, player, team);
                open_menu(host, hub, uuid, MenuKind::TeamSelector);
            }
        }
        MenuKind::ItemShop(tab) => {
            let Some(room_id) = hub.player_room.get(&uuid).cloned() else { return };
            let pot_on = hub.rooms.get(&room_id).is_some_and(|r| r.effective_rules(&hub.config).potions_enabled);
            if slot == 8 {
                if is_left_click { close_player_menu(host, hub, uuid); }
                return;
            }
            let new_tab = match slot {
                0 => Some(ShopTab::Blocks),
                1 => Some(ShopTab::Melee),
                2 => Some(ShopTab::Armor),
                3 => Some(ShopTab::Tools),
                4 => Some(ShopTab::Ranged),
                5 => Some(ShopTab::Utility),
                6 if pot_on => Some(ShopTab::Potions),
                _ => None,
            };
            if let Some(nt) = new_tab {
                if is_left_click && nt != tab {
                    open_menu(host, hub, uuid, MenuKind::ItemShop(nt));
                }
                return;
            }
            if let Some(entry) = shop_entries(tab).iter().find(|e| e.slot == slot).copied() {
                if buy_item(host, hub, &room_id, player, entry, is_shift_click) {
                    open_menu(host, hub, uuid, MenuKind::ItemShop(tab));
                }
            }
        }
        MenuKind::UpgradeShop => {
            let Some(room_id) = hub.player_room.get(&uuid).cloned() else { return };
            if slot == 26 {
                close_player_menu(host, hub, uuid);
                return;
            }
            if matches!(slot, 10 | 11 | 12 | 13 | 14 | 16) {
                if buy_upgrade(host, hub, &room_id, player, slot) {
                    open_menu(host, hub, uuid, MenuKind::UpgradeShop);
                }
            }
        }
    }
}

fn buy_item(
    host: &mut dyn ServerHost,
    hub: &mut HubState,
    room_id: &str,
    player: PlayerRef,
    entry: ShopEntry,
    bulk: bool,
) -> bool {
    let uuid = player.uuid();
    let lang = resolve_lang(host, hub.lang_pref(uuid), uuid);
    let (eff, team, sharp, prot, cur_armor, has_shears) = {
        let Some(room) = hub.rooms.get(room_id) else { return false };
        let Some(bp) = room.players.get(&uuid) else { return false };
        if room.phase != GamePhase::Running || bp.eliminated || bp.respawn_ticks > 0 { return false; }
        let up = room.team_state(bp.team).upgrades;
        (room.effective_rules(&hub.config), bp.team, up.sharpness, up.protection, bp.armor_tier, bp.has_shears)
    };
    let unit_cost = entry_cost(entry, &eff);

    match entry.action {
        ShopAction::Armor(tier) => {
            if cur_armor >= tier {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(tr(lang, "你已经拥有同级或更高级护甲！", "You already have equal or better armor!"), "yellow"));
                return false;
            }
            if !consume_xp(host, player, unit_cost) {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(format!("{}: {unit_cost} XP", tr(lang, "经验不足，需要", "Need")), "red"));
                return false;
            }
            if let Some(p) = hub.rooms.get_mut(room_id).and_then(|r| r.players.get_mut(&uuid)) {
                p.armor_tier = tier;
            }
            give_armor_set(host, player, team, tier, prot);
            play_buy_ok(host, player);
            true
        }
        ShopAction::Shears => {
            if has_shears {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(tr(lang, "你已经拥有永久剪刀！", "You already own permanent shears!"), "yellow"));
                return false;
            }
            let Some(st) = keys::make_equipment(host, "minecraft:shears", None, &[]) else { return false };
            if !has_inventory_space_for(host, player, "minecraft:shears", 1, None) {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(tr(lang, "背包已满！", "Inventory full!"), "red"));
                return false;
            }
            if !consume_xp(host, player, unit_cost) {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(format!("{}: {unit_cost} XP", tr(lang, "经验不足，需要", "Need")), "red"));
                return false;
            }
            if !give_or_notify(host, player, st, lang) {
                refund_xp(host, player, unit_cost);
                play_buy_fail(host, player);
                return false;
            }
            if let Some(p) = hub.rooms.get_mut(room_id).and_then(|r| r.players.get_mut(&uuid)) {
                p.has_shears = true;
            }
            play_buy_ok(host, player);
            true
        }
        _ => {
            let bulk_spec = if bulk { bulk_buy_spec(entry, &eff) } else { None };
            let cur_xp_u = player_xp(host, player).max(0) as u32;
            let (used_bulk, buy_count, buy_cost) = if let Some((max_packs, _, _)) = bulk_spec {
                let afford_packs = cur_xp_u / unit_cost.max(1);
                let packs = max_packs.min(afford_packs);
                if packs == 0 { (false, entry.count, unit_cost) } else { (true, packs * entry.count, packs * unit_cost) }
            } else {
                (false, entry.count, unit_cost)
            };

            let (check_id, check_count, custom_tag, stack_opt) = match entry.action {
                ShopAction::TeamWool => {
                    let id = team.wool_block();
                    (id, buy_count, None, keys::make_item(host, id, buy_count))
                }
                ShopAction::TeamTerracotta => {
                    let id = team.terracotta_block();
                    (id, buy_count, None, keys::make_item(host, id, buy_count))
                }
                ShopAction::Give(id) => {
                    let st = if id == "minecraft:bow" { keys::make_equipment(host, id, None, &[]) } else { keys::make_item(host, id, buy_count) };
                    (id, buy_count, None, st)
                }
                ShopAction::KnockbackStick => {
                    let st = keys::make_tagged_display_item(host, "minecraft:stick", 1, keys::bold(tr(lang, "击退棒 [击退 I]", "KB Stick [KB I]"), "gold"), &[], keys::TAG_KB_STICK, &[("minecraft:knockback", 1)]);
                    ("minecraft:stick", 1, Some(keys::TAG_KB_STICK), st)
                }
                ShopAction::BridgeEgg => {
                    let st = keys::make_tagged_display_item(host, "minecraft:egg", buy_count, keys::bold(tr(lang, "搭桥蛋 [右键]", "Bridge Egg [RC]"), "aqua"), &[], keys::TAG_BRIDGE_EGG, &[]);
                    ("minecraft:egg", buy_count, Some(keys::TAG_BRIDGE_EGG), st)
                }
                ShopAction::RescuePlatform => {
                    let st = keys::make_tagged_display_item(host, "minecraft:blaze_rod", 1, keys::bold(tr(lang, "自救平台 [右键]", "Rescue Platform [RC]"), "gold"), &[], keys::TAG_RESCUE_PLATFORM, &[]);
                    ("minecraft:blaze_rod", 1, Some(keys::TAG_RESCUE_PLATFORM), st)
                }
                ShopAction::ReturnScroll => {
                    let st = keys::make_tagged_display_item(host, "minecraft:paper", 1, keys::bold(tr(lang, "回城卷轴 [右键]", "Return Scroll [RC]"), "aqua"), &[], keys::TAG_RETURN_SCROLL, &[]);
                    ("minecraft:paper", 1, Some(keys::TAG_RETURN_SCROLL), st)
                }
                ShopAction::Sword(id) => (id, 1, None, make_sword_for_team(host, id, sharp)),
                ShopAction::Tool(id) => (id, 1, None, keys::make_equipment(host, id, None, &[])),
                ShopAction::Potion(pk) => {
                    let (eid, secs, amp, rgb, tag, name) = match pk {
                        PotionKind::Speed => ("minecraft:speed", eff.potion_speed_seconds, 1, 0x33EBFF, keys::TAG_POTION_SPEED, tr(lang, "速度 II 药水", "Speed II Potion")),
                        PotionKind::Jump => ("minecraft:jump_boost", eff.potion_jump_seconds, 4, 0x78FF4C, keys::TAG_POTION_JUMP, tr(lang, "跳跃提升 V 药水", "Jump Boost V Potion")),
                        PotionKind::Strength => ("minecraft:strength", eff.potion_strength_seconds, 0, 0xFF5533, keys::TAG_POTION_STRENGTH, tr(lang, "力量 I 药水", "Strength I Potion")),
                    };
                    let st = keys::make_potion_item(host, eid, secs * 20, amp, rgb, tag, keys::bold(name, "light_purple"), &[keys::colored(format!("{secs}s"), "gray")]);
                    ("minecraft:potion", 1, Some(tag), st)
                }
                _ => unreachable!(),
            };

            let Some(st) = stack_opt else {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(tr(lang, "物品创建失败，未扣费。", "Failed to create item; not charged."), "red"));
                return false;
            };
            if !has_inventory_space_for(host, player, check_id, check_count, custom_tag) {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(tr(lang, "背包已满！", "Inventory full!"), "red"));
                return false;
            }
            if !consume_xp(host, player, buy_cost) {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(format!("{}: {buy_cost} XP", tr(lang, "经验不足，需要", "Need")), "red"));
                return false;
            }
            if !give_or_notify(host, player, st, lang) {
                refund_xp(host, player, buy_cost);
                play_buy_fail(host, player);
                return false;
            }
            play_buy_ok(host, player);
            if used_bulk {
                let _ = player.action_bar(host, keys::bold(format!("x{check_count} (-{buy_cost} XP)"), "green"));
            }
            true
        }
    }
}

fn buy_upgrade(
    host: &mut dyn ServerHost,
    hub: &mut HubState,
    room_id: &str,
    player: PlayerRef,
    slot: usize,
) -> bool {
    let uuid = player.uuid();
    let lang = resolve_lang(host, hub.lang_pref(uuid), uuid);
    let (eff, team, up, trap_q) = {
        let Some(room) = hub.rooms.get(room_id) else { return false };
        let Some(bp) = room.players.get(&uuid) else { return false };
        if room.phase != GamePhase::Running || bp.eliminated || bp.respawn_ticks > 0 { return false; }
        let ti = bp.team as usize;
        (room.effective_rules(&hub.config), bp.team, room.team_state(bp.team).upgrades, room.trap_queues[ti].len())
    };

    let (label_zh, label_en, refresh_gear) = match slot {
        10 => {
            let costs = [4u32, 8];
            if (up.sharpness as usize) >= costs.len() { return false; }
            let cost = costs[up.sharpness as usize];
            if !consume_item(host, player, "minecraft:diamond", cost) {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(format!("{}: {cost}", tr(lang, "需要钻石", "Need diamonds")), "red"));
                return false;
            }
            if let Some(r) = hub.rooms.get_mut(room_id) { r.team_state_mut(team).upgrades.sharpness += 1; }
            ("锋利附魔", "Sharpness", true)
        }
        11 => {
            let costs = [2u32, 4, 8, 16];
            if (up.protection as usize) >= costs.len() { return false; }
            let cost = costs[up.protection as usize];
            if !consume_item(host, player, "minecraft:diamond", cost) {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(format!("{}: {cost}", tr(lang, "需要钻石", "Need diamonds")), "red"));
                return false;
            }
            if let Some(r) = hub.rooms.get_mut(room_id) { r.team_state_mut(team).upgrades.protection += 1; }
            ("保护附魔", "Protection", true)
        }
        12 => {
            let costs = [2u32, 4];
            if (up.haste as usize) >= costs.len() { return false; }
            let cost = costs[up.haste as usize];
            if !consume_item(host, player, "minecraft:diamond", cost) {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(format!("{}: {cost}", tr(lang, "需要钻石", "Need diamonds")), "red"));
                return false;
            }
            if let Some(r) = hub.rooms.get_mut(room_id) { r.team_state_mut(team).upgrades.haste += 1; }
            ("急迫挖掘", "Haste", false)
        }
        13 => {
            if !eff.traps_enabled || trap_q >= eff.trap_max_queue {
                return false;
            }
            let cost = eff.trap_cost_for_index(trap_q);
            if !consume_item(host, player, "minecraft:diamond", cost) {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(format!("{}: {cost}", tr(lang, "需要钻石", "Need diamonds")), "red"));
                return false;
            }
            if let Some(r) = hub.rooms.get_mut(room_id) {
                r.trap_queues[team as usize].push(TrapKind::Blindness);
            }
            ("失明陷阱", "Blindness Trap", false)
        }
        14 => {
            let costs = [2u32, 4, 6, 8];
            if (up.forge as usize) >= costs.len() { return false; }
            let cost = costs[up.forge as usize];
            if !consume_item(host, player, "minecraft:diamond", cost) {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(format!("{}: {cost}", tr(lang, "需要钻石", "Need diamonds")), "red"));
                return false;
            }
            if let Some(r) = hub.rooms.get_mut(room_id) { r.team_state_mut(team).upgrades.forge += 1; }
            ("熔炉加速", "Iron Forge", false)
        }
        16 => {
            if up.heal_pool { return false; }
            if !consume_item(host, player, "minecraft:diamond", 1) {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(tr(lang, "需要 1 颗钻石！", "Need 1 diamond!"), "red"));
                return false;
            }
            if let Some(r) = hub.rooms.get_mut(room_id) { r.team_state_mut(team).upgrades.heal_pool = true; }
            ("治愈光环", "Heal Pool", false)
        }
        _ => return false,
    };

    if refresh_gear {
        if let Some(r) = hub.rooms.get(room_id) {
            refresh_team_gear(host, r, team);
        }
    }
    play_buy_ok(host, player);
    let mates: Vec<u128> = hub
        .rooms
        .get(room_id)
        .map(|r| r.players.iter().filter_map(|(&u, bp)| (bp.team == team).then_some(u)).collect())
        .unwrap_or_default();
    for mu in mates {
        let mlang = resolve_lang(host, hub.lang_pref(mu), mu);
        if let Some(mp) = host.player(mu) {
            let msg = match mlang {
                Lang::Zh => format!("{} 购买了队伍升级: {label_zh}！", team.display_zh()),
                Lang::En => format!("{} purchased: {label_en}!", team.display_en()),
            };
            let _ = mp.tell(host, keys::bold(msg, "aqua"));
        }
    }
    true
}

//! Chest GUI menus: Hub selector, Team selector, XP Item Shop (with Bridge Egg!), and Diamond Team Upgrades.
use crate::game::{give_armor_set, give_tool_set, make_sword_for_team, refresh_team_gear};
use crate::keys;
use crate::model::{MenuKind, ModState, OpenMenu, ShopTab};
use mod_api::{ItemStack, MenuReplace, PlayerRef, ServerHost, SoundSource, Text};

fn player_xp(host: &dyn ServerHost, player: PlayerRef) -> i32 {
    player.experience(host).map(|e| e.level).unwrap_or(0).max(0)
}

fn consume_xp(host: &mut dyn ServerHost, player: PlayerRef, amount: u32) -> bool {
    let cur = player_xp(host, player);
    if cur < amount as i32 {
        return false;
    }
    let _ = player.set_experience_levels(host, cur - amount as i32);
    true
}

fn count_item(host: &dyn ServerHost, player: PlayerRef, item_id: &str) -> u32 {
    let Some(slots) = player.inventory_slots(host) else {
        return 0;
    };
    let mut total = 0u32;
    for (_, stack) in slots {
        if stack.item().id(host) == item_id {
            total += stack.count();
        }
    }
    total
}

fn consume_item(host: &mut dyn ServerHost, player: PlayerRef, item_id: &str, amount: u32) -> bool {
    if count_item(host, player, item_id) < amount {
        return false;
    }
    let Some(slots) = player.inventory_slots(host) else {
        return false;
    };
    let mut remain = amount;
    for (slot, mut stack) in slots {
        if remain == 0 {
            break;
        }
        if stack.item().id(host) != item_id {
            continue;
        }
        let c = stack.count();
        if c <= remain {
            remain -= c;
            let _ = player.set_inventory_slot(host, slot, None);
        } else {
            let _ = stack.set_count(c - remain);
            let _ = player.set_inventory_slot(host, slot, Some(stack));
            remain = 0;
        }
    }
    true
}

fn give_or_notify(host: &mut dyn ServerHost, player: PlayerRef, stack: ItemStack) {
    let _ = player.give_stack(host, stack);
}

fn play_buy_ok(host: &mut dyn ServerHost, player: PlayerRef) {
    let _ = player.play_sound(host, "minecraft:entity.experience_orb.pickup", SoundSource::Players, 0.8, 1.3);
}

fn play_buy_fail(host: &mut dyn ServerHost, player: PlayerRef) {
    let _ = player.play_sound(host, "minecraft:block.note_block.bass", SoundSource::Players, 0.8, 0.7);
}

fn fill_bg(host: &dyn ServerHost, items: &mut [Option<ItemStack>]) {
    let pane = keys::make_display_item(
        host,
        "minecraft:gray_stained_glass_pane",
        1,
        keys::plain(" "),
        &[],
    );
    for slot in items.iter_mut() {
        if slot.is_none() {
            *slot = pane.clone();
        }
    }
}

#[derive(Clone, Copy)]
struct ShopEntry {
    slot: usize,
    icon: &'static str,
    count: u32,
    title: &'static str,
    cost_xp: u32,
    action: ShopAction,
}

#[derive(Clone, Copy)]
enum ShopAction {
    TeamWool,
    TeamTerracotta,
    Give(&'static str, u32),
    BridgeEgg,
    RescuePlatform,
    Sword(&'static str),
    Armor(u8),
    Pickaxe,
    Axe,
    Shears,
}

fn shop_entries(tab: ShopTab) -> &'static [ShopEntry] {
    // 1 铁 = 1 经验, 1 金 = 4 经验, 1 绿宝石 = 16 经验
    match tab {
        ShopTab::Blocks => &[
            ShopEntry { slot: 19, icon: "minecraft:white_wool", count: 16, title: "队伍羊毛 x16", cost_xp: 4, action: ShopAction::TeamWool },
            ShopEntry { slot: 20, icon: "minecraft:white_terracotta", count: 16, title: "队伍陶瓦 x16", cost_xp: 12, action: ShopAction::TeamTerracotta },
            ShopEntry { slot: 21, icon: "minecraft:glass", count: 4, title: "防爆玻璃 x4", cost_xp: 12, action: ShopAction::Give("minecraft:glass", 4) },
            ShopEntry { slot: 22, icon: "minecraft:end_stone", count: 12, title: "末地石 x12", cost_xp: 24, action: ShopAction::Give("minecraft:end_stone", 12) },
            ShopEntry { slot: 23, icon: "minecraft:oak_planks", count: 16, title: "橡木板 x16", cost_xp: 16, action: ShopAction::Give("minecraft:oak_planks", 16) },
            ShopEntry { slot: 24, icon: "minecraft:ladder", count: 8, title: "梯子 x8", cost_xp: 4, action: ShopAction::Give("minecraft:ladder", 8) },
            ShopEntry { slot: 25, icon: "minecraft:obsidian", count: 4, title: "黑曜石 x4", cost_xp: 64, action: ShopAction::Give("minecraft:obsidian", 4) },
        ],
        ShopTab::Melee => &[
            ShopEntry { slot: 19, icon: "minecraft:stone_sword", count: 1, title: "石剑", cost_xp: 10, action: ShopAction::Sword("minecraft:stone_sword") },
            ShopEntry { slot: 20, icon: "minecraft:iron_sword", count: 1, title: "铁剑", cost_xp: 28, action: ShopAction::Sword("minecraft:iron_sword") },
            ShopEntry { slot: 21, icon: "minecraft:diamond_sword", count: 1, title: "钻石剑", cost_xp: 64, action: ShopAction::Sword("minecraft:diamond_sword") },
            ShopEntry { slot: 22, icon: "minecraft:netherite_sword", count: 1, title: "下界合金剑", cost_xp: 96, action: ShopAction::Sword("minecraft:netherite_sword") },
            ShopEntry { slot: 24, icon: "minecraft:stick", count: 1, title: "击退棒", cost_xp: 20, action: ShopAction::Give("minecraft:stick", 1) },
        ],
        ShopTab::Armor => &[
            ShopEntry { slot: 19, icon: "minecraft:chainmail_boots", count: 1, title: "永久锁链护甲", cost_xp: 40, action: ShopAction::Armor(1) },
            ShopEntry { slot: 21, icon: "minecraft:iron_boots", count: 1, title: "永久铁护甲", cost_xp: 48, action: ShopAction::Armor(2) },
            ShopEntry { slot: 23, icon: "minecraft:diamond_boots", count: 1, title: "永久钻石护甲", cost_xp: 96, action: ShopAction::Armor(3) },
            ShopEntry { slot: 25, icon: "minecraft:netherite_boots", count: 1, title: "永久下界合金护甲", cost_xp: 128, action: ShopAction::Armor(4) },
        ],
        ShopTab::Tools => &[
            ShopEntry { slot: 20, icon: "minecraft:shears", count: 1, title: "永久剪刀", cost_xp: 20, action: ShopAction::Shears },
            ShopEntry { slot: 22, icon: "minecraft:iron_pickaxe", count: 1, title: "升级镐子 (死亡降1级)", cost_xp: 10, action: ShopAction::Pickaxe },
            ShopEntry { slot: 24, icon: "minecraft:iron_axe", count: 1, title: "升级斧子 (死亡降1级)", cost_xp: 10, action: ShopAction::Axe },
        ],
        ShopTab::Ranged => &[
            ShopEntry { slot: 21, icon: "minecraft:bow", count: 1, title: "弓", cost_xp: 48, action: ShopAction::Give("minecraft:bow", 1) },
            ShopEntry { slot: 23, icon: "minecraft:arrow", count: 8, title: "箭 x8", cost_xp: 8, action: ShopAction::Give("minecraft:arrow", 8) },
        ],
        ShopTab::Utility => &[
            ShopEntry { slot: 19, icon: "minecraft:golden_apple", count: 1, title: "金苹果", cost_xp: 12, action: ShopAction::Give("minecraft:golden_apple", 1) },
            ShopEntry { slot: 20, icon: "minecraft:fire_charge", count: 1, title: "烈焰弹 [右键发射]", cost_xp: 40, action: ShopAction::Give("minecraft:fire_charge", 1) },
            ShopEntry { slot: 21, icon: "minecraft:tnt", count: 1, title: "TNT [放置自动点燃]", cost_xp: 16, action: ShopAction::Give("minecraft:tnt", 1) },
            ShopEntry { slot: 22, icon: "minecraft:ender_pearl", count: 1, title: "末影珍珠", cost_xp: 64, action: ShopAction::Give("minecraft:ender_pearl", 1) },
            ShopEntry { slot: 23, icon: "minecraft:water_bucket", count: 1, title: "水桶", cost_xp: 12, action: ShopAction::Give("minecraft:water_bucket", 1) },
            ShopEntry { slot: 24, icon: "minecraft:egg", count: 1, title: "搭桥蛋 [右键自动铺桥]", cost_xp: 32, action: ShopAction::BridgeEgg },
            ShopEntry { slot: 25, icon: "minecraft:blaze_rod", count: 1, title: "自救平台 [右键脚下生成]", cost_xp: 20, action: ShopAction::RescuePlatform },
        ],
    }
}

pub fn open_menu(host: &mut dyn ServerHost, state: &mut ModState, uuid: u128, kind: MenuKind) {
    let (rows, title, items) = match kind {
        MenuKind::HubSelector => build_hub_selector(host, state),
        MenuKind::BedwarsMapSelector => build_bedwars_map_selector(host, state),
        MenuKind::TeamSelector => build_team_selector(host, state),
        MenuKind::ItemShop(tab) => build_item_shop(host, state, uuid, tab),
        MenuKind::UpgradeShop => build_upgrade_shop(host, state, uuid),
    };
    let replace = if state.open_menus.contains_key(&uuid) {
        MenuReplace::InPlace
    } else {
        MenuReplace::CloseFirst
    };
    if let Ok(Some(window)) = host.open_menu(uuid, rows, title, items, replace) {
        state.open_menus.insert(uuid, OpenMenu { window, kind });
    }
}

fn team_selector_slots(count: usize) -> &'static [usize] {
    match count {
        2 => &[11, 15],
        3 => &[11, 13, 15],
        _ => &[10, 12, 14, 16],
    }
}

fn build_hub_selector(host: &dyn ServerHost, state: &ModState) -> (u8, Text, Vec<Option<ItemStack>>) {
    let mut items = vec![None; 27];
    let bw_online = state.count_in_zone(crate::model::PlayerZone::Bedwars);
    items[11] = keys::make_display_item(
        host,
        "minecraft:grass_block",
        1,
        keys::bold("正常生存 | Survival", "green"),
        &[
            keys::colored("原汁原味的持久生存世界 | Persistent Survival world", "gray"),
            keys::colored("背包/末影箱/坐标自动独立保存 | Separate saved state", "gray"),
            keys::colored(format!("当前在线 | Online: {}", state.count_in_zone(crate::model::PlayerZone::Survival)), "yellow"),
        ],
    );
    items[15] = keys::make_display_item(
        host,
        "minecraft:red_bed",
        1,
        keys::bold("起床战争 | BedWars", "red"),
        &[
            keys::colored("点击选择地图（4队 / 2队 / 自定义）", "gold"),
            keys::colored("Click to open map selector", "gray"),
            keys::colored(format!("当前在线 | Online: {bw_online}"), "aqua"),
        ],
    );
    fill_bg(host, &mut items);
    (3, keys::bold("大厅模式选择 | Mode Selector", "gold"), items)
}

fn map_selector_slots(count: usize) -> &'static [usize] {
    match count {
        1 => &[13],
        2 => &[11, 15],
        3 => &[11, 13, 15],
        _ => &[10, 12, 14, 16, 19, 21, 23, 25],
    }
}

fn build_bedwars_map_selector(host: &dyn ServerHost, state: &ModState) -> (u8, Text, Vec<Option<ItemStack>>) {
    let mut items = vec![None; 27];
    let map_ids = crate::arena::list_available_maps(host);
    let slots = map_selector_slots(map_ids.len());
    let bw_online = state.count_in_zone(crate::model::PlayerZone::Bedwars);
    for (i, id) in map_ids.iter().enumerate() {
        let Some(&slot) = slots.get(i) else {
            break;
        };
        let cfg = crate::arena::load_map_config_by_id(host, id);
        let team_count = cfg.as_ref().map(|c| c.enabled_teams().len()).unwrap_or(4);
        let max_per = cfg.as_ref().map(|c| c.max_players_per_team).unwrap_or(4);
        let display = cfg
            .as_ref()
            .map(|c| c.display_name.clone())
            .unwrap_or_else(|| id.clone());
        let icon = match id.as_str() {
            "autumn_garden_4x5" => "minecraft:red_bed",
            "twin_castle_2x4" => "minecraft:blue_bed",
            _ if team_count <= 2 => "minecraft:yellow_bed",
            _ => "minecraft:lime_bed",
        };
        let status_line = if state.active_map_id == *id {
            format!("当前加载中 · 在线: {bw_online}")
        } else {
            "点击切换并进入（切图需 OP 4）".to_string()
        };
        items[slot] = keys::make_display_item(
            host,
            icon,
            1,
            keys::bold(format!("{team_count}队伍起床战争 · {display}"), if team_count <= 2 { "blue" } else { "red" }),
            &[
                keys::colored(format!("地图 ID: {id}"), "gray"),
                keys::colored(format!("{team_count} 队 × 最多 {max_per} 人"), "gold"),
                keys::colored(status_line, "aqua"),
            ],
        );
    }
    items[26] = keys::make_display_item(
        host,
        "minecraft:compass",
        1,
        keys::bold("返回上一级 | Back", "white"),
        &[keys::colored("返回大厅模式选择菜单", "gray")],
    );
    fill_bg(host, &mut items);
    (3, keys::bold("选择起床战争地图 | Select Map", "red"), items)
}

fn build_team_selector(host: &dyn ServerHost, state: &ModState) -> (u8, Text, Vec<Option<ItemStack>>) {
    let mut items = vec![None; 27];
    let teams = state.map_config.enabled_teams();
    let slots = team_selector_slots(teams.len());
    for (i, team) in teams.iter().enumerate() {
        let Some(&slot) = slots.get(i) else {
            break;
        };
        let count = state.players.values().filter(|p| p.team == *team).count();
        items[slot] = keys::make_display_item(
            host,
            team.bed_item(),
            1,
            keys::bold(format!("加入 {} | {}", team.display_zh(), team.display_en()), team.text_color()),
            &[keys::colored(format!("当前玩家 | Players: {count}"), "gray")],
        );
    }
    let ai_on_icon = if state.ai_enabled { "minecraft:lime_dye" } else { "minecraft:gray_dye" };
    let ai_on_label = if state.ai_enabled { "开 | ON" } else { "关 | OFF" };
    let eff_size = state.effective_team_size();
    let max_size = state.max_team_size();
    items[18] = keys::make_display_item(
        host,
        ai_on_icon,
        1,
        keys::bold(format!("AI 补位开关: {ai_on_label} | AI Fill"), if state.ai_enabled { "green" } else { "gray" }),
        &[
            keys::colored("关闭后全场纯玩家（支持 2 人 4 队单挑）", "gray"),
            keys::colored("需要 OP 4 级权限才能修改 | Requires OP 4", "red"),
        ],
    );
    items[19] = keys::make_display_item(
        host,
        "minecraft:iron_sword",
        eff_size as u32,
        keys::bold(format!("队伍人数: {eff_size}/{max_size} (不够补 AI) | Team Size"), "yellow"),
        &[
            keys::colored("真人不够目标人数时，自动用 AI 补齐到该人数", "gray"),
            keys::colored(format!("例：设 2 人且有 1 真人 → 补 1 个 AI"), "aqua"),
            keys::colored("需要 OP 4 级权限才能修改 | Requires OP 4", "red"),
        ],
    );
    let tm_icon = if state.fill_player_team { "minecraft:blue_dye" } else { "minecraft:gray_dye" };
    let tm_label = if state.fill_player_team { "开 | ON" } else { "关 | OFF" };
    items[20] = keys::make_display_item(
        host,
        tm_icon,
        1,
        keys::bold(format!("己方队伍补 AI: {tm_label} | Fill Own Team"), if state.fill_player_team { "aqua" } else { "gray" }),
        &[
            keys::colored("开：己方也补 AI 至目标人数（不够补差额）", "gray"),
            keys::colored("关：仅敌方空队补 AI 至目标人数", "gray"),
            keys::colored("需要 OP 4 级权限才能修改 | Requires OP 4", "red"),
        ],
    );
    let summary_bots = if !state.ai_enabled {
        "AI 补位: 已关闭（纯玩家）".to_string()
    } else if state.fill_player_team {
        format!("每队目标 {eff_size} 人（含己方，不够补 AI）")
    } else {
        format!("敌队目标 {eff_size} 人（己方不补 AI）")
    };
    items[22] = keys::make_display_item(
        host,
        "minecraft:nether_star",
        1,
        keys::bold("开始游戏 | Start Match", "gold"),
        &[keys::colored(summary_bots, "yellow")],
    );
    items[26] = keys::make_display_item(
        host,
        "minecraft:compass",
        1,
        keys::bold("返回大厅 | Back to Hub", "white"),
        &[],
    );
    fill_bg(host, &mut items);
    (3, keys::bold("选择队伍 / 开始 | Select Team", "red"), items)
}

fn build_item_shop(
    host: &dyn ServerHost,
    state: &ModState,
    uuid: u128,
    tab: ShopTab,
) -> (u8, Text, Vec<Option<ItemStack>>) {
    let mut items = vec![None; 45];
    let cur_xp = host.player(uuid).map(|p| player_xp(host, p)).unwrap_or(0);
    let tabs = [
        (0, ShopTab::Blocks, "minecraft:white_wool", "方块 | Blocks"),
        (1, ShopTab::Melee, "minecraft:iron_sword", "近战 | Melee"),
        (2, ShopTab::Armor, "minecraft:iron_chestplate", "护甲 | Armor"),
        (3, ShopTab::Tools, "minecraft:golden_pickaxe", "工具 | Tools"),
        (4, ShopTab::Ranged, "minecraft:bow", "弓箭 | Ranged"),
        (5, ShopTab::Utility, "minecraft:egg", "道具 | Utility"),
    ];
    for (slot, t, icon, label) in tabs {
        let color = if t == tab { "gold" } else { "white" };
        items[slot] = keys::make_display_item(
            host,
            icon,
            1,
            keys::bold(label, color),
            &[keys::colored(if t == tab { "当前 | Active" } else { "点击切换 | Click" }, "gray")],
        );
    }
    items[7] = keys::make_display_item(
        host,
        "minecraft:experience_bottle",
        1,
        keys::bold(format!("余额 | Balance: {cur_xp} XP"), "green"),
        &[keys::colored("铁 Iron=1 | 金 Gold=4 | 绿宝石 Emerald=16", "gray")],
    );
    items[8] = keys::make_display_item(host, "minecraft:barrier", 1, keys::bold("关闭 | Close", "red"), &[]);

    let bw_p = state.players.get(&uuid);
    for entry in shop_entries(tab) {
        let mut display_cost = entry.cost_xp;
        let mut extra = String::new();
        if let Some(p) = bw_p {
            match entry.action {
                ShopAction::Pickaxe => {
                    let (cost, next_name) = next_pickaxe_cost(p.pickaxe_tier);
                    display_cost = cost;
                    extra = next_name.to_string();
                }
                ShopAction::Axe => {
                    let (cost, next_name) = next_axe_cost(p.axe_tier);
                    display_cost = cost;
                    extra = next_name.to_string();
                }
                _ => {}
            }
        }
        let title_str = if extra.is_empty() {
            entry.title.to_string()
        } else {
            format!("{} → {extra}", entry.title)
        };
        let price_color = if cur_xp >= display_cost as i32 { "green" } else { "red" };
        items[entry.slot] = keys::make_display_item(
            host,
            entry.icon,
            entry.count,
            keys::bold(title_str, "yellow"),
            &[keys::colored(format!("价格: {display_cost} 经验"), price_color)],
        );
    }
    fill_bg(host, &mut items);
    (5, keys::bold(format!("道具商店 · 余额 {cur_xp} 经验"), "gold"), items)
}

fn next_pickaxe_cost(tier: u8) -> (u32, &'static str) {
    match tier {
        0 => (10, "木镐"),
        1 => (10, "石镐"),
        2 => (12, "铁镐"),
        3 => (24, "钻石镐"),
        _ => (0, "已满级"),
    }
}

fn next_axe_cost(tier: u8) -> (u32, &'static str) {
    match tier {
        0 => (10, "木斧"),
        1 => (10, "石斧"),
        2 => (12, "铁斧"),
        3 => (24, "钻石斧"),
        _ => (0, "已满级"),
    }
}

fn build_upgrade_shop(
    host: &dyn ServerHost,
    state: &ModState,
    uuid: u128,
) -> (u8, Text, Vec<Option<ItemStack>>) {
    let mut items = vec![None; 27];
    let up = state
        .players
        .get(&uuid)
        .map(|p| state.team_state(p.team).upgrades)
        .unwrap_or_default();

    let sharp_costs = [4, 8];
    let sharp_cost = if (up.sharpness as usize) < sharp_costs.len() {
        format!("{} 钻石", sharp_costs[up.sharpness as usize])
    } else {
        "已满级".into()
    };
    items[10] = keys::make_display_item(
        host,
        "minecraft:iron_sword",
        1,
        keys::bold(format!("锋利附魔 ({}/2)", up.sharpness), "aqua"),
        &[
            keys::colored("全队武器真实附魔锋利 I / II（含下界合金剑）", "gray"),
            keys::colored(format!("价格: {sharp_cost}"), "aqua"),
        ],
    );

    let prot_costs = [2, 4, 8, 16];
    let prot_cost = if (up.protection as usize) < prot_costs.len() {
        format!("{} 钻石", prot_costs[up.protection as usize])
    } else {
        "已满级".into()
    };
    items[11] = keys::make_display_item(
        host,
        "minecraft:iron_chestplate",
        1,
        keys::bold(format!("保护附魔 ({}/4)", up.protection), "aqua"),
        &[
            keys::colored("全队护甲真实附魔保护 I / II / III / IV", "gray"),
            keys::colored(format!("价格: {prot_cost}"), "aqua"),
        ],
    );

    let haste_costs = [2, 4];
    let haste_cost = if (up.haste as usize) < haste_costs.len() {
        format!("{} 钻石", haste_costs[up.haste as usize])
    } else {
        "已满级".into()
    };
    items[12] = keys::make_display_item(
        host,
        "minecraft:golden_pickaxe",
        1,
        keys::bold(format!("急迫挖掘 ({}/2)", up.haste), "aqua"),
        &[keys::colored("全队永久急迫效果", "gray"), keys::colored(format!("价格: {haste_cost}"), "aqua")],
    );

    let forge_costs = [2, 4, 6, 8];
    let forge_cost = if (up.forge as usize) < forge_costs.len() {
        format!("{} 钻石", forge_costs[up.forge as usize])
    } else {
        "已满级".into()
    };
    items[14] = keys::make_display_item(
        host,
        "minecraft:furnace",
        1,
        keys::bold(format!("熔炉加速 ({}/4)", up.forge), "aqua"),
        &[keys::colored("加速基地资源机产出，III级产绿宝石", "gray"), keys::colored(format!("价格: {forge_cost}"), "aqua")],
    );

    let heal_cost = if up.heal_pool { "已解锁" } else { "1 钻石" };
    items[16] = keys::make_display_item(
        host,
        "minecraft:beacon",
        1,
        keys::bold(if up.heal_pool { "治愈光环 (已解锁)" } else { "治愈光环 (0/1)" }, "green"),
        &[keys::colored("站在自家基地范围获得生命恢复", "gray"), keys::colored(format!("价格: {heal_cost}"), "aqua")],
    );

    items[26] = keys::make_display_item(host, "minecraft:barrier", 1, keys::bold("关闭菜单", "red"), &[]);
    fill_bg(host, &mut items);
    (3, keys::bold("队伍升级 (消耗钻石)", "aqua"), items)
}

pub fn handle_menu_click(
    host: &mut dyn ServerHost,
    state: &mut ModState,
    uuid: u128,
    window: i32,
    slot: i32,
) {
    let Some(open) = state.open_menus.get(&uuid).cloned() else {
        return;
    };
    if open.window != window || slot < 0 {
        return;
    }
    let Some(player) = host.player(uuid) else {
        return;
    };
    let slot = slot as usize;

    match open.kind {
        MenuKind::HubSelector => match slot {
            11 => {
                host.close_menu(uuid);
                state.open_menus.remove(&uuid);
                crate::hub::send_to_survival(host, state, player);
            }
            15 => {
                open_menu(host, state, uuid, MenuKind::BedwarsMapSelector);
            }
            _ => {}
        },
        MenuKind::BedwarsMapSelector => {
            if slot == 26 {
                open_menu(host, state, uuid, MenuKind::HubSelector);
                return;
            }
            let map_ids = crate::arena::list_available_maps(host);
            let slots = map_selector_slots(map_ids.len());
            if let Some(pos) = slots.iter().position(|&s| s == slot) {
                let target_id = map_ids[pos].clone();
                host.close_menu(uuid);
                state.open_menus.remove(&uuid);
                crate::game::join_bedwars_map(host, state, player, &target_id);
            }
        }
        MenuKind::TeamSelector => {
            if matches!(slot, 18 | 19 | 20) {
                if !crate::game::is_op4(host, player) {
                    play_buy_fail(host, player);
                    let _ = player.tell(
                        host,
                        keys::colored("需要 OP 4 级权限才能修改 AI 配置！ | Requires OP level 4.", "red"),
                    );
                    return;
                }
                match slot {
                    18 => {
                        state.ai_enabled = !state.ai_enabled;
                        play_buy_ok(host, player);
                    }
                    19 => {
                        let max_sz = state.max_team_size();
                        state.team_size = if state.team_size >= max_sz { 1 } else { state.team_size + 1 };
                        play_buy_ok(host, player);
                    }
                    20 => {
                        state.fill_player_team = !state.fill_player_team;
                        play_buy_ok(host, player);
                    }
                    _ => {}
                }
                open_menu(host, state, uuid, MenuKind::TeamSelector);
                return;
            }
            if slot == 22 {
                host.close_menu(uuid);
                state.open_menus.remove(&uuid);
                crate::game::try_start_match(host, state, Some(uuid));
                return;
            }
            if slot == 26 {
                host.close_menu(uuid);
                state.open_menus.remove(&uuid);
                crate::hub::send_to_lobby(host, state, player);
                return;
            }
            let teams = state.map_config.enabled_teams();
            let slots = team_selector_slots(teams.len());
            if let Some(pos) = slots.iter().position(|&s| s == slot) {
                let team = teams[pos];
                crate::game::set_team(host, state, player, team);
                open_menu(host, state, uuid, MenuKind::TeamSelector);
            }
        }
        MenuKind::ItemShop(tab) => {
            if slot == 8 {
                host.close_menu(uuid);
                state.open_menus.remove(&uuid);
                return;
            }
            let new_tab = match slot {
                0 => Some(ShopTab::Blocks),
                1 => Some(ShopTab::Melee),
                2 => Some(ShopTab::Armor),
                3 => Some(ShopTab::Tools),
                4 => Some(ShopTab::Ranged),
                5 => Some(ShopTab::Utility),
                _ => None,
            };
            if let Some(nt) = new_tab {
                open_menu(host, state, uuid, MenuKind::ItemShop(nt));
                return;
            }
            if let Some(entry) = shop_entries(tab).iter().find(|e| e.slot == slot).copied() {
                buy_item(host, state, player, entry);
                open_menu(host, state, uuid, MenuKind::ItemShop(tab));
            }
        }
        MenuKind::UpgradeShop => {
            if slot == 26 {
                host.close_menu(uuid);
                state.open_menus.remove(&uuid);
                return;
            }
            buy_upgrade(host, state, player, slot);
            open_menu(host, state, uuid, MenuKind::UpgradeShop);
        }
    }
}

fn buy_item(host: &mut dyn ServerHost, state: &mut ModState, player: PlayerRef, entry: ShopEntry) {
    let uuid = player.uuid();
    let Some(team) = state.players.get(&uuid).map(|p| p.team) else {
        return;
    };

    match entry.action {
        ShopAction::TeamWool => {
            if !consume_xp(host, player, entry.cost_xp) {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(format!("经验不足！需要 {} 经验。", entry.cost_xp), "red"));
                return;
            }
            if let Some(st) = keys::make_item(host, team.wool_block(), entry.count) {
                give_or_notify(host, player, st);
            }
            play_buy_ok(host, player);
        }
        ShopAction::TeamTerracotta => {
            if !consume_xp(host, player, entry.cost_xp) {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(format!("经验不足！需要 {} 经验。", entry.cost_xp), "red"));
                return;
            }
            if let Some(st) = keys::make_item(host, team.terracotta_block(), entry.count) {
                give_or_notify(host, player, st);
            }
            play_buy_ok(host, player);
        }
        ShopAction::Give(id, count) => {
            if !consume_xp(host, player, entry.cost_xp) {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(format!("经验不足！需要 {} 经验。", entry.cost_xp), "red"));
                return;
            }
            let stack = if id == "minecraft:bow" {
                keys::make_equipment(host, id, None, &[])
            } else {
                keys::make_item(host, id, count)
            };
            if let Some(st) = stack {
                give_or_notify(host, player, st);
            }
            play_buy_ok(host, player);
        }
        ShopAction::BridgeEgg => {
            if !consume_xp(host, player, entry.cost_xp) {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(format!("经验不足！需要 {} 经验。", entry.cost_xp), "red"));
                return;
            }
            if let Some(st) = keys::make_display_item(
                host,
                "minecraft:egg",
                1,
                keys::bold("搭桥蛋 [右键投掷]", "aqua"),
                &[keys::colored("沿视线方向自动铺设 2 格宽队伍羊毛桥！", "gray")],
            ) {
                give_or_notify(host, player, st);
            }
            play_buy_ok(host, player);
        }
        ShopAction::RescuePlatform => {
            if !consume_xp(host, player, entry.cost_xp) {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(format!("经验不足！需要 {} 经验。", entry.cost_xp), "red"));
                return;
            }
            if let Some(st) = keys::make_display_item(
                host,
                "minecraft:blaze_rod",
                1,
                keys::bold("自救平台 [右键使用]", "gold"),
                &[keys::colored("坠落虚空时右键，脚下生成 5×5 防护平台（8秒消失）", "gray")],
            ) {
                give_or_notify(host, player, st);
            }
            play_buy_ok(host, player);
        }
        ShopAction::Sword(id) => {
            if !consume_xp(host, player, entry.cost_xp) {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(format!("经验不足！需要 {} 经验。", entry.cost_xp), "red"));
                return;
            }
            if let Some(slots) = player.inventory_slots(host) {
                for (slot, stack) in slots {
                    if stack.item().id(host).ends_with("_sword") {
                        let _ = player.set_inventory_slot(host, slot, None);
                    }
                }
            }
            let sharp = state.team_state(team).upgrades.sharpness;
            if let Some(st) = make_sword_for_team(host, id, sharp) {
                give_or_notify(host, player, st);
            }
            play_buy_ok(host, player);
        }
        ShopAction::Armor(tier) => {
            let cur = state.players.get(&uuid).map(|p| p.armor_tier).unwrap_or(0);
            if cur >= tier {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored("你已经拥有同级或更高级护甲！", "yellow"));
                return;
            }
            if !consume_xp(host, player, entry.cost_xp) {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(format!("经验不足！需要 {} 经验。", entry.cost_xp), "red"));
                return;
            }
            if let Some(p) = state.players.get_mut(&uuid) {
                p.armor_tier = tier;
            }
            let prot = state.team_state(team).upgrades.protection;
            give_armor_set(host, player, team, tier, prot);
            play_buy_ok(host, player);
            let _ = player.tell(host, keys::bold("永久护甲升级成功！", "green"));
        }
        ShopAction::Shears => {
            if state.players.get(&uuid).is_some_and(|p| p.has_shears) {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored("你已经拥有永久剪刀！", "yellow"));
                return;
            }
            if !consume_xp(host, player, entry.cost_xp) {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(format!("经验不足！需要 {} 经验。", entry.cost_xp), "red"));
                return;
            }
            if let Some(p) = state.players.get_mut(&uuid) {
                p.has_shears = true;
            }
            if let Some(st) = keys::make_equipment(host, "minecraft:shears", None, &[]) {
                give_or_notify(host, player, st);
            }
            play_buy_ok(host, player);
        }
        ShopAction::Pickaxe => {
            let tier = state.players.get(&uuid).map(|p| p.pickaxe_tier).unwrap_or(0);
            if tier >= 4 {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored("镐子已满级！", "yellow"));
                return;
            }
            let (cost, _) = next_pickaxe_cost(tier);
            if !consume_xp(host, player, cost) {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(format!("经验不足！需要 {cost} 经验。"), "red"));
                return;
            }
            let next = tier + 1;
            if let Some(p) = state.players.get_mut(&uuid) {
                p.pickaxe_tier = next;
                give_tool_set(host, player, next, 0, false, true);
            }
            play_buy_ok(host, player);
        }
        ShopAction::Axe => {
            let tier = state.players.get(&uuid).map(|p| p.axe_tier).unwrap_or(0);
            if tier >= 4 {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored("斧子已满级！", "yellow"));
                return;
            }
            let (cost, _) = next_axe_cost(tier);
            if !consume_xp(host, player, cost) {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(format!("经验不足！需要 {cost} 经验。"), "red"));
                return;
            }
            let next = tier + 1;
            if let Some(p) = state.players.get_mut(&uuid) {
                p.axe_tier = next;
                give_tool_set(host, player, 0, next, false, true);
            }
            play_buy_ok(host, player);
        }
    }
}

fn buy_upgrade(host: &mut dyn ServerHost, state: &mut ModState, player: PlayerRef, slot: usize) {
    let uuid = player.uuid();
    let Some(team) = state.players.get(&uuid).map(|p| p.team) else {
        return;
    };
    let up = state.team_state(team).upgrades;

    let (label, refresh_gear) = match slot {
        10 => {
            let costs = [4u32, 8];
            if (up.sharpness as usize) >= costs.len() {
                return;
            }
            let cost = costs[up.sharpness as usize];
            if !consume_item(host, player, "minecraft:diamond", cost) {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(format!("需要 {cost} 颗钻石！"), "red"));
                return;
            }
            let next = up.sharpness + 1;
            state.team_state_mut(team).upgrades.sharpness = next;
            (if next == 1 { "锋利附魔 I" } else { "锋利附魔 II" }, true)
        }
        11 => {
            let costs = [2u32, 4, 8, 16];
            if (up.protection as usize) >= costs.len() {
                return;
            }
            let cost = costs[up.protection as usize];
            if !consume_item(host, player, "minecraft:diamond", cost) {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(format!("需要 {cost} 颗钻石！"), "red"));
                return;
            }
            let next = up.protection + 1;
            state.team_state_mut(team).upgrades.protection = next;
            (match next { 1 => "保护附魔 I", 2 => "保护附魔 II", 3 => "保护附魔 III", _ => "保护附魔 IV" }, true)
        }
        12 => {
            let costs = [2u32, 4];
            if (up.haste as usize) >= costs.len() {
                return;
            }
            let cost = costs[up.haste as usize];
            if !consume_item(host, player, "minecraft:diamond", cost) {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(format!("需要 {cost} 颗钻石！"), "red"));
                return;
            }
            state.team_state_mut(team).upgrades.haste += 1;
            ("急迫挖掘", false)
        }
        14 => {
            let costs = [2u32, 4, 6, 8];
            if (up.forge as usize) >= costs.len() {
                return;
            }
            let cost = costs[up.forge as usize];
            if !consume_item(host, player, "minecraft:diamond", cost) {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored(format!("需要 {cost} 颗钻石！"), "red"));
                return;
            }
            state.team_state_mut(team).upgrades.forge += 1;
            ("熔炉加速", false)
        }
        16 => {
            if up.heal_pool {
                return;
            }
            if !consume_item(host, player, "minecraft:diamond", 1) {
                play_buy_fail(host, player);
                let _ = player.tell(host, keys::colored("需要 1 颗钻石！", "red"));
                return;
            }
            state.team_state_mut(team).upgrades.heal_pool = true;
            ("治愈光环", false)
        }
        _ => return,
    };

    if refresh_gear {
        refresh_team_gear(host, state, team);
    }

    play_buy_ok(host, player);
    let msg = keys::bold(format!("{} 购买了队伍升级: {label}！", team.display_zh()), "aqua");
    for (puuid, bp) in &state.players {
        if bp.team == team {
            if let Some(p) = host.player(*puuid) {
                let _ = p.tell(host, msg.clone());
            }
        }
    }
}

//! Server-side custom `CommandArgumentType` providers for Brigadier Tab completion (`1230`).
//! Keeps lock-free/isolated snapshots of dynamic map/room IDs so `suggest()` never deadlocks on `STATE`.
use crate::config::{RULE_SPECS, find_rule_spec};
use crate::keys;
use mod_api::{
    CommandArgumentError, CommandArgumentKind, CommandArgumentType, CommandSender,
    CommandSuggestion, Registrar, Text,
};
use std::sync::{Mutex, OnceLock, PoisonError};

#[derive(Default)]
struct SuggestCache {
    maps: Vec<String>,
    rooms: Vec<String>,
}

static SUGGEST_CACHE: OnceLock<Mutex<SuggestCache>> = OnceLock::new();

fn cache() -> std::sync::MutexGuard<'static, SuggestCache> {
    SUGGEST_CACHE
        .get_or_init(|| Mutex::new(SuggestCache::default()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

pub fn update_map_suggestions(ids: Vec<String>) {
    cache().maps = ids;
}

pub fn update_room_suggestions(ids: Vec<String>) {
    cache().rooms = ids;
}

fn filter_prefix<'a>(items: impl IntoIterator<Item = &'a str>, prefix: &str) -> Vec<CommandSuggestion> {
    let p = prefix.trim().to_ascii_lowercase();
    items
        .into_iter()
        .filter(|s| s.to_ascii_lowercase().starts_with(&p))
        .map(CommandSuggestion::new)
        .collect()
}

pub struct RuleKeyArg;
impl CommandArgumentType for RuleKeyArg {
    fn kind(&self) -> CommandArgumentKind {
        CommandArgumentKind::Word
    }
    fn parse(&self, raw: &str) -> Result<String, CommandArgumentError> {
        let k = raw.trim();
        if find_rule_spec(k).is_some() {
            Ok(k.to_string())
        } else {
            Err(CommandArgumentError::new(Text::literal(format!("unknown rule '{k}'"))))
        }
    }
    fn suggest(&self, _sender: Option<&CommandSender>, prefix: &str) -> Vec<CommandSuggestion> {
        let p = prefix.trim().to_ascii_lowercase();
        RULE_SPECS
            .iter()
            .filter(|r| r.key.starts_with(&p))
            .map(|r| CommandSuggestion::with_tooltip(r.key, format!("{} [{}]", r.desc_en, r.range_hint)))
            .collect()
    }
}

pub struct LangArg;
impl CommandArgumentType for LangArg {
    fn kind(&self) -> CommandArgumentKind {
        CommandArgumentKind::Word
    }
    fn parse(&self, raw: &str) -> Result<String, CommandArgumentError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" | "zh" | "en" | "中文" | "英文" | "自动" => Ok(raw.trim().to_string()),
            other => Err(CommandArgumentError::new(Text::literal(format!("invalid lang '{other}' (auto|zh|en)")))),
        }
    }
    fn suggest(&self, _sender: Option<&CommandSender>, prefix: &str) -> Vec<CommandSuggestion> {
        filter_prefix(["auto", "zh", "en"], prefix)
    }
}

pub struct OnOffArg;
impl CommandArgumentType for OnOffArg {
    fn kind(&self) -> CommandArgumentKind {
        CommandArgumentKind::Word
    }
    fn parse(&self, raw: &str) -> Result<String, CommandArgumentError> {
        Ok(raw.trim().to_string())
    }
    fn suggest(&self, _sender: Option<&CommandSender>, prefix: &str) -> Vec<CommandSuggestion> {
        filter_prefix(["on", "off", "true", "false"], prefix)
    }
}

pub struct MapIdArg;
impl CommandArgumentType for MapIdArg {
    fn kind(&self) -> CommandArgumentKind {
        CommandArgumentKind::Word
    }
    fn parse(&self, raw: &str) -> Result<String, CommandArgumentError> {
        let s = raw.trim();
        if keys::is_safe_slug(s) {
            Ok(s.to_string())
        } else {
            Err(CommandArgumentError::new(Text::literal(format!("invalid map id '{s}'"))))
        }
    }
    fn suggest(&self, _sender: Option<&CommandSender>, prefix: &str) -> Vec<CommandSuggestion> {
        let snap = cache().maps.clone();
        if snap.is_empty() {
            filter_prefix(["autumn_garden_4x5", "twin_castle_2x4", "shattered_glacier_4x5"], prefix)
        } else {
            filter_prefix(snap.iter().map(String::as_str), prefix)
        }
    }
}

pub struct RoomIdArg;
impl CommandArgumentType for RoomIdArg {
    fn kind(&self) -> CommandArgumentKind {
        CommandArgumentKind::Word
    }
    fn parse(&self, raw: &str) -> Result<String, CommandArgumentError> {
        let s = raw.trim();
        if keys::is_safe_slug(s) {
            Ok(s.to_string())
        } else {
            Err(CommandArgumentError::new(Text::literal(format!("invalid room id '{s}'"))))
        }
    }
    fn suggest(&self, _sender: Option<&CommandSender>, prefix: &str) -> Vec<CommandSuggestion> {
        let snap = cache().rooms.clone();
        if snap.is_empty() {
            filter_prefix(["default"], prefix)
        } else {
            filter_prefix(snap.iter().map(String::as_str), prefix)
        }
    }
}

pub struct TeamArg;
impl CommandArgumentType for TeamArg {
    fn kind(&self) -> CommandArgumentKind {
        CommandArgumentKind::Word
    }
    fn parse(&self, raw: &str) -> Result<String, CommandArgumentError> {
        Ok(raw.trim().to_string())
    }
    fn suggest(&self, _sender: Option<&CommandSender>, prefix: &str) -> Vec<CommandSuggestion> {
        filter_prefix(["red", "blue", "green", "yellow"], prefix)
    }
}

pub struct CategoryArg;
impl CommandArgumentType for CategoryArg {
    fn kind(&self) -> CommandArgumentKind {
        CommandArgumentKind::Word
    }
    fn parse(&self, raw: &str) -> Result<String, CommandArgumentError> {
        Ok(raw.trim().to_string())
    }
    fn suggest(&self, _sender: Option<&CommandSender>, prefix: &str) -> Vec<CommandSuggestion> {
        filter_prefix(["match", "combat", "economy", "potion_trap", "room_ai", "feedback"], prefix)
    }
}

pub fn register_all_args(registrar: &mut dyn Registrar) {
    registrar.register_command_argument("horizon_bedwars:rule_key", RuleKeyArg);
    registrar.register_command_argument("horizon_bedwars:lang", LangArg);
    registrar.register_command_argument("horizon_bedwars:onoff", OnOffArg);
    registrar.register_command_argument("horizon_bedwars:map_id", MapIdArg);
    registrar.register_command_argument("horizon_bedwars:room_id", RoomIdArg);
    registrar.register_command_argument("horizon_bedwars:team", TeamArg);
    registrar.register_command_argument("horizon_bedwars:rule_cat", CategoryArg);
}

//! Automatic client-locale detection (`PlayerRef::locale` in Horizon 1230 / #31977),
//! persistent `/bw lang <auto|zh|en>` override, and centralized bilingual UI/chat helpers.
use crate::model::{GamePhase, TeamColor};
use mod_api::{ServerHost, Text};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LangPref {
    #[default]
    Auto,
    Zh,
    En,
}

impl LangPref {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" | "自动" => Some(Self::Auto),
            "zh" | "zh_cn" | "zh-cn" | "cn" | "chinese" | "中文" => Some(Self::Zh),
            "en" | "en_us" | "en-us" | "english" | "英文" => Some(Self::En),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Zh => "zh",
            Self::En => "en",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Zh,
    En,
}

impl Lang {
    pub fn from_locale(locale: Option<&str>) -> Self {
        match locale {
            Some(loc) if loc.trim().to_ascii_lowercase().starts_with("zh") => Self::Zh,
            Some(_) => Self::En,
            None => Self::En,
        }
    }
}

/// Resolves player language: manual override > client locale (`#31977`) > English fallback.
pub fn resolve_lang(host: &dyn ServerHost, pref: LangPref, uuid: u128) -> Lang {
    match pref {
        LangPref::Zh => Lang::Zh,
        LangPref::En => Lang::En,
        LangPref::Auto => {
            let loc = host.player(uuid).and_then(|p| p.locale(host));
            Lang::from_locale(loc.as_deref())
        }
    }
}

#[inline]
pub fn tr<'a>(lang: Lang, zh: &'a str, en: &'a str) -> &'a str {
    match lang {
        Lang::Zh => zh,
        Lang::En => en,
    }
}

pub fn team_name(lang: Lang, team: TeamColor) -> &'static str {
    match lang {
        Lang::Zh => team.display_zh(),
        Lang::En => team.display_en(),
    }
}

pub fn phase_label(lang: Lang, phase: GamePhase) -> &'static str {
    match (lang, phase) {
        (Lang::Zh, GamePhase::Waiting) => "等待中",
        (Lang::Zh, GamePhase::Countdown) => "倒计时",
        (Lang::Zh, GamePhase::Running) => "进行中",
        (Lang::Zh, GamePhase::Ending) => "结算中",
        (Lang::En, GamePhase::Waiting) => "Waiting",
        (Lang::En, GamePhase::Countdown) => "Countdown",
        (Lang::En, GamePhase::Running) => "Running",
        (Lang::En, GamePhase::Ending) => "Ending",
    }
}

pub fn death_reason(lang: Lang, dmg_type: &str) -> &'static str {
    match (lang, dmg_type) {
        (Lang::Zh, "minecraft:fall") => "摔死了",
        (Lang::En, "minecraft:fall") => "fell to their death",
        (Lang::Zh, "minecraft:explosion" | "minecraft:player_explosion") => "被炸飞了",
        (Lang::En, "minecraft:explosion" | "minecraft:player_explosion") => "was blown up",
        (Lang::Zh, "minecraft:fireball" | "minecraft:unattributed_fireball") => "被烈焰弹击中阵亡",
        (Lang::En, "minecraft:fireball" | "minecraft:unattributed_fireball") => "was fireballed",
        (Lang::Zh, "minecraft:out_of_world") => "掉入了虚空",
        (Lang::En, "minecraft:out_of_world") => "fell into the void",
        (Lang::Zh, "minecraft:arrow") => "被射中阵亡",
        (Lang::En, "minecraft:arrow") => "was shot",
        (Lang::Zh, "minecraft:in_fire" | "minecraft:on_fire" | "minecraft:lava") => "被烧死了",
        (Lang::En, "minecraft:in_fire" | "minecraft:on_fire" | "minecraft:lava") => "burned to death",
        (Lang::Zh, _) => "阵亡了",
        (Lang::En, _) => "died",
    }
}

/// Builds a clickable URL text component for `/bw bug` (validates `http(s)://` upstream).
pub fn link_text(label: &str, url: &str, color: &str) -> Text {
    let mut style = mod_api::text::TextStyle::default();
    style.color = Some(color.to_string());
    style.underlined = Some(true);
    style.italic = Some(false);
    style.click = Some(mod_api::text::TextClick::OpenUrl(url.to_string()));
    Text::literal(label).with_style(style)
}

/// Builds a click-to-copy diagnostic text component for `/bw bug`.
pub fn copy_text(label: &str, payload: &str, color: &str) -> Text {
    let mut style = mod_api::text::TextStyle::default();
    style.color = Some(color.to_string());
    style.underlined = Some(true);
    style.italic = Some(false);
    style.click = Some(mod_api::text::TextClick::CopyToClipboard(payload.to_string()));
    Text::literal(label).with_style(style)
}

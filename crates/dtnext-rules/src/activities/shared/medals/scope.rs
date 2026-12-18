//! 活动事件影响的勋章范围与基线需求。

use dtnext_rules_core::medal::{act44side, activity_template_shop};
use super::*;

#[derive(Clone, Copy)]
pub(crate) enum ActivityScope<'a> {
    Shop(&'a str),
    ArkOdc(&'a str),
    Newspaper(&'a str),
    Firework,
    Gunsmith,
    Informant,
    Act32SideRecruitment,
    Act44SideMissions,
    Act46SideMissions,
    Act55SideMissions,
    CasimirProgress,
    Act13Side,
    Tuning,
    Wolumonde,
    Dossoles,
    DeepSea,
    Act19Side,
    Siracusano,
    LoneTrail,
    Carving,
    Act45SideCharacter,
    Volcano,
}

impl ActivityScope<'_> {
    pub(crate) fn active(self, state: &mut PlayerState, pkg: &Package, now: i64) -> bool {
        match self {
            Self::Act19Side => crate::act19side::edition_at(pkg, now, true).is_some()
                && crate::act19side::entered(state),
            Self::Siracusano => crate::act21side::edition_at(pkg, now, true).is_some(),
            Self::LoneTrail => activity::act25side::edition_at(pkg, now, true).is_some(),
            _ => true,
        }
    }

    pub(crate) fn needs_baselines(self) -> bool {
        matches!(self, Self::Shop(_) | Self::Gunsmith | Self::Wolumonde | Self::Act19Side
            | Self::Siracusano | Self::LoneTrail | Self::Carving)
    }

    pub(crate) fn includes(
        self,
        pkg: &Package,
        def: &MedalDef,
        consumption: &activity_consumption::Targets,
    ) -> bool {
        match self {
            Self::ArkOdc(topic) => {
                def.template == ARKODC_VAR_MEDAL
                    && def.params.first().is_some_and(|id| id == topic)
            }
            Self::Newspaper(activity_id) => {
                matches!(
                    def.template.as_str(),
                    crate::act55side::MEDAL_ALL | crate::act55side::MEDAL_SCORE
                ) && def.params.first().is_some_and(|id| id == activity_id)
            }
            Self::Firework => def.template == crate::act38side::MEDAL_TEMPLATE
                || matches!(def.id.as_str(), "medal_activity_38side_02" | "medal_activity_38side_05"),
            Self::Informant => def.template == activity::act44side::MEDAL_TEMPLATE
                && !def.id.starts_with("medal_activity_27side_"),
            Self::Gunsmith => def.id.starts_with("medal_activity_42side_"),
            Self::Act32SideRecruitment => def.id == "medal_hidden_32side_01",
            Self::Act46SideMissions => matches!(
                def.id.as_str(), "medal_activity_46side_02" | "medal_activity_46side_04"
            ),
            Self::Act55SideMissions => matches!(
                def.id.as_str(), "medal_activity_55side_02" | "medal_activity_55side_05"
            ),
            Self::Act44SideMissions => act44side::is_mission_medal(&def.id),
            Self::CasimirProgress => matches!(
                def.id.as_str(),
                "medal_activity_13d5_07" | "medal_activity_13d5_08" | "medal_activity_13d5_09"
            ),
            Self::Act13Side => def.id.starts_with("medal_activity_13side_"),
            Self::Tuning => matches!(
                def.template.as_str(),
                crate::act29side::MEDAL_FORMS | crate::act29side::MEDAL_DAILY
            ) || matches!(def.id.as_str(), "medal_activity_29side_02" | "medal_activity_29side_05"),
            Self::Wolumonde => def.id.starts_with("medal_activity_11d0_"),
            Self::Dossoles => def.id.starts_with("medal_activity_12side_") && def.template != "ActivityCoinCost",
            Self::DeepSea => matches!(def.template.as_str(), "ActivityTechTreeActive" | "ActivityTreasureGain")
                || def.id == "medal_activity_17side_03",
            Self::Act19Side => def.id.starts_with("medal_activity_19side_"),
            Self::Siracusano => def.id.starts_with("medal_activity_21side_"),
            Self::LoneTrail => def.id.starts_with("medal_activity_25side_"),
            Self::Carving => def.template == crate::act35side::MEDAL_TEMPLATE,
            Self::Act45SideCharacter => def.id == "medal_hidden_45side_01",
            Self::Volcano => def.id.starts_with("medal_activity_27side_"),
            Self::Shop(shop) => {
                def.template == "ActivityCoinCost"
                    && ((shop == "shop_act11d0" && def.id == "medal_activity_11d0_09")
                        || (def.id == "medal_activity_12side_05" && crate::act12side::is_shop(shop))
                        || (shop == "shop_act13side" && def.id == "medal_activity_13side_06")
                        || (shop == crate::act17side::ORIGINAL_SHOP && def.id == "medal_activity_17side_04")
                        || (shop == "shop_act19side" && def.id == "medal_activity_19side_04")
                        || consumption.get(def).is_some_and(|policy| policy.has_original_shop(shop))
                        || (shop == "shop_act20side" && def.id == "medal_activity_20side_03")
                        || (shop == crate::act21side::economy::ORIGINAL_SHOP && def.id == "medal_activity_21side_04")
                        || (shop == dtnext_rules_core::activity::act25side::ORIGINAL_SHOP && def.id == "medal_activity_25side_03")
                        || (shop == "shop_act27side" && def.id == "medal_activity_27side_03")
                        || (shop == "shop_act29side" && def.id == "medal_activity_29side_03")
                        || def
                        .params
                        .first()
                        .and_then(|activity| activity_template_shop(pkg, activity))
                        == Some(shop))
            }
        }
    }
}

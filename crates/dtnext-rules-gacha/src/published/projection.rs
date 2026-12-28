use dtnext_rules_core::prelude::*;
use serde::Serialize;

use super::{Kind, Members, Projection, Published, Scope};
use crate::{
    character_rarity,
    native_text::{attain_char, rate_up_six, render, text},
    PoolInfo, FIVE_STAR, SIX_STAR,
};

impl Projection {
    pub(super) fn new(scope: Scope, members: Members) -> Self {
        Self {
            rule: Published {
                scope,
                kind: Kind::Plain,
            },
            members,
            rate_ups: Vec::new(),
            weights: Vec::new(),
            limited: Vec::new(),
            notes: Vec::new(),
        }
    }

    pub(super) fn rate_up(&mut self, rank: i64, ids: &[impl Serialize], share: f64) {
        if ids.is_empty() {
            return;
        }
        self.rate_ups.push(json!({
            "rarityRank": rank,
            "charIdList": ids,
            "count": ids.len(),
            "percent": share / ids.len() as f64,
        }));
    }

    pub(super) fn publish(
        mut self,
        package: &Package,
        pool: &PoolInfo,
    ) -> Option<(Value, Published)> {
        let classic = pool.rule_type.starts_with("CLASSIC") || pool.rule_type == "FESCLASSIC";
        // 三期详情的四星名单各少一人，仅修正对应窗口，不影响同日其他池的常驻名单。
        let omitted = match pool.pool_id.as_str() {
            "NORM_14_0_3" => Some("char_302_glaze"),
            "NORM_18_0_5" => Some("char_253_greyy"),
            "FESCLASSIC_73_0_1" => Some("char_4130_luton"),
            _ => None,
        };
        if let Some(id) = omitted {
            self.members.get_mut(&3)?.retain(|member| member != id);
        }
        self.validate_members(package, classic)?;
        let (groups, objects) = self.objects(pool, classic);
        let detail = json!({
            "gachaObjGroups": groups,
            "availCharInfo": {"perAvailList": tier_rows(&self.members)},
            "upCharInfo": {"perCharList": self.rate_ups},
            "limitedChar": self.limited,
            "weightUpCharInfoList": self.weights,
            "gachaObjList": objects,
        });
        Some((detail, self.rule))
    }

    fn validate_members(&mut self, package: &Package, classic: bool) -> Option<()> {
        for (rank, ids) in &mut self.members {
            ids.sort_unstable();
            ids.dedup();
            if ids.is_empty() {
                return None;
            }
            for id in ids {
                let row = package.character(id)?;
                if character_rarity(&row) != Some(*rank)
                    || !row.is_obtainable_operator(id)
                {
                    return None;
                }
                if classic {
                    let token = row.nonempty_str("ClassicPotentialItemId")?;
                    package.item(token)?;
                }
            }
        }
        (self.members.len() == 4).then_some(())
    }

    fn objects(&self, pool: &PoolInfo, classic: bool) -> (Value, Vec<Value>) {
        let family = match pool.rule_type.as_str() {
            "ATTAIN" => "跨年欢庆寻访",
            "CLASSIC_ATTAIN" => "跨年欢庆·中坚",
            "BACKFLOW" => "归航寻访",
            "LINKAGE" => match pool.pool_id.as_str() {
                "LINKAGE_17_0_1" | "LINKAGE_48_0_3" => "精英战术专家寻访",
                "LINKAGE_36_0_1" | "LINKAGE_74_0_3" => "狩猎凯旋干员寻访",
                "LINKAGE_48_0_1" => "特殊任务专家寻访",
                "LINKAGE_54_0_1" => "迷宫冒险干员寻访",
                "LINKAGE_65_0_1" => "梦中舞会人偶寻访",
                "LINKAGE_74_0_1" => "泡影迷踪干员寻访",
                "LINKAGE_77_0_1" => "圣城春日学生寻访",
                _ => "联动寻访",
            },
            _ if classic => "中坚寻访",
            _ if !self.limited.is_empty() => "限定寻访",
            _ => "标准寻访",
        };
        let scope = match self.rule.scope {
            Scope::Standard => "与标准寻访共享",
            Scope::Classic => "与中坚寻访共享",
            Scope::Pool => "仅在本期累计",
        };
        let rule = text(5, &format!(
            "前10次寻访至少获得一名五星或以上干员。六星基础出率2%，连续50次未获六星后，每次增加2个百分点，直至100%。保底次数{scope}，获得六星后重置。"
        ));
        let selection = match pool.rule_type.as_str() {
            "FESCLASSIC" => Some(("中坚甄选", 0, 1, 2)),
            "SPECIAL" => Some(("定向甄选", 6, 3, 4)),
            "BACKFLOW" => Some(("归航寻访", 8, 3, 4)),
            _ => None,
        };
        let mut objects = Vec::new();
        let title_type = selection.map_or(0, |(_, title_type, ..)| title_type);
        let heading_type = match pool.rule_type.as_str() {
            "ATTAIN" => 7,
            "BACKFLOW" => 8,
            _ => 0,
        };
        let heading = text(heading_type, &format!("该寻访为【{family}】"));
        if let Some((name, ..)) = selection {
            objects.push(text(title_type, &format!("{name}卡池介绍")));
            objects.extend(self.notes.iter().map(|note| text(5, note)));
            objects.push(text(1, "本期可选干员列表"));
            objects.push(render(if classic {
                "FES_CLASSIC_CHAR"
            } else {
                "SPECIAL_PICKUP_CHAR"
            }));
            objects.push(heading.clone());
            objects.push(rule.clone());
        }
        let start = objects.len();
        objects.push(text(title_type, "卡池干员列表"));
        objects.push(rate_up_six(family));
        let available = match self.rule.kind {
            Kind::Joint => "PICKUP_WITH_56",
            Kind::Front => {
                objects.push(text(1, "全部可能出现的6★干员"));
                objects.push(render("AVAIL_PROTRAIT_ONLY_6"));
                "AVAIL_CHAR_WITHOUT_6"
            }
            _ if selection.is_some() && !classic => "SPECIAL_PICKUP_AVAIL_CHAR",
            _ => "AVAIL_CHAR",
        };
        if matches!(pool.rule_type.as_str(), "ATTAIN" | "CLASSIC_ATTAIN") {
            objects.push(attain_char());
        } else if selection.is_some() || !self.rate_ups.is_empty() {
            objects.push(text(2, "出现概率上升"));
            objects.push(render(match pool.rule_type.as_str() {
                "FESCLASSIC" => "FES_CLASSIC_UP_CHAR",
                "SPECIAL" | "BACKFLOW" => "SPECIAL_PICKUP_SELECT_CHAR",
                _ if !self.limited.is_empty() => "UP_CHAR_WITH_LIMIT",
                _ => "UP_CHAR",
            }));
        }
        objects.push(text(1, if matches!(self.rule.kind, Kind::Front) {
            "全部可能出现的非6★干员"
        } else {
            "全部可能出现的干员"
        }));
        objects.push(render(available));
        objects.push(heading);
        objects.push(rule);
        match self.rule.kind {
            Kind::Double => objects.push(text(
                5,
                "本期累计150抽以后，下一个六星为本期双UP之一；累计300抽以后，下一个六星为另一名，各一次。",
            )),
            Kind::Single => objects.push(text(
                5,
                "连续150抽未获六星UP后，下一名六星为本期UP，仅一次。",
            )),
            _ => {}
        }
        if selection.is_none() {
            objects.extend(self.notes.iter().map(|note| text(5, note)));
        }
        if classic {
            objects.push(text(0, "【通用凭证】获取规则"));
            objects.push(render("IMAGE"));
        }
        let groups = selection.map_or(Value::Null, |(_, _, before, after)| json!([
            {"groupType":before, "startIndex":0, "endIndex":start},
            {"groupType":after, "startIndex":start, "endIndex":objects.len()},
        ]));
        (groups, objects)
    }
}

fn tier_rows(members: &Members) -> Vec<Value> {
    members
        .iter()
        .rev()
        .map(|(&rank, ids)| {
            let total = match rank {
                SIX_STAR => 0.02,
                FIVE_STAR => 0.08,
                3 => 0.5,
                _ => 0.4,
            };
            json!({"rarityRank": rank, "charIdList": ids, "totalPercent": total})
        })
        .collect()
}

use super::{counter_definition, MedalCounter, MedalGroups};
use crate::mission::activity_group;
use dtnext_data::Package;

impl MedalGroups {
    fn original<'a>(&'a self, pkg: &Package, now: i64, id: &str) -> Option<(&'a str, &'a str)> {
        let activities = self.activities.get(id)?;
        if activities.len() != 2 {
            return None;
        }
        let mut pair = activities.iter().map(String::as_str);
        let (a, b) = (pair.next()?, pair.next()?);
        let (first, rerun) = if pkg.activity_info(a)?.bool("IsReplicate")? { (b, a) } else { (a, b) };
        let replica = pkg.activity_info(rerun)?;
        (replica.bool("IsReplicate")? && now < replica.i64("StartTime")?).then_some((first, rerun))
    }

    // 同一枚章在复刻时换参数，战斗累计沿用同一计数键，任务则查当期任务组。
    pub(super) fn resolve_params(
        &self,
        pkg: &Package,
        now: i64,
        id: &str,
        template: &str,
        params: &mut [String],
    ) -> Option<MedalCounter> {
        // RS-TR-1 在两个期次都使用原关卡 ID。
        if id == "medal_activity_30side_09" && params.get(3).is_some_and(|s| s == "act30sre_tr01") {
            params[3] = "act30side_tr01".into();
        }
        let Some((first, rerun)) = self.original(pkg, now, id) else {
            return counter_definition(template, params);
        };
        match template {
            "MissionCompleteSome" => {
                if let [ids, target, ..] = params {
                    if id == "medal_activity_11d0_10" {
                        *ids = ids.replace("5sreActivity_", "11D0Activity_");
                    } else if let Some(group) = activity_group(pkg, first) {
                        let required = if first == "act20side" { 50 } else { group.mission_ids.len() };
                        *ids = group.mission_ids.join(";");
                        *target = required.to_string();
                    }
                }
            }
            "GotCharsBeforeTime" => {
                if let (Some(deadline), Some(end)) = (
                    params.get_mut(1), pkg.activity_info(first).and_then(|row| row.i64("RewardEndTime")),
                ) {
                    *deadline = end.to_string();
                }
            }
            "ActivityCoinCost" => {
                let mut counter = counter_definition(template, params)?;
                counter.target = crate::medal::activity_consumption::original_target(first);
                return Some(counter);
            }
            _ => {}
        }
        if let Some((index, value)) = original_threshold(id) {
            if let Some(target) = params.get_mut(index) {
                *target = value.to_string();
            }
        }
        let counter = counter_definition(template, params);
        if let Some(activity) = params.first_mut().filter(|s| s.as_str() == rerun) {
            *activity = first.to_owned();
        }
        if template == crate::activity::act46side::MEDAL_TEMPLATE {
            return counter_definition(template, params);
        }
        counter
    }
}

// 只有现行表覆盖掉的首开数值需要从首开存档及历期蚀刻章说明还原。
fn original_threshold(id: &str) -> Option<(usize, i64)> {
    Some(match id {
        "medal_activity_12d0_01" | "medal_activity_13d5_02" | "medal_activity_15d0_02"
        | "medal_activity_37side_10" => (2, 100),
        "medal_activity_16d5_02" => (1, 300),
        "medal_activity_18d0_02" | "medal_activity_18d3_02" => (3, 100),
        "medal_activity_12side_12" => (1, 10),
        "medal_activity_13side_04" => (1, 50),
        "medal_activity_27side_05" => (1, 500_000),
        "medal_activity_28side_06" => (2, 300),
        "medal_activity_29side_06" => (1, 20),
        "medal_activity_30side_09" => (2, 80),
        "medal_activity_38side_07" => (3, 200),
        "medal_activity_40side_10" => (2, 15),
        "medal_activity_40side_105" | "medal_activity_44side_10" => (2, 30),
        "medal_activity_44side_05" => (1, 175_000),
        "medal_activity_44side_105" => (2, 50),
        _ => return None,
    })
}

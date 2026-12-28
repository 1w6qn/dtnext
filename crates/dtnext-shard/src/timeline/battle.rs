use super::Reward;
use dtnext_rules::battle::{
    continuous::AutoDeploy, CAMPAIGN_DIAMOND_ID, CAMPAIGN_DIAMOND_TYPE, GOLD_ID, GOLD_TYPE,
};
use dtnext_rules::{
    GrantedItem, StandardBattleFinishOutcome, StandardBattleStartOutcome, TrainingGroundFinish,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Phase {
    Start,
    Finish,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Battle {
    pub(super) phase: Phase,
    pub(super) stage_id: Option<String>,
    #[serde(default, skip_serializing)]
    pub(super) rules: Vec<String>,
    facts: Value,
    #[serde(default, skip_serializing)]
    pub(super) rewards: Vec<Reward>,
    #[serde(default, skip_serializing)]
    pub(super) truncated: bool,
}

impl Battle {
    fn new(phase: Phase, stage_id: Option<String>, rules: Vec<String>, facts: Value) -> Box<Self> {
        Box::new(Self {
            phase,
            stage_id,
            rules,
            facts,
            rewards: Vec::new(),
            truncated: false,
        })
    }

    pub(crate) fn training_start(stage: Option<&str>) -> Box<Self> {
        Self::new(
            Phase::Start,
            stage.map(|id| id.trim().to_owned()),
            vec!["训练场已开放，已保存战斗凭证".into()],
            json!({}),
        )
    }

    pub(crate) fn training_finish(out: &TrainingGroundFinish) -> Box<Self> {
        let mut trace = Self::new(
            Phase::Finish,
            out.stage_id.clone(),
            vec!["训练场战报与开战凭证匹配".into()],
            json!({"首通": out.first}),
        );
        for item in &out.items {
            trace.add("训练场首通", &item.id, item.count, &item.ty);
        }
        trace
    }

    pub(crate) fn start(start: &StandardBattleStartOutcome, mode: Option<AutoDeploy>) -> Box<Self> {
        let mut facts = json!({
            "关卡理智费用": start.ap_charged,
            "演习券消耗": start.practice_cost,
            "理智保护": start.is_ap_protect != 0,
        });
        let mut rules = vec!["通过开战检查，已保存战斗凭证".into()];
        if let Some(mode) = mode {
            let (name, count) = match mode {
                AutoDeploy::Continuous(n) => ("连续代理", n),
                AutoDeploy::Multiple(n) => ("代理指挥+", n),
            };
            facts["计划场次"] = json!(count);
            rules.push(name.to_owned());
        }
        Self::new(Phase::Start, Some(start.stage_id.clone()), rules, facts)
    }

    // 在连续代理拼接前取本场结果。普通奖励列表已合入常规掉落，不能再把两份相加。
    pub(crate) fn finish(out: &StandardBattleFinishOutcome) -> Box<Self> {
        let mut trace = Self::new(
            Phase::Finish,
            out.stage_id.clone(),
            out.evidence
                .rules
                .iter()
                .map(|name| (*name).to_owned())
                .collect(),
            json!({
                "关卡评级": out.complete_state, "击杀": out.kills, "首通": out.first_clear,
                "通关计数增量": out.complete_times_delta, "经验": out.exp_gain,
                "龙门币": out.gold_gain, "信赖": out.favor_gain,
                "本场回执返还理智": out.ap_fail_return,
            }),
        );
        if let Some(ap) = out.evidence.ap_spent {
            trace.facts["计入任务的理智消耗"] = json!(ap);
        }
        if out.evidence.runs > 0 {
            trace.facts["实际场次"] = json!(out.evidence.runs);
        }
        if out.campaign && !out.is_practice {
            trace.facts["剿灭结算前额度"] = json!(out.campaign_fee_before);
            trace.facts["剿灭结算后额度"] = json!(out.campaign_fee_after);
            if out.campaign_gained > 0 {
                trace.add(
                    "剿灭合成玉",
                    CAMPAIGN_DIAMOND_ID,
                    out.campaign_gained,
                    CAMPAIGN_DIAMOND_TYPE,
                );
            }
        }
        if let Some(points) = &out.evidence.trial_points {
            trace.add("联锁试炼积分", &points.id, points.count, &points.item_type);
        }
        if out.six_star_gain != 0 {
            trace.facts["六星关卡积分增量"] = json!(out.six_star_gain);
        }
        if let Some(stats) = &out.drop_coverage {
            for (name, count) in [
                ("掉落采样", stats.sampled),
                ("掉落未配置", stats.unconfigured),
                ("掉落不可用", stats.unavailable),
                ("掉落无覆盖", stats.uncovered),
                ("掉落版本不匹配", stats.incompatible),
            ] {
                if count != 0 {
                    trace.facts[name] = json!(count);
                }
            }
        }
        for (hit, rule) in [
            (out.six_star_extra.is_some(), "模拟作战"),
            (out.is_replay, "代理作战"),
            (out.auto_replay_cancelled, "代理中途取消"),
            (out.assist_friend, "使用助战"),
            (out.campaign, "剿灭作战"),
            (out.evidence.trial_points.is_some(), "联锁竞赛试炼结算"),
            (out.year5_settled, "五周年活动进度或加成"),
            (out.story_collection, "故事集活动结算"),
            (out.fifth_anniv_settled, "慈悲灯塔活动结算"),
            (out.mainline_bp, "主线奖励进度"),
            (!out.equip_missions.is_empty(), "推进模组任务"),
            (!out.unlock_stages.is_empty(), "解锁后续关卡"),
        ] {
            if hit {
                trace.rules.push(rule.to_owned());
            }
        }
        if out.gold_gain > 0 {
            trace.add("基础收益", GOLD_ID, out.gold_gain, GOLD_TYPE);
        }
        for (source, items) in [
            ("首次奖励", &out.first_rewards),
            ("常规掉落", &out.drop_rewards),
            ("特殊掉落", &out.unusual_rewards),
            ("额外掉落", &out.additional_rewards),
            ("家具奖励", &out.furniture_rewards),
            ("狩猎常规", &out.act24side.regular),
            ("狩猎首次", &out.act24side.first),
            ("狩猎餐食", &out.act24side.meal),
        ] {
            for GrantedItem { id, count, ty } in items {
                trace.add(source, id, *count, ty);
            }
        }
        if let Some(item) = &out.item_return {
            trace.add("返还", &item.id, item.count, &item.ty);
        }
        trace
    }

    fn add(&mut self, source: &str, id: &str, count: i64, kind: &str) {
        if self.rewards.len() == dtnext_state::ExecutionEvidence::MAX_GRANTS
            || id.len() + kind.len() > 256
        {
            self.truncated = true;
            self.facts["奖励明细已截断"] = json!(true);
            return;
        }
        self.rewards.push(Reward {
            source: source.to_owned(),
            id: id.to_owned(),
            count,
            kind: kind.to_owned(),
        });
    }
}

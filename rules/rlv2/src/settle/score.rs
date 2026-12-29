use super::*;

// DTNext 本地基础计分；难度倍率单独读取当前主题的 Difficulties。
pub(super) struct BaseScoring;

impl BaseScoring {
    const FLOOR: [i64; 8] = [0, 30, 80, 150, 270, 400, 550, 650];
    const ROGUE_6_FLOOR: [i64; 7] = [0, 40, 80, 150, 270, 400, 550];
    const STEP: i64 = 1;
    const NORMAL_BATTLE: i64 = 10;
    const ELITE_BATTLE: i64 = 20;
    const BOSS_BATTLE: i64 = 30;
    const ITEM: i64 = 5;
    const RECRUIT: i64 = 2;
    pub(super) const ROGUE_5_SPECIAL_DISPLAY_EFFICIENCY: f64 = 1.2000000000000002;

    fn breakdown(floors: FloorScore, zones: i64, statistics: &RunStatistics) -> [[i64; 2]; 7] {
        let grid = matches!(floors, FloorScore::Grid);
        let counts = statistics.score_counts(grid);
        let floors: &[i64] = if grid { &Self::ROGUE_6_FLOOR } else { &Self::FLOOR };
        let tier = zones.clamp(0, floors.len() as i64 - 1);
        let mut detail = [[0, 0]; 7];
        detail[0] = [tier, floors[tier as usize]];
        for ((row, n), weight) in detail[1..].iter_mut().zip(counts).zip([
            Self::STEP, Self::NORMAL_BATTLE, Self::ELITE_BATTLE, Self::BOSS_BATTLE, Self::ITEM, Self::RECRUIT,
        ]) {
            let n = n.max(0);
            *row = [n, n.saturating_mul(weight)];
        }
        detail
    }
}

pub(super) fn buff_score_cap(pkg: &Package, theme: &str) -> Option<i64> {
    let detail = pkg.rogue_detail(theme)?;
    let total = detail.table("DetailConst")?.i64("OuterBuffTokenSum")?;
    let ratio = detail.table("GameConst")?.i64("GpScoreRatio")?;
    if total <= 0 || ratio <= 0 {
        return None;
    }
    i32::try_from(total.checked_mul(ratio)?).ok().map(i64::from)
}

pub(super) fn advance_buff_score(before: i64, gain: i64, cap: Option<i64>) -> i64 {
    cap.map_or(before, |cap| before.saturating_add(gain).min(cap))
}

pub(super) const PENDING_SCORE: &[&str] = &["rlv2", "run", "pendingScore"];

/// GAME_SETTLE 生成时固定本局得分与应得样本。实际入账仍取兑现时的余额和上限。
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct ScorePlan {
    pub(super) detail: [[i64; 2]; 7],
    factor: f64,
    pub(super) score: i64,
    efficiency: f64,
    pub(super) samples: i64,
}

pub(super) struct SampleGrant {
    calculated: i64,
    pub(super) from: i64,
    pub(super) to: i64,
}

impl SampleGrant {
    pub(super) fn new(policy: SettlementPolicy<'_>, calculated: i64, from: i64, cap: i64) -> Self {
        let gain = if policy.credits_regular_samples() { calculated } else { 0 };
        Self { calculated, from, to: from.saturating_add(gain).min(cap).max(from) }
    }

    fn credited(&self) -> i64 {
        self.to - self.from
    }

    pub(super) fn report(&self, policy: SettlementPolicy<'_>) -> Value {
        // 2047、2125 与萨卡兹四局在上限处 from == to，仍显示完整的理论收益。
        let count = if policy.reports_applied_sample_count() { self.credited() } else { self.calculated };
        json!({ "cnt": count, "from": self.from, "to": self.to })
    }
}

impl ScorePlan {
    pub(super) fn capture(
        state: &mut PlayerState, pkg: &Package, policy: SettlementPolicy<'_>, grade: i64,
        input: ScoreInput<'_>, statistics: &RunStatistics,
    ) -> RuleResult<Self> {
        let theme = policy.topic.id();
        let rules = policy.rules();
        // 换层后到首个节点前，trace 尚未包含已进入的新层。
        let passed = statistics.passed_zones.saturating_add(i64::from(input.success == 1));
        let zones = rules.hooks.score_zones(state, &input, passed);
        let detail = BaseScoring::breakdown(rules.floors, zones, statistics);
        let factor = score_factor(pkg, theme, policy.mode, grade)?;
        let raw = detail.iter().fold(0i64, |sum, row| sum.saturating_add(row[1]));
        let score = factor.apply(raw);
        let outer = state.get(&["rlv2", "outer", theme]).unwrap_or_default();
        let (efficiency, samples) = rules.hooks
            .sample_multiplier(state, pkg, input.current, &outer, policy.mode)?.apply(score);
        Ok(Self { detail, factor: factor.display, score, efficiency, samples })
    }

    pub(super) fn report(self, policy: SettlementPolicy<'_>, samples: &SampleGrant, points: i64) -> Value {
        json!({
            "detail": self.detail, "scoreFactor": factor_json(self.factor),
            "score": self.score, "buff": self.efficiency,
            "bp": samples.report(policy),
            "gp": 0, "gpChange": [points, points],
        })
    }
}

struct ScoreFactor {
    display: f64,
    exact_hundredths: Option<i64>,
}

impl ScoreFactor {
    fn from_row(row: Record<'_>) -> Option<Self> {
        let display = factor_f64(row.f32("ScoreFactor")?);
        let exact_hundredths = row.i64("BpValue").and_then(|value| value.checked_add(100))
            .filter(|&rate| rate >= 0 && display == rate as f64 / 100.0);
        Some(Self { display, exact_hundredths })
    }

    pub(super) fn apply(&self, raw: i64) -> i64 {
        if let Some(rate) = self.exact_hundredths {
            let score = (i128::from(raw) * i128::from(rate)).div_euclid(100);
            return i64::try_from(score).unwrap_or(i64::MAX);
        }
        (raw as f64 * self.display).floor() as i64
    }
}

fn score_factor(pkg: &Package, theme: &str, mode: &str, mode_grade: i64) -> RuleResult<ScoreFactor> {
    RuleError::reject_if(!matches!(mode, "NORMAL" | "EASY" | "HARD" | "MONTH_TEAM" | "CHALLENGE"),
        "未知集成战略模式没有结算倍率")?;
    pkg.rogue_detail(theme)
        .and_then(|detail| common::difficulty(&detail, mode, mode_grade))
        .and_then(ScoreFactor::from_row)
        .ok_or_else(|| RuleError::bad_request(format!("当前原包没有 {theme}/{mode}/{mode_grade} 对应的结算倍率")))
}

/// f32 内容包数值 → f64，用最短十进制串解析，避免 1.2f32 变成 1.2000000476837158。
fn factor_f64(value: f32) -> f64 {
    value.to_string().parse::<f64>().unwrap_or(value as f64)
}

/// 整数值的倍率按整数下发（官方 706 是 "scoreFactor":0 而不是 0.0）。
fn factor_json(factor: f64) -> Value {
    if factor.fract() == 0.0 {
        json!(factor as i64)
    } else {
        json!(factor)
    }
}

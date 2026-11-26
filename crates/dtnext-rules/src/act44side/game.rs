use serde::{Deserialize, Serialize};

use crate::random::next_u64;
use crate::RuleError;

use super::content::Activity;

const ENTRY: i64 = 0;
const CHOICE: i64 = 1;
const CHOICE_END: i64 = 2;
const BEFORE_SINGLE_RESULT: i64 = 3;
pub(super) const SINGLE_RESULT: i64 = 4;
pub(super) const RESULT: i64 = 5;
pub(super) const BEGINNER: &str = "citizen_beginner";

const CUSTOMERS_PER_DAY: usize = 3;
const INSIGHTS_PER_DAY: i64 = 3;
const TRUST_RECOMMENDED: i64 = 68;
const TRUST_MAX: i64 = 100;
const ATTENTION_RECOMMENDED: i64 = 50;
const ATTENTION_MAX: i64 = 114;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Game {
    pub state: i64,
    customer_list: Vec<i64>,
    cur_customer: usize,
    news_id: String,
    customer_id: String,
    round: i64,
    boom: bool,
    tag_id: String,
    basic_income: i64,
    customer_line: Option<String>,
    keeper_line: Option<String>,
    insight_times: i64,
    insight: Option<Insight>,
    trade_info: Trade,
    pub settle: Vec<Settlement>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Trade {
    trust: i64,
    attention: i64,
    #[serde(default)]
    patience: i64,
    choices: Vec<String>,
    last_choice: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Insight {
    #[serde(rename = "trustRE")]
    trust_recommended: i64,
    #[serde(rename = "trustMAX")]
    trust_max: i64,
    #[serde(rename = "attentionRE")]
    attention_recommended: i64,
    #[serde(rename = "attentionMAX")]
    attention_max: i64,
    #[serde(default, rename = "patienceRE")]
    patience_recommended: i64,
    #[serde(default, rename = "patienceMAX")]
    patience_max: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Settlement {
    pub customer_id: String,
    pub tag_id: String,
    success: bool,
    success_rate: f64,
    income_rate: f64,
    income: i64,
}

impl Game {
    pub fn start(activity: &Activity, day: i64, rng: &mut u64) -> Result<Self, RuleError> {
        let training = day == 0;
        let mut customer_list = vec![0; if training { 1 } else { CUSTOMERS_PER_DAY }];
        if !training && sample(rng, CUSTOMERS_PER_DAY) == 0 {
            customer_list[sample(rng, CUSTOMERS_PER_DAY)] = 1;
        }
        let mut game = Self {
            state: ENTRY,
            customer_list,
            cur_customer: 0,
            news_id: if training {
                String::new()
            } else {
                pick(rng, &activity.news).clone()
            },
            customer_id: String::new(),
            round: 0,
            boom: false,
            tag_id: String::new(),
            basic_income: 0,
            customer_line: None,
            keeper_line: None,
            insight_times: INSIGHTS_PER_DAY,
            insight: None,
            trade_info: Trade::default(),
            settle: Vec::new(),
        };
        game.deal(activity, training, rng)?;
        Ok(game)
    }

    pub fn advance(
        &mut self,
        activity: &Activity,
        training: bool,
        rng: &mut u64,
    ) -> Result<(), RuleError> {
        match self.state {
            ENTRY => self.enter_choice(activity, training, rng)?,
            CHOICE_END => {
                self.round += 1;
                self.insight = None;
                self.enter_choice(activity, training, rng)?;
            }
            CHOICE if training => return Err(RuleError::bad_request("请完成试营业引导")),
            CHOICE | BEFORE_SINGLE_RESULT => self.settle_customer(activity, rng)?,
            SINGLE_RESULT => {
                if self.cur_customer + 1 < self.customer_list.len() {
                    self.cur_customer += 1;
                    self.deal(activity, training, rng)?;
                } else {
                    self.state = RESULT;
                }
            }
            _ => return Err(RuleError::bad_request("当前阶段无法推进")),
        }
        Ok(())
    }

    pub fn select(
        &mut self,
        activity: &Activity,
        index: i64,
        training: bool,
        rng: &mut u64,
    ) -> Result<(), RuleError> {
        if matches!(self.state, CHOICE_END | BEFORE_SINGLE_RESULT) {
            return Ok(());
        }
        if self.state != CHOICE {
            return Err(RuleError::bad_request("当前阶段无法选择相谈策略"));
        }
        let id = usize::try_from(index)
            .ok()
            .and_then(|index| self.trade_info.choices.get(index))
            .ok_or_else(|| RuleError::bad_request("相谈策略下标无效"))?;
        let choice = activity
            .choices
            .get(id)
            .ok_or_else(|| RuleError::internal("相谈策略已不在内容包中"))?;
        let news = self.news_id.as_str();
        self.trade_info.trust += adjust_gain(choice.trust, news, "news_06");
        self.trade_info.attention += adjust_gain(choice.attention, news, "news_05");
        self.trade_info.patience = self.trade_info.patience.max(self.round) + choice.patience;
        self.keeper_line = id.strip_prefix("dialogue_").and_then(|suffix| {
            dialog(
                rng,
                &activity.keeper_lines,
                &format!("shopkeeper_dialogue{suffix}_"),
            )
        });
        self.trade_info.last_choice = Some(id.clone());
        self.trade_info.choices.clear();
        self.boom = if training {
            self.round >= activity.beginner_dialogue_round
        } else {
            self.trade_info.patience >= self.profile()?.impatient_round
        };
        self.state = if self.boom {
            BEFORE_SINGLE_RESULT
        } else {
            CHOICE_END
        };
        Ok(())
    }

    pub fn use_insight(&mut self) -> Result<(), RuleError> {
        if self.state != CHOICE {
            return Err(RuleError::bad_request("当前阶段无法望气"));
        }
        if self.insight.is_none() {
            if self.insight_times <= 0 {
                return Err(RuleError::bad_request("今日望气次数已用完"));
            }
            self.insight = Some(self.thresholds()?);
            self.insight_times -= 1;
        }
        Ok(())
    }

    pub fn income(&self) -> i64 {
        self.settle
            .iter()
            .fold(0i64, |sum, row| sum.saturating_add(row.income))
    }

    fn deal(
        &mut self,
        activity: &Activity,
        training: bool,
        rng: &mut u64,
    ) -> Result<(), RuleError> {
        let special = self.customer_list.get(self.cur_customer) == Some(&1);
        (self.customer_id, self.tag_id) = if training {
            (BEGINNER.to_owned(), String::new())
        } else if special {
            (
                pick(rng, &activity.special_customers).clone(),
                activity.special_tag.clone(),
            )
        } else {
            (
                draw_regular(activity, &self.news_id, rng).to_owned(),
                pick(rng, &activity.tags).clone(),
            )
        };
        self.state = ENTRY;
        self.round = 0;
        self.boom = false;
        self.basic_income = self.profile()?.deposit;
        self.customer_line = dialog(
            rng,
            &activity.customer_lines,
            &format!("{}_entrance_", self.customer_id),
        );
        self.keeper_line = None;
        self.insight = None;
        self.trade_info = Trade::default();
        Ok(())
    }

    fn enter_choice(
        &mut self,
        activity: &Activity,
        training: bool,
        rng: &mut u64,
    ) -> Result<(), RuleError> {
        let mut options: Vec<&String> = activity.choices.keys().collect();
        if training {
            let pair = if self.round == 0 {
                ["dialogue_c", "dialogue_b"]
            } else {
                ["dialogue_a", "dialogue_d"]
            };
            self.trade_info.choices = pair
                .into_iter()
                .map(|id| activity.choices.get_key_value(id).map(|(id, _)| id.clone()))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| RuleError::internal("缺少试营业相谈策略"))?;
        } else {
            let first = options.swap_remove(sample(rng, options.len()));
            self.trade_info.choices = vec![first.clone(), (*pick(rng, &options)).clone()];
        }
        self.trade_info.last_choice = None;
        self.keeper_line = None;
        let patience = if training {
            activity.beginner_dialogue_round
        } else {
            activity.patience_dialogue_round
        };
        if self.round > 0 {
            let phase = if self.round < patience {
                "highPatience"
            } else {
                "lowPatience"
            };
            self.customer_line = dialog(
                rng,
                &activity.customer_lines,
                &format!("{}_{phase}_", self.customer_id),
            );
        }
        self.state = CHOICE;
        Ok(())
    }

    fn settle_customer(&mut self, activity: &Activity, rng: &mut u64) -> Result<(), RuleError> {
        let profile = self.profile()?;
        let trust = if self.boom {
            0
        } else {
            self.trade_info.trust + profile.trust
        };
        let attention = self.trade_info.attention + profile.attention;
        let chance = trust.clamp(0, TRUST_MAX);
        let success = (sample(rng, TRUST_MAX as usize) as i64) < chance;
        let rate = income_rate(attention);
        let bonus = if success {
            activity.success_multiplier
        } else {
            1
        };
        self.settle.push(Settlement {
            customer_id: self.customer_id.clone(),
            tag_id: self.tag_id.clone(),
            success,
            success_rate: chance as f64,
            income_rate: rate as f64 / 10.0,
            income: self.basic_income * rate * bonus / 10,
        });
        self.customer_line = dialog(
            rng,
            &activity.customer_lines,
            &format!("{}_normalDeal_", self.customer_id),
        );
        let keeper_phase = if self.boom {
            "lowPatience"
        } else if trust < TRUST_RECOMMENDED {
            "lowTrust"
        } else if attention < ATTENTION_RECOMMENDED {
            "lowAttention"
        } else if attention >= ATTENTION_MAX {
            "highAttention"
        } else {
            "highTrust"
        };
        self.keeper_line = dialog(
            rng,
            &activity.keeper_lines,
            &format!("shopkeeper_{keeper_phase}_"),
        )
        .or_else(|| dialog(rng, &activity.keeper_lines, "shopkeeper_normalDeal_"));
        self.insight = Some(self.thresholds()?);
        self.state = SINGLE_RESULT;
        Ok(())
    }

    fn thresholds(&self) -> Result<Insight, RuleError> {
        let profile = self.profile()?;
        Ok(Insight {
            trust_recommended: TRUST_RECOMMENDED - profile.trust,
            trust_max: TRUST_MAX - profile.trust,
            attention_recommended: ATTENTION_RECOMMENDED - profile.attention,
            attention_max: ATTENTION_MAX - profile.attention,
            patience_recommended: profile.impatient_round - 1,
            patience_max: profile.impatient_round,
        })
    }

    fn profile(&self) -> Result<Profile, RuleError> {
        // 原版《PRTS御影手记》r402566 的实测客人、性格和快讯参数。
        let (deposit, impatient_round, trust, attention) = match self.customer_id.as_str() {
            BEGINNER => (360, 2, 0, 30),
            "citizen" | "citizenFemale" => (300, 11, 0, 0),
            "fans" | "fansFemale" => (450, 10, 0, 10),
            "punk" => (450, 8, 30, 10),
            "yakuza" | "yakuzaFemale" => (900, 10, -10, 10),
            "businessmen" => (1200, 9, -20, -5),
            "yakuzaheiress" => (1000, 8, 0, -10),
            "policeman" => (600, 9, 0, 10),
            "haruka" => (800, 10, 10, 10),
            "hoshiguma" => (700, 11, 20, -10),
            _ => return Err(RuleError::internal("未知的相谈室客人")),
        };
        let (extra_deposit, extra_round, extra_trust, extra_attention) = match self.tag_id.as_str()
        {
            "friendly" => (0, 2, 0, 0),
            "sly" => (-30, 0, -10, 20),
            "passionate" => (60, 0, 0, 10),
            "picky" => (30, 1, 0, -10),
            "busy" => (60, -2, 0, 0),
            "shy" => (30, -1, 15, 0),
            "calm" => (-60, 1, -10, -10),
            _ => (0, 0, 0, 0),
        };
        Ok(Profile {
            deposit: deposit + extra_deposit,
            impatient_round: impatient_round + extra_round + i64::from(self.news_id == "news_02"),
            trust: trust + extra_trust + if self.news_id == "news_03" { 10 } else { 0 },
            attention: attention + extra_attention + if self.news_id == "news_04" { 10 } else { 0 },
        })
    }
}

struct Profile {
    deposit: i64,
    impatient_round: i64,
    trust: i64,
    attention: i64,
}

fn adjust_gain(value: i64, news: &str, strong_news: &str) -> i64 {
    if news == strong_news {
        value
            + match value {
                8 => 1,
                16 => 3,
                24 => 4,
                _ => 0,
            }
    } else if news == "news_01" {
        value
            + match value {
                16 => 1,
                24 => 2,
                _ => 0,
            }
    } else {
        value
    }
}

fn income_rate(attention: i64) -> i64 {
    // 下界依次对应 ×1.3 至 ×5.0，零及负兴味保留 ×1.0。
    const THRESHOLDS: [i64; 38] = [
        1, 2, 3, 4, 6, 8, 10, 12, 14, 17, 20, 23, 27, 31, 35, 39, 43, 48, 53, 58, 64, 70, 76, 82,
        88, 94, 102, 109, 117, 125, 133, 141, 149, 158, 167, 176, 186, 196,
    ];
    if attention <= 0 {
        10
    } else {
        12 + THRESHOLDS.partition_point(|min| *min <= attention) as i64
    }
}

fn draw_regular<'a>(activity: &'a Activity, news: &str, rng: &mut u64) -> &'a str {
    let favored: &[&str] = match news {
        "news_07" => &["fans", "fansFemale"],
        "news_08" => &["yakuza", "yakuzaFemale"],
        "news_09" => &["punk"],
        "news_10" => &["businessmen"],
        _ => &[],
    };
    let total = activity.customers.len() + favored.len();
    let index = sample(rng, total);
    activity
        .customers
        .get(index)
        .map_or_else(|| favored[index - activity.customers.len()], String::as_str)
}

fn sample(rng: &mut u64, size: usize) -> usize {
    (next_u64(rng) % size as u64) as usize
}

fn pick<'a, T>(rng: &mut u64, values: &'a [T]) -> &'a T {
    &values[sample(rng, values.len())]
}

fn dialog(rng: &mut u64, choices: &[String], prefix: &str) -> Option<String> {
    let matches: Vec<&String> = choices
        .iter()
        .filter(|line| {
            line.get(..prefix.len())
                .is_some_and(|key| key.eq_ignore_ascii_case(prefix))
        })
        .collect();
    (!matches.is_empty()).then(|| (*pick(rng, &matches)).clone())
}

/// 旧客户端的签到参数在具体活动规则使用时校验。缺失或类型不符均投影为 `None`。
#[derive(Debug)]
pub enum CheckinAction {
    CheckIn {
        activity_id: Option<String>,
        index: Option<i64>,
        dyn_opt: Option<String>,
    },
    LoginReward {
        activity_id: Option<String>,
    },
    PrayReward {
        activity_id: Option<String>,
        pray_array: Option<Vec<Option<i64>>>,
    },
    GridGacha {
        activity_id: Option<String>,
    },
    GridGachaV2 {
        activity_id: Option<String>,
    },
    UniqueLoginReward {
        activity_id: Option<String>,
    },
    FlipRaffle {
        activity_id: Option<String>,
        position: Option<i64>,
    },
    FlipGrandReward {
        activity_id: Option<String>,
    },
    FloatParade {
        activity_id: String,
        strategy: i64,
    },
    SwitchReward {
        activity_id: Option<String>,
        reward: Option<String>,
    },
    AllPlayerCheckIn {
        activity_id: Option<String>,
        index: Option<i64>,
    },
    AllPlayerSync {
        activity_id: Option<String>,
    },
    AllPlayerBehaviorReward {
        activity_id: Option<String>,
        all_behavior_id: Option<String>,
    },
    VersusSign {
        act_id: Option<String>,
        taste_choice: Option<i64>,
    },
    VideoReward {
        activity_id: Option<String>,
        index: Option<i64>,
    },
    CheckInReward {
        activity_id: Option<String>,
        index: Option<i64>,
        is_festival: Option<i64>,
    },
    BlessReward {
        activity_id: Option<String>,
        index: Option<i64>,
        is_festival: Option<i64>,
    },
    ChangeFestivalChar {
        activity_id: Option<String>,
        index: Option<i64>,
        new_char: Option<String>,
    },
    AccessReward {
        activity_id: Option<String>,
    },
    RewardOnlyClaim {
        activity_id: Option<String>,
        pool_id: Option<String>,
    },
    RewardOnlyChoice {
        activity_id: Option<String>,
        pool_id: Option<String>,
    },
    Year5Reward {
        activity_id: String,
        reward_count: i64,
    },
    OpenServerCheckIn {
        index: Option<i64>,
    },
    OpenServerMilestone {
        levels: Option<Vec<i64>>,
    },
}

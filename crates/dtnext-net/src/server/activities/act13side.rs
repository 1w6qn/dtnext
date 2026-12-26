use dtnext_contract::request;
use dtnext_rules::act13side::DailyMissionRandom;
use serde::Deserialize;

#[derive(Deserialize)]
struct SearchReward {
    id: Option<String>,
    #[serde(rename = "type")]
    item_type: Option<String>,
}

pub(crate) fn daily_mission_random(
    req: request::Act13SideDailyMissionSearchRequest,
) -> Option<DailyMissionRandom> {
    let reward = serde_json::from_value::<Option<SearchReward>>(req.reward).ok()?;
    let (reward_id, reward_type) = reward.map(|reward| (reward.id, reward.item_type)).unwrap_or_default();
    Some(DailyMissionRandom {
        activity_id: req.activity_id,
        org_id: req.org_id,
        reward_id,
        reward_type,
    })
}

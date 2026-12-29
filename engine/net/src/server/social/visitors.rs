use super::*;

#[derive(serde::Deserialize)]
pub(super) struct BuildingVisitors {
    pub(super) share: i64,
    pub(super) recent: BTreeMap<String, i64>,
    pub(super) sharing: BTreeMap<String, i64>,
}

pub(super) async fn building_visitor_snapshot(
    state: &ServerState,
    uid: &str,
    now: i64,
) -> Result<BuildingVisitors, PlayerResponse> {
    let value = social_command(
        state,
        uid,
        now,
        "buildingVisitors",
        Value::Null,
        false,
    )
    .await?;
    serde_json::from_value(value.data).map_err(|_| service_unavailable())
}

fn building_visitor_records(visitors: &BTreeMap<String, i64>) -> Vec<(&str, i64)> {
    let mut records: Vec<_> = visitors.iter().map(|(uid, &ts)| (uid.as_str(), ts)).collect();
    records.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    records
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct BuildingCard {
    pub(super) uid: String,
    nick_name: String,
    nick_number: String,
    level: i64,
    secretary: String,
    secretary_skin_id: String,
    secretary_skin_sp: bool,
    avatar: Value,
}

pub(super) async fn recent_visitors(
    state: &ServerState,
    now: i64,
    visitors: &BTreeMap<String, i64>,
) -> Result<String, PlayerResponse> {
    let profiles = building_visitor_profiles(state, now, visitors).await?;
    let entries = profiles.iter().map(|(profile, ts)| recent_visitor_entry(profile, *ts)).collect();
    Ok(Value::Array(entries).to_string())
}

pub(super) async fn building_visitor_profiles(
    state: &ServerState,
    now: i64,
    visitors: &BTreeMap<String, i64>,
) -> Result<Vec<(BuildingCard, i64)>, PlayerResponse> {
    let visitors = building_visitor_records(visitors);
    let profiles = social_profiles(state, now, visitors.iter().map(|(uid, _)| *uid)).await?;
    profiles
        .into_iter()
        .zip(&visitors)
        .map(|(profile, (_, ts))| {
            dtnext_json::from_slice(&profile)
                .map(|profile| (profile, *ts))
                .map_err(|_| service_unavailable())
        })
        .collect()
}

fn recent_visitor_entry(profile: &BuildingCard, ts: i64) -> Value {
    json!({
        "uid": profile.uid,
        "nickName": profile.nick_name,
        "nickNumber": profile.nick_number,
        "secretary": profile.secretary,
        "secretarySkinId": profile.secretary_skin_id,
        "level": profile.level,
        "ts": ts,
    })
}

pub(super) fn info_share_visitor_entry(
    profile: &BuildingCard,
    ts: i64,
    alias: Option<&str>,
) -> Value {
    json!({
        "uid": profile.uid,
        "nickName": profile.nick_name,
        "nickNumber": profile.nick_number,
        "level": profile.level,
        "alias": alias,
        "ts": ts,
        "avatar": profile.avatar,
        "secretary": profile.secretary,
        "secretarySkinId": profile.secretary_skin_id,
        "secretarySkinSp": profile.secretary_skin_sp,
    })
}

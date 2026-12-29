use super::{key_values, number_after, Effects, Record, RelicBuff};

pub(super) fn opening_relic(detail: &Record<'_>, text: &str, effects: &mut Effects) {
    let Some(name) = text
        .strip_prefix("获得收藏品【")
        .and_then(|s| s.strip_suffix('】'))
        .or_else(|| text.strip_suffix("全程保驾护航"))
    else {
        return;
    };
    let mut ids = key_values(detail.list("Items"))
        .filter(|(_, item)| item.str("Name") == Some(name))
        .filter(|(id, _)| detail.dict_record("Relics", id).is_some());
    if let Some((id, _)) = ids.next().filter(|_| ids.next().is_none()) {
        effects
            .rows
            .replace("opening", RelicBuff::label("init_mode_relic", "id", id));
    }
}

pub(super) fn recruit_cost(detail: &Record<'_>, text: &str, effects: &mut Effects) {
    for (key, prefix) in [
        ("hope.3up", "招募3星及以上干员时希望消耗"),
        ("hope.4up", "招募4星及以上干员时希望消耗"),
        ("hope.5", "招募5星干员的希望消耗"),
        ("hope.5", "招募五星干员希望消耗"),
        ("hope.6", "招募6星干员的希望消耗"),
        ("hope.6", "招募六星干员希望消耗"),
        ("hope.noninitial5", "非初始招募五星干员的希望"),
        ("hope.noninitial6", "非初始招募六星干员的希望"),
    ] {
        effects.read(text, key, prefix, "");
    }
    let Some((target, tail)) = text
        .strip_prefix("在【")
        .and_then(|s| s.split_once("】及后续区域"))
    else {
        return;
    };
    let mut floors = key_values(detail.list("Zones"))
        .filter(|(_, zone)| zone.str("Name") == Some(target))
        .filter_map(|(id, _)| id.strip_prefix("zone_")?.parse::<i64>().ok());
    let Some(floor) = floors.next().filter(|_| floors.next().is_none()) else {
        return;
    };
    if let Some(delta) = number_after(tail, "招募6星干员时希望消耗", "") {
        effects.add_recruit("TIER_6", Some(floor as f64), delta);
    }
}

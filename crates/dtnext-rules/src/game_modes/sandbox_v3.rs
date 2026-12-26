mod bag;
mod base_layout;
mod battle;
mod economy;
mod recruit;
mod world;

use anyhow::{ensure, Context as _, Result};
use bag::BagSlot;
use dtnext_rules_core::prelude::*;
use crate::TemplateShopTables;

use super::sandbox::{flag, list, number, opens_new_topics, root_defaults, Context, PARTITION};
const TEMPLATE: &str = "SANDBOX_V3";
const BAND_SELECT: i64 = 0;
const INIT_GAP: i64 = 1;
const IN_BATTLE: i64 = 2;
const GAP_REPORT: i64 = 3;
const EXPEDITION: i64 = 4;
const NORM_GAP: i64 = 5;
const GAME_FINISH: i64 = 6;
const MAP_MUSIC: &str = "music_sandbox_v3_2";

fn empty_reply(_: ()) -> Value {
    json!({})
}

super::sandbox::actions! {
    |ctx, req|
    CreateGame => world::create(ctx, req).map(empty_reply),
    GiveUpGame => world::give_up(ctx).map(empty_reply),
    ProductionRefresh => economy::refresh_production(ctx),
    ProductionHarvest => economy::harvest(ctx),
    SettleGame => world::settle_game(ctx),
    ChooseBand => world::choose_band(ctx, req).map(empty_reply),
    EventChoice => world::event_choice(ctx, req),
    SwitchMode => world::switch_mode(ctx, req).map(empty_reply),
    EatFood => economy::eat_food(ctx, req),
    UnlockTech => world::unlock_tech(ctx, req).map(empty_reply),
    ChangeDefend => world::change_defend(ctx, req).map(empty_reply),
    NextDay => world::next_day(ctx).map(empty_reply),
    HomeUpgrade => economy::home_upgrade(ctx),
    HomeShopBuy => economy::home_buy(ctx, req),
    HomeShopSell => economy::sell(ctx, req, true),
    ShopBuy => economy::shop_buy(ctx, req),
    ShopRefresh => economy::shop_refresh(ctx),
    ShopSell => economy::sell(ctx, req, false),
    ShopBuyRecruit => economy::buy_recruit(ctx),
    InitRecruit => recruit::initial(ctx, req).map(empty_reply),
    GetDailyRecruitList if recruit::require_daily =>
        recruit::daily_list(ctx, req["refresh"].as_bool().context("缺少招募刷新标记")?),
    DailyRecruit if recruit::require_daily => recruit::daily(ctx, req).map(empty_reply),
    BattleStart => battle::start(ctx),
    BattleFinish => battle::finish(ctx, req),
    HomeEnter => Ok(json!({})),
    HomeSave => economy::home_save(ctx, req),
}

pub struct Content {
    topics: Value,
    basic: Value,
    items: Value,
    toolkit_ids: Vec<String>,
    new_topics_open: bool,
}

impl Content {
    pub fn load(package: &Package) -> Result<Option<Self>> {
        use dtnext_rules_core::tables::SANDBOX_TABLE as TABLE;
        let table = some_or!(package.table(TABLE), return Ok(None));
        let mut root: Value = if let Some(bytes) = table.json() {
            dtnext_json::from_slice(bytes)?
        } else {
            package
                .root(TABLE)
                .and_then(|record| record.json())
                .context("读取重启锚点内容表")?
        };
        let topics = root["detail"]["sandboxV3TemplateData"].take();
        if topics.as_object().is_none_or(Map::is_empty) {
            return Ok(None);
        }
        let items = super::sandbox::items(package, root["itemData"].take())?;
        let toolkit_ids = items.iter()
            .filter(|(_, row)| row["itemType"] == "TOOLKIT")
            .map(|(id, _)| id.clone())
            .collect();
        Ok(Some(Self {
            topics,
            basic: root["basicInfo"].take(),
            items: Value::Object(items),
            toolkit_ids,
            new_topics_open: opens_new_topics(package),
        }))
    }

    pub fn contains(&self, topic: &str) -> bool {
        self.topics.get(topic).is_some()
    }

    // 旧休整商店把工具包计入 material，同局的战报和赠予则计入 trap。
    fn restore_shop_toolkits(&self, player: &mut PlayerState, topic: &str) -> Result<()> {
        for id in &self.toolkit_ids {
            let from = [
                PARTITION, "template", TEMPLATE, topic, "current", "bag", "material", id,
            ];
            let count = some_or!(player.get_i64(&from).filter(|&n| n > 0), continue);
            let to = [
                PARTITION, "template", TEMPLATE, topic, "current", "bag", "trap", id,
            ];
            let held = player.get_i64(&to).unwrap_or(0);
            let moved = count.min(i64::from(i32::MAX).saturating_sub(held));
            if held < 0 || moved <= 0 {
                continue;
            }
            player.set_i64(&to, held + moved)?;
            if moved == count {
                player.remove_value_with_delta(&from)?;
            } else {
                player.set_i64(&from, count - moved)?;
            }
        }
        Ok(())
    }
}

fn stage<'a>(ctx: &Context<'a>) -> Result<(&'a Value, &'a Value)> {
    let node_id = string(&ctx.save["current"], "nodeId")?;
    let node = ctx.data["mainMapData"]["nodes"]
        .get(node_id)
        .context("未知建设节点")?;
    let config = ctx.data["stageData"]
        .get(string(node, "stageId")?)
        .context("未知建设关卡")?;
    Ok((node, config))
}

fn string<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value[key].as_str().with_context(|| format!("缺少 {key}"))
}

fn add_count(wallet: &mut Value, id: &str, count: i64, max: i64) -> Result<i64> {
    let previous = number(&wallet[id]);
    let next = previous.checked_add(count).context("道具数量溢出")?;
    ensure!(next >= 0, "{id} 数量不足");
    let next = if count > 0 {
        next.min(max.max(previous))
    } else {
        next
    };
    wallet[id] = json!(next);
    Ok(next - previous)
}

fn add_unique(values: &mut Value, value: Value) -> Result<()> {
    let values = values.as_array_mut().context("缺少生息演算存档清单")?;
    if !values.contains(&value) {
        values.push(value);
    }
    Ok(())
}

fn run_item(ctx: &mut Context<'_>, id: &str, count: i64) -> Result<()> {
    let kind = string(&ctx.items[id], "itemType")?;
    let slot = BagSlot::for_label(kind).with_context(|| format!("建设物资类型无效 {kind}"))?;
    let contents = &mut ctx.save["current"]["bag"][slot.key()];
    if slot.is_collection() {
        add_unique(contents, json!(id))
    } else {
        add_count(contents, id, count, i32::MAX.into()).map(|_| ())
    }
}

fn seed(uid: &str, topic: &str, run: i64, tag: &str) -> u64 {
    uid.bytes()
        .chain([0])
        .chain(topic.bytes())
        .chain(run.to_le_bytes())
        .chain(tag.bytes())
        .fold(0xcbf29ce484222325, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
        })
}

fn roll(seed: &mut u64, upper: u64) -> u64 {
    crate::random::next_u64(seed) % upper.max(1)
}

fn map_music_available(data: &Value, level: i64) -> bool {
    data["archiveMusicUnlockData"][MAP_MUSIC].is_object()
        && data["gameConst"]["highBgmBaseLevel"]
            .as_i64()
            .is_some_and(|minimum| minimum > 0 && level >= minimum)
}

fn archive_map_music(music: &mut Value) -> Result<bool> {
    if list(music).iter().any(|track| track == MAP_MUSIC) {
        return Ok(false);
    }
    if music.is_null() {
        *music = json!([]);
    }
    add_unique(music, json!(MAP_MUSIC))?;
    Ok(true)
}

pub fn refresh(player: &mut PlayerState, content: &Content) -> Result<()> {
    if content.new_topics_open {
        root_defaults(player)?;
    }
    for (topic, data) in content.topics.object_entries() {
        let path = [PARTITION, "template", TEMPLATE, topic];
        if !content.new_topics_open && player.object_row(&path).is_none() {
            continue;
        }
        content.restore_shop_toolkits(player, topic)?;
        player.set_if_missing(&path, || Value::Null)?;
        let summary_path = [PARTITION, "summary", TEMPLATE, topic];
        let (level, in_current) = saved_status(player, topic);
        player.set_if_missing(&summary_path, || summary(level, in_current))?;
        if map_music_available(data, level) {
            let path = [
                PARTITION, "template", TEMPLATE, topic, "collect", "complete", "music",
            ];
            let mut music = player.get(&path).unwrap_or_default();
            if archive_map_music(&mut music)? {
                player.set_value(&path, music)?;
            }
        }
    }
    Ok(())
}

pub fn select_topic(
    player: &mut PlayerState,
    content: &Content,
    topic: &str,
    pin: bool,
) -> Result<Value> {
    ensure!(content.contains(topic), "未知重启锚点主题");
    let path = [PARTITION, "template", TEMPLATE, topic];
    ensure!(
        content.new_topics_open || player.object_row(&path).is_some(),
        "重启锚点当前不开放新主题"
    );
    root_defaults(player)?;
    content.restore_shop_toolkits(player, topic)?;
    let data = &content.topics[topic];
    let mut response = if pin { json!({}) } else { json!({"result": 0}) };
    let initialize = !pin && player.object_row(&path).is_none_or(|save| save.is_null());
    if initialize {
        let mut save = world::initial(data)?;
        world::record_zone_achievements(&mut save, data)?;
        let notices = super::sandbox_push::v3_achievements(topic, &Value::Null, &save);
        super::sandbox_push::merge(&mut response, notices);
        player.set_value(&path, save)?;
    }
    let (level, in_current) = saved_status(player, topic);
    if !pin && !initialize && map_music_available(data, level) {
        let mut collect = player.get(&[PARTITION, "template", TEMPLATE, topic, "collect"]).unwrap_or_default();
        if archive_map_music(&mut collect["complete"]["music"])? {
            player.set_value_with_delta_root(&path, &["collect"], collect)?;
        }
    }
    player.set_value(&[PARTITION, "summary", TEMPLATE, topic], summary(level, in_current))?;
    player.set_value(
        &[PARTITION, if pin { "pin" } else { "topic" }],
        json!(topic),
    )?;
    Ok(response)
}

fn saved_status(player: &mut PlayerState, topic: &str) -> (i64, bool) {
    let save = player.object_row(&[PARTITION, "template", TEMPLATE, topic]);
    let level = save.and_then(|row| row.member("base")).and_then(|base| base.get_i64("level"));
    let current = save.and_then(|row| row.member("current")).is_some_and(|run| run.is_object());
    (level.unwrap_or_default(), current)
}

fn summary(level: i64, in_current: bool) -> Value {
    json!({"baseLv": level.max(1), "inCurrent": in_current})
}

#[derive(Debug)]
pub struct FinishStage(pub &'static str);

impl std::fmt::Display for FinishStage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

pub fn apply(
    player: &mut PlayerState,
    package: &Package,
    content: &Content,
    template_shop: Option<&TemplateShopTables>,
    uid: &str,
    now: i64,
    action: Action,
    request: &Value,
) -> Result<Value> {
    let topic = string(request, "topicId")?;
    ensure!(content.contains(topic), "未知重启锚点主题");
    let path = [PARTITION, "template", TEMPLATE, topic];
    ensure!(
        content.new_topics_open || (action != Action::CreateGame && player.object_row(&path).is_some()),
        "重启锚点当前不开放新主题或探索"
    );
    root_defaults(player)?;
    content.restore_shop_toolkits(player, topic)?;
    let private_path = ["dnExt", "sandboxV3", topic];
    let previous = player.get(&path).unwrap_or_default();
    let previous_private = player.get(&private_path).unwrap_or_else(|| json!({}));
    let mut ctx = Context {
        player, package, template_shop, topic, uid, now, mode: (),
        data: &content.topics[topic],
        basic: &content.basic[topic],
        items: &content.items,
        save: if previous.is_null() {
            world::initial(&content.topics[topic])?
        } else {
            previous.clone()
        },
        private: previous_private.clone(),
    };
    let initial = previous.is_null().then(|| ctx.save.clone());
    use Action::*;
    let mut response = action.execute(&mut ctx, request)?;
    let replay = match action {
        BattleStart => ctx.private["battleSeq"] == previous_private["battleSeq"],
        BattleFinish => ctx.private["lastBattle"] == previous_private["lastBattle"],
        SettleGame => previous["current"].is_null(),
        _ => false,
    };
    if replay {
        return Ok(response);
    }
    let completed_quests = world::refresh_progress(&mut ctx, action, &previous, &previous_private)?;
    if map_music_available(ctx.data, number(&ctx.save["base"]["level"])) {
        archive_map_music(&mut ctx.save["collect"]["complete"]["music"])?;
    }
    let notices = super::sandbox_push::v3(
        topic, ctx.data, initial.as_ref().unwrap_or(&previous), &ctx.save, &completed_quests,
    );
    super::sandbox_push::merge(&mut response, notices);
    if ctx.save != previous {
        let status = summary(number(&ctx.save["base"]["level"]), ctx.save["current"].is_object());
        ctx.player.set_value(&[PARTITION, "summary", TEMPLATE, topic], status)?;
        ctx.player.set_value(&path, ctx.save.take())?;
    }
    ctx.finish_private("sandboxV3", previous_private)?;
    Ok(response)
}

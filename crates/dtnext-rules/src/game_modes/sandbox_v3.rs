mod base_layout;
mod battle;
mod economy;
mod recruit;
mod world;

use anyhow::{ensure, Context as _, Result};
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::TemplateShopTables;

const PARTITION: &str = "sandboxPerm";
const TEMPLATE: &str = "SANDBOX_V3";
const BAND_SELECT: i64 = 0;
const INIT_GAP: i64 = 1;
const IN_BATTLE: i64 = 2;
const GAP_REPORT: i64 = 3;
const EXPEDITION: i64 = 4;
const NORM_GAP: i64 = 5;
const GAME_FINISH: i64 = 6;
const MAP_MUSIC: &str = "music_sandbox_v3_2";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    CreateGame,
    GiveUpGame,
    ProductionRefresh,
    ProductionHarvest,
    SettleGame,
    ChooseBand,
    EventChoice,
    SwitchMode,
    EatFood,
    UnlockTech,
    ChangeDefend,
    NextDay,
    HomeUpgrade,
    HomeShopBuy,
    HomeShopSell,
    ShopBuy,
    ShopRefresh,
    ShopSell,
    ShopBuyRecruit,
    InitRecruit,
    GetDailyRecruitList,
    DailyRecruit,
    BattleStart,
    BattleFinish,
    HomeEnter,
    HomeSave,
}

pub struct Content {
    topics: Value,
    basic: Value,
    items: Value,
}

impl Content {
    pub fn load(package: &Package) -> Result<Option<Self>> {
        const TABLE: &str = "sandbox_perm_table";
        let Some(table) = package.table(TABLE) else {
            return Ok(None);
        };
        let (topics, basic, mut items) = if let Some(bytes) = &table.json {
            let mut root: Value = serde_json::from_slice(bytes)?;
            (
                root["detail"]["sandboxV3TemplateData"].take(),
                root["basicInfo"].take(),
                root["itemData"].take(),
            )
        } else {
            let mut root = package
                .root_record(TABLE, "clz_Torappu_SandboxPermTable")
                .and_then(|record| record.json())
                .context("读取重启锚点内容表")?;
            (
                root["detail"]["sandboxV3TemplateData"].take(),
                root["basicInfo"].take(),
                root["itemData"].take(),
            )
        };
        if topics.as_object().is_none_or(Map::is_empty) {
            return Ok(None);
        }
        for row in items
            .as_object_mut()
            .context("缺少生息演算道具表")?
            .values_mut()
        {
            if let Some(value) = row["itemType"].as_i64() {
                row["itemTypeValue"] = json!(value);
                if let Some(label) = package.enum_name("enum__Torappu_SandboxPermItemType", value) {
                    row["itemType"] = json!(label);
                }
            }
        }
        Ok(Some(Self {
            topics,
            basic,
            items,
        }))
    }

    pub fn contains(&self, topic: &str) -> bool {
        self.topics.get(topic).is_some()
    }
}

struct Context<'a> {
    player: &'a mut PlayerState,
    package: &'a Package,
    template_shop: Option<&'a TemplateShopTables>,
    topic: &'a str,
    data: &'a Value,
    items: &'a Value,
    basic: &'a Value,
    save: Value,
    private: Value,
    uid: &'a str,
    now: i64,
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

fn number(value: &Value) -> i64 {
    value.as_i64().unwrap_or(0)
}

fn flag(value: &Value) -> bool {
    value.as_bool().unwrap_or_else(|| number(value) != 0)
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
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
    let bag = &mut ctx.save["current"]["bag"];
    match kind {
        "RELIC" => add_unique(&mut bag["relic"], json!(id)),
        "RECIPE" => add_unique(&mut bag["recipe"], json!(id)),
        "COIN" => add_count(&mut bag["coin"], id, count, i32::MAX.into()).map(|_| ()),
        "BUILDING" | "TACTICAL" | "TOOLKIT" | "ANIMAL" => {
            add_count(&mut bag["trap"], id, count, i32::MAX.into()).map(|_| ())
        }
        _ => add_count(&mut bag["material"], id, count, i32::MAX.into()).map(|_| ()),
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
    *seed = seed.wrapping_add(0x9e3779b97f4a7c15);
    let mut n = *seed;
    n = (n ^ (n >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    n = (n ^ (n >> 27)).wrapping_mul(0x94d049bb133111eb);
    (n ^ (n >> 31)) % upper.max(1)
}

fn root_defaults(player: &mut PlayerState) -> Result<()> {
    if !player.contains(&[PARTITION, "isClose"]) {
        player.set_value(&[PARTITION, "isClose"], json!(false))?;
    }
    Ok(())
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
    root_defaults(player)?;
    for (topic, data) in content.topics.as_object().into_iter().flatten() {
        let path = [PARTITION, "template", TEMPLATE, topic];
        if !player.contains(&path) {
            player.set_value(&path, Value::Null)?;
        }
        let summary_path = [PARTITION, "summary", TEMPLATE, topic];
        if !player.contains(&summary_path) {
            let save = player.get(&path).unwrap_or_default();
            player.set_value(&summary_path, summary(&save))?;
        }
        let level = player
            .get_i64(&[PARTITION, "template", TEMPLATE, topic, "base", "level"])
            .unwrap_or_default();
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
    root_defaults(player)?;
    let path = [PARTITION, "template", TEMPLATE, topic];
    let mut save = player.get(&path).unwrap_or_default();
    let data = &content.topics[topic];
    if save.is_null() && !pin {
        save = world::initial(data)?;
        player.set_value(&path, save.clone())?;
    } else if !pin
        && map_music_available(data, number(&save["base"]["level"]))
        && archive_map_music(&mut save["collect"]["complete"]["music"])?
    {
        player.set_value(&path, save.clone())?;
    }
    player.set_value(&[PARTITION, "summary", TEMPLATE, topic], summary(&save))?;
    player.set_value(
        &[PARTITION, if pin { "pin" } else { "topic" }],
        json!(topic),
    )?;
    Ok(if pin { json!({}) } else { json!({"result": 0}) })
}

fn summary(save: &Value) -> Value {
    json!({"baseLv": number(&save["base"]["level"]).max(1), "inCurrent": save["current"].is_object()})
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
    root_defaults(player)?;
    let path = [PARTITION, "template", TEMPLATE, topic];
    let private_path = ["dnExt", "sandboxV3", topic];
    let previous = player.get(&path).unwrap_or_default();
    let previous_private = player.get(&private_path).unwrap_or_else(|| json!({}));
    let mut ctx = Context {
        player,
        package,
        template_shop,
        topic,
        uid,
        now,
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
    let mut response = match action {
        CreateGame | GiveUpGame | SettleGame | ChooseBand | EventChoice | SwitchMode
        | UnlockTech | ChangeDefend | NextDay => world::apply(&mut ctx, action, request),
        InitRecruit | GetDailyRecruitList | DailyRecruit => {
            recruit::apply(&mut ctx, action, request)
        }
        BattleStart => battle::start(&mut ctx),
        BattleFinish => battle::finish(&mut ctx, request),
        HomeEnter | HomeSave | HomeUpgrade | HomeShopBuy | HomeShopSell | ProductionRefresh
        | ProductionHarvest | ShopBuy | ShopSell | ShopRefresh | ShopBuyRecruit | EatFood => {
            economy::apply(&mut ctx, action, request)
        }
    }?;
    let completed_quests = world::refresh_progress(&mut ctx, action, &previous, &previous_private)?;
    if map_music_available(ctx.data, number(&ctx.save["base"]["level"])) {
        archive_map_music(&mut ctx.save["collect"]["complete"]["music"])?;
    }
    let notices = super::sandbox_push::v3(
        topic, ctx.data, initial.as_ref().unwrap_or(&previous), &ctx.save, &completed_quests,
    );
    super::sandbox_push::merge(&mut response, notices);
    if ctx.save != previous {
        ctx.player
            .set_value(&[PARTITION, "summary", TEMPLATE, topic], summary(&ctx.save))?;
        ctx.player.set_value(&path, ctx.save)?;
    }
    if ctx.private != previous_private {
        ctx.player.set_value(&private_path, ctx.private)?;
    }
    Ok(response)
}

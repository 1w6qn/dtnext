mod bag;
mod base_layout;
mod battle;
mod economy;
mod recruit;
mod world;

use anyhow::{ensure, Context as _, Result};
use bag::{BagSlot, ITEM_TYPE_ENUM};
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
    toolkit_ids: Vec<String>,
}

impl Content {
    pub fn load(package: &Package) -> Result<Option<Self>> {
        use dtnext_rules_core::tables::SANDBOX_TABLE as TABLE;
        let Some(table) = package.table(TABLE) else {
            return Ok(None);
        };
        let (topics, basic, mut items) = if let Some(bytes) = &table.json {
            let mut root: Value = dtnext_json::from_slice(bytes)?;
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
        let mut toolkit_ids = Vec::new();
        for (id, row) in items.as_object_mut().context("缺少生息演算道具表")? {
            if let Some(value) = row["itemType"].as_i64() {
                row["itemTypeValue"] = json!(value);
                if let Some(label) = package.enum_name(ITEM_TYPE_ENUM, value) {
                    row["itemType"] = json!(label);
                }
            }
            if row["itemType"] == "TOOLKIT" || row["itemType"] == 19 {
                toolkit_ids.push(id.clone());
            }
        }
        Ok(Some(Self {
            topics,
            basic,
            items,
            toolkit_ids,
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
            let Some(count) = player.get_i64(&from).filter(|&n| n > 0) else {
                continue;
            };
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
    let slot = BagSlot::for_label(kind).unwrap_or(BagSlot::Material);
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
        content.restore_shop_toolkits(player, topic)?;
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
    content.restore_shop_toolkits(player, topic)?;
    let path = [PARTITION, "template", TEMPLATE, topic];
    let mut save = player.get(&path).unwrap_or_default();
    let data = &content.topics[topic];
    let mut response = if pin { json!({}) } else { json!({"result": 0}) };
    if save.is_null() && !pin {
        save = world::initial(data)?;
        world::record_zone_achievements(&mut save, data)?;
        let notices = super::sandbox_push::v3_achievements(topic, &Value::Null, &save);
        super::sandbox_push::merge(&mut response, notices);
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
    Ok(response)
}

fn summary(save: &Value) -> Value {
    json!({"baseLv": number(&save["base"]["level"]).max(1), "inCurrent": save["current"].is_object()})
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
    root_defaults(player)?;
    content.restore_shop_toolkits(player, topic)?;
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
        ctx.player
            .set_value(&[PARTITION, "summary", TEMPLATE, topic], summary(&ctx.save))?;
        ctx.player.set_value(&path, ctx.save)?;
    }
    if ctx.private != previous_private {
        ctx.player.set_value(&private_path, ctx.private)?;
    }
    Ok(response)
}

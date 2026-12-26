mod battle;
mod content {
    use dtnext_rules_core::tables::SANDBOX_TABLE as TABLE;
    use anyhow::{Context as _, Result};
    use dtnext_data::Package;
    use serde_json::{Map, Value};

    pub struct Content {
        pub(super) topics: Value,
        pub(super) basic: Value,
        pub(super) items: Value,
    }

    impl Content {
        pub fn load(package: &Package) -> Result<Option<Self>> {
            let Some(table) = package.table(TABLE) else {
                return Ok(None);
            };
            if let Some(bytes) = table.json() {
                let mut root: Value = dtnext_json::from_slice(bytes)?;
                return Ok(Some(Self {
                    topics: root["detail"]["sandboxV2TemplateData"].take(),
                    basic: root["basicInfo"].take(),
                    items: Value::Object(super::super::sandbox::items(package, root["itemData"].take())?),
                }));
            }

            let root = package
                .root(TABLE)
                .context("读取生息演算内容表根记录")?;
            let detail = root.table("Detail").context("读取生息演算主题表")?;
            let mut topics = Map::new();
            if let Some(list) = detail.list("SandboxV2TemplateData") {
                for index in 0..list.len() {
                    let row = list.table(index).context("读取沙洲遗闻主题记录")?;
                    let id = row.str("Key").context("读取沙洲遗闻主题 ID")?;
                    let content = row
                        .table("Value")
                        .and_then(|record| record.json())
                        .with_context(|| format!("解码沙洲遗闻主题 {id}"))?;
                    topics.insert(id.to_owned(), content);
                }
            }
            if topics.is_empty() {
                return Ok(None);
            }

            let read_rows = |field: &str| -> Result<Map<String, Value>> {
                let keys = package
                    .keys(TABLE, field)
                    .with_context(|| format!("缺少 {TABLE}.{field}"))?;
                keys.into_iter()
                    .map(|key| {
                        let row = package
                            .record(TABLE, field, &key)
                            .and_then(|record| record.json())
                            .with_context(|| format!("解码 {TABLE}.{field}[{key}]"))?;
                        Ok((key, row))
                    })
                    .collect()
            };
            let basic = read_rows("BasicInfo")?;
            let items = super::super::sandbox::items(package, Value::Object(read_rows("ItemData")?))?;
            Ok(Some(Self {
                topics: Value::Object(topics),
                basic: Value::Object(basic),
                items: Value::Object(items),
            }))
        }
    }
}
mod economy;
mod racing;
mod world;

use anyhow::{Context as _, Result};
use dtnext_rules_core::prelude::*;

pub use content::Content;

use super::sandbox::{flag, list, number, opens_new_topics, root_defaults, PARTITION};

const NODE_TYPE: &str = "enum__Torappu_SandboxV2NodeType";
const TEMPLATE: &str = "SANDBOX_V2";

fn array_mut(value: &mut Value) -> &mut Vec<Value> {
    if !value.is_array() {
        *value = json!([]);
    }
    value.as_array_mut().expect("array was initialized")
}

super::sandbox::actions! {
    |ctx, req, action|
    ChangeTopic | PinTopic => unreachable!("handled before loading a run"),
    CreateGame => world::create(ctx, false),
    Extract if economy::require_running => economy::extract(ctx, req),
    Cook if economy::require_running => economy::cook(ctx, req),
    Build if economy::require_running => economy::craft(ctx, req),
    Alchemy if economy::require_running => economy::alchemy(ctx, req),
    EatFood if economy::require_running => economy::eat(ctx, req),
    ShopBuy if economy::require_running => economy::shop_buy(ctx, req),
    HomeBuildSave if economy::require_running => economy::construct(ctx, req),
    EventChoice => world::choose(ctx, req),
    StartMission => world::start_mission(ctx, req),
    RiftSetDifficulty | RiftSetTeam | RiftCreate | RiftSettle | RiftClose =>
        battle::rift(ctx, action, req),
    SetSquad => battle::set_squad(ctx, req),
    UnlockTech if economy::require_running => economy::unlock_tech(ctx, req),
    SetSupply if economy::require_running => economy::set_supply(ctx, req),
    RemoveSupply if economy::require_running => economy::remove_supply(ctx, req),
    ToLoad => world::to_load(ctx),
    Load => world::load(ctx, req),
    DiscardAp => world::discard_ap(ctx),
    NextDay => world::next_day(ctx),
    SettleDay => world::settle_day(ctx),
    SettleGame => world::settle_game(ctx),
    BattleStart => battle::start(ctx, req, false),
    BattleFinish => battle::finish(ctx, req, false),
    MonthBattleStart => battle::start(ctx, req, true),
    MonthBattleFinish => battle::finish(ctx, req, true),
    BaseUpgrade if economy::require_running => economy::upgrade(ctx),
    GuideLoad => world::guide_load(ctx),
    GetChallengeReward | EnterChallenge | SettleChallenge | ExitChallenge =>
        battle::challenge(ctx, action, req),
    SwitchMode => world::switch_mode(ctx, req),
    RacingBattleStart if racing::require_unlocked =>
        racing::start(ctx, racing::string(req, "nodeId")?, racing::string(req, "instId")?),
    RacingBattleFinish if racing::require_unlocked => racing::finish(ctx, req),
    RacingRegister if racing::require_unlocked => racing::register(ctx, racing::string(req, "instId")?),
    RacingRelease if racing::require_unlocked => racing::release(ctx, req),
    RacingLearnTalent if racing::require_unlocked => racing::learn(ctx, racing::string(req, "instId")?),
    RacingSaveMark if racing::require_unlocked =>
        racing::mark(ctx, racing::string(req, "instId")?, req["mark"].as_bool().context("缺少喜爱标记")?),
}

pub(super) type Context<'a> = super::sandbox::Context<'a, Expedition>;

pub(super) struct Expedition {
    pub(super) shop_refreshed: bool,
}

impl Context<'_> {
    fn initialize(&mut self) -> Result<()> {
        if self.save.is_null() {
            world::initial(self)?;
        }
        Ok(())
    }

    fn publish_topic(&mut self) -> Result<()> {
        self.initialize()?;
        self.player.set_value(&[PARTITION, "template", TEMPLATE, self.topic], &self.save)?;
        write_summary(self.player, self.topic)
    }

    fn node_type<'a>(&'a self, node: &'a Value) -> Option<&'a str> {
        self.package.enum_text(NODE_TYPE, &node["type"])
    }

    fn trap_type<'a>(&'a self, trap: &'a Value) -> Option<&'a str> {
        self.package.enum_text("enum__Torappu_SandboxV2TrapItemType", &trap["itemType"])
    }

    fn active_dungeon(&self) -> &'static str {
        if flag(&self.save["status"]["isRift"]) {
            "rift"
        } else {
            "main"
        }
    }

    fn ordinary_mode(&self) -> bool {
        let status = &self.save["status"];
        !flag(&status["isGuide"]) && !flag(&status["isChallenge"])
    }

    fn ordinary_main(&self, dungeon: &str) -> bool {
        dungeon == "main" && self.ordinary_mode()
    }

    pub(super) fn record_battle_operator(&mut self, char_id: &str) {
        crate::medal_progress::record_sandbox_v2(self.player, self.topic, Some(char_id));
    }

    pub(super) fn record_rift_clear(&mut self) {
        crate::medal_progress::record_sandbox_v2(self.player, self.topic, None);
    }

    pub(super) fn mission(
        &mut self,
        template: &str,
        amount: i64,
        target: Option<&str>,
    ) -> Result<()> {
        dtnext_rules_core::mission::collection::advance(
            self.player,
            self.package,
            self.now,
            template,
            amount,
            |params| {
                params.get(1).is_some_and(|topic| topic == self.topic)
                    && params.get(3).is_none_or(|filter| {
                        filter.is_empty()
                            || target.is_some_and(|target| {
                                filter.split('^').any(|value| value == target)
                            })
                    })
            },
        )?;
        Ok(())
    }

    pub(super) fn credit_prosperity(&mut self, points: i64) -> Result<i64> {
        let shop = self.basic["templateShopId"]
            .as_str()
            .context("主题缺少奖励商店")?;
        self.credit_shop(shop, points)
    }
}

fn context<'a>(
    player: &'a mut PlayerState,
    package: &'a Package,
    content: &'a Content,
    template_shop: Option<&'a crate::TemplateShopTables>,
    uid: &'a str,
    topic: &'a str,
    now: i64,
) -> Context<'a> {
    Context {
        save: player.get(&[PARTITION, "template", TEMPLATE, topic]).unwrap_or_default(),
        private: player.get(&["dnExt", "sandboxV2", topic]).unwrap_or_else(|| json!({})),
        player, package, template_shop, topic, uid, now,
        data: &content.topics[topic],
        items: &content.items,
        basic: &content.basic[topic],
        mode: Expedition {
            shop_refreshed: false,
        },
    }
}

pub fn refresh(
    player: &mut PlayerState,
    package: &Package,
    content: &Content,
    uid: &str,
    now: i64,
) -> Result<()> {
    if !opens_new_topics(package) {
        return Ok(());
    }
    root_defaults(player)?;
    for (topic, _) in content.topics.object_entries() {
        if !player.contains(&[PARTITION, "template", TEMPLATE, topic]) {
            let mut ctx = context(player, package, content, None, uid, topic, now);
            ctx.publish_topic()?;
        }
    }
    Ok(())
}

pub fn apply(
    player: &mut PlayerState,
    package: &Package,
    content: &Content,
    template_shop: Option<&crate::TemplateShopTables>,
    uid: &str,
    now: i64,
    action: Action,
    request: &Value,
) -> Result<Value> {
    let topic = request["topicId"].as_str().context("缺少生息演算主题")?;
    if !opens_new_topics(package) && !(topic.is_empty() && action == Action::PinTopic) {
        let saved = player.object_row(&[PARTITION, "template", TEMPLATE, topic]).is_some();
        anyhow::ensure!(
            saved && !matches!(action, Action::CreateGame | Action::GuideLoad | Action::EnterChallenge),
            "生息演算当前不开放新主题或挑战"
        );
    }
    root_defaults(player)?;
    if matches!(action, Action::ChangeTopic | Action::PinTopic) {
        let key = if action == Action::ChangeTopic {
            "topic"
        } else {
            "pin"
        };
        anyhow::ensure!(
            (topic.is_empty() && action == Action::PinTopic) || content.basic.get(topic).is_some(),
            "未知的生息演算主题"
        );
        if content.topics.get(topic).is_some() {
            let path = [PARTITION, "template", TEMPLATE, topic];
            if player.object_row(&path).is_none_or(|save| save.is_null()) {
                context(player, package, content, template_shop, uid, topic, now).publish_topic()?;
            } else {
                write_summary(player, topic)?;
            }
        }
        player.set_value(&[PARTITION, key], Value::from(topic))?;
        return Ok(if action == Action::ChangeTopic {
            json!({"result": 0})
        } else {
            json!({})
        });
    }

    anyhow::ensure!(content.topics.get(topic).is_some(), "未知的沙洲遗闻主题");
    let mut ctx = context(player, package, content, template_shop, uid, topic, now);
    let previous = ctx.save.clone();
    let previous_private = ctx.private.clone();
    ctx.initialize()?;
    use Action::*;
    if matches!(
        action,
        BattleStart | MonthBattleStart | RiftCreate | EnterChallenge
    ) {
        anyhow::ensure!(ctx.private["racing"]["battle"].is_null(), "已有待结算比赛");
    }
    racing::refresh_unlock(&mut ctx);
    let mut response = action.execute(&mut ctx, request)?;
    if matches!(
        action,
        CreateGame | NextDay | ToLoad | Load | SettleGame | GuideLoad
    ) {
        if let Some(racing) = ctx.private["racing"].as_object_mut() {
            racing.remove("battle");
        }
    }
    racing::refresh_unlock(&mut ctx);
    let save_changed = if ctx.save == previous {
        false
    } else {
        battle::refresh_raid_conditions(&mut ctx)?;
        publish_delta(
            ctx.player,
            &mut vec![PARTITION, "template", TEMPLATE, topic],
            &previous,
            &ctx.save,
        )?
    };
    if save_changed && !matches!(action, Load | ToLoad) {
        let notices = super::sandbox_push::v2(
            &ctx,
            &previous,
            matches!(action, CreateGame | GuideLoad),
            action == RiftClose,
        );
        super::sandbox_push::merge(&mut response, notices);
    }
    if save_changed {
        write_summary(ctx.player, topic)?;
    }
    if save_changed
        || (ctx.private != previous_private && matches!(action, BattleFinish | RiftSettle))
    {
        crate::medal_progress::settle_sandbox_v2_medals(ctx.player, package, now, topic)?;
    }
    ctx.finish_private("sandboxV2", previous_private)?;
    Ok(response)
}

fn write_summary(player: &mut PlayerState, topic: &str) -> Result<()> {
    let path = [PARTITION, "summary", TEMPLATE, topic];
    let mut value = player.get(&path).unwrap_or_else(|| json!({}));
    let save = player.object_row(&[PARTITION, "template", TEMPLATE, topic]);
    let main = save.and_then(|row| row.member("main"));
    let day = main.and_then(|row| row.member("game")).and_then(|game| game.get_i64("day"));
    let challenge = save.and_then(|row| row.member("status")).and_then(|status| status.get_bool("isChallenge"));
    let season = main.and_then(|row| row.member("map")).and_then(|map| map.member("season"));
    value["day"] = json!(day.unwrap_or_default());
    value["inChallenge"] = json!(challenge.unwrap_or_default());
    value["seasonType"] = json!(season.and_then(|row| row.get_i64("type")).unwrap_or_default());
    player.set_value(&path, value)?;
    Ok(())
}

// Lists are client values. Objects use merge updates and explicit deletion paths.
fn publish_delta<'a>(
    player: &mut PlayerState,
    path: &mut Vec<&'a str>,
    old: &'a Value,
    new: &'a Value,
) -> Result<bool> {
    if old == new {
        return Ok(false);
    }
    if let (Some(old), Some(new)) = (old.as_object(), new.as_object()) {
        for (key, value) in new {
            path.push(key);
            if let Some(prior) = old.get(key) {
                publish_delta(player, path, prior, value)?;
            } else {
                player.set_value(path, value)?;
            }
            path.pop();
        }
        for key in old.keys().filter(|key| !new.contains_key(*key)) {
            path.push(key);
            player.remove_value_with_delta(path)?;
            path.pop();
        }
    } else {
        player.set_value(path, new)?;
    }
    Ok(true)
}

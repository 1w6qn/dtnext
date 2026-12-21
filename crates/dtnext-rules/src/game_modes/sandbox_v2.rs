mod battle;
mod content;
mod economy;
mod racing;
mod world;

use anyhow::{Context as _, Result};
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{Value, json};

pub use content::Content;

const NODE_TYPE: &str = "enum__Torappu_SandboxV2NodeType";
const PARTITION: &str = "sandboxPerm";
const TEMPLATE: &str = "SANDBOX_V2";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    ChangeTopic,
    PinTopic,
    CreateGame,
    Extract,
    Cook,
    Build,
    Alchemy,
    EatFood,
    ShopBuy,
    HomeBuildSave,
    EventChoice,
    StartMission,
    RiftSetDifficulty,
    RiftSetTeam,
    RiftCreate,
    RiftSettle,
    RiftClose,
    SetSquad,
    UnlockTech,
    SetSupply,
    RemoveSupply,
    ToLoad,
    Load,
    DiscardAp,
    NextDay,
    SettleDay,
    SettleGame,
    BattleStart,
    BattleFinish,
    MonthBattleStart,
    MonthBattleFinish,
    BaseUpgrade,
    GuideLoad,
    GetChallengeReward,
    EnterChallenge,
    SettleChallenge,
    ExitChallenge,
    SwitchMode,
    RacingBattleStart,
    RacingBattleFinish,
    RacingRegister,
    RacingRelease,
    RacingLearnTalent,
    RacingSaveMark,
}

pub(crate) struct Context<'a> {
    pub(super) player: &'a mut PlayerState,
    pub(super) package: &'a Package,
    pub(super) template_shop: Option<&'a crate::TemplateShopTables>,
    pub(super) topic: &'a str,
    pub(super) data: &'a Value,
    pub(super) items: &'a Value,
    pub(super) basic: &'a Value,
    racing: Option<&'a content::RacingBoxRule>,
    pub(super) save: Value,
    pub(super) private: Value,
    pub(super) initial_completed_lines: Option<&'static Value>,
    pub(super) shop_refreshed: bool,
    pub(super) uid: &'a str,
    pub(super) now: i64,
}

fn flag(value: &Value) -> bool {
    value
        .as_bool()
        .unwrap_or_else(|| value.as_i64().unwrap_or_default() != 0)
}

impl Context<'_> {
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
        let room = self
            .template_shop
            .and_then(|tables| tables.sandbox_points_room(self.player, shop, self.now));
        let amount = points.max(0).min(room.unwrap_or(i64::MAX));
        if amount == 0 {
            return Ok(0);
        }
        let path = ["tshop", shop, "coin"];
        let balance = self.player.get_i64(&path).unwrap_or(0).max(0);
        self.player.set_i64(&path, balance.saturating_add(amount))?;
        Ok(amount)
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
    let save = player
        .get(&[PARTITION, "template", TEMPLATE, topic])
        .unwrap_or(Value::Null);
    let private = player
        .get(&["dnExt", "sandboxV2", topic])
        .unwrap_or_else(|| json!({}));
    Context {
        player,
        package,
        template_shop,
        topic,
        data: &content.topics[topic],
        items: &content.items,
        basic: &content.basic[topic],
        racing: content.racing.get(topic),
        save,
        private,
        initial_completed_lines: None,
        shop_refreshed: false,
        uid,
        now,
    }
}

pub fn refresh(
    player: &mut PlayerState,
    package: &Package,
    content: &Content,
    uid: &str,
    now: i64,
) -> Result<()> {
    set_root_defaults(player)?;
    if let Some(topics) = content.topics.as_object() {
        for topic in topics.keys() {
            if player.contains(&[PARTITION, "template", TEMPLATE, topic]) {
                continue;
            }
            let mut ctx = context(player, package, content, None, uid, topic, now);
            if ctx.save.is_null() {
                world::initial(&mut ctx)?;
                ctx.player
                    .set_value(&[PARTITION, "template", TEMPLATE, topic], &ctx.save)?;
                write_summary(&mut ctx)?;
            }
        }
    }
    Ok(())
}

fn set_root_defaults(player: &mut PlayerState) -> Result<()> {
    if !player.contains(&[PARTITION, "isClose"]) {
        player.set_value(&[PARTITION, "isClose"], json!(false))?;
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
    set_root_defaults(player)?;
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
            let mut ctx = context(player, package, content, template_shop, uid, topic, now);
            if ctx.save.is_null() {
                world::initial(&mut ctx)?;
            }
            ctx.player
                .set_value(&[PARTITION, "template", TEMPLATE, topic], &ctx.save)?;
            write_summary(&mut ctx)?;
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
    if ctx.save.is_null() {
        world::initial(&mut ctx)?;
    }
    use Action::*;
    if matches!(
        action,
        BattleStart | MonthBattleStart | RiftCreate | EnterChallenge
    ) {
        anyhow::ensure!(ctx.private["racing"]["battle"].is_null(), "已有待结算比赛");
    }
    racing::refresh_unlock(&mut ctx);
    let mut response = match action {
        ChangeTopic | PinTopic => unreachable!("handled above"),
        CreateGame | ToLoad | Load | DiscardAp | NextDay | SettleDay | SettleGame | GuideLoad
        | SwitchMode | EventChoice | StartMission => world::apply(&mut ctx, action, request),
        Extract | Cook | Build | Alchemy | EatFood | ShopBuy | HomeBuildSave | UnlockTech
        | SetSupply | RemoveSupply | BaseUpgrade => economy::apply(&mut ctx, action, request),
        BattleStart | BattleFinish | MonthBattleStart | MonthBattleFinish | RiftSetDifficulty
        | RiftSetTeam | RiftCreate | RiftSettle | RiftClose | SetSquad | GetChallengeReward
        | EnterChallenge | SettleChallenge | ExitChallenge => {
            battle::apply(&mut ctx, action, request)
        }
        RacingBattleStart | RacingBattleFinish | RacingRegister | RacingRelease
        | RacingLearnTalent | RacingSaveMark => racing::apply(&mut ctx, action, request),
    }?;
    if matches!(
        action,
        CreateGame | NextDay | ToLoad | Load | SettleGame | GuideLoad
    ) {
        if let Some(racing) = ctx.private["racing"].as_object_mut() {
            racing.remove("battle");
        }
    }
    racing::refresh_unlock(&mut ctx);
    if ctx.save != previous {
        battle::refresh_raid_conditions(&mut ctx)?;
    }
    let save_changed = ctx.save != previous;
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
        publish_delta(
            ctx.player,
            &mut vec![PARTITION, "template", TEMPLATE, topic],
            &previous,
            &ctx.save,
        )?;
        write_summary(&mut ctx)?;
    }
    if save_changed
        || (ctx.private != previous_private && matches!(action, BattleFinish | RiftSettle))
    {
        crate::medal_progress::settle_sandbox_v2_medals(ctx.player, package, now, topic)?;
    }
    if ctx.private != previous_private {
        ctx.player
            .set_value(&["dnExt", "sandboxV2", topic], ctx.private)?;
    }
    Ok(response)
}

fn write_summary(ctx: &mut Context<'_>) -> Result<()> {
    let summary = ["sandboxPerm", "summary", TEMPLATE, ctx.topic];
    let mut value = ctx.player.get(&summary).unwrap_or_else(|| json!({}));
    value["day"] = json!(
        ctx.save
            .pointer("/main/game/day")
            .and_then(Value::as_i64)
            .unwrap_or(0)
    );
    value["inChallenge"] = json!(ctx.save["status"]["isChallenge"].as_bool().unwrap_or(false));
    value["seasonType"] = json!(
        ctx.save
            .pointer("/main/map/season/type")
            .and_then(Value::as_i64)
            .unwrap_or(0)
    );
    ctx.player.set_value(&summary, value)?;
    Ok(())
}

// Lists are client values. Objects use merge updates and explicit deletion paths.
fn publish_delta<'a>(
    player: &mut PlayerState,
    path: &mut Vec<&'a str>,
    old: &'a Value,
    new: &'a Value,
) -> Result<()> {
    if old == new {
        return Ok(());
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
    Ok(())
}

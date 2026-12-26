//! Player identity, profile and birthday entitlements. The wire operations are independent.

pub mod birthday {
    use dtnext_rules_core::prelude::*;

    pub(crate) fn valid_birthday(month: i64, day: i64) -> bool {
        // 原生日期选择器使用样本闰年，2 月 29 日是合法生日。
        let days = match month {
            2 => 29,
            4 | 6 | 9 | 11 => 30,
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            _ => return false,
        };
        (1..=days).contains(&day)
    }

    pub fn birthday_enabled(package: &Package) -> bool {
        dtnext_rules_core::gamedata::root(package)
            .and_then(|root| root.bool("IsBirthdayFuncEnabled")) == Some(true)
    }

    pub fn bind_birthday(
        state: &mut PlayerState, package: Option<&Package>, month: i64, day: i64,
    ) -> RuleResult<bool> {
        RuleError::reject_if(!valid_birthday(month, day), "无效的生日日期")?;

        let old_month = state.get_i64(&["status", "birthday", "month"]);
        let old_day = state.get_i64(&["status", "birthday", "day"]);
        if let (Some(old_month), Some(old_day)) = (old_month, old_day) {
            if valid_birthday(old_month, old_day) {
                if (old_month, old_day) == (month, day) {
                    return Ok(false);
                }
                return Err(RuleError::bad_request("生日已绑定，不可修改"));
            }
        }

        // BirthdaySettingShowStageId selects the native prompt, not a
        // permission check for an explicit bind from the profile.
        RuleError::reject_if(!package.is_some_and(birthday_enabled), "当前内容包未启用生日设置")?;
        Ok(state.set_value(
            &["status", "birthday"],
            json!({ "month": month, "day": day }),
        )?)
    }
}

pub mod business_card {
    use std::collections::HashSet;
    use dtnext_rules_core::prelude::*;

    pub use dtnext_rules_core::tables::DISPLAY_META_TABLE;

    const COMPONENT_ORDER: i64 = 1;
    const SKIN_ID: i64 = 2;
    const MISC: i64 = 4;
    const SKIN_TMPL: i64 = 8;
    const ALL_FLAGS: i64 = 15;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum NameCardKind {
        Skin,
        Component,
    }

    fn card_data(package: &Package) -> RuleResult<Record<'_>> {
        package
            .root(DISPLAY_META_TABLE)
            .and_then(|root| root.table("NameCardV2Data")).or_internal("内容包缺少名片配置")
    }

    fn card_entry<'a>(data: Record<'a>, kind: NameCardKind, id: &str) -> Option<Record<'a>> {
        let field = match kind {
            NameCardKind::Skin => "SkinData",
            NameCardKind::Component => "RemovableModuleData",
        };
        let entries = data.list(field)?;
        (0..entries.len()).find_map(|index| {
            let entry = entries.table(index)?;
            (entry.str("Key") == Some(id))
                .then(|| entry.table("Value"))
                .flatten()
        })
    }

    // 已有分区即使为 null 也属于存档，不能重新发放初始主题。
    pub(crate) fn initialize_default(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
        if state.contains(&["nameCardStyle"]) {
            return Ok(());
        }
        let Ok(data) = card_data(package) else {
            return Ok(());
        };
        let Some(id) = data
            .table("Consts")
            .and_then(|row| row.str("DefaultNameCardSkinId"))
            .filter(|id| !id.is_empty())
        else {
            return Ok(());
        };
        let skin = some_or!(card_entry(data, NameCardKind::Skin, id), return Ok(()));
        let show_detail = some_or!(skin.bool("DefaultShowDetail"), return Ok(()));
        // FBO 会省略零值和 false，确认内置主题还需检查解锁条件和排期均为空。
        if skin.str("Id") != Some(id)
            || skin.i64_or_zero("UnlockConditionCnt") != 0
            || skin.bool("IsTimeLimit").unwrap_or_default()
            || !skin.list("UnlockDescList").is_some_and(|list| list.is_empty())
            || !skin.list("TimeLimitInfoList").is_some_and(|list| list.is_empty())
            || !skin.i64("SkinTmplCnt").is_some_and(|count| count > 0)
            || skin.i64("SkinStartTime").is_some_and(|since| since > now)
        {
            return Ok(());
        }

        state.set_value(
            &["nameCardStyle"],
            json!({
                "componentOrder": [],
                "skin": { "selected": id, "state": { (id): { "unlock": true, "progress": null } }, "tmpl": {} },
                "misc": { "showDetail": show_detail, "showBirthday": false }
            }),
        )?;
        Ok(())
    }

    fn boolean(value: &Value) -> Option<bool> {
        match value {
            Value::Bool(value) => Some(*value),
            Value::Number(_) if value.as_i64() == Some(0) => Some(false),
            Value::Number(_) if value.as_i64() == Some(1) => Some(true),
            _ => None,
        }
    }

    fn owned_skin<'a>(state: &mut PlayerState, data: Record<'a>, id: &str) -> RuleResult<Record<'a>> {
        let skin = card_entry(data, NameCardKind::Skin, id)
            .ok_or_else(|| RuleError::bad_request(format!("未知名片皮肤：{id}")))?;
        if state.get(&["nameCardStyle", "skin", "state", id, "unlock"]).as_ref().and_then(boolean)
            != Some(true)
        {
            return Err(RuleError::bad_request(format!("名片皮肤未解锁：{id}")));
        }
        Ok(skin)
    }

    #[derive(Default)]
    struct CardEdit<'a> {
        order: Option<&'a Value>,
        selected: Option<&'a str>,
        template: Option<(&'a str, i64)>,
        misc: Vec<(&'static str, bool)>,
    }

    impl CardEdit<'_> {
        fn apply(self, state: &mut PlayerState) -> RuleResult<bool> {
            let root = &["nameCardStyle"];
            let mut changed = false;
            if let Some(order) = self.order {
                changed |= state.set_value_with_delta_root(root, &["componentOrder"], order)?;
            }
            if let Some(id) = self.selected {
                changed |= state.set_value_with_delta_root(root, &["skin", "selected"], json!(id))?;
            }
            if let Some((id, template)) = self.template {
                changed |= state.set_value_with_delta_root(root, &["skin", "tmpl", id], json!(template))?;
            }
            for (key, value) in self.misc {
                changed |= state.set_value_with_delta_root(root, &["misc", key], json!(value))?;
            }
            if !state.contains(root) {
                changed |= state.set_value(root, json!({}))?;
            }
            Ok(changed)
        }
    }

    // 客户端会给 EditNameCardFlag 未选中的字段传 null。选中字段格式错误时按协议忽略整次编辑，业务校验失败才报错。
    pub fn edit_name_card(
        state: &mut PlayerState,
        package: Option<&Package>,
        flag: i64,
        content: &Value,
    ) -> RuleResult<bool> {
        if flag <= 0 || flag & !ALL_FLAGS != 0 {
            return Ok(false);
        }
        let content = some_or!(content.as_object(), return Ok(false));
        let package = package.or_internal("内容包未加载，无法校验名片")?;
        let data = card_data(package)?;
        RuleError::internal_if(
            state.contains(&["nameCardStyle"]) && state.object_len(&["nameCardStyle"]).is_none(),
            "nameCardStyle 存档必须是对象",
        )?;
        let mut edit = CardEdit::default();

        if flag & COMPONENT_ORDER != 0 {
            let Some(Value::Array(components)) = content.get("component") else {
                return Ok(false);
            };
            let limit = data
                .table("Consts")
                .and_then(|constants| constants.i64("RemovableModuleMaxCount"))
                .and_then(|limit| usize::try_from(limit).ok()).or_internal("名片组件数量上限无效")?;
            RuleError::reject_if(components.len() > limit, "名片组件数量超过上限")?;
            let mut seen = HashSet::with_capacity(components.len());
            for component in components {
                let id = some_or!(component.as_str(), return Ok(false));
                if card_entry(data, NameCardKind::Component, id).is_none() {
                    return Err(RuleError::bad_request(format!("未知可移除名片组件：{id}")));
                }
                if !seen.insert(id) {
                    return Err(RuleError::bad_request(format!("名片组件重复：{id}")));
                }
            }
            edit.order = content.get("component");
        }

        if flag & (SKIN_ID | SKIN_TMPL) != 0 {
            let id = some_or!(content.field_str("skinId"), return Ok(false));
            if id.is_empty() {
                return Ok(false);
            }
            let skin_data = owned_skin(state, data, id)?;
            if flag & SKIN_ID != 0 {
                edit.selected = Some(id);
            }
            if flag & SKIN_TMPL != 0 {
                let template = some_or!(content.field_i64("skinTmpl"), return Ok(false));
                let count = skin_data
                    .i64("SkinTmplCnt").filter(|count| *count > 0).or_internal("名片皮肤模板数量无效")?;
                RuleError::reject_if(template < 0 || template >= count, "名片皮肤模板编号超出范围")?;
                RuleError::internal_if(
                    state.object_row(&["nameCardStyle", "skin", "tmpl"]).is_some_and(|row| !row.is_object()),
                    "名片 tmpl 必须是对象",
                )?;
                edit.template = Some((id, template));
            }
        }

        if flag & MISC != 0 {
            let misc = some_or!(content.field_object("misc"), return Ok(false));
            // 旧档用 0/1 表示布尔值。语义相同时保留原表示，避免无效编辑推进任务。
            for field in ["showDetail", "showBirthday"] {
                if let Some(value) = misc.get(field) {
                    edit.misc.push((field, some_or!(boolean(value), return Ok(false))));
                }
            }
            if !edit.misc.is_empty() {
                if let Some(stored) = state.object_row(&["nameCardStyle", "misc"]) {
                    RuleError::internal_if(!stored.is_object(), "名片 misc 必须是对象")?;
                    edit.misc.retain(|(key, value)| stored.get_value(key).as_ref().and_then(boolean) != Some(*value));
                }
            }
        }

        let changed = edit.apply(state)?;
        if changed {
            dtnext_rules_core::mission::on_edit_business_card(state, package)?;
        }
        Ok(changed)
    }
}

pub mod user_profile {
    use dtnext_rules_core::prelude::*;
    use dtnext_rules_core::item::{buy_ap_unlimited, current_ap, grant_ap, Resource};
    use dtnext_rules_core::reset::game_day_key;
    use dtnext_rules_core::tables::DISPLAY_META_TABLE;
    use dtnext_state::WalletCurrency;

    pub const NICKNAME_ACCEPTED: i64 = 0;
    const NICKNAME_INVALID_LENGTH: i64 = 1;
    const NICKNAME_SPECIAL_CHARACTER: i64 = 2;
    const NICKNAME_SENSITIVE_WORD: i64 = 3;

    const NICKNAME_SPECIAL_CHARS: &str = "~!@#$%^&*()_+{}|:\"<>?[]\\;',./";
    const NICKNAME_SENSITIVE_WORDS: &[&str] = &["admin", "ban", "banned", "forbidden", "root"];

    pub const DIAMOND_SHARD_INSUFFICIENT_MSG: &str = "至纯源石不足，是否前往商店购买至纯源石？";

    pub fn evaluate_nick_name(nick_name: &str) -> i64 {
        if nick_name.is_empty() {
            return NICKNAME_INVALID_LENGTH;
        }
        let lower = nick_name.to_lowercase();
        if NICKNAME_SENSITIVE_WORDS.contains(&lower.as_str()) {
            return NICKNAME_SENSITIVE_WORD;
        }
        if nick_name.chars().any(|ch| NICKNAME_SPECIAL_CHARS.contains(ch)) {
            return NICKNAME_SPECIAL_CHARACTER;
        }
        if nick_name.chars().count() > 16 {
            return NICKNAME_INVALID_LENGTH;
        }
        NICKNAME_ACCEPTED
    }

    pub fn change_secretary(
        state: &mut PlayerState,
        package: Option<&Package>,
        char_inst_id: i64,
        skin_id: &str,
    ) -> RuleResult<bool> {
        let key = char_inst_id.to_string();
        let _ = some_or!(state.get_str(&["troop", "chars", key.as_str(), "charId"]), return Ok(false));
        let package = package.or_internal("内容包未加载，无法校验秘书皮肤")?;
        let char_id = crate::char_rotation::secretary_profile(state, package, char_inst_id, skin_id)?;
        state.set_value(&["status", "secretary"], Value::String(char_id))?;
        state.set_value(
            &["status", "secretarySkinId"],
            Value::String(skin_id.to_string()),
        )?;
        Ok(true)
    }

    // 无起始时间的头像也可能属于活动，只有 DEFAULT 组在创建时发放。
    pub(crate) fn initialize_default_avatars(
        state: &mut PlayerState,
        package: &Package,
        now: i64,
    ) -> RuleResult {
        let Some(data) = package
            .root(DISPLAY_META_TABLE)
            .and_then(|root| root.table("PlayerAvatarData"))
        else {
            return Ok(());
        };
        let (Some(default), Some(list)) = (data.str("DefaultAvatarId"), data.list("AvatarList")) else {
            return Ok(());
        };
        struct DefaultIcons(Vec<(String, i64)>);
        let icons = package.cached_projection(|| {
            DefaultIcons(list.records().filter_map(|row| {
                let group = package.enum_name("enum__Torappu_PlayerAvatarGroupType", row.i64("AvatarType")?)?;
                let id = row.str("AvatarId")?;
                (group == "DEFAULT" && !id.is_empty()
                    && !row.bool("IsSecret").unwrap_or_default()
                    && !row.bool("AvatarLimit").unwrap_or_default())
                    .then(|| (id.to_owned(), row.i64_or_zero("AvatarStartTs")))
            }).collect())
        });
        if icons.0.iter().any(|(id, since)| id == default && *since <= now) {
            for (id, since) in &icons.0 {
                if *since <= now && !state.contains(&["avatar", "avatar_icon", id]) {
                    dtnext_rules_core::item::grant(state, Some(package), now, id, "PLAYER_AVATAR", 1)?;
                }
            }
        }
        Ok(())
    }

    pub fn change_avatar(
        state: &mut PlayerState,
        package: Option<&Package>,
        avatar_type: &str,
        avatar_id: &str,
    ) -> RuleResult {
        let package = package.or_internal("内容包未加载，无法校验头像")?;
        RuleError::reject_if(!matches!(avatar_type, "NONE" | "ASSISTANT" | "ICON" | "DEFAULT"), "未知头像类型")?;
        let Some(assistant) = avatar_assistant(package, avatar_id) else {
            return Err(RuleError::bad_request(format!("未知头像: {avatar_id}")));
        };
        RuleError::reject_if((avatar_type == "ASSISTANT") != assistant, "头像类型与头像不匹配")?;
        RuleError::reject_if(!assistant && !state.contains(&["avatar", "avatar_icon", avatar_id]), "头像尚未解锁")?;
        state.set_value(
            &["status", "avatar"],
            json!({ "type": avatar_type, "id": avatar_id }),
        )?;
        Ok(())
    }

    pub fn avatar_known(package: &Package, avatar_id: &str) -> bool {
        avatar_assistant(package, avatar_id).is_some()
    }

    fn avatar_assistant(package: &Package, avatar_id: &str) -> Option<bool> {
        let avatar = package.root(DISPLAY_META_TABLE)?
            .table("PlayerAvatarData")?.list("AvatarList")?.find_by_str("AvatarId", avatar_id)?;
        Some(avatar.i64("AvatarType") == Some(1))
    }

    pub fn change_resume(state: &mut PlayerState, resume: &str) -> RuleResult {
        state.set_value(&["status", "resume"], Value::from(resume))?;
        Ok(())
    }

    pub fn bind_nick_name(state: &mut PlayerState, nick_name: &str) -> RuleResult<i64> {
        let result = evaluate_nick_name(nick_name);
        if result != NICKNAME_ACCEPTED {
            return Ok(result);
        }
        if super::super::onboarding::started(state) {
            if nick_name.trim().is_empty() || nick_name.chars().any(char::is_control) {
                return Ok(NICKNAME_INVALID_LENGTH);
            }
            if let Some(existing) = state.get_str(&["status", "nickName"]).filter(|name| !name.is_empty()) {
                if existing == nick_name {
                    return Ok(NICKNAME_ACCEPTED);
                }
                return Err(RuleError::bad_request("角色已命名，请使用改名卡"));
            }
        }
        state.set_value(&["status", "nickName"], Value::from(nick_name))?;
        Ok(NICKNAME_ACCEPTED)
    }

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct RenameOutcome {
        pub result: i64,
    }

    pub fn use_rename_card(
        package: &Package,
        state: &mut PlayerState,
        now: i64,
        item_id: &str,
        inst_id: Option<&str>,
        nick_name: &str,
    ) -> RuleResult<RenameOutcome> {
        let (item_type, _) = dtnext_rules_core::item::item_meta(package, item_id)?;
        if item_type != "RENAMING_CARD" && item_type != "RENAMING_CARD_2" {
            return Err(RuleError::bad_request(format!(
                "该物品不是改名卡：{item_id}"
            )));
        }
        let result = evaluate_nick_name(nick_name);
        if result != NICKNAME_ACCEPTED {
            return Ok(RenameOutcome { result });
        }
        dtnext_rules_core::item::consumable::check_expiry(state, item_id, inst_id, now)?;
        Resource::of(&item_type, item_id, inst_id)
            .debit(state, Some((package, now)), item_id, 1)?;
        state.set_value(&["status", "nickName"], Value::from(nick_name))?;
        Ok(RenameOutcome {
            result: NICKNAME_ACCEPTED,
        })
    }

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct BuyApOutcome {
        pub allowed: bool,
        pub ap: i64,
    }

    /// 购买理智可以超过 maxAp，但整笔回复不得超过 ApBuyThreshold。
    pub fn buy_ap(
        package: Option<&Package>,
        state: &mut PlayerState,
        now: i64,
    ) -> RuleResult<BuyApOutcome> {
        let one_diamond_ap = positive_constant(package, "OneDiamondAp")?;
        let threshold = positive_constant(package, "ApBuyThreshold")?;
        let ap = current_ap(state, package, now);
        if ap.saturating_add(one_diamond_ap) > threshold {
            return Ok(BuyApOutcome { allowed: false, ap });
        }
        let unlimited = package.and_then(buy_ap_unlimited)
            .or_internal("内容包缺少有效的理智购买次数规则")?;
        let mut next = state.fork();
        if !unlimited {
            let current_day = state.get_i64(&["status", "lastRefreshTs"])
                .is_some_and(|last| last > 0 && game_day_key(last) == game_day_key(now));
            let remain = state.get_i64_or_zero(&["status", "buyApRemainTimes"]);
            if !current_day || remain <= 0 {
                return Ok(BuyApOutcome { allowed: false, ap });
            }
            next.set_i64(&["status", "buyApRemainTimes"], remain - 1)?;
        }
        let cost = positive_constant(package, "ApBuyCost")?;
        RuleError::reject_if(state.wallet_balance(WalletCurrency::AndroidDiamond) < cost, "至纯源石不足")?;
        Resource::Wallet(WalletCurrency::AndroidDiamond)
            .debit(&mut next, package.map(|pkg| (pkg, now)), "至纯源石", cost)?;
        let ap = grant_ap(&mut next, package, now, one_diamond_ap)?;
        *state = next;
        Ok(BuyApOutcome { allowed: true, ap })
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum DiamondShardOutcome {
        Insufficient,
        Ok { shard: i64 },
    }

    pub fn exchange_diamond_shard(
        package: Option<&Package>,
        state: &mut PlayerState,
        count: i64,
    ) -> RuleResult<DiamondShardOutcome> {
        RuleError::reject_if(count <= 0, "非法参数")?;
        if state.wallet_balance(WalletCurrency::AndroidDiamond) < count {
            return Ok(DiamondShardOutcome::Insufficient);
        }
        let rate = positive_constant(package, "DiamondToShdRate")?;
        let amount = count.checked_mul(rate).or_bad_request("兑换数量超出上限")?;
        state.try_update(|next| {
            Resource::Wallet(WalletCurrency::AndroidDiamond).debit(next, None, "至纯源石", count)?;
            let added = Resource::Wallet(WalletCurrency::DiamondShard).credit(next, amount)?;
            Ok(DiamondShardOutcome::Ok { shard: added })
        })
    }

    fn positive_constant(package: Option<&Package>, field: &str) -> RuleResult<i64> {
        package.and_then(dtnext_rules_core::gamedata::root)
            .and_then(|row| row.i64(field)).filter(|value| *value > 0)
            .ok_or_else(|| RuleError::internal(format!("内容包缺少有效的 gamedata_const.{field}")))
    }
}

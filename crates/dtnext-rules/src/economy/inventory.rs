//! Inventory actions and resource lock ownership; keep their command shapes and validation distinct.

pub mod item {
    use dtnext_rules_core::prelude::*;
    use dtnext_rules_core::character::{GAME_DATA_CLASS, GAME_DATA_TABLE};
    use dtnext_rules_core::item::{consumable, current_ap, grant, item_meta, pack_content, Resource};
    use dtnext_rules_core::tables::ITEM_TABLE;

    pub use dtnext_rules_core::item::{grant_ap, item_type_name, pack_rewards};
    pub use dtnext_rules_core::reward::{GrantedItem, ITEM_TYPE_ENUM};

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct UseItemRequest {
        pub item_id: String,
        pub inst_id: Option<String>,
        pub count: i64,
    }

    impl UseItemRequest {
        pub fn new(item_id: impl Into<String>, inst_id: Option<String>, count: i64) -> Self {
            Self {
                item_id: item_id.into(),
                inst_id,
                count,
            }
        }
    }

    #[derive(Debug, Clone, Default)]
    pub struct UseItemOutcome {
        pub items: Vec<GrantedItem>,
    }

    pub fn use_item(
        pkg: &Package,
        state: &mut PlayerState,
        now: i64,
        req: &UseItemRequest,
    ) -> RuleResult<UseItemOutcome> {
        use_items(pkg, state, now, std::slice::from_ref(req))
    }

    /// 同一批中后续物品可以使用前项的产出；全部成功后才提交状态。
    pub fn use_items(
        pkg: &Package,
        state: &mut PlayerState,
        now: i64,
        requests: &[UseItemRequest],
    ) -> RuleResult<UseItemOutcome> {
        state.try_update(|next| {
            let mut outcome = UseItemOutcome::default();
            for req in requests {
                apply_use_item(pkg, next, now, req, &mut outcome)?;
            }
            Ok(outcome)
        })
    }

    fn apply_use_item(
        pkg: &Package,
        state: &mut PlayerState,
        now: i64,
        req: &UseItemRequest,
        outcome: &mut UseItemOutcome,
    ) -> RuleResult {
        enum Effect {
            Pack(Vec<GrantedItem>),
            Ap(i64),
        }

        RuleError::reject_if(req.count <= 0, "数量必须为正整数")?;
        let id = req.item_id.as_str();
        let inst = req.inst_id.as_deref();
        let (item_type, name) = item_meta(pkg, id)?;
        let effect = match item_type.as_str() {
            "ITEM_PACK" => Effect::Pack(pack_content(pkg, id, req.count)?),
            "AP_SUPPLY" => {
                let ap = pkg
                    .record(ITEM_TABLE, "ApSupplies", id)
                    .and_then(|row| row.i64("Ap"))
                    .filter(|&ap| ap > 0)
                    .ok_or_else(|| RuleError::bad_request(format!("该物品无法使用（缺少理智配置）：{id}")))?
                    .checked_mul(req.count).or_bad_request("理智数量溢出")?;
                Effect::Ap(ap)
            }
            _ => return Err(RuleError::bad_request("该物品不能直接使用")),
        };
        consumable::check_expiry(state, id, inst, now)?;
        if let Effect::Ap(ap) = effect {
            let limit = ap_buy_threshold(pkg).or_bad_request("该物品无法使用（缺少理智上限配置）")?;
            let next = current_ap(state, Some(pkg), now).checked_add(ap).or_bad_request("理智数量溢出")?;
            RuleError::reject_if(next > limit, "使用后理智将超过上限")?;
        }
        Resource::of(&item_type, id, inst).debit(state, Some((pkg, now)), &name, req.count)?;
        match effect {
            Effect::Pack(pack) => {
                for bundle in pack {
                    grant(state, Some(pkg), now, &bundle.id, &bundle.ty, bundle.count)?;
                    outcome.items.push(bundle);
                }
            }
            Effect::Ap(ap) => {
                grant_ap(state, Some(pkg), now, ap)?;
            }
        }
        Ok(())
    }

    fn ap_buy_threshold(package: &Package) -> Option<i64> {
        package
            .root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)?
            .i64("ApBuyThreshold")
            .filter(|&limit| limit > 0)
    }

    /// 客户端仓库说明：有期限的药剂到期后自动使用，兑换理智不超过上限。
    pub(crate) fn auto_use_expired_ap(
        state: &mut PlayerState,
        package: &Package,
        now: i64,
    ) -> RuleResult<bool> {
        let Some(limit) = ap_buy_threshold(package) else { return Ok(false) };
        let mut amount = 0i64;
        for id in state.object_keys(&["consumable"]).unwrap_or_default() {
            let Some(ap) = package
                .record(ITEM_TABLE, "ApSupplies", &id)
                .filter(|row| row.bool("HasTs") == Some(true))
                .and_then(|row| row.i64("Ap"))
                .filter(|&ap| ap > 0)
            else {
                continue;
            };
            for inst in state.object_keys(&["consumable", &id]).unwrap_or_default() {
                let expires = state.get_i64_or_zero(&["consumable", &id, &inst, "ts"]);
                let count = state.get_i64_or_zero(&["consumable", &id, &inst, "count"]);
                if count > 0 && expires > 0 && expires < now {
                    state.remove_value_with_delta(&["consumable", &id, &inst])?;
                    amount = amount.saturating_add(ap.saturating_mul(count));
                }
            }
        }
        if amount == 0 {
            return Ok(false);
        }
        let room = limit.saturating_sub(current_ap(state, Some(package), now));
        if room > 0 {
            grant_ap(state, Some(package), now, amount.min(room))?;
        }
        Ok(true)
    }
}

pub mod reslock {
    // 取出时不再校验 CanReslock，以便资格调整后仍可取回历史物品。

    use dtnext_rules_core::prelude::*;

    pub use dtnext_rules_core::tables::{ITEM_TABLE, ITEMS_CONTAINER};
    pub use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
    const CLASSIFY_TYPE_ENUM: &str = dtnext_data::enums::ITEM_CLASSIFY_TYPE;
    const MAX_COUNT: i64 = i32::MAX as i64;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ReslockKind {
        LockInventory,
        UnlockInventory,
        LockConsumable,
        UnlockConsumable,
    }

    impl ReslockKind {
        pub fn wire(self) -> &'static str {
            match self {
                Self::LockInventory => "lockInventory",
                Self::UnlockInventory => "unlockInventory",
                Self::LockConsumable => "lockConsumable",
                Self::UnlockConsumable => "unlockConsumable",
            }
        }

        pub fn from_wire(text: &str) -> Option<Self> {
            Some(match text {
                "lockInventory" => Self::LockInventory,
                "unlockInventory" => Self::UnlockInventory,
                "lockConsumable" => Self::LockConsumable,
                "unlockConsumable" => Self::UnlockConsumable,
                _ => return None,
            })
        }
    }

    pub fn assert_reslockable(package: Option<&Package>, item_id: &str) -> RuleResult {
        let package = package.or_internal("内容包未加载，无法校验保险库资格")?;
        let Some(record) = package.record(ITEM_TABLE, ITEMS_CONTAINER, item_id) else {
            return Err(RuleError::bad_request(format!("物品不存在：{item_id}")));
        };
        if record.bool("CanReslock") != Some(true) {
            return Err(RuleError::bad_request(format!(
                "该物品不可存入保险库：{item_id}"
            )));
        }
        Ok(())
    }

    fn assert_bucket(package: Option<&Package>, item_id: &str, consumable: bool) -> RuleResult {
        let package =
            package.or_internal("内容包未加载，无法校验保险库物品分类")?;
        let record = package
            .record(ITEM_TABLE, ITEMS_CONTAINER, item_id)
            .ok_or_else(|| RuleError::bad_request(format!("物品不存在：{item_id}")))?;
        let classify = record
            .str("ClassifyType")
            .or_else(|| {
                record
                    .i64("ClassifyType")
                    .and_then(|v| package.enum_name(CLASSIFY_TYPE_ENUM, v))
            })
            .ok_or_else(|| RuleError::internal(format!("物品分类缺失：{item_id}")))?;
        let correct = if consumable {
            classify == "CONSUME"
        } else {
            matches!(classify, "NORMAL" | "MATERIAL" | "MEMENTO")
        };
        if !correct {
            return Err(RuleError::bad_request(format!(
                "保险库物品分类与操作不符：{item_id}"
            )));
        }
        Ok(())
    }

    fn validate_count(count: i64) -> RuleResult {
        RuleError::reject_if(!(1..=MAX_COUNT).contains(&count), "数量必须为正 int32")?;
        Ok(())
    }

    fn parse_inst(inst_id: &str) -> RuleResult<String> {
        let valid = inst_id
            .parse::<i32>()
            .ok()
            .filter(|&v| v > 0)
            .filter(|v| v.to_string() == inst_id);
        valid.map(|v| v.to_string()).ok_or_else(|| {
            RuleError::bad_request(format!("消耗品实例 id 必须为规范正 int32：{inst_id}"))
        })
    }

    fn object(value: Option<Value>, label: &str) -> RuleResult<Map<String, Value>> {
        match value {
            None => Ok(Map::new()),
            Some(Value::Object(map)) => Ok(map),
            Some(_) => Err(RuleError::internal(format!(
                "保险库相关存档结构损坏：{label}"
            ))),
        }
    }

    fn partition(state: &mut PlayerState, key: &str) -> RuleResult<Option<Value>> {
        // get() 会把顶层分区解析为对象；损坏的根值解析失败时会消费原始缓冲。
        // 先用无副作用的字节接口校验形状，拒绝请求不能改变既有存档。
        let mut bytes = Vec::new();
        if !state.append_partition_json(key, &mut bytes) {
            return Ok(None);
        }
        dtnext_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| RuleError::internal(format!("保险库相关分区 JSON 损坏：{key}")))
    }

    fn read_reslock(state: &mut PlayerState) -> RuleResult<Map<String, Value>> {
        let mut container = object(partition(state, "reslock")?, "reslock")?;
        for key in ["inventory", "consumable"] {
            match container.get(key) {
                None => {
                    container.insert(key.to_string(), Value::Object(Map::new()));
                }
                Some(Value::Object(_)) => {}
                Some(_) => {
                    return Err(RuleError::internal(format!(
                        "保险库存档结构损坏：reslock.{key}"
                    )))
                }
            }
        }
        Ok(container)
    }

    fn bucket<'a>(container: &'a mut Map<String, Value>, key: &str) -> &'a mut Map<String, Value> {
        container
            .get_mut(key)
            .and_then(Value::as_object_mut)
            .expect("read_reslock validated both buckets")
    }

    fn stored_count(value: Option<&Value>, label: &str) -> RuleResult<i64> {
        match value {
            None => Ok(0),
            Some(value) => value
                .as_i64()
                .filter(|v| (0..=MAX_COUNT).contains(v))
                .ok_or_else(|| RuleError::internal(format!("保险库相关存档数量非法：{label}"))),
        }
    }

    fn add_count(owned: i64, count: i64) -> RuleResult<i64> {
        owned.checked_add(count).filter(|v| *v <= MAX_COUNT).or_bad_request("保险库转移后数量超出 int32")
    }

    fn inventory_count(state: &mut PlayerState, item_id: &str) -> RuleResult<i64> {
        let inventory = object(partition(state, "inventory")?, "inventory")?;
        stored_count(inventory.get(item_id), &format!("inventory.{item_id}"))
    }

    fn live_instance(
        state: &mut PlayerState,
        item_id: &str,
        inst: &str,
    ) -> RuleResult<Option<Map<String, Value>>> {
        let consumable = object(partition(state, "consumable")?, "consumable")?;
        let item = object(
            consumable.get(item_id).cloned(),
            &format!("consumable.{item_id}"),
        )?;
        item.get(inst)
            .cloned()
            .map(|value| object(Some(value), &format!("consumable.{item_id}.{inst}")))
            .transpose()
    }

    fn locked_instances(
        container: &mut Map<String, Value>,
        item_id: &str,
    ) -> RuleResult<Map<String, Value>> {
        object(
            bucket(container, "consumable").get(item_id).cloned(),
            &format!("reslock.consumable.{item_id}"),
        )
    }

    fn instance_fields(entry: &Map<String, Value>, label: &str) -> RuleResult<(i64, i64)> {
        let count = entry.field_i64("count")
            .filter(|v| (0..=MAX_COUNT).contains(v))
            .ok_or_else(|| RuleError::internal(format!("消耗品实例数量非法：{label}")))?;
        let ts = entry.field_i64("ts")
            .ok_or_else(|| RuleError::internal(format!("消耗品实例有效期非法：{label}")))?;
        Ok((count, ts))
    }

    fn assert_active(ts: i64, now: i64) -> RuleResult {
        // 官方 ItemUtil.ConsumableInfo.IsValid: count > 0 && (ts < 0 || ts > curTs)。
        RuleError::reject_if(ts >= 0 && ts <= now, "消耗品实例已过期")?;
        Ok(())
    }

    pub fn lock_inventory(
        state: &mut PlayerState,
        package: Option<&Package>,
        item_id: &str,
        count: i64,
    ) -> RuleResult<i64> {
        validate_count(count)?;
        assert_reslockable(package, item_id)?;
        assert_bucket(package, item_id, false)?;
        let owned = inventory_count(state, item_id)?;
        if owned < count {
            return Err(RuleError::bad_request(format!(
                "物品不足：{item_id} 持有 {owned} < 需要 {count}"
            )));
        }
        let mut container = read_reslock(state)?;
        let locked = stored_count(
            bucket(&mut container, "inventory").get(item_id),
            &format!("reslock.inventory.{item_id}"),
        )?;
        let next = add_count(locked, count)?;
        bucket(&mut container, "inventory").insert(item_id.to_string(), json!(next));
        state.inventory_set(item_id, owned - count)?;
        state.set_value(&["reslock"], Value::Object(container))?;
        Ok(count)
    }

    pub fn unlock_inventory(
        state: &mut PlayerState,
        package: Option<&Package>,
        item_id: &str,
        count: i64,
    ) -> RuleResult<i64> {
        validate_count(count)?;
        assert_bucket(package, item_id, false)?;
        let mut container = read_reslock(state)?;
        let locked = stored_count(
            bucket(&mut container, "inventory").get(item_id),
            &format!("reslock.inventory.{item_id}"),
        )?;
        if locked < count {
            return Err(RuleError::bad_request(format!(
                "保险库内物品不足：{item_id} 存有 {locked} < 需要 {count}"
            )));
        }
        let owned = inventory_count(state, item_id)?;
        let next = add_count(owned, count)?;
        bucket(&mut container, "inventory").insert(item_id.to_string(), json!(locked - count));
        state.inventory_set(item_id, next)?;
        state.set_value(&["reslock"], Value::Object(container))?;
        Ok(count)
    }

    /// 消耗品实例存入；相同实例两侧必须保存同一有效期，不能借合并延长时效。
    pub fn lock_consumable(
        state: &mut PlayerState,
        package: Option<&Package>,
        inst_id: &str,
        item_id: &str,
        count: i64,
        now: i64,
    ) -> RuleResult<i64> {
        validate_count(count)?;
        assert_reslockable(package, item_id)?;
        assert_bucket(package, item_id, true)?;
        let inst = parse_inst(inst_id)?;
        let mut source = live_instance(state, item_id, &inst)?
            .ok_or_else(|| RuleError::bad_request(format!("消耗品实例不存在：{item_id}#{inst}")))?;
        let (owned, ts) = instance_fields(&source, &format!("consumable.{item_id}.{inst}"))?;
        assert_active(ts, now)?;
        if owned < count {
            return Err(RuleError::bad_request(format!(
                "物品不足：{item_id}#{inst} 持有 {owned} < 需要 {count}"
            )));
        }
        let mut container = read_reslock(state)?;
        let mut instances = locked_instances(&mut container, item_id)?;
        let mut destination = match instances.get(&inst) {
            None => json!({"count":0,"ts":ts}).as_object().unwrap().clone(),
            Some(value) => object(
                Some(value.clone()),
                &format!("reslock.consumable.{item_id}.{inst}"),
            )?,
        };
        let (locked, locked_ts) = instance_fields(
            &destination,
            &format!("reslock.consumable.{item_id}.{inst}"),
        )?;
        RuleError::reject_if(locked_ts != ts, "消耗品实例有效期冲突")?;
        let next = add_count(locked, count)?;
        destination.insert("count".to_string(), json!(next));
        source.insert("count".to_string(), json!(owned - count));
        instances.insert(inst.clone(), Value::Object(destination));
        bucket(&mut container, "consumable").insert(item_id.to_string(), Value::Object(instances));
        state.set_value(&["consumable", item_id, &inst], Value::Object(source))?;
        state.set_value(&["reslock"], Value::Object(container))?;
        Ok(count)
    }

    /// 消耗品实例取出；缺失实例按保险库中的原始 ts 重建，已过期物品不能复活。
    pub fn unlock_consumable(
        state: &mut PlayerState,
        package: Option<&Package>,
        inst_id: &str,
        item_id: &str,
        count: i64,
        now: i64,
    ) -> RuleResult<i64> {
        validate_count(count)?;
        assert_bucket(package, item_id, true)?;
        let inst = parse_inst(inst_id)?;
        let mut container = read_reslock(state)?;
        let mut instances = locked_instances(&mut container, item_id)?;
        let value = instances
            .get(&inst)
            .cloned()
            .ok_or_else(|| RuleError::bad_request(format!("保险库内无该实例：{item_id}#{inst}")))?;
        let mut source = object(Some(value), &format!("reslock.consumable.{item_id}.{inst}"))?;
        let (locked, ts) = instance_fields(&source, &format!("reslock.consumable.{item_id}.{inst}"))?;
        assert_active(ts, now)?;
        if locked < count {
            return Err(RuleError::bad_request(format!(
                "保险库内物品不足：{item_id}#{inst} 存有 {locked} < 需要 {count}"
            )));
        }
        let mut destination = live_instance(state, item_id, &inst)?
            .unwrap_or_else(|| json!({"count":0,"ts":ts}).as_object().unwrap().clone());
        let (owned, owned_ts) = instance_fields(&destination, &format!("consumable.{item_id}.{inst}"))?;
        RuleError::reject_if(owned_ts != ts, "消耗品实例有效期冲突")?;
        let next = add_count(owned, count)?;
        source.insert("count".to_string(), json!(locked - count));
        destination.insert("count".to_string(), json!(next));
        instances.insert(inst.clone(), Value::Object(source));
        bucket(&mut container, "consumable").insert(item_id.to_string(), Value::Object(instances));
        state.set_value(&["consumable", item_id, &inst], Value::Object(destination))?;
        state.set_value(&["reslock"], Value::Object(container))?;
        Ok(count)
    }

    pub fn apply_reslock(
        state: &mut PlayerState,
        package: Option<&Package>,
        kind: ReslockKind,
        item_id: &str,
        inst_id: Option<&str>,
        count: i64,
        now: i64,
    ) -> RuleResult<i64> {
        match kind {
            ReslockKind::LockInventory => lock_inventory(state, package, item_id, count),
            ReslockKind::UnlockInventory => unlock_inventory(state, package, item_id, count),
            ReslockKind::LockConsumable => {
                lock_consumable(state, package, inst_id.unwrap_or(""), item_id, count, now)
            }
            ReslockKind::UnlockConsumable => {
                unlock_consumable(state, package, inst_id.unwrap_or(""), item_id, count, now)
            }
        }
    }
}

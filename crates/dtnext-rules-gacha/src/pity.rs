//! Shared rarity history and target guarantees have separate ledgers.

pub(super) mod shared {
    use super::super::*;
    use dtnext_rules_core::ext::{ext_remove, ext_set};

    #[derive(Debug, Clone, Copy)]
    pub(in super::super) struct PityState {
        pub(in super::super) cnt: i64,
        pub(in super::super) max_cnt: i64,
        pub(in super::super) avail: bool,
        pub(in super::super) non_hit: i64,
    }

    /// 抽前保底来源由服务端确定，None 表示历史未知。
    pub(in super::super) struct GachaPityRecord {
        pub(in super::super) scope: String,
        pub(in super::super) non_hit_before: Option<i64>,
        pub(in super::super) source: String,
        pub(in super::super) source_ts: i64,
    }

    // 同一规则枚举可能同时包含标准和限定池。只有明确的跨池延续文案才能证明共享关系。
    pub fn gacha_pity_scope(tables: &GachaTables, pool_id: &str) -> RuleResult<String> {
        let pool = tables
            .pool(pool_id)
            .ok_or_else(|| RuleError::bad_request(format!("卡池不存在：{pool_id}")))?;
        if let Some(facts) = tables.published.get(pool_id) {
            return Ok(match facts.scope {
                super::super::published::Scope::Classic => "classic".to_owned(),
                super::super::published::Scope::Standard => "standard".to_owned(),
                super::super::published::Scope::Pool => format!("pool:{pool_id}"),
            });
        }
        if pool.rule_type == "BACKFLOW" {
            return Ok(format!("pool:{pool_id}"));
        }
        fn collect(value: &Value, scopes: &mut (bool, bool)) {
            match value {
                Value::Array(values) => values.iter().for_each(|value| collect(value, scopes)),
                Value::Object(object) if object.field_str("gachaObject") == Some("TEXT") => {
                    let text = some_or!(object.field_str("param"), return);
                    let mut plain = String::with_capacity(text.len());
                    let mut in_tag = false;
                    for ch in text.chars() {
                        match ch {
                            '<' => in_tag = true,
                            '>' => in_tag = false,
                            _ if !in_tag && !ch.is_whitespace() => plain.push(ch),
                            _ => {}
                        }
                    }
                    scopes.0 |= plain.contains("该次数不会因为【标准寻访】的结束而清零");
                    scopes.1 |= plain.contains("该次数不会因为【中坚寻访】的结束而清零");
                }
                _ => {}
            }
        }
        let mut scopes = (false, false);
        if let Some(list) = tables
            .details
            .get(pool_id)
            .and_then(|detail| detail.get("gachaObjList"))
        {
            collect(list, &mut scopes);
        }
        Ok(match scopes {
            (true, false) => "standard".to_string(),
            (false, true) => "classic".to_string(),
            _ => format!("pool:{pool_id}"),
        })
    }

    // 已用的独立账本无法仅凭计数并入标准账本，保留原隔离关系。
    pub(in super::super) fn live_gacha_pity_scope(
        tables: &GachaTables,
        state: &mut PlayerState,
        pool_id: &str,
    ) -> RuleResult<String> {
        if tables.published.contains_key(pool_id)
            || tables
                .pool(pool_id)
                .is_some_and(|pool| matches!(pool.rule_type.as_str(), "SINGLE" | "CLASSIC_DOUBLE"))
        {
            let isolated = format!("pool:{pool_id}");
            if state.contains(&["dnExt", "gacha", "pityV3", &isolated]) {
                return Ok(isolated);
            }
        }
        gacha_pity_scope(tables, pool_id)
    }

    fn validate_pity_record(record: &GachaPityRecord, pool_id: &str) -> RuleResult {
        let scope_valid = matches!(record.scope.as_str(), "standard" | "classic")
            || record.scope == format!("pool:{pool_id}");
        let count_valid = record
            .non_hit_before
            .map(|count| count >= 0)
            .unwrap_or(true);
        let source_valid = match record.source.as_str() {
            "unknown" => record.non_hit_before.is_none(),
            "fresh" | "wal" | "six_star" => record.non_hit_before.is_some(),
            _ => false,
        };
        RuleError::internal_if(
            !scope_valid || !count_valid || !source_valid || record.source_ts < 0,
            "v3 寻访保底来源记录无效",
        )?;
        Ok(())
    }

    pub fn reset_return_pity(
        state: &mut PlayerState,
        pool_id: &str,
        now: i64,
    ) -> RuleResult {
        state.remove_value_with_delta(&["gacha", "backflow", pool_id])?;
        state.remove_value_with_delta(&["gacha", "normal", pool_id])?;
        ext_remove(state, &["gacha", "normal", pool_id])?;
        fresh_origin_v3(state)?;
        store_pity_record(
            state,
            &GachaPityRecord {
                scope: format!("pool:{pool_id}"),
                non_hit_before: Some(0),
                source: "wal".into(),
                source_ts: now,
            },
        )
    }

    pub(in super::super) fn store_pity_record(
        state: &mut PlayerState,
        record: &GachaPityRecord,
    ) -> RuleResult {
        let path = ["gacha", "pityV3", record.scope.as_str()];
        ext_set_i64(state, &[path[0], path[1], path[2], "version"], 3)?;
        ext_set(
            state,
            &[path[0], path[1], path[2], "source"],
            json!(record.source),
        )?;
        ext_set_i64(
            state,
            &[path[0], path[1], path[2], "sourceTs"],
            record.source_ts,
        )?;
        if let Some(count) = record.non_hit_before {
            ext_set_i64(state, &[path[0], path[1], path[2], "nonHit"], count)?;
        } else {
            ext_remove(state, &[path[0], path[1], path[2], "nonHit"])?;
        }
        Ok(())
    }

    // 仅新建账号可初始化共享保底，空寻访表不足以证明是新账号。
    pub fn initialize_fresh_gacha_pity(state: &mut PlayerState) -> RuleResult {
        if no_pity_v3_ledger(state) {
            ext_set_i64(state, &["gacha", "freshOriginV3"], 1)?;
        }
        fresh_origin_v3(state)?;
        for scope in ["standard", "classic"] {
            if !state.contains(&["dnExt", "gacha", "pityV3", scope]) {
                store_pity_record(
                    state,
                    &GachaPityRecord {
                        scope: scope.to_string(),
                        non_hit_before: Some(0),
                        source: "fresh".to_string(),
                        source_ts: 0,
                    },
                )?;
            }
        }
        Ok(())
    }

    fn no_pity_v3_ledger(state: &mut PlayerState) -> bool {
        match state.get(&["dnExt", "gacha", "pityV3"]) {
            None => true,
            Some(Value::Object(map)) => map.is_empty(),
            _ => false,
        }
    }

    pub(in super::super) fn fresh_origin_v3(state: &mut PlayerState) -> RuleResult<bool> {
        match state.get(&["dnExt", "gacha", "freshOriginV3"]) {
            None => Ok(false),
            Some(value) if value.as_i64() == Some(1) => Ok(true),
            _ => Err(RuleError::internal("v3 寻访新档来源见证无效")),
        }
    }

    pub(in super::super) fn read_pity_record_v3(
        state: &mut PlayerState,
        scope: String,
        pool_id: &str,
    ) -> RuleResult<Option<GachaPityRecord>> {
        if !state.contains(&["dnExt", "gacha", "pityV3", &scope]) {
            return Ok(None);
        }
        let count = state.get(&["dnExt", "gacha", "pityV3", &scope, "nonHit"]);
        RuleError::internal_if(
            count.as_ref().is_some_and(|value| value.as_i64().is_none()),
            "v3 寻访保底计数类型无效",
        )?;
        fresh_origin_v3(state)?;
        let record = GachaPityRecord {
            non_hit_before: count.and_then(|value| value.as_i64()),
            source: state
                .get_str(&["dnExt", "gacha", "pityV3", &scope, "source"])
                .unwrap_or_default(),
            source_ts: ext_get_i64(state, &["gacha", "pityV3", &scope, "sourceTs"])
                .or_internal("v3 寻访保底来源时间缺失")?,
            scope,
        };
        if ext_get_i64(state, &["gacha", "pityV3", &record.scope, "version"]) != Some(3) {
            return Err(RuleError::internal("v3 寻访保底账本版本无效"));
        }
        validate_pity_record(&record, pool_id)?;
        Ok(Some(record))
    }

    pub(in super::super) fn prepare_pity_v3(
        state: &mut PlayerState,
        tables: &GachaTables,
        pool_id: &str,
        now: i64,
    ) -> RuleResult<GachaPityRecord> {
        let scope = live_gacha_pity_scope(tables, state, pool_id)?;
        if let Some(record) = read_pity_record_v3(state, scope.clone(), pool_id)? {
            return Ok(record);
        }
        let fresh_origin = fresh_origin_v3(state)?;
        let record = GachaPityRecord {
            scope,
            non_hit_before: fresh_origin.then_some(0),
            source: if fresh_origin { "fresh" } else { "unknown" }.to_string(),
            source_ts: if fresh_origin { 0 } else { now },
        };
        validate_pity_record(&record, pool_id)?;
        Ok(record)
    }

    pub(in super::super) fn advance_pity_v3(
        record: &mut GachaPityRecord,
        rank: i64,
        now: i64,
    ) -> RuleResult {
        if rank == SIX_STAR {
            record.non_hit_before = Some(0);
            record.source = "six_star".to_string();
            record.source_ts = now;
        } else if let Some(count) = record.non_hit_before {
            record.non_hit_before = Some(count.checked_add(1).or_internal("v3 寻访连续计数溢出")?);
        }
        Ok(())
    }

    pub(in super::super) fn read_pity(state: &mut PlayerState, pool: &PoolInfo) -> PityState {
        let pool_id = &pool.pool_id;
        PityState {
            cnt: state.get_i64_or_zero(&["gacha", "normal", pool_id, "cnt"]),
            max_cnt: pool.guarantee_five_count.unwrap_or(0),
            avail: pool.guarantee_five
                && state
                    .get(&["gacha", "normal", pool_id, "avail"])
                    .and_then(|value| value.as_bool())
                    .unwrap_or(true),
            non_hit: ext_get_i64(state, &["gacha", "normal", pool_id, "nonHit"]).unwrap_or(0),
        }
    }

    pub(in super::super) fn write_pity(
        state: &mut PlayerState,
        pool_id: &str,
        pity: &PityState,
    ) -> RuleResult {
        // 客户端展示的 rarity 从 4 起。逐字段写入，避免 Raw 对象阻断后续子路径。
        if !state.contains(&["gacha", "normal", pool_id]) {
            state.set_i64(&["gacha", "normal", pool_id, "cnt"], 0)?;
            state.set_i64(&["gacha", "normal", pool_id, "maxCnt"], pity.max_cnt)?;
            state.set_i64(&["gacha", "normal", pool_id, "rarity"], FIVE_STAR)?;
            state.set_value(
                &["gacha", "normal", pool_id, "avail"],
                Value::Bool(pity.avail),
            )?;
        }
        state.set_i64(&["gacha", "normal", pool_id, "cnt"], pity.cnt)?;
        ext_set_i64(state, &["gacha", "normal", pool_id, "nonHit"], pity.non_hit)?;
        state.set_value(
            &["gacha", "normal", pool_id, "avail"],
            Value::Bool(pity.avail),
        )?;
        Ok(())
    }
}

pub(super) mod guarantee {
    // 目标保障仅改变已抽中星级内的候选，不提高该星级概率。next5 含义未确认，一次性五星记录仅存于 dnExt。

    use super::super::{
        FIVE_STAR, GachaTables, PoolInfo, SIX_STAR, avail_chars, char_rarity, gacha_pity_scope,
        static_up_list,
    };
    use dtnext_rules_core::ext::{ext_get, ext_get_i64, ext_get_str, ext_set};
    use dtnext_rules_core::prelude::*;
    use serde::{Deserialize, Serialize};
    use std::collections::BTreeSet;

    const LEDGER_ROOT: &str = "guaranteesV3";
    const LOCAL_SOURCE: &str = "local_v3";

    // 历史未知时不能把缺失计数当作零，否则会重复发放一次性保障。
    #[derive(Debug, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Ledger {
        version: u8,
        source: String,
        rule_type: String,
        history: String,
        pulls: i64,
        single_misses: i64,
        single_used: bool,
        attain_sixes: i64,
        first_up_five: Option<String>,
        complement_used: bool,
        updated_at: Option<i64>,
    }

    impl Ledger {
        fn known(&self) -> bool {
            self.history != "unknown"
        }

        fn validate(&self, pool: &PoolInfo) -> RuleResult {
            if self.version != 3
                || self.source != LOCAL_SOURCE
                || self.rule_type != pool.rule_type
                || !matches!(
                    self.history.as_str(),
                    "unknown"
                        | "explicit_zero"
                        | "fresh_origin"
                        | "fresh_scope"
                        | "official_single"
                        | "official_attain"
                        | "observed_six"
                )
                || self.pulls < 0
                || self.single_misses < 0
                || self.attain_sixes < 0
                || self.updated_at.is_some_and(|time| time < 0)
            {
                return Err(RuleError::internal("v3 寻访目标保障账本无效"));
            }
            Ok(())
        }
    }

    fn read_bool(state: &mut PlayerState, path: &[&str]) -> Option<bool> {
        state.get(path).and_then(|value| value.as_bool())
    }

    fn store(state: &mut PlayerState, pool: &PoolInfo, ledger: &Ledger) -> RuleResult {
        let value = serde_json::to_value(ledger)
            .map_err(|error| RuleError::internal(format!("目标保障账本编码失败：{error}")))?;
        ext_set(state, &["gacha", LEDGER_ROOT, &pool.pool_id], value)?;
        Ok(())
    }

    fn existing(state: &mut PlayerState, pool: &PoolInfo) -> RuleResult<Option<Ledger>> {
        let value = some_or!(
            ext_get(state, &["gacha", LEDGER_ROOT, &pool.pool_id]),
            return Ok(None)
        );
        let ledger: Ledger = serde_json::from_value(value)
            .map_err(|error| RuleError::internal(format!("目标保障账本解码失败：{error}")))?;
        ledger.validate(pool)?;
        Ok(Some(ledger))
    }

    /// 必须在本次 write_pity 之前调用，避免把刚写出的 cnt=1 误当作旧档计数。
    fn initialize(
        state: &mut PlayerState,
        tables: &GachaTables,
        pool: &PoolInfo,
    ) -> RuleResult<Ledger> {
        if let Some(ledger) = existing(state, pool)? {
            return Ok(ledger);
        }
        let count = state.get_i64(&["gacha", "normal", &pool.pool_id, "cnt"]);
        let fresh_origin = ext_get_i64(state, &["gacha", "freshOriginV3"]) == Some(1);
        let scope = gacha_pity_scope(tables, &pool.pool_id)?;
        let fresh_scope = ext_get_str(state, &["gacha", "pityV3", &scope, "source"]).as_deref()
            == Some("fresh")
            && ext_get_i64(state, &["gacha", "pityV3", &scope, "nonHit"]) == Some(0);
        // 非零官方计数优先：即使共享组六星来源 fresh，也不能抹去这个池已有的历史。
        let history = if count == Some(0) {
            "explicit_zero"
        } else if count.is_none() && fresh_origin {
            "fresh_origin"
        } else if count.is_none() && fresh_scope {
            "fresh_scope"
        } else {
            "unknown"
        };
        let mut ledger = Ledger {
            version: 3,
            source: LOCAL_SOURCE.to_string(),
            rule_type: pool.rule_type.clone(),
            history: history.to_string(),
            pulls: count.unwrap_or(0).max(0),
            single_misses: 0,
            single_used: false,
            attain_sixes: 0,
            first_up_five: None,
            complement_used: false,
            updated_at: None,
        };
        if pool.rule_type == "SINGLE" {
            let misses = state.get_i64(&["gacha", "single", &pool.pool_id, "singleEnsureCnt"]);
            let used = read_bool(
                state,
                &["gacha", "single", &pool.pool_id, "singleEnsureUse"],
            );
            if let (Some(misses), Some(used)) = (misses, used) {
                RuleError::internal_if(misses < 0, "定向选调连续计数无效")?;
                ledger.history = "official_single".to_string();
                ledger.single_misses = misses;
                ledger.single_used = used;
            }
        } else if matches!(pool.rule_type.as_str(), "ATTAIN" | "CLASSIC_ATTAIN") {
            if let Some(sixes) = state.get_i64(&["gacha", "attain", &pool.pool_id, "attain6Count"])
            {
                RuleError::internal_if(sixes < 0, "首六星保障计数无效")?;
                ledger.history = "official_attain".to_string();
                ledger.attain_sixes = sixes;
            }
        }
        ledger.validate(pool)?;
        store(state, pool, &ledger)?;
        Ok(ledger)
    }

    pub(in super::super) fn plain_text(value: &Value, out: &mut String) {
        match value {
            Value::Array(items) => items.iter().for_each(|value| plain_text(value, out)),
            Value::Object(item) if item.field_str("gachaObject") == Some("TEXT") => {
                if let Some(text) = item.field_str("param") {
                    let mut in_tag = false;
                    for ch in text.chars() {
                        match ch {
                            '<' => in_tag = true,
                            '>' => in_tag = false,
                            _ if !in_tag && !ch.is_whitespace() => out.push(ch),
                            _ => {}
                        }
                    }
                    out.push('\n');
                }
            }
            _ => {}
        }
    }

    fn rule_text(tables: &GachaTables, pool: &PoolInfo) -> RuleResult<String> {
        let detail = tables
            .detail(&pool.pool_id)
            .or_internal("卡池缺少本期保障详情")?;
        let mut text = String::new();
        if let Some(list) = detail.get("gachaObjList") {
            plain_text(list, &mut text);
        }
        Ok(text)
    }

    pub(in super::super) fn number_between(text: &str, prefix: &str, suffix: &str) -> Option<i64> {
        text.match_indices(prefix).find_map(|(offset, _)| {
            let rest = &text[offset + prefix.len()..];
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            if digits.is_empty() || !rest[digits.len()..].starts_with(suffix) {
                return None;
            }
            digits.parse::<i64>().ok().filter(|number| *number > 0)
        })
    }

    fn single_threshold(tables: &GachaTables, pool: &PoolInfo) -> RuleResult<i64> {
        if tables
            .published
            .get(&pool.pool_id)
            .is_some_and(|facts| matches!(facts.kind, super::super::published::Kind::Single))
        {
            return Ok(150);
        }
        let text = rule_text(tables, pool)?;
        RuleError::internal_if(
            !text.contains("下一次招募到的六星干员") || !text.contains("仅生效一次"),
            "卡池缺少可核验的定向选调条款",
        )?;
        number_between(&text, "连续", "次没有获得本期出率上升的六星干员")
            .or_internal("卡池缺少可核验的定向选调门槛")
    }

    fn valid_ids(package: &Package, ids: Vec<String>, rank: i64) -> Vec<String> {
        ids.into_iter()
            .filter(|id| char_rarity(package, id) == Some(rank))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    fn up_ids(package: &Package, tables: &GachaTables, pool: &PoolInfo, rank: i64) -> Vec<String> {
        valid_ids(package, static_up_list(tables, &pool.pool_id, rank), rank)
    }

    fn nonempty(ids: Vec<String>) -> RuleResult<Option<Vec<String>>> {
        RuleError::internal_if(ids.is_empty(), "卡池保障目标为空或稀有度不符")?;
        Ok(Some(ids))
    }

    pub(in super::super) fn candidates(
        state: &mut PlayerState,
        package: &Package,
        tables: &GachaTables,
        pool: &PoolInfo,
        rank: i64,
    ) -> RuleResult<Option<Vec<String>>> {
        if !matches!(
            pool.rule_type.as_str(),
            "SINGLE" | "ATTAIN" | "CLASSIC_ATTAIN" | "LINKAGE"
        ) {
            return Ok(None);
        }
        // 先验证 SINGLE 规则文本，不把详情污染或缺失解释成“本池没有保障”。
        let threshold = if pool.rule_type == "SINGLE" {
            Some(single_threshold(tables, pool)?)
        } else {
            None
        };
        let ledger = initialize(state, tables, pool)?;
        if pool.rule_type == "SINGLE" {
            if rank == SIX_STAR
                && ledger.known()
                && !ledger.single_used
                && ledger.single_misses >= threshold.unwrap_or(i64::MAX)
            {
                return nonempty(up_ids(package, tables, pool, SIX_STAR));
            }
        } else if matches!(pool.rule_type.as_str(), "ATTAIN" | "CLASSIC_ATTAIN") {
            RuleError::internal_if(pool.attain_rare_6_num != 1, "首六星保障次数配置尚未核验")?;
            if rank == SIX_STAR && ledger.known() && ledger.attain_sixes < pool.attain_rare_6_num {
                let detail = tables
                    .detail(&pool.pool_id)
                    .or_internal("首六星保障缺少本池候选")?;
                let all = valid_ids(package, avail_chars(detail, SIX_STAR), SIX_STAR);
                let mut owned: BTreeSet<String> = state
                    .get(&["dexNav", "character"])
                    .and_then(|value| value.as_object().cloned())
                    .map(|characters| {
                        characters
                            .into_iter()
                            .filter_map(|(id, value)| {
                                let obtained = value.field_i64("count").unwrap_or(0) > 0
                                    || value.field_i64("charInstId").unwrap_or(0) > 0;
                                obtained.then_some(id)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                // 图鉴记录表示“曾获得过”；在队实例也能证明已持有，避免不完整导入档误算未持有。
                if let Some(Value::Object(characters)) = state.get(&["troop", "chars"]) {
                    owned.extend(
                        characters.values().filter_map(|character| {
                            character.field_str("charId").map(str::to_string)
                        }),
                    );
                }
                let missing: Vec<String> = all
                    .iter()
                    .filter(|id| !owned.contains(*id))
                    .cloned()
                    .collect();
                return nonempty(if missing.is_empty() { all } else { missing });
            }
        } else if rank == FIVE_STAR && ledger.known() {
            let text = rule_text(tables, pool)?;
            let up = up_ids(package, tables, pool, FIVE_STAR);
            let complement = text.contains("首次获得任意一名当期概率上升的5星干员后")
                && text.contains("下一次获得5星干员时必定是另一名");
            if complement && !ledger.complement_used {
                if let Some(first) = &ledger.first_up_five {
                    return nonempty(up.into_iter().filter(|id| id != first).collect());
                }
            }
            let first_threshold =
                number_between(&text, "前", "次寻访没有获得本期出率上升的5星干员");
            if ledger.first_up_five.is_none()
                && first_threshold.is_some_and(|threshold| ledger.pulls >= threshold)
            {
                return nonempty(up);
            }
        }
        Ok(None)
    }

    // 必须在发放干员前更新保障，否则首次持有判定会读到本次奖励。
    pub(in super::super) fn finish(
        state: &mut PlayerState,
        package: &Package,
        tables: &GachaTables,
        pool: &PoolInfo,
        char_id: &str,
        now: i64,
    ) -> RuleResult {
        if !matches!(
            pool.rule_type.as_str(),
            "SINGLE" | "ATTAIN" | "CLASSIC_ATTAIN" | "LINKAGE"
        ) {
            return Ok(());
        }
        RuleError::internal_if(now < 0, "寻访目标保障业务时间无效")?;
        let rank = char_rarity(package, char_id).or_internal("寻访目标保障收到未知干员")?;
        let mut ledger = existing(state, pool)?.or_internal("寻访目标保障缺少抽前初始化")?;
        ledger.pulls = ledger
            .pulls
            .checked_add(1)
            .or_internal("寻访目标保障次数溢出")?;
        ledger.updated_at = Some(now);
        if pool.rule_type == "SINGLE" && ledger.known() {
            let threshold = single_threshold(tables, pool)?;
            let up = up_ids(package, tables, pool, SIX_STAR);
            RuleError::internal_if(up.is_empty(), "定向选调缺少目标六星")?;
            if !ledger.single_used {
                if rank == SIX_STAR && up.iter().any(|id| id == char_id) {
                    // 提前自然获得 UP 只重置连续未中计数；达门槛后才消费一次保障。
                    ledger.single_used = ledger.single_misses >= threshold;
                    ledger.single_misses = 0;
                } else {
                    ledger.single_misses = ledger
                        .single_misses
                        .checked_add(1)
                        .or_internal("定向选调连续次数溢出")?;
                }
            }
            state.set_i64(
                &["gacha", "single", &pool.pool_id, "singleEnsureCnt"],
                ledger.single_misses,
            )?;
            state.set_value(
                &["gacha", "single", &pool.pool_id, "singleEnsureUse"],
                json!(ledger.single_used),
            )?;
            // 初始就下发目标头像，不能等保障实际触发后才填。
            let current = state.get_str(&["gacha", "single", &pool.pool_id, "singleEnsureChar"]);
            if !current.as_ref().is_some_and(|id| up.contains(id)) {
                state.set_value(
                    &["gacha", "single", &pool.pool_id, "singleEnsureChar"],
                    json!(up[0]),
                )?;
            }
        } else if matches!(pool.rule_type.as_str(), "ATTAIN" | "CLASSIC_ATTAIN") && rank == SIX_STAR
        {
            if ledger.known() {
                if ledger.attain_sixes < pool.attain_rare_6_num {
                    ledger.attain_sixes += 1;
                }
            } else {
                // 历史未知不能补发首六星；观测本次六星后，至少已获得一次这一事实可证。
                ledger.history = "observed_six".to_string();
                ledger.attain_sixes = pool.attain_rare_6_num;
            }
            state.set_i64(
                &["gacha", "attain", &pool.pool_id, "attain6Count"],
                ledger.attain_sixes,
            )?;
        } else if pool.rule_type == "LINKAGE" && rank == FIVE_STAR {
            let up = up_ids(package, tables, pool, FIVE_STAR);
            if up.iter().any(|id| id == char_id) {
                if ledger.first_up_five.is_none() {
                    ledger.first_up_five = Some(char_id.to_string());
                } else if !ledger.complement_used {
                    ledger.complement_used = true;
                }
            }
        }
        store(state, pool, &ledger)
    }
}

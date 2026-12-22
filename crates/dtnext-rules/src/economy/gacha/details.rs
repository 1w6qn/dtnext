//! Pool detail adapters for original package rows and explicitly supported scoped rules.

pub(super) mod generated_detail {
    use dtnext_rules_core::prelude::*;
    use super::super::{
        avail_chars, char_rarity, dynamic_value, string_list, CHARACTER_TABLE,
        CHARS_CONTAINER, FIVE_STAR, GACHA_TABLE, SIX_STAR,
    };

    // PC 2.8.01 的 RecruitSpecified6GachaItemView 仅声明 TEN，名单来自本池 DynMeta。
    fn specified_six(package: &Package, meta: &Value) -> Option<Vec<String>> {
        let ids = meta.get("charIdList")?;
        if ids.as_array()?.len() != 10 {
            return None;
        }
        let candidates = valid_candidates(package, string_list(Some(ids)), SIX_STAR);
        (candidates.len() == 10).then_some(candidates)
    }

    pub(in super::super) fn matches_specified_six(package: &Package, id: &str, detail: &Value) -> bool {
        let Some(expected) = package.record(GACHA_TABLE, "GachaPoolClient", id)
            .and_then(|row| dynamic_value(&row, "DynMeta"))
            .and_then(|meta| specified_six(package, &meta))
        else {
            return false;
        };
        let mut actual = avail_chars(detail, SIX_STAR);
        actual.sort_unstable();
        actual == expected
            && string_list(super::super::per_char_entry(detail, SIX_STAR).and_then(|row| row.get("charIdList")))
                .iter().all(|id| expected.contains(id))
            && detail["weightUpCharInfoList"].array_items()
                .filter(|row| row["rarityRank"] == SIX_STAR)
                .all(|row| row["charId"].as_str().is_some_and(|id| expected.iter().any(|s| s == id)))
    }

    pub(in super::super) fn from_newbee_text(package: &Package, pool_id: &str) -> Option<Value> {
        let record = package.record(GACHA_TABLE, "NewbeeGachaPoolClient", pool_id)?;
        let ranks = newbee_ranks(package, record.str("GachaPoolDetail")?)?;
        let rows = ranks.into_iter().map(|(rank, weight, candidates)| json!({
            "rarityRank": rank, "charIdList": candidates, "totalPercent": weight / 100.0,
        })).collect::<Vec<_>>();
        Some(json!({
            "gachaObjGroups": null,
            "availCharInfo": {"perAvailList": rows},
            "upCharInfo": {"perCharList": []},
            "limitedChar": [],
            "weightUpCharInfoList": [],
            "gachaObjList": [
                text(0, "新人寻访干员列表"),
                text(4, "本期名单和基础出率取自内容包说明。"),
                render("AVAIL_CHAR"),
            ],
        }))
    }

    fn valid_candidates(package: &Package, mut ids: Vec<String>, rank: i64) -> Vec<String> {
        ids.retain(|id| char_rarity(package, id) == Some(rank));
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    fn newbee_ranks(package: &Package, detail: &str) -> Option<Vec<(i64, f64, Vec<String>)>> {
        let mut roster = std::collections::HashMap::new();
        for id in package.keys(CHARACTER_TABLE, CHARS_CONTAINER)? {
            let Some(row) = package.record(CHARACTER_TABLE, CHARS_CONTAINER, &id) else { continue };
            if !id.starts_with("char_") || row.bool("IsNotObtainable") == Some(true) { continue }
            let Some(name) = row.nonempty_str("Name") else { continue };
            roster.entry((row.i64_or_zero("Rarity"), name)).and_modify(|result| *result = None).or_insert(Some(id));
        }
        // 已知两种排版仅换行转义不同；不能把未知分档或名字悄悄补成全角色池。
        let detail = detail.replace("\\n", "\n");
        let mut lines = detail.lines().map(str::trim);
        let mut ranks = Vec::new();
        let mut total = 0.0f64;
        while let Some(header) = lines.next() {
            if !header.starts_with('★') { continue; }
            let (stars, label) = header.split_once('(')?;
            if !stars.chars().all(|ch| ch == '★') { return None; }
            let rank = i64::try_from(stars.chars().count()).ok()?.checked_sub(1)?;
            if !(0..=SIX_STAR).contains(&rank) || ranks.iter().any(|(other, _, _)| *other == rank) {
                return None;
            }
            let label = label.strip_suffix("%)")?;
            if !label.bytes().all(|ch| ch.is_ascii_digit() || ch == b'.') { return None; }
            let percent: f64 = label.parse().ok()?;
            if !(percent > 0.0 && percent <= 100.0) { return None; }
            let mut ids = Vec::new();
            for name in lines.next()?.split('/').map(str::trim) {
                let id = roster.get(&(rank, name))?.as_ref()?;
                if ids.contains(id) { return None }
                ids.push(id.clone());
            }
            total += percent;
            ranks.push((rank, percent, ids));
        }
        ((total - 100.0).abs() < 1e-8
            && [FIVE_STAR, SIX_STAR].iter().all(|required| ranks.iter().any(|(rank, _, _)| rank == required)))
            .then_some(ranks)
    }

    fn text(kind: i64, param: &str) -> Value {
        json!({"gachaObject": "TEXT", "type": kind, "imageType": 0, "param": param})
    }

    fn render(kind: &str) -> Value {
        json!({"gachaObject": kind, "type": 0, "imageType": 0, "param": null})
    }
}

pub(super) mod kernel_target {
    //! V080 captured standard and Core transfers: two one-time character guarantees,
    //! separate from the shared six-star rarity counter.
    use dtnext_rules_core::prelude::*;
    use serde::{Deserialize, Serialize};
    use super::super::{
        avail_chars, char_rarity, fresh_origin_v3, per_char_entry, string_list, GachaTables, PoolInfo,
        Rng, SIX_STAR,
    };

    const PRIVATE: &str = "kernelTargetV1";

    #[derive(Debug)]
    pub(in super::super) struct Rule {
        up: [String; 2],
        first_threshold: i64,
        second_threshold: i64,
    }

    /// A matching capture supplies the UP pair. Core also declares it in the native table.
    /// Read the thresholds from capture text, not the banner ID or window.
    pub(in super::super) fn from_capture(package: &Package, pool: &PoolInfo, detail: &Value) -> Option<Rule> {
        let (name, family) = match pool.rule_type.as_str() {
            "DOUBLE" => ("标准选调", "标准寻访"),
            "CLASSIC_DOUBLE" => ("中坚选调", "中坚寻访"),
            _ => return None,
        };
        let native = package.record(super::super::GACHA_TABLE, "GachaPoolClient", &pool.pool_id)?;
        if native.str("GuaranteeName") != Some(name) {
            return None;
        }
        let text = detail
            .get("gachaObjList")?
            .as_array()?
            .iter()
            .filter(|item| item["gachaObject"] == "TEXT")
            .filter_map(|item| item.field_str("param"))
            .map(strip_markup)
            .collect::<Vec<_>>()
            .join("\n");
        let number_between = super::super::guarantee::number_between;
        let first_threshold = number_between(
            &text,
            &format!("【{name}】在本期【{family}】中，累计寻访"),
            "次后，则下次招募到的六星干员必定为本期出率上升的六星干员之一（仅限一次）",
        )?;
        let second_threshold = number_between(
            &text,
            "累计寻访",
            "次后，则下次招募到的六星干员必定为本期出率上升的另一名六星干员（仅限一次）",
        )?;
        if first_threshold >= second_threshold
            || !text.contains(&format!("该累计次数会在本期【{family}】的结束时清零"))
        {
            return None;
        }
        let row = per_char_entry(detail, SIX_STAR)?;
        let up: [String; 2] = string_list(row.get("charIdList")).try_into().ok()?;
        let avail = avail_chars(detail, SIX_STAR);
        if row["count"].as_i64() != Some(2)
            || up[0] == up[1]
            || up.iter().any(|id| char_rarity(package, id) != Some(SIX_STAR) || !avail.contains(id))
            || (pool.rule_type == "CLASSIC_DOUBLE"
                && (pool.main_6_rarity_char_id == pool.sub_6_rarity_char_id
                    || !up.contains(&pool.main_6_rarity_char_id)
                    || !up.contains(&pool.sub_6_rarity_char_id)))
        {
            return None;
        }
        Some(Rule { up, first_threshold, second_threshold })
    }

    fn strip_markup(s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        let mut tag = false;
        for ch in s.chars() {
            match ch {
                '<' => tag = true,
                '>' => tag = false,
                _ if !tag && !ch.is_whitespace() => out.push(ch),
                _ => {}
            }
        }
        out
    }

    #[derive(Debug, Deserialize, Serialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Ledger {
        version: u8,
        last_count: i64,
        first: Option<String>,
        second_used: bool,
    }

    impl Ledger {
        fn valid(&self, rule: &Rule, count: i64) -> bool {
            self.version == 1
                && self.last_count == count
                && count >= 0
                && self.first.as_ref().is_none_or(|id| count > rule.first_threshold && rule.up.contains(id))
                && (!self.second_used || (self.first.is_some() && count > rule.second_threshold))
        }
    }

    enum Hint<'a> {
        None,
        Either,
        Other(&'a str),
    }

    pub(in super::super) struct Draw<'a> {
        rule: &'a Rule,
        ledger: Ledger,
    }

    pub(in super::super) fn before<'a>(
        state: &mut PlayerState,
        tables: &'a GachaTables,
        pool: &PoolInfo,
        count: i64,
    ) -> RuleResult<Option<Draw<'a>>> {
        let rule = some_or!(tables.kernel_target_rules.get(&pool.pool_id), return Ok(None));
        let id = pool.pool_id.as_str();
        if let Some(raw) = state.get(&["dnExt", "gacha", PRIVATE, id]) {
            return Ok(serde_json::from_value::<Ledger>(raw)
                .ok()
                .filter(|value| value.valid(rule, count))
                .map(|ledger| Draw { rule, ledger }));
        }
        if !(0..rule.first_threshold).contains(&count)
            || !fresh_origin_v3(state)?
            || state.contains(&["gacha", "double", id])
        {
            // A fresh mark cannot establish whether an older >=150 history
            // already consumed a transfer. Preserve imported wire data as-is.
            return Ok(None);
        }
        Ok(Some(Draw {
            rule,
            ledger: Ledger {
                version: 1,
                last_count: count,
                first: None,
                second_used: false,
            },
        }))
    }

    impl Draw<'_> {
        fn hint(&self) -> Hint<'_> {
            if self.ledger.second_used {
                return Hint::None;
            }
            match self.ledger.first.as_deref() {
                None if self.ledger.last_count >= self.rule.first_threshold => Hint::Either,
                Some(first) if self.ledger.last_count >= self.rule.second_threshold => self
                    .rule
                    .up
                    .iter()
                    .find(|id| id.as_str() != first)
                    .map(|id| Hint::Other(id.as_str()))
                    .unwrap_or(Hint::None),
                _ => Hint::None,
            }
        }

        pub(in super::super) fn select(&self, rank: i64, rng: &mut Rng) -> Option<String> {
            if rank != SIX_STAR {
                return None;
            }
            match self.hint() {
                Hint::None => None,
                Hint::Either => rng.pick(&self.rule.up).cloned(),
                Hint::Other(id) => Some(id.to_string()),
            }
        }

        pub(in super::super) fn finish(
            mut self,
            state: &mut PlayerState,
            pool: &PoolInfo,
            ordinal: i64,
            rank: i64,
            char_id: &str,
        ) -> RuleResult {
            if rank == SIX_STAR {
                match self.hint() {
                    Hint::Either => {
                        RuleError::internal_if(!self.rule.up.iter().any(|id| id == char_id), "首次双UP选调结果不在当期双UP中")?;
                        self.ledger.first = Some(char_id.to_string());
                    }
                    Hint::Other(id) => {
                        RuleError::internal_if(id != char_id, "第二次双UP选调结果不是剩余目标")?;
                        self.ledger.second_used = true;
                    }
                    Hint::None => {}
                }
            }
            self.ledger.last_count = ordinal;
            let (state_value, target) = match self.hint() {
                Hint::None => (0, ""),
                Hint::Either => (1, ""),
                Hint::Other(id) => (2, id),
            };
            let show_cnt = i32::try_from(ordinal)
                .map_err(|_| RuleError::internal("双UP选调显示计数溢出"))?;
            let private = serde_json::to_value(&self.ledger)
                .map_err(|error| RuleError::internal(format!("双UP选调账本编码失败：{error}")))?;
            let id = pool.pool_id.as_str();
            state.set_value(&["dnExt", "gacha", PRIVATE, id], private)?;
            // Client's C# doubleGacha member is serialized under "double".
            // HitCharState reflects the upcoming hint, not a used-claim flag.
            state.set_value(
                &["gacha", "double", id],
                json!({"showCnt":show_cnt,"hitCharState":state_value,"hitCharId":target}),
            )?;
            Ok(())
        }
    }
}

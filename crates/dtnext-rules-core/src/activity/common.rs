pub mod dyn_act {
    use crate::prelude::*;
    use crate::tables::{ACTIVITY_CLASS, ACTIVITY_TABLE};
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine as _;

    const MAX_DECODED_BYTES: usize = 1024 * 1024;
    const MAX_BASE64_BYTES: usize = MAX_DECODED_BYTES.div_ceil(3) * 4;
    const MAX_DEPTH: usize = 16;
    const MAX_ENTRIES: usize = 16_384;

    pub fn require_dyn_act_config(package: &Package, activity_id: &str) -> RuleResult<Value> {
        let root = package
            .root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)
            .or_internal("内容包缺少 ActivityTable")?;
        let entry = root
            .list("DynActs")
            .and_then(|rows| rows.find_by_str("Key", activity_id))
            .ok_or_else(|| {
                RuleError::bad_request(format!("活动 {activity_id} 缺少 DynActs 配置"))
            })?;
        let encoded = entry
            .table("Value")
            .and_then(|value| value.str("Base64"))
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                RuleError::internal(format!("活动 {activity_id} 的 DynActs 数据无效"))
            })?;
        let decoded = decode_dyn_act(encoded);
        if decoded.as_object().is_none_or(Map::is_empty) {
            return Err(RuleError::internal(format!(
                "活动 {activity_id} 的 DynActs 配置无法解析"
            )));
        }
        Ok(decoded)
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Source {
        Activity,
        Gacha,
    }

    // 卡池的 hg__internal__JObject 允许 Base64 填充与空白穿插，也允许文档尾部有多余字节。
    pub fn decode_gacha_value(input: &str) -> Option<Value> {
        fn value(ch: u8) -> Option<u8> {
            Some(match ch {
                b'A'..=b'Z' => ch - b'A',
                b'a'..=b'z' => ch - b'a' + 26,
                b'0'..=b'9' => ch - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => return None,
            })
        }
        let mut out = Vec::with_capacity(input.len() * 3 / 4);
        let mut acc: u32 = 0;
        let mut bits = 0u32;
        for ch in input.bytes() {
            if ch == b'=' || ch.is_ascii_whitespace() {
                continue;
            }
            let v = value(ch)?;
            acc = (acc << 6) | u32::from(v);
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((acc >> bits) as u8);
            }
        }
        let mut entries = usize::MAX;
        document(&mut out.as_slice(), Source::Gacha, 0, &mut entries, false)
    }

    fn decode_dyn_act(input: &str) -> Value {
        if input.len() > MAX_BASE64_BYTES {
            return Value::Null;
        }
        let Ok(bytes) = STANDARD.decode(input) else {
            return Value::Null;
        };
        if bytes.len() > MAX_DECODED_BYTES {
            return Value::Null;
        }
        let mut input = bytes.as_slice();
        let mut entries = MAX_ENTRIES;
        match document(&mut input, Source::Activity, 0, &mut entries, false) {
            Some(value) if input.is_empty() => value,
            _ => Value::Null,
        }
    }

    fn take<'a>(input: &mut &'a [u8], len: usize) -> Option<&'a [u8]> {
        let (value, remaining) = input.split_at_checked(len)?;
        *input = remaining;
        Some(value)
    }

    fn fixed<const N: usize>(input: &mut &[u8]) -> Option<[u8; N]> {
        take(input, N)?.try_into().ok()
    }

    fn length(input: &mut &[u8]) -> Option<usize> {
        usize::try_from(u32::from_le_bytes(fixed(input)?)).ok()
    }

    fn document(
        input: &mut &[u8],
        source: Source,
        depth: usize,
        entries: &mut usize,
        array: bool,
    ) -> Option<Value> {
        let gacha = source == Source::Gacha;
        if depth >= MAX_DEPTH + usize::from(gacha) {
            return None;
        }
        let size = length(input)?.checked_sub(4)?;
        let mut body = take(input, size)?.strip_suffix(&[0])?;
        let mut object = Map::new();
        let mut values = Vec::new();
        while !body.is_empty() {
            *entries = entries.checked_sub(1)?;
            let [kind] = fixed(&mut body)?;
            let name_end = body.iter().position(|byte| *byte == 0)?;
            let name =
                std::str::from_utf8(take(&mut body, name_end + 1)?.strip_suffix(&[0])?).ok()?;
            let value = match kind {
                0x01 => {
                    let value = f64::from_le_bytes(fixed(&mut body)?);
                    if gacha && !value.is_finite() {
                        return None;
                    }
                    Value::from(value)
                }
                0x02 => {
                    let size = length(&mut body)?;
                    let bytes = take(&mut body, size)?.strip_suffix(&[0])?;
                    Value::from(std::str::from_utf8(bytes).ok()?)
                }
                0x03 | 0x04 => document(&mut body, source, depth + 1, entries, kind == 0x04)?,
                0x08 => match fixed(&mut body)? {
                    [0] => Value::Bool(false),
                    [1] => Value::Bool(true),
                    _ if gacha => Value::Bool(true),
                    _ => return None,
                },
                0x0a => Value::Null,
                0x10 => Value::from(i32::from_le_bytes(fixed(&mut body)?)),
                0x09 if gacha => return None,
                0x09 | 0x12 => Value::from(i64::from_le_bytes(fixed(&mut body)?)),
                _ => return None,
            };
            if array {
                let sequential = if gacha {
                    name.parse::<usize>().ok()? == values.len()
                } else {
                    name == values.len().to_string()
                };
                if !sequential {
                    return None;
                }
                values.push(value);
            } else if object.insert(name.to_owned(), value).is_some() {
                return None;
            }
        }
        Some(if array {
            Value::Array(values)
        } else {
            Value::Object(object)
        })
    }
}

pub mod wallet {
    use crate::prelude::*;

    pub enum ActivityMirror {
        Always,
        ExistingBalance,
    }

    pub enum WalletInit {
        CreateMissingShop,
        FillMissingFields,
        RepairNulls,
    }

    pub struct ActivityWallet<'a> {
        pub shop: &'a str,
        pub token: &'a str,
        pub activity_coin: [&'a str; 4],
        pub mirror: ActivityMirror,
        pub init: WalletInit,
        pub invalid_balance: &'static str,
    }

    impl ActivityWallet<'_> {
        pub fn credit(&self, state: &mut PlayerState, added: i64) -> RuleResult {
            let shop_coin = ["tshop", self.shop, "coin"];
            let activity = state.get_i64(&self.activity_coin);
            let inventory = state.inventory_count(self.token).max(0);
            // 导入档可能只有一个余额镜像。旧仓库是独立发放的代币，迁入成功后才清除。
            let balance = state
                .get_i64(&shop_coin)
                .or(activity)
                .unwrap_or(0)
                .checked_add(inventory)
                .and_then(|balance| balance.checked_add(added))
                .filter(|balance| *balance >= 0)
                .ok_or_else(|| RuleError::internal(self.invalid_balance))?;

            let activity_mirror = (matches!(self.mirror, ActivityMirror::Always)
                || activity.is_some())
            .then_some(self.activity_coin.as_slice());
            let mut mirrors = [Some(shop_coin.as_slice()), activity_mirror];
            match self.init {
                WalletInit::CreateMissingShop => {
                    state.set_if_missing(
                        &shop_coin[..2],
                        || json!({"info": [], "progressInfo": {}}),
                    )?;
                }
                WalletInit::RepairNulls => {
                    for path in [
                        &self.activity_coin[..2],
                        &self.activity_coin[..3],
                        &shop_coin[..2],
                    ] {
                        if state.get(path) == Some(Value::Null) {
                            state.set_value(path, json!({}))?;
                        }
                    }
                    self.fill_shop_fields(state, true)?;
                }
                // 故事集首次建档时先写活动分区，保持全量和增量的分区顺序。
                WalletInit::FillMissingFields => mirrors.reverse(),
            }
            for path in mirrors.into_iter().flatten() {
                state.set_i64(path, balance)?;
            }
            if matches!(self.init, WalletInit::FillMissingFields) {
                self.fill_shop_fields(state, false)?;
            }
            if inventory > 0 {
                state.inventory_remove_with_delta(self.token)?;
            }
            Ok(())
        }

        fn fill_shop_fields(&self, state: &mut PlayerState, repair_null: bool) -> RuleResult {
            for (field, default) in [("info", json!([])), ("progressInfo", json!({}))] {
                let path = ["tshop", self.shop, field];
                if !state.contains(&path) || (repair_null && state.get(&path) == Some(Value::Null))
                {
                    state.set_value(&path, default)?;
                }
            }
            Ok(())
        }
    }
}

pub mod window {
    use crate::prelude::*;
    use crate::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};

    #[derive(Clone, Copy)]
    pub enum ActivityPeriod {
        Play,
        Claim,
    }

    impl ActivityPeriod {
        pub fn from_rewards(rewards: bool) -> Self {
            if rewards {
                Self::Claim
            } else {
                Self::Play
            }
        }

        pub fn end(self, row: Record<'_>) -> Option<i64> {
            row.i64(match self {
                Self::Play => "EndTime",
                Self::Claim => "RewardEndTime",
            })
        }

        fn range(self, row: Record<'_>) -> Option<std::ops::RangeInclusive<i64>> {
            Some(row.i64("StartTime")?..=self.end(row)?)
        }

        pub fn contains(self, row: Record<'_>, now: i64) -> bool {
            self.range(row).is_some_and(|range| range.contains(&now))
        }

        pub fn positive_range(self, row: Record<'_>) -> Option<std::ops::RangeInclusive<i64>> {
            self.range(row).filter(|range| *range.start() > 0)
        }

        pub fn contains_with_positive_start(self, row: Record<'_>, now: i64) -> bool {
            self.positive_range(row)
                .is_some_and(|range| range.contains(&now))
        }

        pub fn is_open(self, package: &Package, id: &str, now: i64) -> bool {
            package
                .record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id)
                .is_some_and(|row| self.contains(row, now))
        }

        pub fn is_open_with_positive_start(self, package: &Package, id: &str, now: i64) -> bool {
            package
                .record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id)
                .is_some_and(|row| self.contains_with_positive_start(row, now))
        }
    }

    pub struct ActivityWindow {
        start: i64,
        play_end: i64,
        claim_end: i64,
    }

    impl ActivityWindow {
        pub fn from_fields(row: Record<'_>) -> Option<Self> {
            Some(Self {
                start: row.i64("StartTime")?,
                play_end: ActivityPeriod::Play.end(row)?,
                claim_end: ActivityPeriod::Claim.end(row)?,
            })
        }

        pub fn validated(row: Record<'_>) -> Option<Self> {
            Self::from_fields(row)
                .filter(|w| w.start > 0 && w.start <= w.play_end && w.play_end <= w.claim_end)
        }

        pub fn allows(&self, period: ActivityPeriod, now: i64) -> bool {
            let end = match period {
                ActivityPeriod::Play => self.play_end,
                ActivityPeriod::Claim => self.claim_end,
            };
            (self.start..=end).contains(&now)
        }

        pub fn bounds(self) -> (i64, i64, i64) {
            (self.start, self.play_end, self.claim_end)
        }
    }

    pub fn validated_times(row: Record<'_>) -> Option<(i64, i64, i64)> {
        ActivityWindow::validated(row).map(ActivityWindow::bounds)
    }

    pub fn edition_at<'a>(
        package: &Package,
        now: i64,
        rewards: bool,
        editions: impl IntoIterator<Item = &'a str>,
    ) -> Option<&'a str> {
        let period = ActivityPeriod::from_rewards(rewards);
        editions
            .into_iter()
            .find(|id| period.is_open_with_positive_start(package, id, now))
    }

    pub fn latest_edition_at<'a>(
        editions: impl IntoIterator<Item = (&'a str, ActivityWindow)>,
        period: ActivityPeriod,
        now: i64,
    ) -> Option<&'a str> {
        editions
            .into_iter()
            .filter(|(_, window)| window.allows(period, now))
            .map(|(id, window)| (window.start, id))
            .max()
            .map(|(_, id)| id)
    }

    /// 0 或缺失的边界表示该侧不受限。
    pub fn in_activity_window(record: Record<'_>, now: i64) -> bool {
        let start = record.i64_or_zero("StartTime");
        let end = record.i64_or_zero("EndTime");
        (start <= 0 || now >= start) && (end <= 0 || now <= end)
    }

    pub fn event_open(pkg: &Package, activity: &str, now: i64) -> bool {
        pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, activity)
            .is_some_and(|record| in_activity_window(record, now))
    }

    /// 游玩结束后仍可能领奖，缺少奖励截止时间时保持关闭。
    pub fn mission_reward_open(package: &Package, id: &str, now: i64) -> bool {
        package
            .record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id)
            .and_then(|row| ActivityPeriod::Claim.range(row))
            .is_some_and(|range| *range.start() >= 0 && range.contains(&now))
    }
}

pub mod tables {
    use crate::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_CLASS, ACTIVITY_TABLE};
    use dtnext_data::record::key_values;
    use dtnext_data::{List, Package, Record};

    pub fn verified_basic<'a>(package: &'a Package, id: &str, kind: &str) -> Option<Record<'a>> {
        let row = package.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id)?;
        let name = package.enum_name(dtnext_data::enums::ACTIVITY_TYPE, row.i64("Type")?)?;
        (name == kind && row.str("Id") == Some(id)).then_some(row)
    }

    pub fn detail_list<'a>(package: &'a Package, field: &str) -> Option<List<'a>> {
        package
            .root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)?
            .table("Activity")?
            .list(field)
    }

    /// 在第一个匹配的键停止；即使缺少 Value，也不改用后面同名的行。
    pub fn first_detail<'a>(package: &'a Package, field: &str, id: &str) -> Option<Record<'a>> {
        detail_list(package, field)?
            .find_by_str("Key", id)?
            .table("Value")
    }

    /// 跳过缺少键或值的行，保留内容包的顺序与重复键。
    pub fn detail_entries<'a>(
        package: &'a Package,
        field: &str,
    ) -> impl Iterator<Item = (&'a str, Record<'a>)> {
        key_values(detail_list(package, field))
    }

    pub fn dictionary<'a>(
        record: Record<'a>,
        field: &str,
    ) -> impl Iterator<Item = (&'a str, Record<'a>)> {
        key_values(record.list(field))
    }
}

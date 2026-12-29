use super::{Bundles, DropPatterns, FixedDrops, LuckyFurniture, ModePools, Window};
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

type EventTokens = BTreeMap<String, BTreeMap<String, BTreeMap<String, [Option<i64>; 2]>>>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Document {
    schema_version: u32,
    region: String,
    releases: Vec<(String, String)>,
    #[serde(default)]
    permanent_stage_releases: Vec<(String, String)>,
    minimum_samples: u64,
    #[serde(default)]
    estimate_missing_weights: bool,
    #[serde(default)]
    lucky_furniture: Vec<LuckyFurniture>,
    windows: Vec<WindowData>,
    fixed: Vec<Fixed>,
    #[serde(default)]
    event_tokens: EventTokens,
    mode_pools: ModePools,
    bundles: Bundles,
    unweighted: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fixed {
    edition: String,
    stage: String,
    rank: i64,
    first: bool,
    item: String,
    count: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WindowData {
    stage: String,
    rank: Option<i64>,
    zone: String,
    start: i64,
    end: Option<i64>,
    samples: u64,
    #[serde(default, rename = "minimumSamples")]
    minimum_samples: Option<u64>,
    items: Vec<String>,
    // [number of runs, item index, units, ...]. [n] is an observed empty combination.
    outcomes: Vec<Vec<u64>>,
}

fn ident(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 160
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'#' | b'.'))
}

impl DropPatterns {
    pub fn from_json(bytes: &[u8]) -> anyhow::Result<Self> {
        let data: Document =
            serde_json::from_slice(bytes).map_err(|e| anyhow::anyhow!("data/drop.json: {e}"))?;
        if data.schema_version != 1
            || data.region != "CN"
            || data.minimum_samples == 0
            || data.releases.is_empty()
            || data.windows.is_empty()
        {
            bail!("data/drop.json: 版本、区服、发行或样本不足");
        }

        let releases = release_index(data.releases)?;
        let stages = stage_windows(data.windows)?;
        let fixed = fixed_drops(data.fixed, data.event_tokens)?;
        validate_modes(&data.mode_pools, data.minimum_samples)?;
        validate_bundles(&data.bundles)?;
        for row in &data.lucky_furniture {
            if !ident(&row.theme) || row.start < 0 || row.end.is_some_and(|end| end <= row.start)
                || row.edition.as_ref().is_some_and(|id| !ident(id))
            {
                bail!("data/drop.json: 幸运掉落主题或有效期无效");
            }
        }
        Ok(Self {
            releases,
            estimate_missing_weights: data.estimate_missing_weights,
            lucky_furniture: data.lucky_furniture,
            permanent_stage_releases: release_index(data.permanent_stage_releases)?,
            minimum: data.minimum_samples,
            stages,
            fixed,
            modes: data.mode_pools,
            bundles: data.bundles,
            unweighted: data.unweighted,
        })
    }
}

fn release_index(rows: Vec<(String, String)>) -> Result<BTreeSet<(String, String)>> {
    let mut releases = BTreeSet::new();
    for (client, res) in rows {
        if !ident(&client) || !ident(&res) || !releases.insert((client, res)) {
            bail!("data/drop.json: 资源版无效或重复");
        }
    }
    Ok(releases)
}

fn stage_windows(rows: Vec<WindowData>) -> Result<BTreeMap<String, Vec<Window>>> {
    let mut stages = BTreeMap::<String, Vec<Window>>::new();
    for row in rows {
        let (stage, window) = row.decode()?;
        let list = stages.entry(stage).or_default();
        if list.iter().any(|w| {
            w.rank == window.rank && w.zone == window.zone
                && window.end.is_none_or(|end| w.start < end)
                && w.end.is_none_or(|end| window.start < end)
        }) {
            bail!("data/drop.json: 同一关卡分区的观测期重叠");
        }

        list.push(window);
    }
    Ok(stages)
}

impl WindowData {
    fn decode(self) -> Result<(String, Window)> {
        // 旧样本均由三星代理采集。二星样本须明确标记评级。
        let rank = self.rank.unwrap_or(3);
        if !ident(&self.stage)
            || !matches!(rank, 2 | 3)
            || !ident(&self.zone)
            || self.start < 0
            || self.end.is_some_and(|t| t <= self.start)
            || self.samples == 0
            || self.minimum_samples == Some(0)
            || self.outcomes.is_empty()
            || self.items.len() > 1024
            || self.items.iter().any(|s| !ident(s))
            || self.items.iter().collect::<BTreeSet<_>>().len() != self.items.len()
        {
            bail!("data/drop.json: 关卡、时间、样本或物品索引不合法");
        }
        let mut total = 0u64;
        let mut outcomes = Vec::with_capacity(self.outcomes.len());
        let mut seen = BTreeSet::new();
        for compact in self.outcomes {
            if compact.len() % 2 == 0 || compact.len() > 257 || compact[0] == 0 {
                bail!("data/drop.json: 逐局组合格式或频数错误");
            }
            let mut items = Vec::with_capacity(compact.len() / 2);
            for pair in compact[1..].chunks_exact(2) {
                let i = usize::try_from(pair[0])
                    .ok()
                    .filter(|i| *i < self.items.len())
                    .context("掉落物品索引越界")?;
                let units = i64::try_from(pair[1])
                    .ok()
                    .filter(|n| *n > 0)
                    .context("掉落件数无效")?;
                items.push((i, units));
            }
            items.sort_unstable_by_key(|(i, _)| *i);
            if items.windows(2).any(|pair| pair[0].0 == pair[1].0) || !seen.insert(items.clone()) {
                bail!("data/drop.json: 重复条目或重复组合");
            }
            total = total.checked_add(compact[0]).context("掉落样本总数溢出")?;
            outcomes.push((total, items));
        }
        if total != self.samples {
            bail!("data/drop.json: {} 组合次数与总局数不一致", self.stage);
        }

        Ok((
            self.stage,
            Window {
                rank,
                zone: self.zone,
                start: self.start,
                end: self.end,
                samples: self.samples,
                minimum_samples: self.minimum_samples,
                items: self.items,
                outcomes,
            },
        ))
    }
}

fn fixed_drops(rows: Vec<Fixed>, tokens: EventTokens) -> Result<FixedDrops> {
    let mut fixed = BTreeMap::new();
    for row in rows {
        if !ident(&row.edition)
            || !ident(&row.stage)
            || !ident(&row.item)
            || !matches!(row.rank, 2 | 3)
            || row.count < 0
            || fixed
                .insert(
                    (row.edition, row.stage, row.rank, row.first, row.item),
                    (row.count, false),
                )
                .is_some()
        {
            bail!("data/drop.json: 定额掉落规则无效或重复");
        }
    }

    add_event_tokens(&mut fixed, tokens)?;
    Ok(fixed)
}

fn add_event_tokens(fixed: &mut FixedDrops, tokens: EventTokens) -> Result<()> {
    for (edition, items) in tokens {
        if !ident(&edition) || items.is_empty() {
            bail!("无效活动代币期次或空目录");
        }
        for (item, stages) in items {
            if !ident(&item) || stages.is_empty() {
                bail!("无效活动代币或空关卡");
            }
            for (stage, amounts) in stages {
                if !ident(&stage) || amounts.iter().all(Option::is_none) {
                    bail!("无效活动代币关卡或未指定条件");
                }
                for (i, amount) in amounts.into_iter().enumerate() {
                    if let Some(n) = amount {
                        let key = (edition.clone(), stage.clone(), 3, i == 0, item.clone());
                        if n <= 0 || fixed.insert(key, (n, true)).is_some() {
                            bail!("活动代币定额无效或重复");
                        }
                    }
                }
            }
        }
    }

    Ok(())
}

fn validate_modes(pools: &ModePools, minimum_samples: u64) -> Result<()> {
    for (mode, editions) in pools {
        if !ident(mode) {
            bail!("data/drop.json: 奖池名称无效");
        }
        for (edition, choices) in editions {
            if !ident(edition) || choices.is_empty() {
                bail!("data/drop.json: 奖池期次或候选无效");
            }
            let mut ids = BTreeSet::new();
            let mut total = 0u64;
            for (weight, item, qty) in choices {
                if *weight == 0
                    || item.as_deref().is_some_and(|id| !ident(id))
                    || (item.is_some() && *qty <= 0)
                    || (item.is_none() && *qty != 0)
                    || !ids.insert((item, qty))
                {
                    bail!("data/drop.json: 奖池权重、数量或空奖无效");
                }
                total = total.checked_add(*weight).context("奖池总权重溢出")?;
            }
            if mode == "voucher.singleMaterial"
                && (total < minimum_samples
                    || choices.iter().any(|(_, i, q)| i.is_none() || *q != 1))
            {
                bail!("data/drop.json: 单件补给箱缺少完整的有效单选样本");
            }
        }
    }

    Ok(())
}

fn validate_bundles(bundles: &Bundles) -> Result<()> {
    for (mode, fields) in bundles {
        if !ident(mode) {
            bail!("无效的组合掉落域");
        }
        for (id, opts) in fields {
            let mut total = 0u64;
            if !ident(id) || opts.is_empty() {
                bail!("无效的组合掉落关卡或空池");
            }
            let mut combos = BTreeSet::new();
            for (weight, items) in opts {
                let set = items.iter().map(|(id, _)| id).collect::<BTreeSet<_>>();
                let mut sorted = items.clone();
                sorted.sort();
                if *weight == 0
                    || items.len() > 128
                    || set.len() != items.len()
                    || !combos.insert(sorted)
                    || items.iter().any(|(id, q)| !ident(id) || *q <= 0)
                {
                    bail!("无效的组合掉落权重或奖励");
                }
                total = total.checked_add(*weight).context("组合掉落权重溢出")?;
            }
        }
    }

    Ok(())
}

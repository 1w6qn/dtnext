mod corpus;
mod input;
mod native;
mod output;
mod shops;
mod skins;
mod tokens;
mod vouchers;

use anyhow::{ensure, Context, Result};
use clap::{Args, ValueEnum};
use corpus::Corpus;
use dtnext_data::Package;
pub(super) use dtnext_rules_drops::stage_scope;
use native::Native;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

const DROP_TABLE: &str = "drop.json";
const ACTIVITY_SHOP: &str = "shop/templateShop.json";

#[derive(Copy, Clone, PartialEq, Eq, ValueEnum)]
pub enum Domain {
    All,
    Crisis,
    Skins,
    Activity,
    Tokens,
    Vouchers,
}

impl Domain {
    fn includes(self, domain: Domain) -> bool {
        self == Self::All || self == domain
    }
}

#[derive(Args)]
pub(super) struct Options {
    /// 同版不可变发行目录；省略时打开目前所选本机发行
    #[arg(long)]
    package: Option<PathBuf>,
    /// 默认比较而不写；显式提供后原子替换各自的业务文件
    #[arg(long)]
    write: bool,
    /// 仅处理所选领域（activity=活动商店，tokens=活动币确定性掉落）
    #[arg(long, value_enum, default_value = "all")]
    domain: Domain,
    /// 既有业务目录（相对仓库根），保留其它用户配置和未能重建的历史记录
    #[arg(long, default_value = "data")]
    data: PathBuf,
    /// 将选定的成品写入另一个目录而非基准目录，只在明确指定时导出
    #[arg(long, conflicts_with = "write")]
    output: Option<PathBuf>,
    /// 读取 generate --export-sources 导出的公开页面事实输入；绝不转而联网
    #[arg(long)]
    input: Option<PathBuf>,
    /// 可选：导出一次处理用的公开输入，可供审计/离线重新生成；默认不保存网页副本
    #[arg(long, conflicts_with = "input")]
    export_sources: Option<PathBuf>,
    /// 每批公开 API 读取间隔毫秒；遵守服务端的 Retry-After
    #[arg(long,default_value_t=500,value_parser=clap::value_parser!(u64).range(250..=60000))]
    delay_ms: u64,
    /// 逐项打印被保留或拒绝推断的范围
    #[arg(long)]
    details: bool,
}

impl Options {
    pub fn run(&self, site: &str) -> Result<()> {
        let mut generation = input::load(self, site)?;
        let outputs = generation.tables(self.domain, &self.data, self.input.is_some())?;
        generation.report.print(&outputs, self.details);
        if let Some(path) = &self.export_sources {
            output::export_sources(path, &generation.wiki.data)?;
        }
        output::publish(self, &outputs)
    }
}

struct Generation {
    package: Package,
    native: Native,
    has_drop_samples: bool,
    wiki: Corpus,
    report: Report,
}

struct Output {
    name: &'static str,
    original: Option<Vec<u8>>,
    value: Value,
    changed: bool,
    pretty: bool,
}

impl Generation {
    fn tables(&mut self, selected: Domain, data: &Path, offline: bool) -> Result<Vec<Output>> {
        let mut outputs = Vec::new();
        for (domain, scope, name, pretty) in [
            (Domain::Crisis, "crisis", "shop/crisis-season.json", false),
            (Domain::Skins, "skins", "shop/SkinGoodList.json", false),
            (Domain::Activity, "activities", ACTIVITY_SHOP, true),
            (Domain::Tokens, "tokens", DROP_TABLE, false),
            (Domain::Vouchers, "vouchers", "depot/voucher.json", true),
        ] {
            if !selected.includes(domain) {
                continue;
            }
            if domain == Domain::Tokens && !self.has_drop_samples {
                if selected == Domain::Tokens {
                    anyhow::bail!("缺少既有掉落联合样本输入；不能从维基重建概率模型")
                }
                self.report.skip("缺少必须保留的联合分布输入", name);
                continue;
            }
            let (original, baseline) = input::read_baseline(data, domain, name)?;
            let value = self.generate_table(domain, &baseline)?;
            self.resolve_facts(scope, offline)?;
            outputs.push(Output {
                name,
                original,
                changed: value != baseline,
                value,
                pretty,
            });
        }
        Ok(outputs)
    }

    fn generate_table(&mut self, domain: Domain, baseline: &Value) -> Result<Value> {
        let native = &self.native;
        let wiki = &mut self.wiki;
        let report = &mut self.report;
        match domain {
            Domain::Crisis => {
                let value = shops::crisis(native, wiki, baseline, report)?;
                ensure!(
                    ["v1", "v2"].into_iter().all(|version| value
                        .get(version)
                        .and_then(Value::as_object)
                        .is_some_and(|goods| !goods.is_empty())),
                    "没有可确认的危机合约货单"
                );
                Ok(value)
            }
            Domain::Skins => skins::generate(native, wiki, baseline, report),
            Domain::Activity => {
                let value = shops::event(native, wiki, baseline, report)?;
                dtnext_data::resources::validate_config(ACTIVITY_SHOP, &value)?;
                Ok(value)
            }
            Domain::Tokens => {
                let value = tokens::generate(native, &self.package, wiki, baseline, report)?;
                dtnext_rules_drops::DropPatterns::from_json(&serde_json::to_vec(&value)?)
                    .context("掉落业务校验不通过")?;
                Ok(value)
            }
            Domain::Vouchers => vouchers::generate(native, wiki, baseline, report),
            Domain::All => unreachable!(),
        }
    }

    fn resolve_facts(&mut self, scope: &str, offline: bool) -> Result<()> {
        let saved = &mut self.wiki.data.resolved;
        let resolved = self.report.facts.get(scope);
        if offline {
            ensure!(
                saved.get(scope) == resolved,
                "离线结构化事实与本次解析不符：{scope}；未改业务表"
            );
        } else if let Some(resolved) = resolved {
            saved.insert(scope.to_owned(), resolved.clone());
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Report {
    counts: BTreeMap<(String, String), usize>,
    skips: BTreeMap<String, BTreeSet<String>>,
    facts: BTreeMap<String, BTreeMap<String, Value>>,
}

impl Report {
    pub fn fact(&mut self, scope: &str, key: &str, v: Value) {
        self.facts
            .entry(scope.to_owned())
            .or_default()
            .insert(key.to_owned(), v);
    }

    pub fn count(&mut self, scope: &str, kind: &str, n: usize) {
        *self.counts.entry((scope.into(), kind.into())).or_default() += n
    }

    pub fn skip(&mut self, kind: &str, what: impl AsRef<str>) {
        self.skips
            .entry(kind.into())
            .or_default()
            .insert(what.as_ref().to_owned());
    }

    fn print(&self, outputs: &[Output], details: bool) {
        for output in outputs {
            let status = if output.changed {
                "有变化"
            } else {
                "一致"
            };
            println!("{status} {}", output.name);
        }
        for ((area, kind), count) in &self.counts {
            println!("{area} / {kind}: {count}");
        }
        for (kind, skip) in &self.skips {
            println!(
                "保留或跳过 / {kind}: {}{}",
                skip.len(),
                if details {
                    format!(" [{}]", skip.iter().cloned().collect::<Vec<_>>().join("; "))
                } else {
                    String::new()
                }
            );
        }
    }
}

pub(super) fn templates<'a>(src: &'a str, name: &'a str) -> impl Iterator<Item = &'a str> {
    src.match_indices("{{").filter_map(move |(start, _)| {
        let text = &src[start + 2..];
        let text = text.strip_prefix(name)?;
        if !text.starts_with(['\n', '\r', '|']) {
            return None;
        }
        let b = text.as_bytes();
        let (mut pos, mut depth) = (0, 1usize);
        while pos + 1 < b.len() {
            match &b[pos..pos + 2] {
                b"{{" => {
                    depth += 1;
                    pos += 2
                }
                b"}}" => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(&text[..pos]);
                    }
                    pos += 2
                }
                _ => pos += 1,
            }
        }
        None
    })
}

mod corpus;
mod native;
mod shops;
mod skins;
mod tokens;
mod vouchers;
use anyhow::{ensure, Context, Result};
use clap::{Args, ValueEnum};
use corpus::Corpus;
use dtnext_data::resources::{current_id_if_present, OpenedRelease};
pub(super) use dtnext_rules_core::drop_catalog::stage_scope;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
};
#[derive(Copy, Clone, PartialEq, Eq, ValueEnum)]
pub enum Domain {
    All,
    Crisis,
    Skins,
    Activity,
    Tokens,
    Vouchers,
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
struct Output {
    name: &'static str,
    original: Option<Vec<u8>>,
    value: Value,
    changed: bool,
    pretty: bool,
}
impl Options {
    pub fn run(&self, site: &str) -> Result<()> {
        let release = if let Some(dir) = &self.package {
            let id = dir
                .file_name()
                .and_then(|s| s.to_str())
                .context("请使用不可变发行目录路径")?;
            OpenedRelease::verify_dir(dir.clone(), id)?
        } else {
            let root = Path::new("data/resources");
            let id = current_id_if_present(root)?.context("未选择原包；请使用 --package")?;
            OpenedRelease::open_local(root, &id, None)?
        };
        let pkg = release.package.context("发行中没有同版原生数据表")?;
        let mut wiki = Corpus::new(self.input.as_deref(), site, self.delay_ms)?;
        let mut report = Report::default();
        let drop_path = self.data.join("drop.json");
        let old: Value = if drop_path.try_exists()? {
            crate::read_json(&drop_path)?
        } else {
            Value::Null
        };
        let native = native::Native::read(&pkg, &old)?;
        report.count("原包", "危机合约赛季", native.cc.len());
        report.count(
            "原包",
            "有 TemplateShopId 的活动",
            native
                .editions
                .values()
                .filter(|e| !e.shop.is_empty())
                .count(),
        );
        report.count(
            "原包",
            "命名时装",
            native.skins.values().map(Vec::len).sum(),
        );
        report.count("原包", "带自选类别的道具", native.vouchers.len());
        let want = |d| self.domain == Domain::All || self.domain == d;
        let mut contracts = Vec::<String>::new();
        if want(Domain::Activity) || want(Domain::Crisis) {
            contracts.extend(
                ["模块:EventShopList", "模板:道具图标", "模板:招聘合同"]
                    .into_iter()
                    .map(str::to_owned),
            );
        }
        if want(Domain::Tokens) {
            contracts.push("模板:关卡报酬".into())
        }
        if want(Domain::Skins) {
            contracts.extend(
                ["模板:干员时装", "模块:RhodesFashion"]
                    .into_iter()
                    .map(str::to_owned),
            );
        }
        if want(Domain::Vouchers) {
            contracts.push("模板:干员头像".into());
        }
        wiki.fetch(contracts.clone())?;
        for title in contracts {
            let body = wiki.confirmed(&title)?;
            let verified = match title.as_str() {
                "模块:EventShopList" => {
                    body.contains("\";;\"")
                        && body.lines().any(|l| {
                            l.contains("可兑换道具")
                                && l.find("库存")
                                    .zip(l.find("单价"))
                                    .is_some_and(|(a, b)| a < b)
                        })
                        && body
                            .lines()
                            .any(|l| l.contains("num_limit") && l.contains("datum_table[3]"))
                        && body
                            .lines()
                            .any(|l| l.contains("unit_price") && l.contains("datum_table[4]"))
                }
                "模板:关卡报酬" => body.contains("{{{n|"),
                "模板:干员时装" => {
                    body.contains("价格单位|源石") && body.contains("复刻价格单位")
                }
                "模块:RhodesFashion" => body.contains("retroSkin") && body.contains("eventNo"),
                _ => !body.is_empty(),
            };
            ensure!(verified, "{title} 的规则结构发生变化，保留原业务表");
        }
        if want(Domain::Activity) || want(Domain::Tokens) {
            wiki.fetch(native.editions.values().flat_map(|e| e.titles()))?;
        }
        let mut out = Vec::new();
        for (d, path, pretty) in [
            (Domain::Crisis, "shop/crisis-season.json", false),
            (Domain::Skins, "shop/SkinGoodList.json", false),
            (Domain::Activity, "shop/templateShop.json", true),
            (Domain::Tokens, "drop.json", false),
            (Domain::Vouchers, "depot/voucher.json", true),
        ] {
            if !want(d) {
                continue;
            }
            if d == Domain::Tokens && old.is_null() {
                if self.domain == Domain::Tokens {
                    anyhow::bail!("缺少既有掉落联合样本输入；不能从维基重建概率模型")
                }
                report.skip("缺少必须保留的联合分布输入", path);
                continue;
            }
            let input = self.data.join(path);
            let bytes = match fs::read(&input) {
                Ok(v) => Some(v),
                Err(e)
                    if e.kind() == std::io::ErrorKind::NotFound
                        && matches!(
                            d,
                            Domain::Crisis | Domain::Skins | Domain::Activity | Domain::Vouchers
                        ) =>
                {
                    None
                }
                Err(e) => return Err(e).with_context(|| format!("读取 {}", input.display())),
            };
            let baseline: Value = match &bytes {
                Some(v) => serde_json::from_slice(v.strip_prefix(b"\xef\xbb\xbf").unwrap_or(v))
                    .with_context(|| format!("读取 {path}"))?,
                None => serde_json::json!({}),
            };
            ensure!(baseline.is_object(), "{path} 不是业务表");
            let v = match d {
                Domain::Crisis => shops::crisis(&native, &mut wiki, &baseline, &mut report)?,
                Domain::Skins => skins::generate(&native, &mut wiki, &baseline, &mut report)?,
                Domain::Activity => shops::event(&native, &wiki, &baseline, &mut report)?,
                Domain::Tokens => tokens::generate(&native, &pkg, &wiki, &baseline, &mut report)?,
                Domain::Vouchers => vouchers::generate(&native, &mut wiki, &baseline, &mut report)?,
                _ => unreachable!(),
            };
            if d == Domain::Crisis {
                ensure!(
                    v.get("v1")
                        .and_then(Value::as_object)
                        .is_some_and(|x| !x.is_empty())
                        && v.get("v2")
                            .and_then(Value::as_object)
                            .is_some_and(|x| !x.is_empty()),
                    "没有可确认的危机合约货单"
                );
            }
            if d == Domain::Tokens {
                dtnext_rules_core::drop_catalog::DropPatterns::from_json(&serde_json::to_vec(&v)?)
                    .map_err(|e| anyhow::anyhow!("掉落业务校验不通过: {e:?}"))?;
            }
            if d == Domain::Activity {
                dtnext_data::resources::validate_config("shop/templateShop.json", &v)?;
            }
            let changed = v != baseline;
            out.push(Output {
                name: path,
                value: v,
                original: bytes,
                changed,
                pretty,
            });
        }
        for (domain, resolved) in &report.facts {
            if self.input.is_some() {
                ensure!(
                    wiki.data.resolved.get(domain) == Some(resolved),
                    "离线结构化事实与本次解析不符：{domain}；未改业务表"
                );
            } else {
                wiki.data.resolved.insert(domain.clone(), resolved.clone());
            }
        }
        for o in &out {
            println!("{} {}", if o.changed { "有变化" } else { "一致" }, o.name);
        }
        for ((area, kind), count) in &report.counts {
            println!("{area} / {kind}: {count}");
        }
        for (kind, skip) in &report.skips {
            println!(
                "保留或跳过 / {kind}: {}{}",
                skip.len(),
                if self.details {
                    format!(" [{}]", skip.iter().cloned().collect::<Vec<_>>().join("; "))
                } else {
                    String::new()
                }
            );
        }
        if let Some(path) = &self.export_sources {
            ensure!(
                path.parent().is_some_and(|p| !p.as_os_str().is_empty()),
                "请提供带目录的公开输入导出路径"
            );
            ensure!(!path.exists(), "公开输入导出文件已存在，不覆盖");
            crate::save_json(path, &wiki.data, false)?;
        }
        if !self.write && self.output.is_none() {
            println!("预览完成；未改动业务文件。");
            return Ok(());
        }
        let root = self.output.as_deref().unwrap_or(&self.data);
        // 先检查所有源仍等于读取时原文、序列化所有候选，再逐文件同卷原子替换。不生成备份。
        let mut files = Vec::new();
        for o in &out {
            if !o.changed && self.output.is_none() {
                continue;
            }
            let src = self.data.join(o.name);
            match fs::read(&src) {
                Ok(v) => ensure!(
                    o.original.as_deref() == Some(v.as_slice()),
                    "源已更改，停止：{}",
                    src.display()
                ),
                Err(e) => ensure!(
                    e.kind() == std::io::ErrorKind::NotFound && o.original.is_none(),
                    "源读取失败：{}",
                    src.display()
                ),
            }
            let dest = root.join(o.name);
            let dir = dest.parent().context("输出目录无效")?;
            fs::create_dir_all(dir)?;
            let mut file = tempfile::NamedTempFile::new_in(dir)?;

            if !o.changed && o.original.is_some() {
                file.write_all(o.original.as_ref().unwrap())?
            } else {
                if o.pretty {
                    let before = o.original.as_deref().unwrap_or(&[]);
                    let indent = before
                        .split(|b| *b == b'\n')
                        .nth(1)
                        .map(|s| s.iter().take_while(|v| **v == b' ').count())
                        .filter(|n| (1..=16).contains(n))
                        .unwrap_or(2);
                    let indent = vec![b' '; indent];
                    let fmt = serde_json::ser::PrettyFormatter::with_indent(&indent);
                    let mut ser = serde_json::Serializer::with_formatter(&mut file, fmt);
                    serde::Serialize::serialize(&o.value, &mut ser)?;
                } else {
                    serde_json::to_writer(&mut file, &o.value)?
                }
                writeln!(file)?;
            }
            file.flush()?;
            files.push((file, dest));
        }
        for (file, dest) in files {
            file.persist(&dest)
                .with_context(|| format!("替换 {}", dest.display()))?;
            println!("已写 {}", dest.display());
        }
        Ok(())
    }
}

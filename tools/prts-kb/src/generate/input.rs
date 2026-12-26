use super::{corpus::Corpus, native::Native, Domain, Generation, Options, Report, DROP_TABLE};
use anyhow::{ensure, Context, Result};
use dtnext_data::{
    resources::{current_id_if_present, OpenedRelease},
    Package,
};
use serde_json::Value;
use std::{fs, io::ErrorKind, path::Path};

pub(super) fn load(options: &Options, site: &str) -> Result<Generation> {
    let package = open_package(options.package.as_deref())?;
    let mut wiki = Corpus::new(options.input.as_deref(), site, options.delay_ms)?;
    let drop_path = options.data.join(DROP_TABLE);
    let drops = if drop_path.try_exists()? {
        crate::read_json(&drop_path)?
    } else {
        Value::Null
    };
    let native = Native::read(&package, &drops)?;
    let report = native_report(&native);
    fetch_pages(options.domain, &native, &mut wiki)?;
    Ok(Generation {
        package,
        native,
        has_drop_samples: !drops.is_null(),
        wiki,
        report,
    })
}

fn open_package(dir: Option<&Path>) -> Result<Package> {
    let release = if let Some(dir) = dir {
        let id = dir
            .file_name()
            .and_then(|s| s.to_str())
            .context("请使用不可变发行目录路径")?;
        OpenedRelease::verify_dir(dir.to_owned(), id)?
    } else {
        let root = Path::new("data/resources");
        let id = current_id_if_present(root)?.context("未选择原包；请使用 --package")?;
        OpenedRelease::open_local(root, &id, None)?
    };
    release.package.context("发行中没有同版原生数据表")
}

fn native_report(native: &Native) -> Report {
    let mut report = Report::default();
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
    report
}

fn fetch_pages(domain: Domain, native: &Native, wiki: &mut Corpus) -> Result<()> {
    let mut contracts = Vec::new();
    if domain.includes(Domain::Activity) || domain.includes(Domain::Crisis) {
        contracts.extend(["模块:EventShopList", "模板:道具图标", "模板:招聘合同"]);
    }
    if domain.includes(Domain::Tokens) {
        contracts.push("模板:关卡报酬");
    }
    if domain.includes(Domain::Skins) {
        contracts.extend(["模板:干员时装", "模块:RhodesFashion"]);
    }
    if domain.includes(Domain::Vouchers) {
        contracts.push("模板:干员头像");
    }
    wiki.fetch(contracts.iter().copied().map(str::to_owned))?;
    for title in contracts {
        let body = wiki.confirmed(title)?;
        ensure!(
            matches_contract(title, body),
            "{title} 的规则结构发生变化，保留原业务表"
        );
    }
    if domain.includes(Domain::Activity) || domain.includes(Domain::Tokens) {
        wiki.fetch(
            native
                .editions
                .values()
                .flat_map(|edition| edition.titles()),
        )?;
    }
    Ok(())
}

fn matches_contract(title: &str, body: &str) -> bool {
    match title {
        "模块:EventShopList" => {
            body.contains("\";;\"")
                && body.lines().any(|line| {
                    line.contains("可兑换道具")
                        && line
                            .find("库存")
                            .zip(line.find("单价"))
                            .is_some_and(|(stock, price)| stock < price)
                })
                && body
                    .lines()
                    .any(|line| line.contains("num_limit") && line.contains("datum_table[3]"))
                && body
                    .lines()
                    .any(|line| line.contains("unit_price") && line.contains("datum_table[4]"))
        }
        "模板:关卡报酬" => body.contains("{{{n|"),
        "模板:干员时装" => body.contains("价格单位|源石") && body.contains("复刻价格单位"),
        "模块:RhodesFashion" => body.contains("retroSkin") && body.contains("eventNo"),
        _ => !body.is_empty(),
    }
}

pub(super) fn read_baseline(
    data: &Path,
    domain: Domain,
    name: &str,
) -> Result<(Option<Vec<u8>>, Value)> {
    let path = data.join(name);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound && domain != Domain::Tokens => {
            return Ok((None, serde_json::json!({})));
        }
        Err(error) => return Err(error).with_context(|| format!("读取 {}", path.display())),
    };
    let json = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    let value: Value = serde_json::from_slice(json).with_context(|| format!("读取 {name}"))?;
    ensure!(value.is_object(), "{name} 不是业务表");
    Ok((Some(bytes), value))
}

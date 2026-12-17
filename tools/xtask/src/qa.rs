use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{collections::HashSet, fs};

pub(crate) const CATALOG: &str = "scripts/audit/client-qa.catalog.json";

struct Case<'a> {
    id: &'a str,
    priority: &'a str,
    group: &'a str,
    title: &'a str,
    branch: &'a str,
    precondition: &'a str,
    routes: Vec<&'a str>,
    steps: Vec<&'a str>,
    assertions: Vec<&'a str>,
    dependencies: Vec<&'a str>,
}

fn cases(book: &Value) -> Result<Vec<Case<'_>>> {
    let entries = book["cases"]
        .as_array()
        .filter(|entries| book["version"] == 1 && !entries.is_empty())
        .context("客户端用例目录为空或版本不符。")?;
    let mut ids = HashSet::new();
    let mut cases = Vec::with_capacity(entries.len());
    for (index, item) in entries.iter().enumerate() {
        let field = |key: &str| {
            item[key]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .with_context(|| format!("第 {} 条用例缺少 {key}", index + 1))
        };
        let id = field("id")?;
        let list = |key: &str, min: usize| -> Result<Vec<&str>> {
            let array = item[key]
                .as_array()
                .filter(|a| a.len() >= min)
                .with_context(|| format!("用例 {id} 缺少 {key} 或条目不足"))?;
            let mut unique = HashSet::new();
            array
                .iter()
                .map(|entry| {
                    entry
                        .as_str()
                        .filter(|s| !s.trim().is_empty() && unique.insert(*s))
                        .with_context(|| format!("用例 {id} 的 {key} 条目无效或重复"))
                })
                .collect()
        };
        let priority = field("priority")?;
        ensure!(
            id.len() <= 96
                && id.as_bytes()[0].is_ascii_lowercase()
                && id
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
                && matches!(priority, "P0" | "P1" | "P2" | "P3"),
            "非法用例标识或优先级 {id} {priority}"
        );
        let dependencies = list("dependsOn", 0)?;
        for dep in &dependencies {
            ensure!(ids.contains(dep), "用例 {id} 依赖缺失或不在前序的 {dep}");
        }
        ensure!(ids.insert(id), "用例重复 {id}");
        cases.push(Case {
            id,
            priority,
            group: field("group")?,
            title: field("title")?,
            branch: field("branch")?,
            precondition: field("precondition")?,
            routes: list("routes", 1)?,
            steps: list("steps", 1)?,
            assertions: list("assertions", 2)?,
            dependencies,
        });
    }
    Ok(cases)
}

pub(crate) fn run(args: &[String]) -> Result<()> {
    let mut queries = args
        .iter()
        .filter(|s| !matches!(s.as_str(), "--plan" | "--offline"));
    let query = queries.next();
    ensure!(queries.next().is_none(), "请提供一个用例 ID、分组或路由。");
    let source = fs::read_to_string(CATALOG).context(CATALOG)?;
    let book: Value =
        serde_json::from_str(source.trim_start_matches('\u{feff}')).context(CATALOG)?;
    let cases = cases(&book)?;
    let Some(query) = query else {
        let width = cases.iter().map(|case| case.id.len()).max().unwrap_or(2);
        println!("优先级  分组      {:width$}  标题", "ID");
        for case in cases {
            let padding = "　".repeat(4_usize.saturating_sub(case.group.chars().count()));
            println!(
                "{}      {}{padding}  {:width$}  {}",
                case.priority, case.group, case.id, case.title
            );
        }
        return Ok(());
    };

    // 目录的依赖在前，逆序补齐间接依赖后，按原顺序各展示一次。
    let mut selected = HashSet::new();
    for case in cases.iter().rev() {
        if selected.contains(case.id)
            || case.id.eq_ignore_ascii_case(query)
            || case.group.eq_ignore_ascii_case(query)
            || case.routes.iter().any(|route| {
                *route == query || route.split_once(' ').is_some_and(|(_, path)| path == query)
            })
        {
            selected.insert(case.id);
            selected.extend(case.dependencies.iter().copied());
        }
    }
    ensure!(
        !selected.is_empty(),
        "没有匹配「{query}」的手工用例。运行 cargo xtask qa 查看目录。"
    );
    for case in cases.into_iter().filter(|case| selected.contains(case.id)) {
        println!(
            "[{}] {} · {} · {}",
            case.priority, case.id, case.title, case.branch
        );
        println!("  路由  {}", case.routes.join("，"));
        println!("  准备  {}", case.precondition);
        for (i, step) in case.steps.iter().enumerate() {
            println!("  {}. {step}", i + 1);
        }
        for assertion in case.assertions {
            println!("  核对  {assertion}");
        }
        println!();
    }
    Ok(())
}

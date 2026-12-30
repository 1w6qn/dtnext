use super::{Step, Task, TASKS};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};

pub(crate) struct Entry {
    pub task: &'static Task,
    pub when: String,
    pub stop: bool,
}

fn task(id: &str) -> Result<&'static Task> {
    TASKS
        .iter()
        .find(|t| t.id == id)
        .with_context(|| format!("未知任务 {id}"))
}

pub(crate) fn parse_dsl(source: &str) -> Result<Value> {
    let mut order = Vec::new();
    let mut steps = json!({});
    for (num, line) in source.lines().enumerate() {
        let mut words = line
            .split('#')
            .next()
            .unwrap_or_default()
            .split_whitespace();
        let Some(id) = words.next() else { continue };
        task(id)?;
        ensure!(!order.contains(&id), "编排里重复指定了 {id}");
        order.push(id);
        let mut rest: Vec<_> = words.collect();
        let mut rule = json!({});
        if let [prefix @ .., "on-fail", policy] = rest.as_slice() {
            ensure!(
                matches!(*policy, "continue" | "stop"),
                "第 {} 行 on-fail 只能用 stop 或 continue",
                num + 1
            );
            rule["onFailure"] = json!(policy);
            rest.truncate(prefix.len());
        }
        if !rest.is_empty() {
            ensure!(
                rest[0] == "when" && rest.len() > 1,
                "第 {} 行格式应为 任务ID [when 条件] [on-fail stop|continue]",
                num + 1
            );
            rule["when"] = json!(rest[1..].join(" "));
        }
        if rule != json!({}) {
            steps[id] = rule;
        }
    }
    let out = json!({"order":order,"steps":steps});
    resolve(&out, &[])?;
    Ok(out)
}

pub(crate) fn resolve(pipeline: &Value, selected: &[String]) -> Result<Vec<Entry>> {
    if let Some(text) = pipeline.as_str() {
        return resolve(&parse_dsl(text)?, selected);
    }
    ensure!(
        pipeline.is_null() || pipeline.is_object(),
        "taskPipeline 必须为对象或任务编排文本"
    );
    for id in selected {
        task(id)?;
    }
    let mut order = Vec::new();
    if let Some(ids) = pipeline.get("order") {
        for key in ids.as_array().context("taskPipeline.order 应为数组")? {
            let id = task(key.as_str().context("order 应只含任务 ID")?)?.id;
            ensure!(!order.contains(&id), "任务 {id} 重复");
            order.push(id);
        }
    }
    for t in TASKS {
        if !order.contains(&t.id) {
            order.push(t.id);
        }
    }
    let steps = &pipeline["steps"];
    if !steps.is_null() {
        for (id, rule) in steps.as_object().context("taskPipeline.steps 应为对象")? {
            task(id)?;
            ensure!(rule.is_object(), "任务 {id} 的规则应为对象");
        }
    }
    let mut entries = Vec::new();
    for (i, &id) in order.iter().enumerate() {
        let rule = &steps[id];
        let policy = &rule["onFailure"];
        ensure!(
            policy.is_null() || policy == "continue" || policy == "stop",
            "{id} 失败策略应为 continue 或 stop"
        );
        let when = match rule.get("when") {
            None => "",
            Some(v) => v.as_str().context("when 应为字符串")?.trim(),
        };
        condition(when, Some(&order[..i]), &[]).with_context(|| format!("任务 {id} 的条件无效"))?;
        if selected.is_empty() || selected.iter().any(|s| s == id) {
            entries.push(Entry {
                task: task(id)?,
                when: when.into(),
                stop: policy == "stop",
            });
        }
    }
    Ok(entries)
}

struct Parser<'a> {
    text: &'a str,
    earlier: Option<&'a [&'a str]>,
    results: &'a [Step],
}

pub(super) fn condition(source: &str, earlier: Option<&[&str]>, results: &[Step]) -> Result<bool> {
    if source.is_empty() {
        return Ok(true);
    }
    let mut p = Parser {
        text: source,
        earlier,
        results,
    };
    let value = p.or(0)?;
    ensure!(p.text.trim().is_empty(), "多余的条件内容 {}", p.text);
    Ok(value)
}

impl Parser<'_> {
    fn take(&mut self, token: &str) -> bool {
        if let Some(t) = self.text.trim_start().strip_prefix(token) {
            self.text = t;
            true
        } else {
            false
        }
    }
    fn or(&mut self, depth: u32) -> Result<bool> {
        let mut v = self.and(depth)?;
        while self.take("||") {
            v |= self.and(depth)?;
        }
        Ok(v)
    }
    fn and(&mut self, depth: u32) -> Result<bool> {
        let mut v = self.term(depth)?;
        while self.take("&&") {
            v &= self.term(depth)?;
        }
        Ok(v)
    }
    fn term(&mut self, depth: u32) -> Result<bool> {
        ensure!(depth < 64, "条件嵌套过深");
        if self.take("!") {
            return Ok(!self.term(depth + 1)?);
        }
        if self.take("(") {
            let v = self.or(depth + 1)?;
            ensure!(self.take(")"), "条件缺少右括号");
            return Ok(v);
        }
        let text = self.text.trim_start();
        let n = text
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
            .count();
        let (word, tail) = text.split_at(n);
        self.text = tail;
        match word {
            "true" => return Ok(true),
            "false" => return Ok(false),
            "" => bail!("缺少任务条件"),
            _ => {}
        }
        let (id, property) = word.split_once('.').context("条件格式应为 任务ID.结果")?;
        if let Some(earlier) = self.earlier {
            ensure!(earlier.contains(&id), "只能引用前序任务，无法引用 {id}");
        }
        let result = self.results.iter().find(|s| s.id == id);
        Ok(match property {
            "ok" | "failed" | "skipped" => result.is_some_and(|r| r.status == property),
            "ran" => result.is_some_and(|r| r.status != "skipped"),
            "enabled" => result.is_some_and(|r| r.enabled),
            _ => bail!("无效的任务结果 {property}"),
        })
    }
}

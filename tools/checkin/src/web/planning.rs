use super::{
    store::{items, string},
    App,
};
use crate::{
    config::{Account, StateFile},
    data::table,
    tasks::{plan, sync_profile, Context as TaskContext, Control},
};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::sync::Arc;

pub(super) fn options() -> Result<Value> {
    let names = |data: &Value, prefix: &str| -> Value {
        data.as_object()
            .into_iter()
            .flatten()
            .filter_map(|(id, item)| {
                if !id.starts_with(prefix) {
                    return None;
                }
                let name = item["name"].as_str().filter(|s| !s.is_empty())?;
                Some((id.clone(), json!(name)))
            })
            .collect()
    };
    let stages: Value = table("stages")?
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(id, s)| {
            if s[2].as_i64().unwrap_or_default() <= 0 {
                return None;
            }
            Some((
                id.clone(),
                json!(format!(
                    "{} {}",
                    s[0].as_str()?,
                    s[1].as_str().unwrap_or_default()
                )),
            ))
        })
        .collect();
    Ok(
        json!({"characters":names(table("character_table")?,"char_"),"items":names(&table("item_table")?["items"],""),"stages":stages}),
    )
}

impl App {
    pub(super) fn skland_profile(&self, id: &str, body: &Value) -> Result<Value> {
        ensure!(body["confirm"] == true, "森空岛同步需要确认");
        let doc = self.store.read();
        let row = items(&doc, "accounts")
            .iter()
            .find(|a| a["id"] == id)
            .context("账号不存在")?;
        let account = Account::resolve(&doc, row, 1)?;
        ensure!(
            account.region() == "cn" || !string(&account.config["skland"], "token").is_empty(),
            "非官服账号请单独配置森空岛令牌"
        );
        let _guard = account.acquire(&self.dir)?;
        let file = StateFile(self.dir.join("state.json"));
        let mut state = file.read(&account.state_key)?;
        let previous = self
            .jobs
            .lock()
            .unwrap()
            .profiles
            .get(id)
            .cloned()
            .unwrap_or_default();
        let result = sync_profile(&account, &mut state, &previous);
        file.store(&account.state_key, &state)?;
        let data = result?;
        let result = json!({"syncedAt":data["syncedAt"],"level":data["user"]["status"]["level"],
            "ap":data["user"]["status"]["ap"],"maxAp":data["user"]["status"]["maxAp"],
            "operators":data["operators"],"notes":data["notes"]});
        let mut jobs = self.jobs.lock().unwrap();
        ensure!(
            items(&self.store.read(), "accounts")
                .iter()
                .any(|r| r == row),
            "账号设置已更新，请重新同步"
        );
        jobs.profiles.insert(id.into(), data);
        Ok(result)
    }

    pub(super) fn preview(&self, mut body: Value) -> Result<Value> {
        let id = string(&body, "accountId");
        let (snapshot, source) = if body.get("playerData").is_some() {
            ensure!(body["playerData"].is_object(), "快照需要 JSON 对象");
            (body["playerData"].take(), "file")
        } else if self.live.contains(id) {
            (self.live.profile(id)?, "live")
        } else {
            let data = self
                .jobs
                .lock()
                .unwrap()
                .profiles
                .get(id)
                .cloned()
                .context("暂无本次服务运行期间的账号数据，请选择本地快照，或先在账号页检查登录")?;
            let source = if data["source"] == "skland" {
                "skland"
            } else {
                "profile"
            };
            (data, source)
        };
        let synced = if matches!(source, "profile" | "skland") {
            snapshot["syncedAt"].clone()
        } else {
            Value::Null
        };
        let mut config = body["config"].take();
        ensure!(config.is_object(), "需要账号配置");
        let actions = match string(&body, "kind") {
            "building" => {
                config["enableBuilding"] = json!(true);
                vec!["building".to_owned()]
            }
            "growth" => vec![
                "growth".to_owned(),
                "sanity".to_owned(),
                "stockCraft".to_owned(),
                "growthApply".to_owned(),
            ],
            _ => bail!("请选择要预览的排班或养成方案"),
        };
        let account = Arc::new(Account::offline(config)?);
        let notes = if source == "skland" {
            items(&snapshot, "notes").to_vec()
        } else {
            vec![]
        };
        let mut ctx = TaskContext::open(
            account,
            json!({}),
            Arc::new(Control::default()),
            true,
            Some(snapshot),
            None,
        )?;
        for note in notes.iter().filter_map(Value::as_str) {
            ctx.highlight(note);
        }
        if body["kind"] == "building" {
            ensure!(
                ctx.data["building"]["rooms"].is_object(),
                "快照中缺少基建设施数据"
            );
        } else {
            ensure!(ctx.data["troop"]["chars"].is_object(), "快照中缺少干员数据");
        }
        let tasks = plan::resolve(&Value::Null, &actions)?;
        let report = ctx.execute(&tasks, None)?;
        Ok(json!({"report":report,"source":source,"syncedAt":synced}))
    }
}

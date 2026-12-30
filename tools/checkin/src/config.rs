use crate::protocol::md5;
use anyhow::{ensure, Context, Result};
use fs2::FileExt;
use serde_json::{json, Value};
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

pub(crate) fn merge(target: &mut Value, patch: &Value) {
    if let (Some(dst), Some(src)) = (target.as_object_mut(), patch.as_object()) {
        for (key, value) in src {
            if let Some(old) = dst.get_mut(key) {
                merge(old, value);
            } else {
                dst.insert(key.clone(), value.clone());
            }
        }
    } else {
        target.clone_from(patch);
    }
}

pub(crate) fn defaults() -> Value {
    json!({
        "enableCheckin":true, "enableMail":true, "enableMission":true, "enableProgressRewards":false,
        "enableFreeGacha":true,"enableActivity":true,"enableShop":true, "enableActivityShop":false,
        "enableRecruit":true,"enablePotential":false,"enableTokenExchange":false,
        "enableAssistRotation":false,"enableBuilding":true,"enableSocial":true,"enableCampaign":true,
        "enableBattle":false,"enableRoguelike":false,"enableTower":false,
        "enableBatchBuilding":true, "assignChars":false,"building":{},"battleStages":[],
        "battlePlan":{"stages":[],"retainAp":0,"maxWaitSeconds":600,"deriveBattleData":true,"simulateBattleData":true},
        "recruit":{"useExpedite":false,"manualTags":[11],"durationHours":9,"minLicenseReserve":1},
        "shop":{"priority":[],"blacklist":[],"reserve":0},
        "activityShop":{"priority":[],"blacklist":[],"reserve":0,"maxBuys":20},
        "campaign":{"firstClear":false},"social":{"visitFriends":10},"activity":{},
        "skland":{"enable":false,"games":{"arknights":true,"endfield":true}},
        "roguelike":{},"tower":{},"battleLog":{}
    })
}

pub(crate) fn load(path: &Path) -> Result<Value> {
    let bytes = fs::read(path).with_context(|| format!("读取 {}", path.display()))?;
    serde_json::from_slice(bytes.strip_prefix(&[239, 187, 191]).unwrap_or(&bytes))
        .with_context(|| format!("解析 {}", path.display()))
}

pub(crate) fn save(path: &Path, value: &impl serde::Serialize) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(&mut file, value)?;
    file.write_all(b"\n")?;
    file.as_file().sync_all()?;
    file.persist(path)
        .with_context(|| format!("保存 {}", path.display()))?;
    Ok(())
}

pub(crate) fn lock(path: &Path, wait: bool) -> Result<File> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    if wait {
        FileExt::lock_exclusive(&file)?;
    } else {
        FileExt::try_lock_exclusive(&file)?;
    }
    Ok(file)
}

fn overlay_env(v: &mut Value, name: &str) -> Result<()> {
    if let Ok(text) = env::var(name) {
        let patch: Value =
            serde_json::from_str(&text).with_context(|| format!("{name} 需要 JSON 对象"))?;
        ensure!(patch.is_object(), "{name} 需要 JSON 对象");
        merge(v, &patch);
    }
    Ok(())
}

pub(crate) fn root_config(path: Option<&Path>) -> Result<Value> {
    let mut root = if let Some(p) = path {
        load(p)?
    } else {
        json!({})
    };
    ensure!(root.is_object(), "配置需要 JSON 对象");
    overlay_env(&mut root, "CHECKIN_CONFIG_JSON")?;
    if let Ok(tokens) = env::var("CHECKIN_SKLAND_TOKENS") {
        let tokens: Value = serde_json::from_str(&tokens)
            .context("CHECKIN_SKLAND_TOKENS 需要按账号键提供 JSON 对象")?;
        for (key, token) in tokens
            .as_object()
            .context("CHECKIN_SKLAND_TOKENS 需要 JSON 对象")?
        {
            let Some(token) = token.as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            let Some(bucket) = root["accounts"].get_mut(key).filter(|b| b.is_object()) else {
                continue;
            };
            ensure!(
                bucket["skland"].is_null() || bucket["skland"].is_object(),
                "skland 应为对象"
            );
            bucket["skland"]["token"] = json!(token);
        }
    }
    if !root["notify"].is_object() {
        root["notify"] = json!({});
    }
    overlay_env(&mut root["notify"], "CHECKIN_NOTIFY_JSON")?;
    for (key, var) in [
        ("serverChanKey", "SERVERCHAN_KEY"),
        ("telegramBotToken", "TELEGRAM_BOT_TOKEN"),
        ("telegramChatId", "TELEGRAM_CHAT_ID"),
        ("barkKey", "BARK_KEY"),
        ("webhook", "NOTIFY_WEBHOOK"),
    ] {
        if let Ok(s) = env::var(var) {
            root["notify"][key] = json!(s);
        }
    }
    if let Ok(s) = env::var("CHECKIN_KEY_SALT") {
        root["keySalt"] = json!(s);
    }
    if root["region"].is_null() {
        root["region"] = json!(env::var("CHECKIN_REGION").unwrap_or_else(|_| "cn".to_owned()));
    }
    Ok(root)
}

pub(crate) fn normalize(root: &Value, bucket: &Value) -> Result<Value> {
    ensure!(bucket.is_object(), "账号配置需要 JSON 对象");
    let mut conf = defaults();
    for part in [&root["defaults"], bucket] {
        if part.is_object() {
            merge(&mut conf, part);
        }
    }
    if !bucket["taskPipeline"].is_null() {
        conf["taskPipeline"] = bucket["taskPipeline"].clone();
    }
    if conf["region"].is_null() {
        conf["region"] = json!(root["region"].as_str().unwrap_or("cn"));
    }
    ensure!(
        matches!(
            conf["region"].as_str(),
            Some("cn" | "bilibili" | "en" | "jp" | "kr")
        ),
        "区服仅支持 cn、bilibili、en、jp、kr"
    );
    ensure!(
        conf["battlePlan"].is_object()
            && conf["battlePlan"]["stages"].is_array()
            && conf["battleStages"].is_array(),
        "battlePlan.stages 和 battleStages 必须为数组"
    );
    if conf["battlePlan"]["stages"] == json!([]) {
        if conf["battleStages"] != json!([]) {
            conf["battlePlan"]["stages"] = conf["battleStages"].clone();
        } else if let Some(stage) = conf["battleStage"].as_str().filter(|s| !s.is_empty()) {
            conf["battlePlan"]["stages"] = json!([stage]);
        }
    }
    conf["battleStages"] = conf["battlePlan"]["stages"].clone();
    let plan = &conf["battlePlan"];
    for (name, value) in [
        ("battlePlan.growth", &plan["growth"]),
        ("battlePlan.growth.execute", &plan["growth"]["execute"]),
        ("battlePlan.native", &plan["native"]),
        ("schedule", &conf["schedule"]),
        ("schedule.auto", &conf["schedule"]["auto"]),
        ("skland.games", &conf["skland"]["games"]),
    ] {
        ensure!(value.is_null() || value.is_object(), "{name} 应为对象");
    }
    for (name, value) in [
        ("battlePlan.growth.goals", &plan["growth"]["goals"]),
        ("schedule.plans", &conf["schedule"]["plans"]),
        (
            "schedule.auto.include",
            &conf["schedule"]["auto"]["include"],
        ),
    ] {
        ensure!(value.is_null() || value.is_array(), "{name} 应为数组");
    }
    for key in ["useSanityPotion", "useOriginium"] {
        let v = &plan[key];
        ensure!(
            v.is_null() || v.is_boolean() || v.as_i64().is_some_and(|n| n >= 0),
            "battlePlan.{key} 需要布尔值或非负整数"
        );
    }
    for (key, min) in [
        ("retainAp", 0),
        ("maxTimesPerStage", 1),
        ("maxWaitSeconds", 1),
    ] {
        ensure!(
            plan[key].is_null() || plan[key].as_i64().is_some_and(|n| n >= min),
            "battlePlan.{key} 需要不小于 {min} 的整数"
        );
    }
    ensure!(
        plan["stages"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s.as_str().is_some_and(|s| !s.trim().is_empty())),
        "battlePlan.stages 需要非空关卡 ID"
    );
    if !plan["stockTarget"].is_null() {
        for item in plan["stockTarget"]
            .as_array()
            .context("battlePlan.stockTarget 需要数组")?
        {
            ensure!(
                item["itemId"]
                    .as_str()
                    .is_some_and(|s| !s.trim().is_empty())
                    && item["count"].as_i64().is_some_and(|n| n >= 0),
                "库存目标需要 itemId 和非负整数 count"
            );
        }
    }
    for (name, default) in defaults().as_object().unwrap() {
        if default.is_boolean() {
            ensure!(conf[name].is_boolean(), "{name} 应为布尔值");
        }
        if default.is_object() {
            ensure!(conf[name].is_object(), "{name} 应为对象");
        }
    }
    Ok(conf)
}

pub(crate) struct Account {
    pub id: String,
    pub label: String,
    pub phone: String,
    pub password: Zeroizing<String>,
    pub config: Value,
    pub key: String,
    pub state_key: String,
    pub salt: String,
}

impl Account {
    pub(crate) fn offline(config: Value) -> Result<Self> {
        Self::resolve(
            &json!({}),
            &json!({"phone":"offline","password":"offline","label":"离线预览","config":config}),
            1,
        )
    }

    pub(crate) fn region(&self) -> &str {
        self.config["region"].as_str().unwrap_or("cn")
    }

    pub(crate) fn resolve(root: &Value, entry: &Value, index: usize) -> Result<Self> {
        let phone = entry["phone"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_owned();
        let password = Zeroizing::new(
            entry["password"]
                .as_str()
                .or(entry["pwd"].as_str())
                .unwrap_or_default()
                .to_owned(),
        );
        ensure!(
            !phone.is_empty() && !password.is_empty(),
            "账号 {index} 缺少账号或密码"
        );
        let salt = root["keySalt"].as_str().unwrap_or_default().to_owned();
        let current = md5(format!("{salt}{phone}"));
        let mut key = current.clone();
        let mut bucket = json!({});
        for candidate in [current, md5(&phone)] {
            if let Some(found) = [&root["accounts"][&candidate], &root[&candidate]]
                .into_iter()
                .find(|v| v.is_object())
            {
                key = candidate;
                bucket = found.clone();
                break;
            }
        }
        if let Some(conf) = entry.get("config") {
            ensure!(conf.is_object(), "账号 {index} 配置格式错误");
            merge(&mut bucket, conf);
        }
        if let Some(region) = entry.get("region") {
            bucket["region"] = region.clone();
        }
        let config = normalize(root, &bucket)?;
        let state_key = match config["region"].as_str() {
            Some("cn") | None => key.clone(),
            Some(region) => format!("{region}:{key}"),
        };
        let label = entry["label"]
            .as_str()
            .or(config["label"].as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("账号 {index}"));
        let id = entry["id"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| state_key.clone());
        Ok(Self {
            id,
            label,
            phone,
            password,
            config,
            key,
            state_key,
            salt,
        })
    }

    pub(crate) fn acquire(&self, dir: &Path) -> Result<File> {
        let name = md5(format!("{}:{}", self.region(), self.phone));
        lock(&dir.join("locks").join(name), false).context("该账号已有运行中的任务")
    }
}

pub(crate) fn accounts(root: &Value) -> Result<Vec<Account>> {
    let mut entries = Vec::new();
    for i in 0..=9 {
        let suffix = if i == 0 {
            String::new()
        } else {
            format!("_{i}")
        };
        let get = |name: &str| env::var(format!("CHECKIN_{name}{suffix}")).ok();
        let (phone, password) = (get("PHONE"), get("PASSWORD"));
        if phone.is_some() || password.is_some() {
            entries.push(json!({"phone":phone,"password":password,"label":get("LABEL")}));
        }
    }
    if let Ok(text) = env::var("CHECKIN_ACCOUNTS") {
        entries.extend(
            serde_json::from_str::<Vec<Value>>(&text).context("CHECKIN_ACCOUNTS 需要 JSON 数组")?,
        );
    }
    if let Some(items) = root["accounts"].as_array() {
        entries.extend(items.iter().filter(|e| e["enabled"] != false).cloned());
    }
    let mut out = Vec::<Account>::new();
    for (index, entry) in entries.iter().enumerate() {
        let account = Account::resolve(root, entry, index + 1)?;
        if !out
            .iter()
            .any(|a| a.phone == account.phone && a.region() == account.region())
        {
            out.push(account);
        }
    }
    Ok(out)
}

pub(crate) struct StateFile(pub PathBuf);
impl StateFile {
    fn load(&self) -> Result<Value> {
        if !self.0.try_exists()? {
            return Ok(json!({"version":1,"accounts":{}}));
        }
        let value = load(&self.0)?;
        ensure!(value["accounts"].is_object(), "本地状态缺少 accounts");
        Ok(value)
    }
    pub(crate) fn read(&self, key: &str) -> Result<Value> {
        let mut file = self.load()?;
        let value = file["accounts"][key].take();
        ensure!(value.is_null() || value.is_object(), "无效的账号状态");
        Ok(if value.is_object() { value } else { json!({}) })
    }
    pub(crate) fn store(&self, key: &str, state: &Value) -> Result<()> {
        let _guard = lock(&self.0.with_added_extension("lock"), true)?;
        let mut file = self.load()?;
        file["accounts"][key] = state.clone();
        save(&self.0, &file)
    }
}

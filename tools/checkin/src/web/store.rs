use crate::{
    config::{self, Account},
    tasks::plan,
};
use anyhow::{anyhow, bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use chrono::Utc;
use ring::{aead, pbkdf2};
use serde_json::{json, Value};
use std::{
    env, fs,
    io::Write,
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::Mutex,
};
use zeroize::Zeroizing;

pub(super) const VAULT: &str = "vault.json";
const ITERATIONS: u32 = 600_000;
const SECRET_FIELDS: [&str; 5] = [
    "serverChanKey",
    "telegramBotToken",
    "telegramChatId",
    "barkKey",
    "webhook",
];

pub(super) fn random_id() -> String {
    hex::encode(rand::random::<[u8; 16]>())
}

fn cipher(src: &str) -> Result<aead::LessSafeKey> {
    let src = src.trim();
    let bytes = Zeroizing::new(if src.len() == 64 {
        hex::decode(src)?
    } else {
        STANDARD.decode(src)?
    });
    let key = aead::UnboundKey::new(&aead::AES_256_GCM, &bytes)
        .map_err(|_| anyhow!("主密钥需要 32 字节 hex 或 base64"))?;
    Ok(aead::LessSafeKey::new(key))
}

fn key(dir: &Path, create: bool) -> Result<aead::LessSafeKey> {
    if let Ok(s) = env::var("CHECKIN_MASTER_KEY") {
        return cipher(&s);
    }
    let path = dir.join("master.key");
    if !path.try_exists()? {
        ensure!(
            create && !dir.join(VAULT).try_exists()?,
            "缺少 master.key，请恢复原主密钥"
        );
        let mut options = fs::OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&path)?;
        file.write_all(hex::encode(rand::random::<[u8; 32]>()).as_bytes())?;
        file.sync_all()?;
    }
    cipher(&Zeroizing::new(fs::read_to_string(path)?))
}

fn encrypt(key: &aead::LessSafeKey, doc: &Value) -> Result<String> {
    let iv = rand::random::<[u8; 12]>();
    let mut data = Zeroizing::new(serde_json::to_vec(doc)?);
    let tag = key
        .seal_in_place_separate_tag(
            aead::Nonce::assume_unique_for_key(iv),
            aead::Aad::empty(),
            &mut data,
        )
        .map_err(|_| anyhow!("保存账号数据失败"))?;
    Ok(format!(
        "v1:{}:{}:{}",
        STANDARD.encode(iv),
        STANDARD.encode(tag),
        STANDARD.encode(&*data)
    ))
}

fn decrypt(key: &aead::LessSafeKey, field: &str) -> Result<Zeroizing<Vec<u8>>> {
    let fields: Vec<_> = field.split(':').collect();
    let ["v1", nonce, tag, body] = fields.as_slice() else {
        bail!("账号密文格式无效")
    };
    let nonce = aead::Nonce::try_assume_unique_for_key(&STANDARD.decode(nonce)?)
        .map_err(|_| anyhow!("加密数据无效"))?;
    let tag = STANDARD.decode(tag)?;
    ensure!(tag.len() == 16, "加密数据无效");
    let mut data = Zeroizing::new(STANDARD.decode(body)?);
    data.extend_from_slice(&tag);
    let n = key
        .open_in_place(nonce, aead::Aad::empty(), &mut data)
        .map_err(|_| anyhow!("账号数据损坏或主密钥不匹配，请核对 master.key"))?
        .len();
    data.truncate(n);
    Ok(data)
}

fn password_fields(username: &str, password: &str) -> Result<Value> {
    let username = username.trim();
    ensure!(
        !username.is_empty() && username.len() <= 128,
        "请填写用户名"
    );
    ensure!(password.chars().count() >= 8, "管理密码至少需要 8 个字符");
    let salt = rand::random::<[u8; 16]>();
    let mut hash = [0u8; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(ITERATIONS).unwrap(),
        &salt,
        password.as_bytes(),
        &mut hash,
    );
    Ok(
        json!({"username":username,"hash":hex::encode(hash),"salt":hex::encode(salt),"iterations":ITERATIONS}),
    )
}

pub(super) fn verify(doc: &Value, username: &str, password: &str) -> Result<()> {
    let admin = &doc["admin"];
    let salt = hex::decode(string(admin, "salt"))?;
    let hash = hex::decode(string(admin, "hash"))?;
    let rounds = admin["iterations"]
        .as_u64()
        .and_then(|n| NonZeroU32::new(n as u32))
        .context("请先初始化控制台")?;
    let valid = pbkdf2::verify(
        pbkdf2::PBKDF2_HMAC_SHA256,
        rounds,
        &salt,
        password.as_bytes(),
        &hash,
    )
    .is_ok();
    ensure!(
        valid && username.trim() == string(admin, "username"),
        "用户名或密码错误"
    );
    Ok(())
}

pub(super) fn string<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}
pub(super) fn items<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map(Vec::as_slice).unwrap_or_default()
}

pub(super) struct Store {
    path: PathBuf,
    key: aead::LessSafeKey,
    doc: Mutex<Value>,
}

impl Store {
    pub(super) fn open(dir: &Path, create: bool) -> Result<Self> {
        let path = dir.join(VAULT);
        let key = key(dir, create)?;
        let doc = if path.try_exists()? {
            let value = config::load(&path)?;
            let data = decrypt(&key, value.as_str().context("账号存储格式无效")?)?;
            let doc: Value = serde_json::from_slice(&data)?;
            ensure!(
                doc["version"] == 1 && doc["accounts"].is_array() && doc["admin"].is_object(),
                "不支持的账号存储格式"
            );
            doc
        } else {
            ensure!(create, "尚未初始化本机控制台");
            Value::Null
        };
        Ok(Self {
            path,
            key,
            doc: Mutex::new(doc),
        })
    }

    pub(super) fn read(&self) -> Value {
        self.doc.lock().unwrap().clone()
    }
    pub(super) fn ready(&self) -> bool {
        !self.doc.lock().unwrap().is_null()
    }

    pub(super) fn update<T>(&self, f: impl FnOnce(&mut Value) -> Result<T>) -> Result<T> {
        let mut current = self.doc.lock().unwrap();
        let mut doc = current.clone();
        let output = f(&mut doc)?;
        config::save(&self.path, &encrypt(&self.key, &doc)?)?;
        *current = doc;
        Ok(output)
    }

    pub(super) fn setup(&self, body: &Value) -> Result<()> {
        let admin = password_fields(string(body, "username"), string(body, "password"))?;
        self.update(|doc|{
            ensure!(doc.is_null(),"控制台已初始化");
            *doc=json!({"version":1,"admin":admin,"keySalt":random_id(),"accounts":[],
                "schedule":{"enabled":false,"timezone":"Asia/Shanghai","time":"06:00","catchUp":true,"plans":[]},
                "notify":{"onlyOnFailure":false},"retentionRuns":60,"runTimeoutMinutes":120,
                "createdAt":Utc::now().to_rfc3339(),"scheduleSince":Utc::now().timestamp()});
            Ok(())
        })
    }

    pub(super) fn change_password(&self, body: &Value) -> Result<()> {
        self.update(|doc| {
            let user = string(&doc["admin"], "username");
            verify(doc, user, string(body, "oldPassword"))?;
            doc["admin"] = password_fields(user, string(body, "password"))?;
            Ok(())
        })
    }

    pub(super) fn prune(&self, id: &str, original: &Value, done: &[usize]) -> Result<usize> {
        self.update(|doc| {
            let Some(account) = doc["accounts"]
                .as_array_mut()
                .and_then(|rows| rows.iter_mut().find(|a| a["id"] == id))
            else {
                return Ok(0);
            };
            let growth = &mut account["config"]["battlePlan"]["growth"];
            if growth["autoRemoveCompleted"] == false || growth["goals"] != *original {
                return Ok(0);
            }
            let goals = growth["goals"].as_array_mut().context("养成目标列表无效")?;
            let count = goals.len();
            for i in (0..count).rev() {
                if done.contains(&i) {
                    goals.remove(i);
                }
            }
            Ok(count - goals.len())
        })
    }

    pub(super) fn settings(&self, body: &Value) -> Result<()> {
        self.update(|doc| {
            if let Some(schedule) = body.get("schedule") {
                super::schedule::validate(schedule, doc)?;
                if *schedule != doc["schedule"] {
                    doc["schedule"] = schedule.clone();
                    doc["scheduleSince"] = json!(Utc::now().timestamp());
                }
            }
            if let Some(n) = body.get("notify") {
                ensure!(n.is_object(), "通知设置应为对象");
                for field in SECRET_FIELDS
                    .into_iter()
                    .chain(["barkServer", "onlyOnFailure"])
                {
                    if let Some(v) = n.get(field) {
                        if v.is_null() {
                            doc["notify"].as_object_mut().unwrap().shift_remove(field);
                        } else if field == "onlyOnFailure" {
                            doc["notify"][field] = json!(v == true);
                        } else if let Some(s) = v.as_str().filter(|s| !s.is_empty()) {
                            if matches!(field, "barkServer" | "webhook") {
                                let url = url::Url::parse(s).context("通知地址无效")?;
                                ensure!(
                                    matches!(url.scheme(), "http" | "https"),
                                    "通知地址应使用 HTTP 或 HTTPS"
                                );
                            }
                            doc["notify"][field] = json!(s.trim());
                        }
                    }
                }
            }
            for (name, max) in [("retentionRuns", 1000), ("runTimeoutMinutes", 1440)] {
                if let Some(v) = body.get(name) {
                    ensure!(
                        v.as_u64().is_some_and(|n| (1..=max).contains(&n)),
                        "{name} 须在 1 到 {max} 之间"
                    );
                    doc[name] = v.clone();
                }
            }
            Ok(())
        })
    }
}

pub(super) fn safe_settings(doc: &Value) -> Value {
    let mut fields = json!({});
    for key in SECRET_FIELDS {
        fields[key] = json!(!string(&doc["notify"], key).is_empty());
    }
    json!({"username":doc["admin"]["username"],"schedule":doc["schedule"],"retentionRuns":doc["retentionRuns"],
        "runTimeoutMinutes":doc["runTimeoutMinutes"],"notify":{"onlyOnFailure":doc["notify"]["onlyOnFailure"],
            "barkServer":doc["notify"]["barkServer"],"configured":fields}})
}

pub(super) fn public(entry: &Value) -> Value {
    let mut cfg = entry["config"].clone();
    let has_token = !string(&cfg["skland"], "token").is_empty();
    if let Some(sk) = cfg["skland"].as_object_mut() {
        sk.shift_remove("token");
    }
    let suffix: String = string(entry, "phone")
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    json!({"id":entry["id"],"label":entry["label"],"enabled":entry["enabled"],"config":cfg,
        "phoneMasked":format!("****{suffix}"),"hasSklandToken":has_token})
}

pub(super) fn put(doc: &mut Value, body: &Value, id: Option<&str>) -> Result<Value> {
    let previous = if let Some(id) = id {
        items(doc, "accounts")
            .iter()
            .find(|a| a["id"] == id)
            .context("账号不存在")?
            .clone()
    } else {
        Value::Null
    };
    let mut entry = if previous.is_object() {
        previous.clone()
    } else {
        json!({"id":random_id(),"enabled":true,"config":{}})
    };
    for name in ["label", "phone", "password"] {
        if let Some(v) = body[name].as_str().filter(|s| !s.is_empty()) {
            entry[name] = json!(if name == "password" { v } else { v.trim() });
        }
    }
    ensure!(!string(&entry, "label").is_empty(), "请填写账号名称");
    if let Some(enabled) = body["enabled"].as_bool() {
        entry["enabled"] = json!(enabled);
    }
    if let Some(c) = body.get("config") {
        ensure!(c.is_object(), "账号配置需要 JSON 对象");
        entry["config"] = c.clone();
    }
    let mut config = config::normalize(doc, &entry["config"])?;
    let changed = previous.is_object()
        && (previous["phone"] != entry["phone"]
            || previous["config"]["region"] != config["region"]);
    if changed {
        ensure!(
            !string(body, "password").is_empty(),
            "变更登录账号或区服时请重新填写密码或令牌"
        );
        config["skland"]
            .as_object_mut()
            .unwrap()
            .shift_remove("token");
    }
    if let Some(token) = body.get("sklandToken") {
        if token.is_null() {
            config["skland"]
                .as_object_mut()
                .unwrap()
                .shift_remove("token");
        } else if let Some(s) = token.as_str().filter(|s| !s.is_empty()) {
            config["skland"]["token"] = json!(s.trim());
        } else if !changed {
            config["skland"]["token"] = previous["config"]["skland"]["token"].clone();
        }
    } else if !changed
        && config["skland"]["token"].is_null()
        && previous["config"]["skland"]["token"].is_string()
    {
        config["skland"]["token"] = previous["config"]["skland"]["token"].clone();
    }
    if let Some(dsl) = body["pipeline"].as_str() {
        config["taskPipeline"] = plan::parse_dsl(dsl)?;
    }
    plan::resolve(&config["taskPipeline"], &[])?;
    entry["config"] = config;
    Account::resolve(doc, &entry, 1)?;
    ensure!(
        !items(doc, "accounts")
            .iter()
            .any(|a| a["phone"] == entry["phone"]
                && a["config"]["region"] == entry["config"]["region"]
                && a["id"] != entry["id"]),
        "该账号已添加"
    );
    let accounts = doc["accounts"].as_array_mut().context("未初始化")?;
    if let Some(row) = accounts.iter_mut().find(|a| a["id"] == entry["id"]) {
        *row = entry.clone();
    } else {
        accounts.push(entry.clone());
    }
    Ok(public(&entry))
}

pub(super) fn delete(doc: &mut Value, id: &str) -> Result<()> {
    let accounts = doc["accounts"].as_array_mut().context("未初始化")?;
    let i = accounts
        .iter()
        .position(|a| a["id"] == id)
        .context("账号不存在")?;
    accounts.remove(i);
    for plan in doc["schedule"]["plans"]
        .as_array_mut()
        .into_iter()
        .flatten()
    {
        if let Some(ids) = plan["accountIds"].as_array_mut() {
            if ids.iter().any(|v| v == id) {
                ids.retain(|v| v != id);
                if ids.is_empty() {
                    plan["enabled"] = json!(false);
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn saved(dir: &Path) -> Result<(Vec<Account>, Value)> {
    let doc = Store::open(dir, false)?.read();
    let accounts = items(&doc, "accounts")
        .iter()
        .enumerate()
        .filter(|(_, a)| a["enabled"] == true)
        .map(|(i, a)| Account::resolve(&doc, a, i + 1))
        .collect::<Result<Vec<_>>>()?;
    Ok((accounts, doc["notify"].clone()))
}

pub(crate) fn import(dir: &Path, source: &Path) -> Result<usize> {
    let _guard =
        config::lock(&dir.join(super::host::LOCK), false).context("导入前请先停止本机控制台")?;
    let store = Store::open(dir, false)?;
    let src = config::load(source)?;
    ensure!(src["accounts"].is_array(), "备份中没有 accounts 数组");
    let key_text = Zeroizing::new(match env::var("CHECKIN_IMPORT_KEY") {
        Ok(s) => s,
        Err(_) => fs::read_to_string(source.with_file_name("master.key"))
            .context("需要备份的 master.key 或 CHECKIN_IMPORT_KEY")?,
    });
    let old_key = cipher(&key_text)?;
    let decode = |v: &Value| -> Result<String> {
        Ok(std::str::from_utf8(&decrypt(&old_key, v.as_str().context("缺少密文")?)?)?.to_owned())
    };
    store.update(|doc|{
        let mut count=0;
        for a in items(&src,"accounts"){
            let mut data=json!({"phone":a["phone"],"label":a["label"],"password":decode(&a["passwordEnc"])?,
                "enabled":false,"config":a["config"]});
            if a["sklandTokenEnc"].is_string(){data["sklandToken"]=json!(decode(&a["sklandTokenEnc"])?);}
            if a["battleLog"].is_object(){data["config"]["battleLog"]=a["battleLog"].clone();}
            put(doc,&data,None)?;
            count+=1;
        }
        Ok(count)
    })
}

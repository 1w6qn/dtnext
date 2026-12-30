use super::{digest, text};
use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use dtnext_data::resources::sha256;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
};

mod normalize;
mod replay;
mod roster;

const JOURNAL_LIMIT: u64 = 16 * 1024 * 1024;

// 2.8.01 BattleLogger.LogManual* 与 ReplayController._TryExecuteOperation 互证。
const DEPLOY: i64 = 0;
const WITHDRAW: i64 = 1;
const SKILL: i64 = 2;

fn journal_kind(op: Option<i64>) -> Option<&'static str> {
    match op? {
        DEPLOY => Some("deploy"),
        WITHDRAW => Some("withdraw"),
        SKILL => Some("skill"),
        _ => None,
    }
}

fn files(path: &Path, paths: &mut Vec<PathBuf>) -> Result<()> {
    if path.is_file() {
        paths.push(path.to_owned());
        return Ok(());
    }
    for item in fs::read_dir(path)? {
        let item = item?;
        let kind = item.file_type()?;
        let child = item.path();
        if kind.is_dir() {
            files(&child, paths)?;
        } else if kind.is_file()
            && child
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("json"))
        {
            paths.push(child);
        }
    }
    Ok(())
}

fn journal_body(encoded: &str) -> Result<Vec<u8>> {
    ensure!(encoded.len() <= 32 * 1024 * 1024, "录像超过限制");
    let bytes = STANDARD.decode(encoded).context("录像编码无效")?;
    let mut zip = zip::ZipArchive::new(Cursor::new(&bytes)).context("录像容器无效")?;
    let end = bytes
        .len()
        .checked_sub(22 + zip.comment().len())
        .context("录像目录截断")?;
    // ZIP 的名字索引会合并重名条目，原始目录也必须只含一份日志。
    ensure!(
        zip.offset() == 0
            && zip.len() == 1
            && bytes[end..].starts_with(b"PK\x05\x06")
            && bytes[end + 8..end + 12] == [1, 0, 1, 0],
        "录像目录或条目数异常"
    );
    let entry = zip
        .by_name("default_entry")
        .context("缺少可读的 default_entry")?;
    let size = entry.size();
    ensure!(
        entry.is_file() && !entry.encrypted() && size <= JOURNAL_LIMIT,
        "不是可读的明文录像条目"
    );
    let mut body = Vec::new();
    entry
        .take(JOURNAL_LIMIT + 1)
        .read_to_end(&mut body)
        .context("录像条目损坏")?;
    ensure!(body.len() as u64 == size, "录像长度不符");
    Ok(body)
}

fn journal(body: &[u8]) -> Result<Value> {
    let mut value: Value = serde_json::from_slice(body).context("录像 JSON 无效")?;
    let j = value.get_mut("journal").map(Value::take).unwrap_or(value);
    ensure!(
        j["metadata"].is_object() && j["squad"].is_array() && j["logs"].is_array(),
        "缺少录像元数据、阵容或操作列表"
    );
    Ok(j)
}

fn identifier(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| {
        !s.is_empty()
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.#-".contains(&c))
    })
}

fn char_id(v: &Value) -> Option<&str> {
    identifier(v).filter(|s| s.starts_with("char_"))
}

fn member(unit: &Value, operators: &BTreeSet<&str>) -> Value {
    let skin = unit["skinId"]
        .as_str()
        .and_then(|s| s.split(['#', '@']).next())
        .filter(|id| id.starts_with("char_") && operators.contains(id));
    let (id, binding) = if let Some(template) = char_id(&unit["tmplId"]) {
        (Some(template), "template")
    } else if let Some(id) = char_id(&unit["charId"]) {
        (Some(id), "explicit")
    } else if let Some(id) = skin {
        (Some(id), "skin_and_log")
    } else {
        (None, "unresolved")
    };
    json!({"char_id":id,"binding":binding,
        "level":unit["level"].as_i64(),"phase":unit["phase"].as_i64(),
        "potential_rank":unit["potentialRank"].as_i64(),"favor_battle_phase":unit["favorBattlePhase"].as_i64(),
        "skill_id":identifier(&unit["skillId"]).filter(|s|s.starts_with("sk")),
        "skill_index":unit["skillIndex"].as_i64(),"skill_level":unit["skillLvl"].as_i64(),
        "module":identifier(&unit["uniequipId"]).filter(|s|s.starts_with("uniequip_")),
        "module_level":unit["uniequipLevel"].as_i64(),"assist":unit["isAssistChar"].as_bool()})
}

struct Candidate {
    stage: Option<String>,
    seed: Option<i32>,
    metadata: Value,
    recorded_squad: Value,
    squad: Vec<Value>,
    operations: Vec<Value>,
    deployments: BTreeMap<String, u64>,
    runes: Option<usize>,
    references: Vec<Value>,
}

impl Candidate {
    fn extract(mut j: Value) -> Self {
        let logs = j["logs"].as_array().unwrap();
        let operators = logs
            .iter()
            .filter_map(|o| char_id(&o["signiture"]["charId"]))
            .collect();
        let squad = j["squad"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|unit| !unit.is_null())
            .map(|unit| member(unit, &operators))
            .collect();
        let mut deployments = BTreeMap::<String, u64>::new();
        let mut signatures = BTreeMap::new();
        let operations = logs
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let id = char_id(&row["signiture"]["charId"]);
                let op = row["op"].as_i64();
                if op == Some(DEPLOY)
                    && let Some(id) = id
                {
                    *deployments.entry(id.to_owned()).or_default() += 1;
                }
                let sig = id.zip(row["signiture"]["uniqueId"].as_i64()).map(|key| {
                    let slot = signatures.len();
                    *signatures.entry(key).or_insert(slot)
                });
                json!({"index":index,"op":op,"kind":journal_kind(op),"char_id":id,"signature":sig,
                "timestamp":row["timestamp"].as_number(),"direction":row["direction"].as_i64(),
                "row":row["pos"]["row"].as_i64(),"col":row["pos"]["col"].as_i64(),
                "has_extra_info":!row["extraInfo"].is_null() && row["extraInfo"] != ""})
            })
            .collect();
        Self {
            stage: identifier(&j["metadata"]["stageId"]).map(str::to_owned),
            seed: j["randomSeed"].as_i64().and_then(|n| i32::try_from(n).ok()),
            metadata: j["metadata"].take(),
            recorded_squad: j["squad"].take(),
            squad,
            operations,
            deployments,
            runes: j["runeList"].as_array().map(Vec::len),
            references: vec![],
        }
    }

    fn link(&mut self, number: usize, battle: Option<usize>, doc: &Value, hash: &str) {
        let e = &doc["evidence"];
        let r = &e["recording"];
        let version = &e["release"];
        let stage = identifier(&e["stageId"]);
        let stage_match = stage.is_some() && stage == self.stage.as_deref();
        let hash_match = e["replayHash"] == hash && r["hash"] == hash;
        let squad_match = self.recorded_squad == r["squad"];
        let metadata_match = self.metadata == r["metadata"];
        let seed_match = e["seed"]
            .as_i64()
            .or_else(|| r["randomSeed"].as_i64())
            .zip(self.seed)
            .map(|(a, b)| a == i64::from(b));
        let deployment_match = e["deployments"].as_object().map(|counts| {
            counts.len() == self.deployments.len()
                && self
                    .deployments
                    .iter()
                    .all(|(id, n)| counts.get(id).and_then(Value::as_u64) == Some(*n))
        });
        let kills_match = e["kills"]
            .as_u64()
            .zip(self.metadata["killedEnemiesCnt"].as_u64())
            .map(|(a, b)| a == b);
        let slot = match e["slot"].as_str() {
            Some(s @ ("created" | "replaced" | "replayed" | "preserved")) => s,
            _ => "unknown",
        };
        let same_battle = matches!(slot, "created" | "replaced")
            && e["replay"] == false
            && battle.is_some()
            && matches!((e["startSeq"].as_u64(),e["finishSeq"].as_u64(),e["saveReplaySeq"].as_u64()),
                (Some(a),Some(b),Some(c)) if a < b && b < c)
            && stage_match
            && hash_match
            && squad_match
            && metadata_match
            && seed_match != Some(false)
            && kills_match != Some(false);
        let link = if same_battle {
            "saved_this_battle"
        } else if slot == "replayed" && e["replay"] == true && stage_match && hash_match {
            "replayed"
        } else if slot == "preserved" {
            "previous_slot"
        } else {
            "unconfirmed"
        };
        let package = digest(&e["package"]).then_some(&e["package"]);
        let release = digest(&version["releaseId"]).then_some(&version["releaseId"]);
        let version = json!({"client":identifier(&version["clientVersion"]),"resources":identifier(&version["resVersion"]),
            "release":release,"package":package});
        let version_match = self.metadata["clientVersion"]
            .as_str()
            .zip(self.metadata["resVersion"].as_str())
            .map(|(client, res)| version["client"] == client && version["resources"] == res);
        self.references.push(json!({"archive":number,"battle":battle,"slot":slot,"link":link,"stage":stage,
            "stage_match":stage_match,"archive_version":version,"journal_version_match":version_match,
            "journal_seed_match":seed_match,"replay_hash_match":hash_match,"recorded_squad_match":squad_match,
            "metadata_match":metadata_match,"deployment_counts_match":deployment_match,
            "kills_match":kills_match,
            "plan":plan_alignment(&doc["plan"], &self.operations)}));
    }

    fn report(mut self, hash: String, catalog: Option<&crate::Catalog>) -> Value {
        let mut gaps = Vec::new();
        let same: Vec<_> = self
            .references
            .iter()
            .filter(|r| r["link"] == "saved_this_battle" && r["journal_version_match"] != false)
            .collect();
        let origin = same
            .first()
            .map(|row| row["archive_version"].clone())
            .filter(|v| {
                v.as_object().is_some_and(|o| o.values().all(text))
                    && same.iter().all(|r| r["archive_version"] == *v)
            });
        if origin.is_none() {
            gaps.push("缺少可关联原局且版本一致的保存回执，重用时的版本不能替代原局版本");
        }
        for row in &mut self.references {
            let version = &row["archive_version"];
            let comparable = version.as_object().is_some_and(|o| o.values().all(text));
            row["same_version_as_saved"] =
                json!(origin.as_ref().filter(|_| comparable).map(|v| version == v));
        }
        let bound = self.squad.iter().filter(|u| text(&u["char_id"])).count();
        if self.squad.is_empty() || bound != self.squad.len() {
            gaps.push("阵容中存在未绑定干员");
        }
        if self.squad.iter().any(|u| {
            [
                "level",
                "phase",
                "potential_rank",
                "favor_battle_phase",
                "skill_index",
                "skill_level",
                "module_level",
            ]
            .iter()
            .any(|key| !u[*key].is_i64())
                || u["skill_index"].as_i64().is_some_and(|n| n >= 0) && !text(&u["skill_id"])
                || u["module_level"].as_i64().is_some_and(|n| n > 0) && !text(&u["module"])
        }) {
            gaps.push("干员练度、技能或模组参数不完整");
        }
        if self.seed.is_none() || self.stage.is_none() {
            gaps.push("缺少关卡或可用战斗种子");
        }
        if self.runes != Some(0) {
            gaps.push("无法从候选确定完整关卡附加条件");
        }
        let linked_ops = self
            .operations
            .iter()
            .filter(|op| {
                text(&op["char_id"])
                    && self
                        .squad
                        .iter()
                        .any(|unit| unit["char_id"] == op["char_id"])
            })
            .count();
        if self.operations.is_empty() || linked_ops != self.operations.len() {
            gaps.push("部分操作无法关联阵容或缺少操作日志");
        }
        if self.operations.iter().any(|o| {
            o["kind"].is_null()
                || !o["row"].is_i64()
                || !o["col"].is_i64()
                || o["op"] == 0 && !o["direction"].is_i64()
        }) {
            gaps.push("操作中有未知类型或缺失参数");
        }
        if self.operations.iter().any(|o| o["has_extra_info"] == true) {
            gaps.push("操作含额外信息，候选未导出该字段");
        }
        let monotonic = self.operations.iter().all(|o| o["timestamp"].is_number())
            && self
                .operations
                .windows(2)
                .all(|p| p[0]["timestamp"].as_f64() <= p[1]["timestamp"].as_f64());
        if !monotonic {
            gaps.push("日志时标缺失或倒退");
        }
        let mut report = json!({"journal_hash":hash,"stage":self.stage,"battle_seed":self.seed,"saved_version":origin,
            "squad":self.squad,"bound_members":bound,"operations":self.operations,"bound_operations":linked_ops,
            "monotonic_timestamps":monotonic,"rune_count":self.runes,
            "references":self.references,"gaps":gaps});
        if let Some(c) = catalog {
            report["simulation"] = normalize::candidate(c, &self, origin.as_ref());
        }
        report
    }
}

fn plan_alignment(plan: &Value, operations: &[Value]) -> Value {
    let Some(actions) = plan["actions"].as_array() else {
        return Value::Null;
    };
    let deploys: Vec<_> = actions
        .iter()
        .filter(|a| matches!(a["type"].as_str(), Some("Deploy" | "部署")))
        .collect();
    let recorded: Vec<_> = operations.iter().filter(|op| op["op"] == 0).collect();
    let mut matching = 0;
    let mut heights = BTreeSet::new();
    for (action, op) in deploys.iter().zip(&recorded) {
        let direction = match action["direction"]
            .as_str()
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("up" | "上") => 0,
            Some("right" | "右") => 1,
            Some("down" | "下") => 2,
            Some("left" | "左") => 3,
            _ => continue,
        };
        if action["location"][0].is_i64()
            && action["location"][0] == op["col"]
            && op["direction"] == direction
        {
            matching += 1;
            if let (Some(y), Some(row)) = (action["location"][1].as_u64(), op["row"].as_u64())
                && let Some(height) = y.checked_add(row).and_then(|n| n.checked_add(1))
            {
                heights.insert(height);
            }
        }
    }
    json!({"deployments":deploys.len(),"recorded_deployments":recorded.len(),
        "planned_skills":actions.iter().filter(|a|matches!(a["type"].as_str(),Some("Skill"|"技能"))).count(),
        "planned_withdrawals":actions.iter().filter(|a|matches!(a["type"].as_str(),Some("Retreat"|"撤退"))).count(),
        "same_column_and_direction":matching,"implied_heights":heights})
}

pub fn archives(path: &Path) -> Result<Value> {
    inspect(path, None)
}

pub fn normalized_archives(c: &crate::Catalog, path: &Path) -> Result<Value> {
    inspect(path, Some(c))
}

fn inspect(path: &Path, catalog: Option<&crate::Catalog>) -> Result<Value> {
    let mut paths = Vec::new();
    files(path, &mut paths)?;
    paths.sort();
    let mut candidates = BTreeMap::<String, Candidate>::new();
    let mut containers = BTreeMap::<String, String>::new();
    let mut battles = BTreeMap::<String, usize>::new();
    let mut errors = Vec::new();
    for (i, path) in paths.iter().enumerate() {
        let result = (|| -> Result<()> {
            let bytes = crate::read_file(path, 64 * 1024 * 1024)
                .map_err(|_| anyhow::anyhow!("文件不可读或过大"))?;
            let doc: Value =
                serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
                    .context("归档 JSON 无效")?;
            let encoded = doc["battleReplay"].as_str().context("缺少录像文本")?;
            ensure!(doc["evidence"].is_object(), "缺少作战归档证据");
            let container = sha256(encoded.as_bytes());
            let hash = if let Some(hash) = containers.get(&container) {
                hash.clone()
            } else {
                let body = journal_body(encoded)?;
                let hash = sha256(&body);
                if let std::collections::btree_map::Entry::Vacant(slot) =
                    candidates.entry(hash.clone())
                {
                    slot.insert(Candidate::extract(journal(&body)?));
                }
                containers.insert(container.clone(), hash.clone());
                hash
            };
            let battle = doc["evidence"]["battleId"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|id| {
                    let number = battles.len() + 1;
                    *battles.entry(id.to_owned()).or_insert(number)
                });
            candidates
                .get_mut(&hash)
                .unwrap()
                .link(i + 1, battle, &doc, &container);
            Ok(())
        })();
        if let Err(error) = result {
            errors.push(json!({"archive":i+1,"reason":error.to_string()}));
        }
    }
    let decoded = paths.len() - errors.len();
    let candidates: Vec<_> = candidates
        .into_iter()
        .map(|(hash, c)| c.report(hash, catalog))
        .collect();
    let mut links = BTreeMap::<&str, usize>::new();
    for candidate in &candidates {
        for reference in candidate["references"].as_array().unwrap() {
            *links
                .entry(reference["link"].as_str().unwrap())
                .or_default() += 1;
        }
    }
    Ok(
        json!({"format":"dtnext-archives-v1","status":"insufficient","files":paths.len(),"decoded":decoded,
        "distinct_battles":battles.len(),"unique_replays":candidates.len(),"reused_copies":decoded-candidates.len(),
        "errors":errors,"links":links,"candidates":candidates,
            "operation_codes":{"client":"2.8.01","source":"BattleLogger.LogManual* / ReplayController._TryExecuteOperation",
                "deploy":DEPLOY,"withdraw":WITHDRAW,"skill":SKILL},
        "scope":[
            "按录像 default_entry 原文摘要去重，序号只在本次审阅中有效。保存、代理重播与沿用旧槽分别列出。",
            "skin_and_log 表示皮肤前缀与操作中的干员 ID 相符。作业只核对部署顺序中的列与方向，推算行高未经独立地图验证。",
            "匹配项为 null 时缺少独立字段。recorded_squad_match 只核对归档所附的阵容副本。"
        ],
        "gaps":[
            "操作码按 2.8.01 客户端的日志写入与录像执行路径解释。时间戳为原始秒数，操作生效帧和忽略时段需同局记录确认。",
            "缺少逐帧事件、单位状态和随机结果。候选未通过同局逐帧验证，不可直接充当客户端参考。"
        ]}),
    )
}

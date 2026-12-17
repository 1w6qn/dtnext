//! Typed read-only projections returned by save inspection and display-catalog commands.
//! UI edit drafts and selection/filter state stay outside this model.
use serde::Deserialize;
use serde_json::Value;
#[derive(Default, Deserialize)]
pub(super) struct DisplayCatalog {
    #[serde(default, rename = "contentHash")]
    pub(super) content_hash: Option<String>,
    pub(super) items: std::collections::BTreeMap<String, String>,
    #[serde(default, rename = "itemIcons")]
    pub(super) item_icons: std::collections::BTreeMap<String, String>,
    pub(super) operators: std::collections::BTreeMap<String, String>,
    #[serde(default, rename = "itemTypes")]
    pub(super) item_types: std::collections::BTreeMap<String, String>,
    #[serde(default, rename = "operatorDetails")]
    pub(super) operator_details: std::collections::BTreeMap<String, OperatorDetails>,
    #[serde(default, rename = "journeyRules")]
    pub(super) journey_rules: Value,
    #[serde(default, rename = "stageNames")]
    pub(super) stage_names: std::collections::BTreeMap<String, String>,
    #[serde(default, rename = "skillNames")]
    pub(super) skill_names: std::collections::BTreeMap<String, String>,
    #[serde(default, rename = "moduleNames")]
    pub(super) module_names: std::collections::BTreeMap<String, String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Overview {
    pub(super) uid: Option<String>,
    pub(super) found: bool,
    pub(super) source: String,
    #[serde(default)]
    unavailable_partitions: std::collections::BTreeMap<String, String>,
    #[serde(skip)]
    pub(super) read_at: Option<chrono::DateTime<chrono::Local>>,
    pub(super) name: Option<String>,
    pub(super) level: Option<i64>,
    pub(super) exp: Option<i64>,
    pub(super) gold: Option<i64>,
    pub(super) orundum: Option<i64>,
    pub(super) ap: Option<i64>,
    pub(super) max_ap: Option<i64>,
    pub(super) social_point: Option<i64>,
    pub(super) recruit_license: Option<i64>,
    pub(super) stage: Option<String>,
    pub(super) operator_count: Option<usize>,
    #[serde(default)]
    pub(super) operators: Vec<Operator>,
    pub(super) items: Option<Vec<Item>>,
    pub(super) squads: Option<Vec<Squad>>,
    #[serde(default)]
    pub(super) squad_defaults: bool,
    pub(super) draw_history: Option<Vec<DrawBatch>>,
    pub(super) replays: Option<Vec<SavedReplay>>,
    pub(super) shop_status: Option<Value>,
    pub(super) rogue: Option<super::rogue::Run>,
    pub(super) building: Option<Value>,
    pub(super) stronghold: Option<Value>,
    pub(super) journey: Option<Value>,
    pub(super) progress: Option<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Operator {
    pub(super) id: String,
    pub(super) level: Option<i64>,
    pub(super) phase: Option<i64>,
    pub(super) instance_id: Option<u64>,
    pub(super) current_tmpl: Option<String>,
    pub(super) exp: Option<i64>,
    pub(super) potential: Option<i64>,
    pub(super) favor_point: Option<f64>,
    pub(super) skill_level: Option<i64>,
    pub(super) gain_time: Option<i64>,
    pub(super) skin: Option<String>,
    pub(super) current_equip: Option<String>,
    pub(super) default_skill_index: Option<i64>,
    pub(super) equip_level: Option<i64>,
    pub(super) equip_locked: Option<bool>,
    #[serde(default)]
    pub(super) skills: Vec<OwnedSkill>,
}

impl Operator {
    pub(super) fn active_id(&self) -> &str {
        self.current_tmpl.as_deref().filter(|id| !id.is_empty()).unwrap_or(&self.id)
    }

    pub(super) fn presentation<'a>(&'a self, catalog: &'a DisplayCatalog) -> (&'a str, Option<&'a OperatorDetails>) {
        let id = self.active_id();
        let details = catalog.operator_details.get(id);
        if id != self.id
            && details.and_then(|detail| detail.base_id.as_deref()) != Some(self.id.as_str())
        {
            return (id, None);
        }
        (catalog.operators.get(id).map_or(id, String::as_str), details)
    }

    pub(super) fn portrait_id(&self, catalog: &DisplayCatalog) -> Option<&str> {
        let id = self.active_id();
        (id == self.id || self.presentation(catalog).1.is_some()).then_some(id)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct OwnedSkill {
    pub(super) id: String,
    pub(super) unlock: Option<bool>,
    pub(super) specialize_level: Option<i64>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SavedReplay {
    pub(super) stage_id: String,
    #[serde(default)]
    pub(super) record_id: String,
    #[serde(default)]
    pub(super) current: bool,
    #[serde(default)]
    pub(super) status: String,
    pub(super) started_at: Option<i64>,
    #[serde(default)]
    pub(super) origin: Value,
}

impl SavedReplay {
    pub(super) fn title<'a>(&'a self, catalog: &'a DisplayCatalog, release: Option<&str>) -> &'a str {
        // 仅用录制时的发布解释关卡名称，避免拿另一包的同名关卡标注旧录像。
        if release.is_some_and(|id| self.origin["release"]["releaseId"].as_str() == Some(id))
            && self.origin["customContentHash"].is_null()
        {
            if let Some(title) = catalog.stage_names.get(&self.stage_id) {
                return title;
            }
        }
        &self.stage_id
    }
}

#[derive(Deserialize)]
pub(super) struct Item {
    pub(super) id: String,
    pub(super) count: i64,
}

#[derive(Deserialize)]
pub(super) struct Squad {
    pub(super) id: String,
    pub(super) name: Option<String>,
    pub(super) members: Vec<Option<String>>,
    #[serde(rename = "memberInstances")]
    pub(super) member_instances: Option<Vec<Option<u64>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DrawBatch {
    pub(super) ts: i64,
    pub(super) pool_id: String,
    pub(super) pool_name: String,
    pub(super) chars: Vec<DrawOperator>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DrawOperator {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) stars: Option<i64>,
    pub(super) is_new: bool,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct OperatorDetails {
    pub(super) base_id: Option<String>,
    pub(super) profession: Option<String>,
    pub(super) branch: Option<String>,
    pub(super) branch_name: Option<String>,
    pub(super) stars: Option<i64>,
}

impl Overview {
    pub(super) fn snapshot_issue(&self, keys: &[&str]) -> Option<&'static str> {
        keys.iter().find_map(|key| self.unavailable_partitions.get(*key))
            .map(|reason| match reason.as_str() {
                "tooLarge" => "这部分数据超过快照的 8 MiB 读取上限。可启动本机服务后刷新存档。",
                _ => "这部分快照读取失败。请检查存档文件或换用完整备份。",
            })
    }

    pub(super) fn from_report(result: &Value) -> anyhow::Result<Self> {
        let mut overview = Self::deserialize(result)?;
        overview.read_at = Some(chrono::Local::now());
        Ok(overview)
    }

    pub(super) fn receipt(&self) -> &'static str {
        if self.source == "template" {
            "满配开局预览已生成，尚未写入存档"
        } else if self.found {
            "存档已读取"
        } else {
            "新存档 · 尚未开始"
        }
    }
}

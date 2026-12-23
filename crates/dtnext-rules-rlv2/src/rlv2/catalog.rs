use dtnext_rules_core::prelude::*;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Debug, Deserialize)]
#[serde(transparent)]
pub struct Overrides(BTreeMap<String, Value>);
impl Overrides {
    pub fn for_theme(&self, theme: &str) -> Option<&Value> {
        self.0.get(theme)
    }
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomInputs {
    enabled: bool,
    pub maps: Overrides,
    pub pools: Overrides,
}
#[derive(Debug)]
pub struct Catalog {
    pub custom_enabled: bool,
    inputs: CustomInputs,
    presets: BTreeMap<String, Vec<String>>,
}
impl Catalog {
    pub fn parse(bytes: &[u8]) -> RuleResult<Self> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct File {
            schema_version: u32,
            custom: CustomInputs,
            #[serde(default)]
            preset_items: BTreeMap<String, Vec<String>>,
        }
        let File {
            schema_version,
            custom,
            preset_items,
        } = serde_json::from_slice(bytes)
            .map_err(|e| RuleError::internal(format!("rlv2.json: {e}")))?;
        RuleError::internal_if(schema_version != 1, "未知的集成战略配置版本")?;
        for (name, group) in [("maps", &custom.maps), ("pools", &custom.pools)] {
            for (key, value) in &group.0 {
                super::runtime::Theme::parse(key)?;
                RuleError::internal_if(
                    !value.is_object(),
                    &format!("custom.{name}.{key} 必须为对象"),
                )?;
            }
        }
        Ok(Self {
            custom_enabled: custom.enabled,
            inputs: custom,
            presets: preset_items,
        })
    }
    pub fn custom_inputs(&self) -> &CustomInputs {
        &self.inputs
    }
    pub(super) fn initial_items(&self, id: &str) -> Option<&[String]> {
        self.presets.get(id).map(Vec::as_slice)
    }
    pub fn inspect(&self) -> Value {
        json!({"schemaVersion":1,"customEnabled":self.custom_enabled,"presetCount":self.presets.len(),"maps":self.inputs.maps.0.keys().collect::<Vec<_>>(),"pools":self.inputs.pools.0.keys().collect::<Vec<_>>()})
    }
}

use super::Compiler;
use anyhow::{ensure, Context, Result};
use dtnext_data::schema::spec::{class_key, column_slot, source_scalar};
use dtnext_data::schema::{ClassSpecs, FieldSpec};
use std::collections::HashMap;

/// 2.8.01 的 FlatLookupConverter 按序列化字段分配槽。公开的运行期字段不一定写入 FBO。
pub(super) fn align_v080(classes: &mut ClassSpecs) -> Result<()> {
    for (class, fields) in classes {
        match class.as_str() {
            "clz_Torappu_GameDataConsts" => {
                insert(fields, 260, "FriendNameCardShowMedalGroupCountLimit", "int")?;
                insert(fields, 262, "MedalRemakeRedPointTs", "long")?;
            }
            "clz_Torappu_NameCardV2Consts" => insert(fields, 12, "ModuleMedalId", "string")?,
            "clz_Torappu_EnemyDatabase_AttributesData" => {
                insert(
                    fields,
                    70,
                    "IsolateImmune",
                    "clz_Torappu_Undefinable_1_System_Boolean_",
                )?;
            }
            "clz_Torappu_AttributesData" | "clz_Torappu_AttributesDeltaData" => {
                fields.retain(|f| {
                    !matches!(
                        f.name.as_str(),
                        "EpDamageResistance"
                            | "EpResistance"
                            | "DamageHitratePhysical"
                            | "DamageHitrateMagical"
                            | "MaxEp"
                            | "EpRecoveryPerSec"
                    )
                });
                number_slots(fields);
                insert(fields, 62, "IsolateImmune", "bool")?;
            }
            "clz_Torappu_BuffData" => {
                if fields.iter().any(|f| f.slot == 58 && f.name == "LifeTime") {
                    for f in fields.iter_mut().filter(|f| f.slot >= 58) {
                        f.slot += 2;
                    }
                }
                insert(fields, 58, "RemainingTimeKey", "string")?;
            }
            "clz_Torappu_LevelData_WaveData_FragmentData_ActionData" => {
                fields.retain(|f| {
                    !matches!(
                        f.name.as_str(),
                        "UseExtraRoute" | "IsValid" | "NotCountInTotal" | "ExtraMeta" | "ActionId"
                    )
                });
                number_slots(fields);
            }
            _ => {}
        }
    }
    Ok(())
}

fn number_slots(fields: &mut [FieldSpec]) {
    fields.sort_by_key(|f| f.slot);
    for (i, field) in fields.iter_mut().enumerate() {
        field.slot = column_slot(i);
    }
}

fn insert(fields: &mut Vec<FieldSpec>, slot: usize, name: &str, ty: &str) -> Result<()> {
    if let Some(old) = fields.iter().find(|f| f.slot == slot || f.name == name) {
        ensure!(
            old.slot == slot && old.name == name && old.ty == ty,
            "conflicting slot for {name}: {old:?}"
        );
    } else {
        fields.push(FieldSpec {
            name: name.into(),
            ty: ty.into(),
            slot,
        });
        fields.sort_by_key(|f| f.slot);
    }
    Ok(())
}

impl Compiler<'_, '_> {
    /// 仅校正已有字段的标量声明，保留 FBO 的顺序和泛型实例名。派生类的同名字段优先。
    pub(super) fn refine_integers(&mut self, classes: &mut ClassSpecs) -> Result<()> {
        let mut types = HashMap::new();
        for (name, &index) in &self.types {
            let class = class_key(name);
            if classes.contains_key(&class) {
                ensure!(
                    !self.collisions.contains(name) && types.insert(class, index).is_none(),
                    "ambiguous resource class {name}"
                );
            }
        }
        for (class, fields) in classes {
            // AsNumpy 是旧导出器为同一向量生成的访问器。
            fields.retain(|f| !(f.ty == "unknown" && f.name.ends_with("AsNumpy")));
            if class.starts_with("dict__int__") || class.starts_with("kvp__int__") {
                set_integer(fields, "Key");
            } else if class.starts_with("clz_Torappu_KeyFrames_2_KeyFrame_") {
                set_integer(fields, "Level");
            } else if class == "clz_Torappu_Undefinable_1_System_Int32_" {
                set_integer(fields, "MValue");
            }
            let Some(&index) = types.get(class) else {
                continue;
            };
            let mut pending: Vec<_> = fields
                .iter_mut()
                .filter(|f| matches!(f.ty.as_str(), "enum" | "int" | "ubyte"))
                .collect();
            let mut def = &self.md.types()[index];
            while !pending.is_empty() {
                for field in self.md.fields_of(def) {
                    let name = self.md.field_name(field);
                    let name = name.strip_prefix("m_").unwrap_or(name);
                    let Some(i) = pending
                        .iter()
                        .position(|f| f.name.trim_end_matches('_').eq_ignore_ascii_case(name))
                    else {
                        continue;
                    };
                    let target = pending.swap_remove(i);
                    let ty = self.type_ref(field.type_index)?;
                    if source_scalar(&ty.0) == Some("int") {
                        target.ty = "int".into();
                    } else if self
                        .types
                        .get(&ty.0)
                        .is_some_and(|&i| self.md.types()[i].is_enum())
                    {
                        target.ty = self
                            .convert(&ty, false, 0)
                            .with_context(|| format!("{class}.{}", target.name))?;
                    }
                }
                if pending.is_empty() || def.parent_type_index < 0 {
                    break;
                }
                let parent = self.type_ref(def.parent_type_index)?;
                let Some(&index) = self.types.get(&parent.0) else {
                    break;
                };
                def = &self.md.types()[index];
            }
        }
        Ok(())
    }
}

fn set_integer(fields: &mut [FieldSpec], name: &str) {
    if let Some(field) = fields.iter_mut().find(|f| f.name == name && f.ty == "enum") {
        field.ty = "int".into();
    }
}

use crate::{
    Catalog, Entry, Stage,
    stage::{Assignment, enemy},
};
use dtnext_data::Record;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

use super::{DREAM, FOUNTAIN, SNOW, Spawns, TREE};

const DREAM_ENV: &str = "env_056_act56side_dreamkeeper_manager_iter2";
const POOL_ENV: &str = "env_040_act48side";

#[derive(PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Source {
    Deployment {
        environment: &'static str,
        places: Vec<(usize, u32)>,
    },
    Snow {
        device: &'static str,
        visible: usize,
    },
    Periodic {
        environment: &'static str,
        pools: usize,
    },
    DropShell {
        parent: String,
    },
    Lasso {
        parent: String,
        pools: usize,
    },
}

#[derive(Default, PartialEq)]
pub(in crate::distill) struct Sources(pub(super) BTreeMap<String, Source>);

fn text<'a>(row: Record<'a>, key: &str) -> Option<&'a str> {
    let mut fields = row
        .records("Blackboard")
        .filter(|p| p.str("Key").is_some_and(|s| s.eq_ignore_ascii_case(key)));
    let value = fields.next()?.nonempty_str("ValueStr")?;
    fields.next().is_none().then_some(value)
}

fn devices(s: &Stage, id: &str, skills: &[&str]) -> usize {
    let mut cells = BTreeSet::new();
    for p in s
        .rules
        .predefined_devices
        .iter()
        .filter(|p| !p.hidden && p.id == id)
    {
        if !p.skill.as_deref().is_some_and(|v| skills.contains(&v)) || !cells.insert(p.position) {
            return 0;
        }
    }
    cells.len()
}

impl Sources {
    pub(in crate::distill) fn load(
        c: &Catalog,
        e: &Entry,
        s: &Stage,
        scheduled: &Spawns,
    ) -> Option<Self> {
        let (row, _, _) = c.root(e).ok()?;
        // 只接受已选难度的原生全图规则和已展开的额外条件。可选词条不在此列。
        let environment = |key: &str| {
            let native = row
                .records("Runes")
                .filter(|r| {
                    r.str("Key") == Some("env_system_new")
                        && r.i64("DifficultyMask")
                            .is_some_and(|mask| mask & e.difficulty != 0)
                        && r.i64("ProfessionMask") == Some(1023)
                        && r.i64("BuildableMask") == Some(3)
                        && text(*r, "key") == Some(key)
                })
                .count();
            let extra = s
                .identity
                .context
                .conditions
                .iter()
                .flat_map(|c| &c.runes)
                .filter(|r| {
                    r.key == "env_system_new"
                        && r.blackboard
                            .iter()
                            .filter(|p| p.key.eq_ignore_ascii_case("key"))
                            .map(|p| p.value_str.as_deref())
                            .eq([Some(key)])
                })
                .count();
            native + extra == 1
        };
        let mut bindings = BTreeMap::new();
        if environment(DREAM_ENV) {
            let places = s
                .waves
                .iter()
                .enumerate()
                .flat_map(|(wave, w)| {
                    w.cues.iter().filter_map(move |cue| {
                        matches!(cue.assignment, Assignment::Place { .. })
                            .then_some((wave, cue.tick))
                    })
                })
                .collect();
            bindings.insert(
                DREAM.to_owned(),
                Source::Deployment {
                    environment: DREAM_ENV,
                    places,
                },
            );
        }
        let trees = devices(s, TREE, &["sktok_smtree"]);
        if trees > 0 {
            bindings.insert(
                SNOW.to_owned(),
                Source::Snow {
                    device: TREE,
                    visible: trees,
                },
            );
        }
        let pools = devices(s, "trap_279_pirene", &["sktok_pirene_1", "sktok_pirene_2"]);
        if pools > 0 && environment(POOL_ENV) {
            bindings.insert(
                FOUNTAIN.to_owned(),
                Source::Periodic {
                    environment: POOL_ENV,
                    pools,
                },
            );
        }
        for parent in &s.enemies {
            if !scheduled.contains_key(&parent.id) {
                continue;
            }
            let (name, child) = match parent.prefab.as_deref() {
                Some("enemy_10245_dcttur") => ("DropShell", "enemy_10246_dcttus"),
                Some("enemy_10245_dcttur_2") => ("DropShell", "enemy_10246_dcttus_2"),
                Some("enemy_10160_mnlaur") if pools > 0 => ("Lasso", "enemy_10161_mnserv"),
                Some("enemy_10160_mnlaur_2") if pools > 0 => ("Lasso", "enemy_10161_mnserv_2"),
                _ => continue,
            };
            let Some(skill) = enemy::skill(&c.pkg, row, &parent.id, name) else {
                continue;
            };
            if text(skill, "enemy_key") != Some(child) {
                continue;
            }
            let parent = parent.id.clone();
            let source = if name == "DropShell" {
                Source::DropShell { parent }
            } else {
                Source::Lasso { parent, pools }
            };
            if bindings.insert(child.to_owned(), source).is_some() {
                return None;
            }
        }
        Some(Self(bindings))
    }
}

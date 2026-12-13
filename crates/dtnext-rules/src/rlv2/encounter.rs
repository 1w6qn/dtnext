use super::*;

fn scene_stem(scene_id: &str) -> &str {
    scene_id
        .strip_prefix("scene_")
        .unwrap_or(scene_id)
        .strip_suffix("_enter")
        .unwrap_or(scene_id.strip_prefix("scene_").unwrap_or(scene_id))
}

pub(super) fn followup_choices(detail: &Record<'_>, choice_id: &str) -> Vec<String> {
    let Some(choices) = detail.list("Choices") else {
        return Vec::new();
    };
    for index in 0..choices.len() {
        let Some(entry) = choices.table(index) else {
            continue;
        };
        if entry.str("Key") != Some(choice_id) {
            continue;
        }
        let Some(next_scene) = entry
            .table("Value")
            .and_then(|value| value.str("NextSceneId"))
        else {
            return Vec::new();
        };
        return scene_choices(detail, next_scene);
    }
    Vec::new()
}

pub(super) fn scene_choices(detail: &Record<'_>, scene_id: &str) -> Vec<String> {
    if let Some(options) = super::jiyuan_copper::divine_scene_options(scene_id) {
        return options;
    }
    if let Some(options) = super::phantom_endings::choices(scene_id) {
        return options;
    }
    if let Some(options) = super::sarkaz_story::scene_options(scene_id) {
        return options;
    }
    if let Some(options) = super::caerula_story::scene_options(scene_id) {
        return options;
    }
    if let Some(options) = super::caerula_events::scene_options(scene_id) {
        return options;
    }
    if let Some(options) = super::sami_exchange::scene_options(scene_id)
        .or_else(|| super::sami_story::scene_options(detail, scene_id))
    {
        return options;
    }
    if let Some((stem, choices)) = super::blackstream_story::scene_options(scene_id) {
        return choices.iter().map(|id| format!("choice_ro6_{stem}_{id}")).collect();
    }
    if let Some(selector) = scene_id.strip_prefix("scene_ro6_portal") {
        if let Some((family, branch)) = selector.rsplit_once('_') {
            let stem = format!("choice_ro6_portal{family}");
            return match branch {
                "enter" => [1, 2, 3, 5, 6].into_iter().map(|n| format!("{stem}_{n}")).collect(),
                "1" => vec![format!("{stem}_4")],
                _ => vec!["choice_leave".into()],
            };
        }
    }

    if let Some(options) = super::jiyuan_mechanics::scene_options(scene_id) {
        return options;
    }
    if let Some(options) = super::portal::sky_scene_options(scene_id) {
        return options;
    }
    let (stem, suffixes): (&str, &[u8]) = match scene_id {
        "scene_ro5_double5_enter" => ("ro5_double5", &[1, 2, 3]),
        "scene_ro5_double5_2" => ("ro5_double5", &[4, 7, 8]),
        "scene_ro5_double5_3" => ("ro5_double5", &[4, 7, 8]),
        "scene_ro5_double5_4" => ("ro5_double5", &[5, 6, 7, 8]),
        "scene_ro5_double5b_enter" => ("ro5_double5b", &[1, 2, 3]),
        "scene_ro5_double5b_2" => ("ro5_double5b", &[4, 5]),
        "scene_ro5_double5b_3" => ("ro5_double5b", &[4, 6]),
        "scene_ro6_sala1_enter" => ("ro6_sala1", &[1, 2]),
        "scene_ro6_sala2_enter" => ("ro6_sala2", &[1, 2]),
        "scene_ro6_sala1_1" => ("ro6_sala1", &[3]),
        "scene_ro6_sala2_1" => ("ro6_sala2", &[3]),
        "scene_ro6_sala1_2" | "scene_ro6_sala2_2" => return vec!["choice_leave".into()],
        "scene_ro6_normal2_enter" => ("ro6_normal2", &[1, 2, 6]),
        "scene_ro6_normal5_enter" => ("ro6_normal5", &[1, 2, 3, 4, 5]),
        "scene_ro6_task1_enter" => ("ro6_task1", &[1, 2]),
        "scene_ro6_task2_enter" => ("ro6_task2", &[1, 2]),
        "scene_ro6_task1_1" => ("ro6_task1", &[3, 4]),
        "scene_ro6_task2_1" => ("ro6_task2", &[3, 4]),
        "scene_ro6_surprise_enter" => ("ro6_surprise", &[1]),
        "scene_ro6_surprise_1" => ("ro6_surprise", &[5]),
        "scene_ro6_surprise_2" => ("ro6_surprise", &[2]),
        "scene_ro6_surprise_3" => ("ro6_surprise", &[3]),
        "scene_ro6_surprise_4" => ("ro6_surprise", &[4]),
        "scene_ro6_surprise_5" => ("ro6_surprise", &[6]),
        "scene_ro6_surprise_6" => ("ro6_surprise", &[7]),
        "scene_ro6_surprise_7" => ("ro6_surprise", &[8]),
        "scene_ro6_surprise_8" => return vec!["choice_leave".into()],
        "scene_ro6_surprise_9" => ("ro6_surprise", &[9]),
        "scene_ro6_surprise_10" => ("ro6_surprise", &[10]),
        "scene_ro6_surprise_11" => ("ro6_surprise", &[11]),
        "scene_ro6_sacrifice1_enter" => ("ro6_sacrifice1", &[1, 5, 11]),
        "scene_ro6_sacrifice2_enter" => ("ro6_sacrifice2", &[1, 5, 11]),
        "scene_ro6_sacrifice1_1" => ("ro6_sacrifice1", &[6, 10]),
        "scene_ro6_sacrifice2_1" => ("ro6_sacrifice2", &[6, 10]),
        "scene_ro6_scout_enter" => ("ro6_scout", &[1, 2, 3]),
        "scene_ro6_scout_1" | "scene_ro6_scout_2" => return vec!["choice_leave".into()],
        "scene_ro6_scout_3" => ("ro6_scout", &[4]),
        "scene_ro6_final1_enter" => ("ro6_final1", &[1, 2, 8]),
        "scene_ro6_final1_1" => ("ro6_final1", &[1, 10]),
        "scene_ro6_final1_4" => ("ro6_final1", &[3]),
        "scene_ro6_final1_6" => ("ro6_final1", &[3]),
        "scene_ro6_final1_3" => ("ro6_final1", &[3]),
        "scene_ro6_evacuate_enter" => ("ro6_evacuate", &[1, 2]),
        "scene_ro6_evacuate2_enter" => ("ro6_evacuate2", &[1, 2]),
        "scene_ro6_evacuate3_enter" => ("ro6_evacuate3", &[1, 2]),
        "scene_ro6_evacuate_1" => ("ro6_evacuate", &[4]),
        "scene_ro6_evacuate2_1" => ("ro6_evacuate2", &[4]),
        "scene_ro6_evacuate3_1" => ("ro6_evacuate3", &[4]),
        _ => ("", &[]),
    };
    if !suffixes.is_empty() {
        return suffixes
            .iter()
            .map(|suffix| format!("choice_{stem}_{suffix}"))
            .collect();
    }
    if scene_id.ends_with("_enter") {
        return Vec::new();
    }
    let stem = scene_stem(scene_id);
    let choices = detail_choices(detail);
    let mut candidate = stem;
    loop {
        let prefix = format!("choice_{candidate}_");
        let family: Vec<&ChoiceRow> = choices
            .iter()
            .filter(|choice| choice.id.starts_with(&prefix) && choice.ty != 1)
            .collect();
        if !family.is_empty() {
            let branch = stem
                .rsplit_once('_')
                .and_then(|(_, suffix)| suffix.parse::<usize>().ok());
            if let Some(branch) = branch {
                let mapped_suffix = branch.saturating_add(10);
                let mapped: Vec<&ChoiceRow> = family
                    .iter()
                    .copied()
                    .filter(|choice| {
                        choice
                            .id
                            .rsplit('_')
                            .next()
                            .and_then(|suffix| suffix.parse::<usize>().ok())
                            == Some(mapped_suffix)
                    })
                    .collect();
                if let Some(first) = mapped.first() {
                    let next_scene = first.next_scene.as_str();
                    let last = family
                        .iter()
                        .copied()
                        .filter(|choice| {
                            choice.next_scene == next_scene
                                && choice
                                    .id
                                    .rsplit('_')
                                    .next()
                                    .and_then(|value| value.parse::<usize>().ok())
                                    .is_some()
                        })
                        .max_by_key(|choice| {
                            choice
                                .id
                                .rsplit('_')
                                .next()
                                .and_then(|value| value.parse::<usize>().ok())
                                .unwrap_or(0)
                        });
                    let mut result = vec![first.id.clone()];
                    if let Some(last) = last {
                        if last.id != first.id {
                            result.push(last.id.clone());
                        }
                    }
                    return result;
                }

                let terminal: Vec<&ChoiceRow> = family
                    .iter()
                    .copied()
                    .filter(|choice| choice.next_scene.is_empty())
                    .collect();
                if !terminal.is_empty() {
                    let index = branch.saturating_sub(1).min(terminal.len() - 1);
                    return vec![terminal[index].id.clone()];
                }
            }
            return Vec::new();
        }
        let Some((parent, _)) = candidate.rsplit_once('_') else {
            return Vec::new();
        };
        candidate = parent;
    }
}

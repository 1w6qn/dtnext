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
                                && choice.id.rsplit('_').next().and_then(|value| value.parse::<usize>().ok()).is_some()
                        })
                        .max_by_key(|choice| {
                            choice.id.rsplit('_').next().and_then(|value| value.parse::<usize>().ok()).unwrap_or(0)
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

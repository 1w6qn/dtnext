use super::{array_mut, contains, number, Context};
use serde_json::json;

pub(in crate::game_modes::sandbox_v2) fn add(ctx: &mut Context<'_>, id: &str, increment: i64, threshold: i64) {
    let previous = number(&ctx.save["collect"]["pending"]["achievement"][id][0]);
    record(ctx, id, previous.saturating_add(increment), threshold);
}

pub(in crate::game_modes::sandbox_v2) fn record(
    ctx: &mut Context<'_>,
    id: &str,
    progress: i64,
    threshold: i64,
) {
    let collect = &mut ctx.save["collect"];
    if !ctx.data["achievementData"][id].is_object()
        || contains(&collect["complete"]["achievement"], id)
    {
        return;
    }
    let saved = &collect["pending"]["achievement"][id];
    let progress = progress.max(number(&saved[0]));
    let threshold = saved[1]
        .as_i64()
        .filter(|threshold| *threshold > 0)
        .unwrap_or(threshold);
    if progress >= threshold {
        array_mut(&mut collect["complete"]["achievement"]).push(json!(id));
        if let Some(pending) = collect["pending"]["achievement"].as_object_mut() {
            pending.remove(id);
        }
    } else if progress > 0 {
        collect["pending"]["achievement"][id] = json!([progress, threshold]);
    }
}

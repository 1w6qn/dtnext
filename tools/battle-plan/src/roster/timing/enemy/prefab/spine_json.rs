use super::events::{Clip, Clips};
use serde::{Deserialize, de::IgnoredAny};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct Skeleton<'a> {
    skeleton: Header,
    #[serde(borrow)]
    events: BTreeMap<&'a str, IgnoredAny>,
    #[serde(borrow)]
    animations: BTreeMap<&'a str, Value>,
}

#[derive(Deserialize)]
struct Header {
    spine: String,
}

// Spine 的片长取所有时间轨的末帧。出手点只取事件轨，保留重复事件供调用方判歧义。
fn track(
    value: &Value,
    depth: usize,
    clip: &mut Clip,
    events: Option<&BTreeMap<&str, IgnoredAny>>,
) -> Option<()> {
    if depth > 0 {
        for child in value.as_object()?.values() {
            track(child, depth - 1, clip, events)?;
        }
        return Some(());
    }
    let mut previous = 0.;
    for frame in value.as_array()? {
        let frame = frame.as_object()?;
        let time = match frame.get("time") {
            Some(number) => number.as_f64()? as f32,
            None => 0.,
        };
        if !time.is_finite() || time < previous {
            return None;
        }
        previous = time;
        clip.duration = clip.duration.max(time);
        if let Some(defined) = events {
            let name = frame.get("name")?.as_str()?;
            defined.get(name)?;
            match name {
                "OnAttack" => clip.attack.push(time),
                "OnStart" => clip.start.push(time),
                _ => {}
            }
        }
    }
    Some(())
}

pub(super) fn decode(data: &[u8]) -> Option<Clips<'_>> {
    let file: Skeleton<'_> = serde_json::from_slice(data).ok()?;
    if file.skeleton.spine != "3.8.99" || file.animations.is_empty() {
        return None;
    }
    let mut clips = Clips::new();
    for (name, animation) in file.animations {
        if name.is_empty() {
            return None;
        }
        let mut clip = Clip::default();
        for (kind, group) in animation.as_object()? {
            let depth = match kind.as_str() {
                "slots" | "bones" | "paths" => 2,
                "ik" | "transform" => 1,
                "deform" => 3,
                "drawOrder" | "events" => 0,
                _ => return None,
            };
            track(
                group,
                depth,
                &mut clip,
                (kind == "events").then_some(&file.events),
            )?;
        }
        clips.insert(name, clip);
    }
    Some(clips)
}

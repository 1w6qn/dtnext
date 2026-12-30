use super::{Fields, Scene, common, event_mode, events::Clips, one};
use std::collections::BTreeMap;

pub(super) struct Segments<'a> {
    normal: [&'a str; 2],
    downward: Option<[&'a str; 2]>,
    pub(super) max_scale: f32,
}

impl<'a> Segments<'a> {
    pub(super) fn read(file: &'a [u8], scene: &Scene<'_>, action: &Fields<'_>) -> Option<Self> {
        let object = action.reference("m_GameObject")?;
        let mode = scene.parent(scene.parent(object)?)?;
        let controllers = Scene::parse(file, &["_oneshotAnim"])?;
        Self::in_mode(&controllers, scene, action, mode, false)
    }

    pub(super) fn in_mode(
        controllers: &Scene<'a>,
        scene: &Scene<'_>,
        action: &Fields<'_>,
        mode: i64,
        reload: bool,
    ) -> Option<Self> {
        if !event_mode(action, i32::from(reload))
            || ["_animKey", "_downAnimKey", "_upAnimKey"]
                .iter()
                .any(|key| action.text(key) != Some(""))
        {
            return None;
        }
        // 控制器必须与所选子动作挂在同一物体，不能借用同名动作。
        let object = action.reference("m_GameObject")?;
        let controller = one(controllers.components.values().filter(|c| {
            c.reference("m_GameObject") == Some(object) && c.field("_oneshotAnim").is_some()
        }))?;
        if !controller.enabled()
            || controller.field("_onlyPlayBeginAnimWhenFirstAttack") != Some(&[1])
            || controller.field("_loopAnim").is_some()
            || controller.text("_endAnim") != Some("")
            || controller.number("_minAnimScale") != Some(-1.)
        {
            return None;
        }
        let normal = [
            controller.text("_beginAnim")?,
            controller.text("_oneshotAnim")?,
        ];
        let downward = match controller.field("_overrideDownAnimation")? {
            [0] => None,
            [1] if controller.text("endAnim") == Some("") => Some([
                controller.text("beginAnim")?,
                controller.text("oneshotAnim")?,
            ]),
            _ => return None,
        };
        for key in normal.into_iter().chain(downward.into_iter().flatten()) {
            if key.is_empty()
                || scene.components.values().any(|m| {
                    m.reference("m_GameObject") == Some(mode)
                        && m.values("fromAnimKey").contains(&key.as_bytes())
                })
            {
                return None;
            }
        }
        Some(Self {
            normal,
            downward,
            max_scale: controller
                .number("_maxAnimScale")
                .filter(|&v| v == -1. || v > 0.)?,
        })
    }

    pub(super) fn bind<'b>(
        &self,
        names: &BTreeMap<&str, &'b str>,
        views: &[Clips<'_>],
    ) -> Option<(f32, Vec<&'b str>)> {
        let duration = |clips: &Clips<'_>, begin: &str| {
            let clip = clips.get(begin)?;
            (clip.attack.is_empty() && clip.start.is_empty() && clip.duration > 0.)
                .then_some(clip.duration)
        };
        let intro = *names.get(self.normal[0])?;
        let first = common(views, |clips| duration(clips, intro))?;
        let mut keys = vec![*names.get(self.normal[1])?];
        if let Some([begin, attack]) = self.downward {
            let begin = *names.get(begin)?;
            let attack = *names.get(attack)?;
            for view in views.iter().filter(|v| v.contains_key(attack)) {
                if duration(view, begin)? != first {
                    return None;
                }
            }
            // 主动作和所有实际存在的方向动作还要通过同一 OnAttack 时标检查。
            keys.push(attack);
        }
        Some((first, keys))
    }
}

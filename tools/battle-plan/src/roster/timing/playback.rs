use super::{
    Clips,
    standard::{Fields, Scene},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Reset {
    HalfFrame,
    Epsilon,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Playback {
    pub duration: f32,
    pub max_scale: Option<f32>,
    pub reset: Reset,
}

impl Playback {
    pub(crate) fn valid(self, event: Option<f32>) -> bool {
        self.duration.is_finite()
            && self.duration > 0.
            && event.is_some_and(|at| (0. ..=self.duration).contains(&at))
            && self.max_scale.is_none_or(|v| v.is_finite() && v > 0.)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PlaybackRule {
    max_scale: Option<f32>,
    reset: Reset,
}

impl PlaybackRule {
    pub(super) fn read(action: &Fields<'_>) -> Option<Self> {
        Self::with_max(action, action.number("_maxAnimScale")?)
    }

    pub(super) fn with_max(action: &Fields<'_>, max: f32) -> Option<Self> {
        let reset = match action.field("_resetCdStrategy")? {
            [1, 0, 0, 0] => Reset::HalfFrame,
            [3, 0, 0, 0] => Reset::Epsilon,
            _ => return None,
        };
        (max != 0.).then_some(Self {
            max_scale: (max > 0.).then_some(max),
            reset,
        })
    }

    // 组合攻击由已校对的动作键绑定。不同子动作的缩放规则不一致时不推定其一。
    pub(super) fn combined(file: &[u8]) -> Option<Self> {
        let scene = Scene::linked(file, &["_animKey"])?;
        let mut attacks = scene.components.values().filter(|a| {
            a.field("_waitForAttackEvent") == Some(&[1])
                && a.field("_timeMode") == Some(&[0; 4])
                && a.text("_animKey").is_some_and(|k| !k.is_empty())
        });
        let first = Self::read(attacks.next()?)?;
        attacks
            .all(|a| Self::read(a) == Some(first))
            .then_some(first)
    }
    pub(super) fn bind(self, views: &[Clips<'_>], keys: &[&str]) -> Option<Playback> {
        let first = views.first()?.get(*keys.first()?)?.duration;
        if first <= 0. || !first.is_finite() {
            return None;
        }
        for key in keys {
            let mut clips = views.iter().filter_map(|c| c.get(*key)).peekable();
            clips.peek()?;
            if !clips.all(|c| c.duration == first) {
                return None;
            }
        }
        Some(Playback {
            duration: first,
            max_scale: self.max_scale,
            reset: self.reset,
        })
    }
}

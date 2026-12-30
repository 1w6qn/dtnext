use super::{
    frames::{Flag, Triggered},
    health,
};
use crate::{
    roster::{
        FPS,
        timing::{Playback, Reset},
    },
    stage::STEP_SECONDS,
};

pub(super) fn release(
    event: f32,
    playback: Option<Playback>,
    base: f32,
    speed: f32,
    cooldown: &mut u32,
    flags: &mut Triggered,
) -> u32 {
    let Some(action) = playback else {
        flags.add(Flag::UnboundPlayback);
        return (event * FPS as f32 * 100. / speed).round() as u32;
    };
    let interval = health::attack_time(base, speed);
    let mut scale = (interval / action.duration).max(0.1);
    if let Some(cap) = action.max_scale
        && scale > cap
    {
        scale = cap;
        flags.add(Flag::ScaleLimit);
    }
    flags.add(Flag::Playback);
    if action.reset == Reset::Epsilon {
        flags.add(Flag::PreciseCooldown);
        *cooldown = (((f64::from(interval) - 1e-5) / STEP_SECONDS).ceil() as u32).max(1);
    }
    // Unit 在本帧 OnLateTick 首次推进动作，OnAttack 由跨过事件点触发。
    let delta = STEP_SECONDS as f32 * scale.recip();
    ((f64::from(event) / f64::from(delta)).ceil() as u32).saturating_sub(1)
}

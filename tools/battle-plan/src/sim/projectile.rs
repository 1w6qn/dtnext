use super::*;
use crate::roster::timing::Arc;

pub(super) fn stamp_arc(arc: Option<Arc>, push: &mut impl FnMut(u64)) {
    if let Some(spec) = arc {
        push(
            u64::from(spec.raise_height.to_bits()) << 32
                | u64::from(spec.no_raise_height_threshold.to_bits()),
        );
    }
}

#[derive(Clone, Copy, Serialize)]
struct Parabola {
    origin: [f32; 2],
    height: f32,
    elevation: f32,
    duration: u32,
    elapsed: u32,
}

impl Parabola {
    fn new(spec: Arc, origin: Point, target: Point, speed: f32) -> Self {
        let d = f64::from(origin.distance2(target)).sqrt();
        let height = if d <= f64::from(spec.no_raise_height_threshold) {
            0.
        } else {
            spec.raise_height
        };
        // 资源仅限定速度和抛高。试算用 y=4hu(1-u) 的弧长估计飞行历时，尚无原生命中帧。
        let rise = 4. * f64::from(height);
        let length = if rise == 0. || d == 0. {
            d
        } else {
            0.5 * ((d * d + rise * rise).sqrt() + d * d / rise * (rise / d).asinh())
        };
        let duration = ((length * f64::from(FPS) / f64::from(speed)).ceil() as u32).max(1);
        Self {
            origin: [origin.row, origin.col],
            height,
            elevation: 0.,
            duration,
            elapsed: 0,
        }
    }

    fn advance(&mut self, point: &mut Point, target: Point) -> bool {
        self.elapsed += 1;
        if self.elapsed >= self.duration {
            return true;
        }
        let t = self.elapsed as f32 / self.duration as f32;
        self.elevation = 4. * self.height * t * (1. - t);
        *point = Point {
            row: self.origin[0],
            col: self.origin[1],
        }
        .towards(target, t);
        false
    }
}

#[derive(Clone, Copy)]
pub(super) struct Path {
    position: Point,
    speed: f32,
    curve: Option<Parabola>,
}

impl Path {
    pub(super) fn new(position: Point, speed: f32, arc: Option<(Arc, Point)>) -> Self {
        Self {
            position,
            speed,
            curve: arc.map(|(p, end)| Parabola::new(p, position, end, speed)),
        }
    }

    pub(super) fn jump(&mut self, position: Point) {
        self.position = position;
        self.curve = None;
    }

    pub(super) fn position(&self) -> Point {
        self.position
    }

    pub(super) fn invert_arc(&mut self) {
        if let Some(curve) = &mut self.curve {
            curve.height = -curve.height;
        }
    }

    pub(super) fn advance(&mut self, target: Point) -> bool {
        if let Some(curve) = &mut self.curve {
            return curve.advance(&mut self.position, target);
        }
        let step = self.speed / FPS as f32;
        let delta = self.position.distance2(target).sqrt();
        if delta <= step {
            return true;
        }
        self.position = self.position.towards(target, step / delta);
        false
    }

    pub(super) fn stamp(&self, mut push: impl FnMut(u64)) {
        push(u64::from(self.speed.to_bits()));
        push(u64::from(self.position.row.to_bits()) << 32 | u64::from(self.position.col.to_bits()));
        if let Some(p) = self.curve {
            push(u64::from(p.origin[0].to_bits()) << 32 | u64::from(p.origin[1].to_bits()));
            push(u64::from(p.height.to_bits()) << 32 | u64::from(p.elevation.to_bits()));
            push(u64::from(p.duration) << 32 | u64::from(p.elapsed));
        }
    }

    pub(super) fn describe(&self, mut row: serde_json::Value) -> serde_json::Value {
        row["position"] = serde_json::json!([self.position.row, self.position.col]);
        row["speed"] = self.speed.into();
        row["arc"] = serde_json::json!(self.curve);
        row
    }
}

use super::{ActionTiming, Spawn, SpawnClock};

#[derive(Clone, Copy)]
enum Item {
    Spawn(usize),
    Control(usize),
    Notice,
}

#[derive(Clone, Copy)]
struct Event {
    offset: f32,
    item: Item,
}

// 2.8.01 Scheduler 的比较器只比较 timeOffset。等时元素也会交换，
// 即使只需要出怪顺序，移除提示或改用稳定排序也会改变结果。
fn order(events: &mut [Event]) {
    let mut pending = vec![(0, events.len())];
    while let Some((lo, hi)) = pending.pop() {
        if hi <= lo + 1 {
            continue;
        }
        let pivot = events[lo + (hi - lo - 1) / 2].offset;
        let (mut left, mut right) = (lo, hi);
        while left < right {
            while events[left].offset < pivot {
                left += 1;
            }
            while events[right - 1].offset > pivot {
                right -= 1;
            }
            if left < right {
                right -= 1;
                events.swap(left, right);
                left += 1;
            }
        }
        if hi > left + 1 {
            pending.push((left, hi));
        }
        if right > lo + 1 {
            pending.push((lo, right));
        }
    }
}

pub(super) fn wait(seconds: f32) -> u32 {
    ((seconds / crate::stage::STEP_SECONDS as f32).round_ties_even() as u32).max(1)
}

pub(super) fn fragment(
    actions: &mut [ActionTiming],
    spawns: &mut [Spawn],
    pre: f32,
    now: &mut u32,
    clock: SpawnClock,
) {
    let mut queue = Vec::with_capacity(actions.len() + spawns.len());
    let mut first = 0;
    for (i, a) in actions.iter().enumerate() {
        let mut offset = pre + a.delay_seconds;
        if a.kind == 0 {
            offset = (offset - a.birth_delay).max(0.);
            for j in 0..a.count {
                queue.push(Event {
                    offset: offset + j as f32 * a.interval_seconds,
                    item: Item::Spawn(first + j),
                });
            }
            first += a.count;
        }
        if a.kind == 1 || a.kind == 0 && a.auto_preview_route {
            let cursor = if a.kind == 1 { offset } else { offset - 3. };
            for time in [cursor, cursor + 0.3] {
                queue.push(Event {
                    offset: time,
                    item: Item::Notice,
                });
            }
        }
        match a.kind {
            0 if a.auto_display_enemy_info => queue.push(Event {
                offset,
                item: Item::Notice,
            }),
            0 | 1 => {}
            _ => queue.push(Event {
                offset,
                item: Item::Control(i),
            }),
        }
    }
    order(&mut queue);
    let origin = now
        .saturating_add_signed((pre / crate::stage::STEP_SECONDS as f32).round_ties_even() as i32);
    let mut last = 0.;
    for event in queue {
        if event.offset > last {
            *now = now.saturating_add(wait(event.offset - last));
        }
        last = event.offset;
        match event.item {
            Item::Spawn(i) => {
                let spawn = &mut spawns[i];
                spawn.reservation_tick = *now;
                if clock == SpawnClock::Queue {
                    spawn.tick = *now;
                    spawn.fragment = origin;
                }
            }
            Item::Control(i) => {
                let a = &mut actions[i];
                if a.script_key.is_some() {
                    a.trigger_tick = Some(if clock.uses_events() {
                        *now
                    } else if clock.countdown() {
                        a.countdown_start + a.countdown_delay
                    } else {
                        a.start + a.delay
                    });
                }
            }
            Item::Notice => {}
        }
        *now = now.saturating_add(1);
    }
    *now = now.saturating_add(1);
}

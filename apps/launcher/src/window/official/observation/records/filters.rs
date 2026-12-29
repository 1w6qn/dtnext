use super::*;
use dtnext_ops::official_observation::{Direction, Protocol, State};

const PROTOCOLS: [(&str, Option<Protocol>); 4] = [
    ("全部协议", None),
    ("HTTP", Some(Protocol::Http)),
    ("TCP", Some(Protocol::Tcp)),
    ("SDK", Some(Protocol::Sdk)),
];
const SOURCES: [(&str, Option<Source>); 3] = [
    ("全部来源", None),
    ("实时官服", Some(Source::LiveOfficial)),
    ("选定日志", Some(Source::Imported)),
];
const STATES: [(&str, &[State]); 4] = [
    ("全部状态", &[]),
    ("等待响应", &[State::Pending]),
    ("完成 / 应用帧", &[State::Complete, State::Observed]),
    (
        "错误 / 超时 / 停止",
        &[State::Error, State::Timeout, State::Stopped],
    ),
];
const DIRECTIONS: [(&str, Option<Direction>); 3] = [
    ("全部方向", None),
    ("仅 TCP 发送", Some(Direction::Send)),
    ("仅 TCP 接收", Some(Direction::Receive)),
];

#[derive(Default)]
pub(super) struct Filters {
    protocol: usize,
    source: usize,
    state: usize,
    direction: usize,
    pub(super) oldest_first: bool,
}

impl Filters {
    pub(super) fn matches(&self, record: &SafeRecord) -> bool {
        let states = STATES[self.state].1;
        PROTOCOLS[self.protocol]
            .1
            .is_none_or(|protocol| record.protocol == protocol)
            && SOURCES[self.source]
                .1
                .is_none_or(|source| record.source == source)
            && (states.is_empty() || states.contains(&record.state))
            && DIRECTIONS[self.direction].1.is_none_or(|direction| {
                record
                    .tcp
                    .as_ref()
                    .is_some_and(|tcp| tcp.direction == direction)
            })
    }

    pub(super) fn buttons(&self, p: Palette, cx: &Context<Desktop>) -> Div {
        let button = |id: &'static str, title: &'static str, change: fn(&mut Filters)| {
            click(id, secondary("", tr(title), p), cx, move |app, _, _| {
                let records = &mut app.observation.records;
                change(&mut records.filters);
                records.offset = 0;
            })
        };
        let order = if self.oldest_first {
            "时间升序"
        } else {
            "时间降序"
        };
        row()
            .flex_wrap()
            .gap(px(8.))
            .child(button("obs-proto", PROTOCOLS[self.protocol].0, |f| {
                f.protocol = (f.protocol + 1) % PROTOCOLS.len()
            }))
            .child(button("obs-source", SOURCES[self.source].0, |f| {
                f.source = (f.source + 1) % SOURCES.len()
            }))
            .child(button("obs-state", STATES[self.state].0, |f| {
                f.state = (f.state + 1) % STATES.len()
            }))
            .child(button("obs-direction", DIRECTIONS[self.direction].0, |f| {
                f.direction = (f.direction + 1) % DIRECTIONS.len()
            }))
            .child(button("obs-order", order, |f| {
                f.oldest_first = !f.oldest_first
            }))
    }
}

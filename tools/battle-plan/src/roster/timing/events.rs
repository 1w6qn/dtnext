use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Clip {
    pub duration: f32,
    pub start: Vec<f32>,
    pub attack: Vec<f32>,
}

pub(super) type Clips<'a> = BTreeMap<&'a str, Clip>;

// 只读 3.8.99 事件表。其他轨道只检查记录边界、计时和长度。
pub(super) fn decode(data: &[u8], offset: usize) -> Option<Clips<'_>> {
    let (names, _) = header(data.get(..offset)?)?;
    table(&names, data.get(offset..)?)
}

fn header(data: &[u8]) -> Option<(Vec<&str>, &[u8])> {
    let mut header = Reader(data);
    header.skip_string()?;
    if header.string()? != "3.8.99" {
        return None;
    }
    header.take(16)?;
    if header.byte()? != 0 {
        header.take(4)?;
        header.skip_string()?;
        header.skip_string()?;
    }
    let names = (0..header.count()?)
        .map(|_| header.string())
        .collect::<Option<Vec<_>>>()?;
    Some((names, header.0))
}

// 雪猎的 BeastOnAttack 排在 OnAttack 之前。它只定位事件表，不计作干员出手。
// 所有候选须完整解到末尾，且恰有一个。
pub(super) fn discover(data: &[u8]) -> Option<Clips<'_>> {
    let (names, rest) = header(data)?;
    let attack = names
        .iter()
        .position(|name| *name == "OnAttack")
        .or_else(|| names.iter().position(|name| *name == "OnStart"))?
        + 1;
    let beast = names
        .iter()
        .position(|name| *name == "BeastOnAttack")
        .map(|i| i + 1);
    let first = |index: usize| (index as u8 & 127) | if index > 127 { 128 } else { 0 };
    let mut candidates = rest.windows(2).enumerate().filter_map(|(i, prefix)| {
        let count = prefix[0] as usize;
        if (prefix[1] != first(attack) && beast.map(first) != Some(prefix[1]))
            || count == 0
            || count > names.len()
            || count > 127
        {
            return None;
        }
        let mut r = Reader(&rest[i + 1..]);
        let index = r.count()?;
        if index != attack && Some(index) != beast {
            return None;
        }
        table(&names, &rest[i..])
    });
    let unique = candidates.next()?;
    candidates.next().is_none().then_some(unique)
}

fn table<'a>(names: &[&'a str], data: &'a [u8]) -> Option<Clips<'a>> {
    let mut r = Reader(data);
    let mut definitions = Vec::new();
    for _ in 0..r.count()? {
        let name = *names.get(r.count()?.checked_sub(1)?)?;
        r.count()?;
        r.take(4)?;
        r.skip_string()?;
        let extended = r.skip_string()?;
        if extended {
            r.take(8)?;
        }
        definitions.push((name, extended));
    }
    let mut clips = Clips::new();
    let count = r.count()?;
    if count == 0 || count > r.0.len() / 10 {
        return None;
    }
    for _ in 0..count {
        let key = r.string()?;
        if key.is_empty() {
            return None;
        }
        let mut clip = Clip {
            duration: r.tracks()?,
            ..Clip::default()
        };
        for _ in 0..r.count()? {
            let time = r.time()?;
            let &(event, extended) = definitions.get(r.count()?)?;
            r.count()?;
            r.take(4)?;
            if r.byte()? != 0 {
                r.skip_string()?;
            }
            if extended {
                r.take(8)?;
            }
            clip.duration = clip.duration.max(time);
            match event {
                "OnAttack" => clip.attack.push(time),
                "OnStart" => clip.start.push(time),
                _ => {}
            }
        }
        if clips.insert(key, clip).is_some() {
            return None;
        }
    }
    r.0.is_empty().then_some(clips)
}

struct Reader<'a>(&'a [u8]);

#[derive(Clone, Copy)]
enum Payload {
    Reference,
    Bytes(usize),
    Deform,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(n)?;
        self.0 = tail;
        Some(head)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }

    fn count(&mut self) -> Option<usize> {
        let mut value = 0_u32;
        for shift in (0..32).step_by(7) {
            let byte = self.byte()?;
            if shift == 28 && byte > 15 {
                return None;
            }
            value |= u32::from(byte & 127) << shift;
            if byte < 128 {
                return Some(value as usize);
            }
        }
        None
    }

    fn skip_string(&mut self) -> Option<bool> {
        let len = self.count()?;
        self.take(len.saturating_sub(1))?;
        Some(len > 0)
    }

    fn string(&mut self) -> Option<&'a str> {
        let len = self.count()?.checked_sub(1)?;
        std::str::from_utf8(self.take(len)?).ok()
    }

    fn time(&mut self) -> Option<f32> {
        let t = f32::from_be_bytes(self.take(4)?.try_into().ok()?);
        (t.is_finite() && t >= 0.).then_some(t)
    }

    fn track(&mut self, payload: Payload) -> Option<f32> {
        let count = self.count()?;
        let mut last = 0.;
        for i in 0..count {
            let time = self.time()?;
            // 部分附件切换轨在循环边界回到零，出手事件轨仍按时间排序。
            if time < last && !matches!(payload, Payload::Reference) {
                return None;
            }
            last = time.max(last);
            match payload {
                Payload::Reference => {
                    self.count()?;
                    continue;
                }
                Payload::Bytes(bytes) => {
                    self.take(bytes)?;
                }
                Payload::Deform => {
                    let count = self.count()?;
                    if count > 0 {
                        self.count()?;
                        self.take(count.checked_mul(4)?)?;
                    }
                }
            }
            if i + 1 < count {
                match self.byte()? {
                    0 | 1 => {}
                    2 => {
                        self.take(16)?;
                    }
                    _ => return None,
                }
            }
        }
        Some(last)
    }

    fn tracks(&mut self) -> Option<f32> {
        use Payload::{Bytes, Deform, Reference};
        let mut end = 0_f32;
        for table in [
            [Reference, Bytes(4), Bytes(8)].as_slice(),
            &[Bytes(4), Bytes(8), Bytes(8), Bytes(8)],
        ] {
            end = end.max(self.groups(table)?);
        }
        for size in [11, 16] {
            for _ in 0..self.count()? {
                self.count()?;
                end = end.max(self.track(Bytes(size))?);
            }
        }
        end = end.max(self.groups(&[Bytes(4), Bytes(4), Bytes(8)])?);
        for _ in 0..self.count()? {
            self.count()?;
            for _ in 0..self.count()? {
                self.count()?;
                for _ in 0..self.count()? {
                    self.count()?;
                    end = end.max(self.track(Deform)?);
                }
            }
        }
        for _ in 0..self.count()? {
            end = end.max(self.time()?);
            for _ in 0..self.count()? {
                self.count()?;
                self.count()?;
            }
        }
        Some(end)
    }

    fn groups(&mut self, kinds: &[Payload]) -> Option<f32> {
        let mut end = 0_f32;
        for _ in 0..self.count()? {
            self.count()?;
            for _ in 0..self.count()? {
                let payload = *kinds.get(self.byte()? as usize)?;
                end = end.max(self.track(payload)?);
            }
        }
        Some(end)
    }
}

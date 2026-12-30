mod circle;

use std::collections::BTreeMap;

// Unity SerializedFile v22 的对象列表按原顺序包含本地引用与类型树序号。
// unityfs::objects 提供相应的只读对象切片，无需按名称猜测能力与动作的关联。

#[derive(Default)]
pub(crate) struct Scene<'a> {
    pub(crate) components: BTreeMap<i64, Fields<'a>>,
    pub(crate) root_radii: BTreeMap<i64, f32>,
    active_components: BTreeMap<i64, &'a [u8]>,
    pub(super) names: BTreeMap<i64, &'a str>,
    parents: BTreeMap<i64, i64>,
    transforms: BTreeMap<i64, i64>,
    externals: Vec<&'a str>,
    texts: BTreeMap<i64, &'a [u8]>,
}

#[derive(Default)]
pub(crate) struct Fields<'a>(BTreeMap<&'a str, Vec<&'a [u8]>>);

impl<'a> Fields<'a> {
    pub(super) fn values(&self, k: &str) -> &[&'a [u8]] {
        self.0.get(k).map_or(&[], Vec::as_slice)
    }
    pub(crate) fn field(&self, k: &str) -> Option<&'a [u8]> {
        match self.values(k) {
            [v] => Some(v),
            _ => None,
        }
    }
    pub(crate) fn text(&self, k: &str) -> Option<&'a str> {
        std::str::from_utf8(self.field(k)?).ok()
    }
    pub(crate) fn reference(&self, k: &str) -> Option<i64> {
        Self::local_id(self.field(k)?)
    }
    pub(super) fn local_id(data: &[u8]) -> Option<i64> {
        if data.len() != 12 || data[..4] != [0; 4] {
            return None;
        }
        Some(i64::from_le_bytes(data[4..].try_into().ok()?))
    }
    pub(crate) fn number(&self, k: &str) -> Option<f32> {
        let val = f32::from_le_bytes(self.field(k)?.try_into().ok()?);
        val.is_finite().then_some(val)
    }
    pub(crate) fn enabled(&self) -> bool {
        self.field("m_Enabled") == Some(&[1])
    }
}

impl<'a> Scene<'a> {
    pub(super) fn isolated_pair(&self, root: i64) -> bool {
        self.active_components
            .get(&root)
            .and_then(|data| word(data))
            == Some(3)
            && !self
                .parents
                .values()
                .any(|id| self.transforms.get(id) == Some(&root))
    }

    pub(crate) fn root_component(&self, root: i64, marker: &str) -> Option<&Fields<'a>> {
        if self.parents.get(&root) != Some(&0) {
            return None;
        }
        let mut refs = Buffer::new(self.active_components.get(&root)?);
        let mut found = None;
        for _ in 0..refs.size()? {
            if refs.size()? != 0 {
                return None;
            }
            let id = i64::from_le_bytes(refs.take(8)?.try_into().ok()?);
            let Some(fields) = self.components.get(&id) else {
                continue;
            };
            if fields.field(marker).is_some() {
                if found.is_some()
                    || !fields.enabled()
                    || fields.reference("m_GameObject") != Some(root)
                {
                    return None;
                }
                found = Some(fields);
            }
        }
        refs.rest.is_empty().then_some(found?)
    }

    pub(crate) fn parent(&self, go: i64) -> Option<i64> {
        self.transforms.get(self.parents.get(&go)?).copied()
    }
    pub(crate) fn name(&self, go: i64) -> Option<&'a str> {
        self.names.get(&go).copied()
    }
    pub(super) fn parse(file: &'a [u8], wanted: &[&str]) -> Option<Self> {
        Self::load(file, wanted, false)
    }

    pub(crate) fn linked(file: &'a [u8], wanted: &[&str]) -> Option<Self> {
        Self::load(file, wanted, true)
    }

    pub(crate) fn external(&self, pointer: &[u8]) -> Option<(&'a str, i64)> {
        let index = (word(pointer)? as usize).checked_sub(1)?;
        let path = self
            .externals
            .get(index)
            .copied()?
            .strip_prefix("archive:/")?;
        let (archive, name) = path.split_once('/')?;
        let id = i64::from_le_bytes(pointer[4..].try_into().ok()?);
        (archive == name && name.starts_with("CAB-") && id != 0).then_some((name, id))
    }

    pub(crate) fn text_asset(&self, id: i64) -> Option<(&'a str, &'a [u8])> {
        let mut data = Buffer::new(self.texts.get(&id).copied()?);
        let name = data.string()?;
        let len = data.size()?;
        Some((name, data.take(len)?))
    }

    pub(crate) fn assets(file: &'a [u8]) -> Option<Vec<(&'a str, i64)>> {
        let objects = dtnext_unityfs::objects(file, 142).ok()?;
        let [asset] = objects.as_slice() else {
            return None;
        };
        let mut data = Buffer::new(*asset);
        data.string()?;
        let preload = data.size()?;
        data.take(preload.checked_mul(12)?)?;
        let mut assets = Vec::new();
        for _ in 0..data.size()? {
            let name = data.string()?;
            data.take(8)?;
            let local = data.size()? == 0;
            let id = i64::from_le_bytes(data.take(8)?.try_into().ok()?);
            if local && id != 0 {
                assets.push((name, id));
            }
        }
        Some(assets)
    }

    fn load(file: &'a [u8], wanted: &[&str], linked: bool) -> Option<Self> {
        let circles = linked && wanted.contains(&"m_Radius");
        let components = wanted.contains(&"m_Component");
        let version = u32::from_be_bytes(file.get(8..12)?.try_into().ok()?);
        if version != 22 || file.get(16) != Some(&0) {
            return None;
        }
        let mut buf = Buffer::new(file);
        buf.take(48)?;
        buf.cstr()?;
        buf.take(4)?;
        if buf.byte()? != 1 {
            return None;
        }
        let mut types = Vec::new();
        for _ in 0..buf.size()? {
            let class = buf.size()?;
            buf.take(if class == 114 { 35 } else { 19 })?;
            let count = buf.size()?;
            let size = buf.size()?;
            let nodes = buf.take(count.checked_mul(32)?)?;
            let strings = buf.take(size)?;
            let mut tree = Vec::new();
            if matches!(class, 1 | 4 | 114) || (circles && class == circle::CLASS) {
                for raw in nodes.chunks_exact(32) {
                    let level = raw[2];
                    if level > 48 {
                        return None;
                    }
                    tree.push(Node {
                        level,
                        array: raw[3] & 1 != 0,
                        string: label(strings, word(&raw[4..])?)? == "string",
                        name: label(strings, word(&raw[8..])?)?,
                        size: word(&raw[12..])? as i32,
                        align: word(&raw[20..])? & 0x4000 != 0,
                    });
                }
                if class == 114 && !tree.iter().any(|n| wanted.contains(&n.name)) {
                    tree.clear();
                }
            }
            types.push((class, tree));
            let deps = buf.size()?;
            buf.take(deps.checked_mul(4)?)?;
        }
        let count = buf.size()?;
        buf.align()?;
        let ids = buf.take(count.checked_mul(24)?)?;
        let mut scene = Self::default();
        let mut classes = BTreeMap::new();
        let mut roots = BTreeMap::new();
        if linked {
            let scripts = buf.size()?;
            buf.take(scripts.checked_mul(12)?)?;
            for _ in 0..buf.size()? {
                buf.cstr()?;
                buf.take(20)?;
                scene.externals.push(buf.cstr()?);
            }
            let objects = dtnext_unityfs::objects(file, 49).ok()?;
            let mut data = objects.into_iter();
            for entry in ids.chunks_exact(24) {
                let class = types.get(word(&entry[20..])? as usize)?.0;
                if circles || class == 49 {
                    let id = i64::from_le_bytes(entry[..8].try_into().ok()?);
                    if circles && classes.insert(id, class).is_some() {
                        return None;
                    }
                    if class == 49 && scene.texts.insert(id, data.next()?).is_some() {
                        return None;
                    }
                }
            }
        }
        for class in [1, 4, 114]
            .into_iter()
            .chain(circles.then_some(circle::CLASS))
        {
            let objects = dtnext_unityfs::objects(file, class as i32).ok()?;
            let mut data = objects.into_iter();
            for entry in ids.chunks_exact(24) {
                let (ty, tree) = types.get(word(&entry[20..])? as usize)?;
                if *ty != class {
                    continue;
                }
                let obj = data.next()?;
                if tree.is_empty() {
                    continue;
                }
                let id = i64::from_le_bytes(entry[..8].try_into().ok()?);
                let mut fields = Fields::default();
                let mut cursor = Buffer::new(obj);
                if cursor.walk(tree, "", &mut fields).is_none() || !cursor.rest.is_empty() {
                    if class == circle::CLASS {
                        continue;
                    }
                    return None;
                }
                match class {
                    1 => {
                        if components
                            && fields.field("m_IsActive") == Some(&[1])
                            && let Some(refs) = fields.field("m_Component")
                        {
                            scene.active_components.insert(id, refs);
                        }
                        if circles && let Some(shape) = circle::Circle::attached(&fields, &classes)
                        {
                            roots.insert(id, shape);
                        }
                        if scene.names.insert(id, fields.text("m_Name")?).is_some() {
                            return None;
                        }
                    }
                    4 => {
                        let go = fields.reference("m_GameObject")?;
                        if let Some(shape) = roots.get(&go)
                            && (shape.transform != id || !circle::unit_root(&fields))
                        {
                            roots.remove(&go);
                        }
                        if scene
                            .parents
                            .insert(go, fields.reference("m_Father")?)
                            .is_some()
                            || scene.transforms.insert(id, go).is_some()
                        {
                            return None;
                        }
                    }
                    circle::CLASS => {
                        if let Some(go) = fields.reference("m_GameObject")
                            && let Some(shape) = roots.get(&go)
                            && shape.collider == id
                            && scene.transforms.get(&shape.transform) == Some(&go)
                            && let Some(radius) = circle::radius(&fields)
                        {
                            scene.root_radii.insert(go, radius);
                        }
                    }
                    _ => {
                        if scene.components.insert(id, fields).is_some() {
                            return None;
                        }
                    }
                }
            }
        }
        Some(scene)
    }
}

// 内置字符串池中的字段和类型偏移。其他名称随类型树存放。
fn label(table: &[u8], index: u32) -> Option<&str> {
    if index < 0x8000_0000 {
        return Buffer::new(table.get(index as usize..)?).cstr();
    }
    Some(match index & 0x7fff_ffff {
        349 => "m_Enabled",
        374 => "m_GameObject",
        427 => "m_Name",
        840 => "string",
        _ => "",
    })
}

fn word(bytes: &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?))
}
struct Node<'a> {
    level: u8,
    array: bool,
    string: bool,
    name: &'a str,
    size: i32,
    align: bool,
}
fn subtree<'a, 'b>(nodes: &mut &'a [Node<'b>]) -> Option<&'a [Node<'b>]> {
    let level = nodes.first()?.level;
    let end = 1 + nodes[1..].iter().take_while(|n| n.level > level).count();
    let (head, tail) = nodes.split_at_checked(end)?;
    *nodes = tail;
    Some(head)
}
struct Buffer<'a> {
    rest: &'a [u8],
    size: usize,
}
impl<'a> Buffer<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            rest: bytes,
            size: bytes.len(),
        }
    }
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (out, tail) = self.rest.split_at_checked(len)?;
        self.rest = tail;
        Some(out)
    }
    fn size(&mut self) -> Option<usize> {
        Some(word(self.take(4)?)? as usize)
    }
    fn byte(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }
    fn align(&mut self) -> Option<()> {
        let pos = self.size - self.rest.len();
        self.take(pos.next_multiple_of(4) - pos)?;
        Some(())
    }
    fn cstr(&mut self) -> Option<&'a str> {
        let len = self.rest.iter().position(|b| *b == 0)?;
        std::str::from_utf8(&self.take(len + 1)?[..len]).ok()
    }
    fn string(&mut self) -> Option<&'a str> {
        let len = self.size()?;
        let value = std::str::from_utf8(self.take(len)?).ok()?;
        self.align()?;
        Some(value)
    }
    fn walk(&mut self, tree: &[Node<'a>], group: &str, out: &mut Fields<'a>) -> Option<()> {
        let (node, mut children) = tree.split_first()?;
        let group = if node.level == 1 { node.name } else { group };
        let before = self.rest;
        let value = if node.string {
            let n = self.size()?;
            let text = self.take(n)?;
            self.align()?;
            text
        } else if node.array {
            let count = self.size()?;
            subtree(&mut children)?;
            let item = subtree(&mut children)?;
            if !children.is_empty() || count > self.rest.len() {
                return None;
            }
            for _ in 0..count {
                self.walk(item, group, out)?;
            }
            &[]
        } else if children.is_empty() {
            self.take(node.size.try_into().ok()?)?
        } else {
            while !children.is_empty() {
                self.walk(subtree(&mut children)?, group, out)?;
            }
            &before[..before.len() - self.rest.len()]
        };
        if node.level == 1
            || (group == "_animations" && matches!(node.name, "animKey" | "animName" | "speed"))
            || (group == "_down" && matches!(node.name, "beginAnim" | "oneshotAnim" | "endAnim"))
            || (group == "_abilityConfigs"
                && matches!(
                    node.name,
                    "_ability"
                        | "_trigger"
                        | "_alwaysUseTrigger"
                        | "_useInputTarget"
                        | "_checkInputTargetInTrigger"
                ))
            || (group == "_buffs"
                && matches!(
                    node.name,
                    "loadFromDB"
                        | "key"
                        | "templateKey"
                        | "lifeTimeType"
                        | "maxStackCnt"
                        | "triggerInterval"
                        | "blackboard"
                        | "abnormalFlags"
                        | "abnormalImmunes"
                        | "abnormalAntis"
                        | "abnormalCombos"
                        | "abnormalComboImmunes"
                        | "attributeType"
                        | "formulaItem"
                        | "loadFromBlackboard"
                        | "fetchBaseValueFromSourceEntity"
                        | "value"
                ))
            || matches!(node.name, "fromAnimKey" | "toAnimKey")
        {
            out.0.entry(node.name).or_default().push(value);
        }
        if node.align {
            self.align()?;
        }
        Some(())
    }
}

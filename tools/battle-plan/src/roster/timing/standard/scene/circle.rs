use super::{BTreeMap, Buffer, Fields};

pub(super) const CLASS: usize = 58;

pub(super) struct Circle {
    pub transform: i64,
    pub collider: i64,
}

impl Circle {
    pub fn attached(go: &Fields<'_>, types: &BTreeMap<i64, usize>) -> Option<Self> {
        if go.field("m_IsActive") != Some(&[1]) {
            return None;
        }
        let mut refs = Buffer::new(go.field("m_Component")?);
        let mut transform = None;
        let mut collider = None;
        // 限于单一圆形根碰撞器。拒绝复合形状及未识别的额外原生组件。
        for _ in 0..refs.size()? {
            if refs.size()? != 0 {
                return None;
            }
            let id = i64::from_le_bytes(refs.take(8)?.try_into().ok()?);
            match *types.get(&id)? {
                4 if transform.is_none() => transform = Some(id),
                CLASS if collider.is_none() => collider = Some(id),
                50 | 114 => {}
                _ => return None,
            }
        }
        refs.rest.is_empty().then_some(Self {
            transform: transform?,
            collider: collider?,
        })
    }
}

fn vector(data: Option<&[u8]>, expected: &[f32]) -> bool {
    data.is_some_and(|raw| {
        let (chunks, tail) = raw.as_chunks::<4>();
        tail.is_empty()
            && chunks
                .iter()
                .copied()
                .map(f32::from_le_bytes)
                .eq(expected.iter().copied())
    })
}

pub(super) fn unit_root(fields: &Fields<'_>) -> bool {
    fields.reference("m_Father") == Some(0)
        && vector(fields.field("m_LocalScale"), &[1., 1., 1.])
        && vector(fields.field("m_LocalRotation"), &[0., 0., 0., 1.])
}

pub(super) fn radius(fields: &Fields<'_>) -> Option<f32> {
    if !fields.enabled()
        || fields.field("m_IsTrigger") != Some(&[1])
        || fields.field("m_UsedByEffector") != Some(&[0])
        || fields.field("m_UsedByComposite") != Some(&[0])
        || !vector(fields.field("m_Offset"), &[0., 0.])
    {
        return None;
    }
    fields.number("m_Radius").filter(|r| *r > 0.)
}

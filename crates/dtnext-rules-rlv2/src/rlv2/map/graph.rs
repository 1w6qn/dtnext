use super::*;

/// Wire coordinates are stable across both drivers. Movement never changes the
/// client's node identifiers, even when an encounter temporarily changes kind.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(in crate::rlv2) struct NodeCoord {
    pub(in crate::rlv2) x: i64,
    pub(in crate::rlv2) y: i64,
}

impl NodeCoord {
    pub(in crate::rlv2) const fn new(x: i64, y: i64) -> Self { Self { x, y } }

    pub(in crate::rlv2) fn parse(pos: &Value) -> Option<Self> {
        Some(Self::new(pos.field_i64("x")?, pos.field_i64("y")?))
    }

    pub(in crate::rlv2) fn index(self) -> Option<i64> {
        (self.x >= 0 && (0..100).contains(&self.y)).then_some(())?;
        self.x.checked_mul(100)?.checked_add(self.y)
    }

    pub(in crate::rlv2) fn position(self) -> Value {
        json!({"x": self.x,"y": self.y})
    }

    pub(in crate::rlv2) fn edge(self, locked: bool) -> Value {
        let mut edge = self.position();
        if locked { edge["key"] = json!(true); }
        edge
    }
}

/// The node/link view is read-only: policy differs (next columns versus
/// path traversal), but both use the same stored edges and wire coordinates.
pub(in crate::rlv2) struct ZoneGraph<'a> {
    nodes: &'a Map<String, Value>,
}

impl<'a> ZoneGraph<'a> {
    pub(in crate::rlv2) fn new(nodes: &'a Map<String, Value>) -> Self { Self { nodes } }

    pub(in crate::rlv2) fn at(&self, coordinate: NodeCoord) -> Option<(&'a String, &'a Value)> {
        self.nodes.iter().find(|(_, n)| NodeCoord::parse(&n["pos"]) == Some(coordinate))
    }

    pub(in crate::rlv2) fn contains_at(&self, coordinate: NodeCoord, mut accept: impl FnMut(&Value)->bool) -> bool {
        self.nodes.values().any(|node| NodeCoord::parse(&node["pos"]) == Some(coordinate) && accept(node))
    }

    pub(in crate::rlv2) fn edge_to(from: &'a Value, destination: NodeCoord) -> Option<&'a Value> {
        from.field_array("next")?.iter().find(|edge| NodeCoord::parse(edge) == Some(destination))
    }

    pub(in crate::rlv2) fn left(&self) -> Option<i64> {
        self.nodes.values().filter_map(|node| node["pos"].field_i64("x")).min()
    }
}

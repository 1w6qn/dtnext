//! Shared immutable action history; candidate forks only clone the tail pointer.
use super::Step;
use serde::{Serialize, Serializer};
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    rc::Rc,
};

#[derive(Clone, Default)]
pub(super) struct History {
    tail: Option<Rc<Link>>,
    len: usize,
}
struct Link {
    previous: Option<Rc<Link>>,
    step: Step,
    action_hash: u64,
}
impl History {
    pub(super) fn kept_staff(&self) -> bool {
        self.tail.as_ref().is_none_or(|link| link.step.staff_rooms_changed == 0)
    }

    pub(super) fn push(&mut self, step: Step) {
        let mut hash = DefaultHasher::new();
        self.tail
            .as_ref()
            .map(|link| link.action_hash)
            .hash(&mut hash);
        step.actions.hash(&mut hash);
        self.tail = Some(Rc::new(Link {
            previous: self.tail.clone(),
            step,
            action_hash: hash.finish(),
        }));
        self.len += 1;
    }
    pub(super) fn iter(&self) -> impl Iterator<Item = &Step> {
        let mut steps = Vec::with_capacity(self.len);
        let mut link = self.tail.as_deref();
        while let Some(current) = link {
            steps.push(&current.step);
            link = current.previous.as_deref();
        }
        steps.into_iter().rev()
    }
    pub(super) fn same_actions(&self, other: &Self) -> bool {
        if self.len != other.len || self.hash_value() != other.hash_value() {
            return false;
        }
        let mut left = self.tail.as_ref();
        let mut right = other.tail.as_ref();
        while let (Some(a), Some(b)) = (left, right) {
            if Rc::ptr_eq(a, b) {
                return true;
            }
            if a.step.actions != b.step.actions {
                return false;
            }
            left = a.previous.as_ref();
            right = b.previous.as_ref();
        }
        true
    }
    fn hash_value(&self) -> Option<u64> {
        self.tail.as_ref().map(|link| link.action_hash)
    }
}
impl PartialEq for History {
    fn eq(&self, other: &Self) -> bool {
        self.same_actions(other)
    }
}
impl Eq for History {}
impl Hash for History {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.len.hash(state);
        self.hash_value().hash(state);
    }
}
impl Serialize for History {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.iter())
    }
}

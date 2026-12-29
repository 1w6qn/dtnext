//! 证据只属于本次候选态。嵌套试算沿用写时复制，放弃分支时连同结果一起丢弃。
use std::panic::Location;
use std::sync::Arc;

use crate::PlayerState;

#[derive(Clone, Default)]
pub struct ExecutionEvidence {
    pub rules: Vec<&'static str>,
    pub grants: Vec<Grant>,
    pub truncated: bool,
}

impl ExecutionEvidence {
    pub const MAX_GRANTS: usize = 256;

    pub fn can_append(len: usize, id: &str, kind: &str) -> bool {
        len < Self::MAX_GRANTS && id.len() + kind.len() <= 256
    }
}

#[derive(Clone)]
pub struct Grant {
    pub site: &'static Location<'static>,
    pub id: String,
    pub kind: String,
    pub count: i64,
}

impl PlayerState {
    fn evidence_mut(&mut self) -> &mut ExecutionEvidence {
        Arc::make_mut(self.evidence.get_or_insert_with(Arc::default))
    }

    pub fn record_rule(&mut self, name: &'static str) {
        let rules = &mut self.evidence_mut().rules;
        if !rules.contains(&name) {
            rules.push(name);
        }
    }

    #[track_caller]
    pub fn record_grant(&mut self, id: &str, kind: &str, count: i64) {
        let evidence = self.evidence_mut();
        let site = Location::caller();
        if let Some(row) = evidence
            .grants
            .iter_mut()
            .find(|row| row.site == site && row.id == id && row.kind == kind)
        {
            if let Some(sum) = row.count.checked_add(count) {
                row.count = sum;
                return;
            }
        }
        if !ExecutionEvidence::can_append(evidence.grants.len(), id, kind) {
            evidence.truncated = true;
            return;
        }
        evidence.grants.push(Grant {
            site,
            id: id.to_owned(),
            kind: kind.to_owned(),
            count,
        });
    }

    pub fn clear_evidence(&mut self) {
        self.evidence = None;
    }
}

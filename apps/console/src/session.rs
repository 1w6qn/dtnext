//! 浏览器会话只保存在内存中。

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::token::rand_hex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Viewer,
    Operator,
}

#[derive(Debug, Clone)]
pub struct Session {
    pub role: Role,
    pub csrf: String,
    last_seen: Instant,
}

#[derive(Default)]
pub struct Sessions {
    inner: Mutex<HashMap<String, Session>>,
}

impl Sessions {
    pub fn insert(&self, role: Role, ttl: Duration) -> (String, String) {
        let sid = rand_hex::<24>();
        let csrf = rand_hex::<16>();
        let now = Instant::now();
        let mut map = self.inner.lock().expect("sessions poisoned");
        map.retain(|_, s| now.duration_since(s.last_seen) <= ttl);
        map.insert(
            sid.clone(),
            Session {
                role,
                csrf: csrf.clone(),
                last_seen: now,
            },
        );
        (sid, csrf)
    }

    pub fn get(&self, sid: &str, ttl: Duration) -> Option<Session> {
        let now = Instant::now();
        let mut map = self.inner.lock().expect("sessions poisoned");
        let session = map.get_mut(sid)?;
        if now.duration_since(session.last_seen) > ttl {
            map.remove(sid);
            return None;
        }
        session.last_seen = now;
        Some(session.clone())
    }

    pub fn remove(&self, sid: &str) {
        self.inner.lock().expect("sessions poisoned").remove(sid);
    }

    /// 当前会话数（含尚未被访问过期清理的条目，用于概览展示）。
    pub fn len(&self) -> usize {
        self.inner.lock().expect("sessions poisoned").len()
    }
}

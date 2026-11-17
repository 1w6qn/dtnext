//! 浏览器会话（内存表，不落盘）：sid → {role, csrf, created, last_seen}。

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Viewer,
    Operator,
}

#[derive(Debug, Clone)]
pub struct Session {
    pub role: Role,
    pub csrf: String,
    pub created: Instant,
    pub last_seen: Instant,
}

#[derive(Default)]
pub struct Sessions {
    inner: Mutex<HashMap<String, Session>>,
}

impl Sessions {
    pub fn insert(&self, role: Role, ttl: Duration) -> (String, String) {
        let sid = rand_hex(24);
        let csrf = rand_hex(16);
        let now = Instant::now();
        let mut map = self.inner.lock().expect("sessions poisoned");
        map.retain(|_, s| now.duration_since(s.last_seen) <= ttl);
        map.insert(
            sid.clone(),
            Session {
                role,
                csrf: csrf.clone(),
                created: now,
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

    pub fn remove(&self, sid: &str) -> bool {
        self.inner
            .lock()
            .expect("sessions poisoned")
            .remove(sid)
            .is_some()
    }

    pub fn clear(&self) {
        self.inner.lock().expect("sessions poisoned").clear();
    }

    /// 当前会话数（含尚未被访问过期清理的条目，用于概览展示）。
    pub fn len(&self) -> usize {
        self.inner.lock().expect("sessions poisoned").len()
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

pub fn rand_hex(bytes: usize) -> String {
    use rand::RngCore;
    let mut buf = vec![0u8; bytes];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    hex::encode(buf)
}

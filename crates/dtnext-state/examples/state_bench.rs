//! 类型化状态的加载 / 编码微基准（真实存档）。
//!
//! 用法：
//!   cargo run --release -p dtnext-state --example state_bench [-- <save.json>]
//!
//! 报告：serde 导入 vs 共享导入耗时、分区切片/规范化数量、全量编码（首次/缓存/
//! 修改后）、delta 生成耗时。用于 docs/perf 与 M1 三门槛回归。

use std::hint::black_box;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dtnext_state::PlayerState;

const DEFAULT_SAVE: &str = r"D:\develop\DoctorateTs\data\user\databases\1.json";

fn timed(label: &str, n: usize, mut f: impl FnMut()) {
    // 预热一次，避免首次分配的噪声。
    f();
    let start = Instant::now();
    for _ in 0..n {
        f();
    }
    let elapsed = start.elapsed() / n as u32;
    println!("{label:<42} {}", format_duration(elapsed));
}

fn format_duration(d: Duration) -> String {
    let us = d.as_secs_f64() * 1_000_000.0;
    if us >= 1000.0 {
        format!("{:.2} ms", us / 1000.0)
    } else {
        format!("{:.1} us", us)
    }
}

fn main() -> anyhow::Result<()> {
    let path = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_SAVE));
    let bytes = std::fs::read(&path)?;
    println!("save: {} ({} bytes)", path.display(), bytes.len());

    // 1) serde 整树导入（M0 路径：解析 + 规范化 + 拆分区）
    timed("from_save_json (serde round-trip)", 20, || {
        let state = PlayerState::from_save_json(&bytes).unwrap();
        assert_eq!(state.partition_count(), 52);
    });

    // 2) 共享导入（M1 路径：只扫描顶层 + 区间共享，零拷贝）
    let shared = Arc::new(bytes.clone());
    timed("from_save_shared (scan + zero-copy)", 200, || {
        let state = PlayerState::from_save_shared(Arc::clone(&shared)).unwrap();
        assert_eq!(state.partition_count(), 52);
    });

    let mut state = PlayerState::from_save_shared(Arc::clone(&shared))?;
    println!(
        "partitions: total={} raw/shared={} parsed={}",
        state.partition_count(),
        state.raw_partitions(),
        state.parsed_partitions()
    );
    let expected_len = state.user_bytes().len();
    println!("user bytes: {expected_len}");

    // 3) 全量编码：单个分区被修改后（缓存失效）需要重编码一次
    let mut hot = PlayerState::from_save_shared(Arc::clone(&shared))?;
    timed("user_bytes first build (all raw)", 200, || {
        let mut s = PlayerState::from_save_shared(Arc::clone(&shared)).unwrap();
        assert_eq!(s.user_bytes().len(), expected_len);
    });
    timed("user_bytes cached (no changes)", 2000, || {
        assert_eq!(hot.user_bytes().len(), expected_len);
    });
    // 下面几项都把状态热好后再计时，不含 from_save_shared 的 3-4ms 导入成本。
    let mut edited = PlayerState::from_save_shared(Arc::clone(&shared))?;
    let mut level = 99i64;
    timed("user_bytes after 1 partition edit", 200, || {
        level = if level == 99 { 100 } else { 99 };
        edited.set_i64(&["status", "level"], level).unwrap();
        assert!(edited.user_bytes().len() > expected_len / 2);
        edited.clear_dirty();
    });

    // 4) delta 生成（保留脏分区，编码后读取即清空）
    let mut delta_state = PlayerState::from_save_shared(Arc::clone(&shared))?;
    let mut level = 99i64;
    timed("set + take_delta_json (1 dirty path)", 2000, || {
        level = if level == 99 { 100 } else { 99 };
        delta_state.set_i64(&["status", "level"], level).unwrap();
        assert!(delta_state.take_delta_json().is_some());
    });

    // 5) 深读 + 写回一个分区（槽树已解析后的热路径）
    let mut hot_state = PlayerState::from_save_shared(Arc::clone(&shared))?;
    let mut cur = hot_state.get_i64(&["status", "level"]).unwrap();
    timed("read+write status.level (parsed tree)", 5000, || {
        cur = hot_state.get_i64(&["status", "level"]).unwrap_or(0) + 1;
        hot_state.set_i64(&["status", "level"], cur).unwrap();
        hot_state.clear_dirty();
    });

    // 6) 可回滚操作：分别覆盖原始分区、已解析分区以及 fork 后的读写成本。
    let raw_state = PlayerState::from_save_shared(Arc::clone(&shared))?;
    timed("fork (all raw)", 500, || {
        black_box(raw_state.fork());
    });
    timed("fork + user_bytes (all raw)", 200, || {
        let mut draft = raw_state.fork();
        black_box(draft.user_bytes());
    });
    let mut parsed = PlayerState::from_save_shared(Arc::clone(&shared))?;
    let keys: Vec<String> = parsed.partition_keys().map(str::to_string).collect();
    for key in &keys {
        black_box(parsed.object_keys(&[key]));
    }
    timed("fork (all parsed)", 500, || {
        black_box(parsed.fork());
    });
    timed("fork + user_bytes (all parsed)", 200, || {
        let mut draft = parsed.fork();
        black_box(draft.user_bytes());
    });
    timed("fork + read status.level (parsed)", 500, || {
        let mut draft = parsed.fork();
        black_box(draft.get_i64(&["status", "level"]));
    });
    let next_level = parsed.get_i64(&["status", "level"]).unwrap() + 1;
    timed("fork + edit status.level + delta", 500, || {
        let mut draft = parsed.fork();
        draft.set_i64(&["status", "level"], next_level).unwrap();
        black_box(draft.take_delta_json());
    });
    timed("fork + inventory_add + delta", 500, || {
        let mut draft = parsed.fork();
        draft.inventory_add("2001", 1).unwrap();
        black_box(draft.take_delta_json());
    });
    let mut committed = parsed.fork();
    timed("fork + inventory delta + commit (steady)", 500, || {
        let mut draft = committed.fork();
        draft.inventory_add("2001", 1).unwrap();
        black_box(draft.take_delta_json());
        committed = draft;
    });
    let mut committed = parsed.fork();
    timed("fork + status delta + commit (steady)", 500, || {
        let mut draft = committed.fork();
        let level = draft.get_i64(&["status", "level"]).unwrap();
        draft.set_i64(&["status", "level"], level + 1).unwrap();
        black_box(draft.take_delta_json());
        committed = draft;
    });

    Ok(())
}

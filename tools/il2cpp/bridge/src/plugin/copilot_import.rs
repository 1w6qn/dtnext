//! Explicit, bounded MAA JSON imports. No imported content is executable.
//! Public API endpoint verified against upstream MaaUrls.cs / CopilotHelper.cs.

mod input;
mod remote;
#[cfg(windows)]
mod windows_http;

use input::{classify, load};
use remote::{download, search};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

const MAX_BYTES: usize = 512 * 1024;
const MAX_NODES: usize = 65_536;
const MAX_DEPTH: usize = 48;
#[cfg(windows)]
const API_HOST: &str = "prts.maa.plus";
static STORE: OnceLock<Arc<Mutex<Store>>> = OnceLock::new();

#[derive(Clone, Debug, PartialEq)]
enum Input {
    Json(String),
    File(PathBuf),
    Remote(u32),
    Search(String),
}
impl Input {
    fn source(&self) -> String {
        match self {
            Self::Json(_) => "作业 JSON".to_owned(),
            Self::File(path) => format!(
                "本地 JSON：{}",
                path.file_name().unwrap_or_default().to_string_lossy()
            ),
            Self::Remote(id) => format!("MAA 作业 {id}"),
            Self::Search(stage) => format!("PRTS Plus：{stage}"),
        }
    }
}
#[derive(Default)]
struct Store {
    generation: u64,
    worker_busy: bool,
    status: Option<Value>,
}
impl Store {
    fn snapshot(&self) -> Value {
        let mut value = self
            .status
            .clone()
            .unwrap_or_else(|| json!({"id":self.generation,"status":"idle","source":""}));
        value["workerBusy"] = self.worker_busy.into();
        value
    }
    fn clear(&mut self) -> Value {
        self.generation = self.generation.wrapping_add(1);
        self.status = None;
        self.snapshot()
    }
}
fn global() -> &'static Arc<Mutex<Store>> {
    STORE.get_or_init(|| Arc::new(Mutex::new(Store::default())))
}
pub fn dispatch(action: &str, payload: Value) -> Result<Value> {
    match action {
        "load" => {
            let fields = payload.as_object().context("导入参数必须为对象")?;
            if fields.keys().any(|key| key != "kind" && key != "input") {
                bail!("未知导入参数");
            }
            let kind = payload["kind"].as_str().context("缺少导入类型")?;
            let text = payload["input"].as_str().context("缺少导入内容")?;
            let input = classify(kind, text)?;
            begin(global(), input, load)
        }
        "search" => {
            let fields = payload.as_object().context("检索参数必须为对象")?;
            if fields.len() != 1 {
                bail!("仅允许指定关卡 ID");
            }
            let stage = payload["stage"].as_str().context("缺少关卡 ID")?;
            if stage.is_empty()
                || stage.len() > 96
                || !stage
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            {
                bail!("关卡 ID 无效");
            }
            begin(global(), Input::Search(stage.to_owned()), load)
        }
        "status" => Ok(global()
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .snapshot()),
        "clear" => Ok(global()
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clear()),
        _ => bail!("未知 MAA 导入操作"),
    }
}
fn begin(
    store: &Arc<Mutex<Store>>,
    input: Input,
    loader: impl FnOnce(Input) -> Result<Value> + Send + 'static,
) -> Result<Value> {
    let source = input.source();
    let id = {
        let mut state = store.lock().unwrap_or_else(|p| p.into_inner());
        if state.worker_busy {
            bail!("上次作业导入尚未结束，请稍后重试");
        }
        state.generation = state.generation.wrapping_add(1);
        let id = state.generation;
        state.worker_busy = true;
        state.status = Some(json!({"id":id,"status":"loading","source":source}));
        id
    };
    let shared = Arc::clone(store);
    let started = std::thread::Builder::new()
        .name("dtnext-maa-import".to_owned())
        .spawn(move || {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| loader(input)))
                .unwrap_or_else(|_| Err(anyhow::anyhow!("作业导入线程异常退出")));
            let mut state = shared.lock().unwrap_or_else(|p| p.into_inner());
            state.worker_busy = false;
            // Clear invalidates the job, but its bounded worker must finish
            // before another worker may start. It can never publish stale data.
            if state.generation != id {
                return;
            }
            state.status = Some(match outcome {
                Ok(content) => {
                    json!({"id":id,"status":"ready","source":source,"content":content})
                }
                Err(error) => {
                    json!({"id":id,"status":"error","source":source,"error":format!("{error:#}")})
                }
            });
        });
    if let Err(error) = started {
        let mut state = store.lock().unwrap_or_else(|p| p.into_inner());
        state.worker_busy = false;
        state.status =
            Some(json!({"id":id,"status":"error","error":format!("无法启动导入线程：{error}")}));
        bail!("无法启动作业导入线程：{error}");
    }
    Ok(store.lock().unwrap_or_else(|p| p.into_inner()).snapshot())
}

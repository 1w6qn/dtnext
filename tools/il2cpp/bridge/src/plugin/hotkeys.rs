//! Bounded, persistent plugin bindings and an explicit keyboard recorder.
//! This module never sends game input; it only reads keys and exposes actions.
// Android retains binding configuration for compatibility; it never polls keys.
#![cfg_attr(target_os = "android", allow(dead_code))]
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::sync::{Mutex, OnceLock};

// Empty aliases are edge-triggered UI commands, never held battle inputs.
pub const DEFINITIONS: [(&str, &str, &str); 20] = [
    ("overlayToggle", "F8", ""),
    ("battleNormal", "C", "C"),
    ("battleSingle", "1", "1"),
    ("battleDouble", "2", "2"),
    ("battleHold", "F", "F"),
    ("battleRelease", "R", "R"),
    ("battleStep", "X", "X"),
    ("battleSpeed3", "3", "3"),
    ("battleSpeed16", "4", "4"),
    ("enemyInspect", "Z", "Z"),
    ("quickBattle", "Alt+1", ""),
    ("quickStats", "Alt+2", ""),
    ("quickBuffs", "Alt+3", ""),
    ("quickTimeline", "Alt+4", ""),
    ("quickVideo", "Alt+5", ""),
    ("quickMaa", "Alt+6", ""),
    ("quickStronghold", "Alt+7", ""),
    ("quickJournal", "Alt+8", ""),
    ("quickDaily", "Alt+9", ""),
    ("quickBindings", "Alt+0", ""),
];
const COUNT: usize = DEFINITIONS.len();
const CTRL: u8 = 1;
const ALT: u8 = 2;
const SHIFT: u8 = 4;
const WIN: u8 = 8;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Binding {
    code: u8,
    modifiers: u8,
}
fn key_name(code: u8) -> Option<String> {
    Some(match code {
        b'A'..=b'Z' | b'0'..=b'9' => (code as char).to_string(),
        0x70..=0x7b => format!("F{}", code - 0x70 + 1),
        0x60..=0x69 => format!("Numpad{}", code - 0x60),
        8 => "Backspace".into(),
        9 => "Tab".into(),
        13 => "Enter".into(),
        32 => "Space".into(),
        33 => "PageUp".into(),
        34 => "PageDown".into(),
        35 => "End".into(),
        36 => "Home".into(),
        37 => "Left".into(),
        38 => "Up".into(),
        39 => "Right".into(),
        40 => "Down".into(),
        45 => "Insert".into(),
        46 => "Delete".into(),
        0xba => "Semicolon".into(),
        0xbb => "Equals".into(),
        0xbc => "Comma".into(),
        0xbd => "Minus".into(),
        0xbe => "Period".into(),
        0xbf => "Slash".into(),
        0xc0 => "Backquote".into(),
        0xdb => "LeftBracket".into(),
        0xdc => "Backslash".into(),
        0xdd => "RightBracket".into(),
        0xde => "Quote".into(),
        _ => return None,
    })
}
impl Binding {
    fn label(self) -> String {
        if self.code == 0 {
            return "None".into();
        }
        let mut parts = Vec::new();
        if self.modifiers & CTRL != 0 {
            parts.push("Ctrl".to_owned());
        }
        if self.modifiers & ALT != 0 {
            parts.push("Alt".to_owned());
        }
        if self.modifiers & SHIFT != 0 {
            parts.push("Shift".to_owned());
        }
        parts.push(key_name(self.code).unwrap_or_default());
        parts.join("+")
    }
    fn held(self, sample: &Sample) -> bool {
        self.code != 0 && sample.down[self.code as usize] && sample.modifiers() == self.modifiers
    }
}
pub fn parse(value: &str) -> Result<Binding> {
    let value = value.trim();
    if value.is_empty() || value.eq_ignore_ascii_case("none") {
        return Ok(Binding::default());
    }
    if value.len() > 64 || !value.is_ascii() {
        bail!("快捷键只支持有界的英文按键名称");
    }
    let mut binding = Binding::default();
    for part in value.split('+') {
        let part = part.trim();
        let modifier = match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => CTRL,
            "alt" => ALT,
            "shift" => SHIFT,
            _ => 0,
        };
        if modifier != 0 {
            if binding.modifiers & modifier != 0 {
                bail!("快捷键修饰键重复");
            }
            binding.modifiers |= modifier;
        } else {
            if binding.code != 0 {
                bail!("快捷键须为一个主键加可选 Ctrl/Alt/Shift");
            }
            if part.eq_ignore_ascii_case("esc") || part.eq_ignore_ascii_case("escape") {
                bail!("Esc 用于取消录制，请选择其他按键");
            }
            binding.code = (1..=255)
                .filter_map(|code| key_name(code).map(|name| (code, name)))
                .find(|(_, name)| {
                    name.eq_ignore_ascii_case(part)
                        || (part.eq_ignore_ascii_case("return") && name == "Enter")
                })
                .map(|(code, _)| code)
                .context("不支持该按键，请使用字母、数字、F1–F12 或常用导航键")?;
        }
    }
    if binding.code == 0 {
        bail!("快捷键缺少主键，不能只使用修饰键");
    }
    Ok(binding)
}
pub(super) fn required(key: &str) -> bool {
    key == "overlayToggle"
}

/// Old configurations can already use the new defaults. Keep every explicit binding
/// and leave only the colliding new shortcut unbound; explicit duplicates still fail.
pub(super) fn preserve_existing(merged: &mut Value, supplied: &Value) {
    let Some(saved) = supplied.as_object() else {
        return;
    };
    for (key, default, alias) in DEFINITIONS {
        if alias.is_empty() && !required(key) && !saved.contains_key(key)
            && saved.keys().any(|other| merged[other] == default)
        {
            merged[key] = "None".into();
        }
    }
}

pub fn normalize(key: &str, value: &Value) -> Result<Value> {
    if !DEFINITIONS.iter().any(|def| def.0 == key) {
        bail!("未知快捷键动作：{key}");
    }
    let binding = parse(value.as_str().context("快捷键必须为字符串")?)?;
    if required(key) && binding.code == 0 {
        bail!("管理器入口快捷键不能禁用");
    }
    Ok(binding.label().into())
}
pub fn defaults() -> Value {
    let mut value = json!({});
    for (key, binding, _) in DEFINITIONS {
        value[key] = binding.into();
    }
    value
}
fn compile(value: &Value) -> Result<[Binding; COUNT]> {
    let object = value.as_object().context("快捷键分组必须为对象")?;
    if object.len() != DEFINITIONS.len() {
        bail!("快捷键分组字段不完整或含未知动作");
    }
    let mut out = [Binding::default(); COUNT];
    for (index, (key, _, _)) in DEFINITIONS.iter().enumerate() {
        let normalized = normalize(key, &value[key])?;
        out[index] = parse(normalized.as_str().unwrap())?;
        if out[index].code != 0 {
            for previous in 0..index {
                if out[previous] == out[index] {
                    bail!(
                        "快捷键 {} 与 {} 冲突：{}",
                        key,
                        DEFINITIONS[previous].0,
                        out[index].label()
                    );
                }
            }
        }
    }
    Ok(out)
}
pub fn validate(value: &Value) -> Result<()> {
    compile(value).map(|_| ())
}

#[derive(Clone)]
struct Sample {
    down: [bool; 256],
    taps: [bool; 256],
}
impl Default for Sample {
    fn default() -> Self {
        Self {
            down: [false; 256],
            taps: [false; 256],
        }
    }
}
impl Sample {
    fn modifiers(&self) -> u8 {
        (if self.down[0x11] || self.down[0xa2] || self.down[0xa3] {
            CTRL
        } else {
            0
        }) | (if self.down[0x12] || self.down[0xa4] || self.down[0xa5] {
            ALT
        } else {
            0
        }) | (if self.down[0x10] || self.down[0xa0] || self.down[0xa1] {
            SHIFT
        } else {
            0
        }) | (if self.down[0x5b] || self.down[0x5c] {
            WIN
        } else {
            0
        })
    }
    fn any(&self) -> bool {
        self.modifiers() != 0
            || (1..=255)
                .any(|key| (key_name(key).is_some() || key == 27) && self.down[key as usize])
    }
}
#[derive(Default)]
struct Capture {
    id: u64,
    key: Option<&'static str>,
    status: &'static str,
    binding: Option<String>,
    reason: Option<String>,
    armed: bool,
}
struct Runtime {
    bindings: [Binding; COUNT],
    previous: Sample,
    held: [bool; COUNT],
    focused: bool,
    release_guard: bool,
    editing: bool,
    overlay_pending: Option<&'static str>,
    capture: Capture,
}
impl Default for Runtime {
    fn default() -> Self {
        Self {
            bindings: compile(&defaults()).unwrap(),
            previous: Sample::default(),
            held: [false; COUNT],
            focused: false,
            release_guard: true,
            editing: false,
            overlay_pending: None,
            capture: Capture {
                status: "idle",
                ..Default::default()
            },
        }
    }
}
impl Runtime {
    fn status(&self) -> Value {
        let mut out =
            json!({"id":self.capture.id,"status":self.capture.status,"editing":self.editing});
        if let Some(key) = self.capture.key {
            out["key"] = key.into();
        }
        if let Some(binding) = &self.capture.binding {
            out["binding"] = binding.clone().into();
        }
        if let Some(reason) = &self.capture.reason {
            out["message"] = reason.clone().into();
        }
        out
    }
    fn suppress(&mut self) {
        self.held = [false; COUNT];
        self.overlay_pending = None;
        self.release_guard = true;
    }
    fn cancel(&mut self, reason: &str) {
        if self.capture.key.is_some() {
            self.capture.status = "cancelled";
            self.capture.binding = None;
            self.capture.reason = Some(reason.into());
        }
        self.suppress();
    }
    fn update(&mut self, focused: bool, sample: Sample) {
        if !focused {
            if self.focused || self.capture.status == "listening" {
                self.cancel("游戏失去焦点，录制已取消");
            }
            self.focused = false;
            self.held = [false; COUNT];
            self.overlay_pending = None;
            self.release_guard = true;
            self.previous = sample;
            return;
        }
        if !self.focused {
            self.focused = true;
            self.release_guard = true;
        }
        if self.editing {
            self.suppress();
            self.previous = sample;
            return;
        }
        if self.capture.status == "listening" {
            self.held = [false; COUNT];
            self.overlay_pending = None;
            if !self.capture.armed {
                if !sample.any() {
                    self.capture.armed = true;
                }
            } else if sample.down[27] || sample.taps[27] {
                self.cancel("已取消快捷键录制");
            } else if sample.modifiers() & WIN != 0 {
                self.capture.reason = Some("不支持 Windows 系统组合键，请松开后重新输入".into());
            } else if let Some(code) = (1..=255).find(|code| {
                key_name(*code).is_some()
                    && ((sample.down[*code as usize] && !self.previous.down[*code as usize])
                        || sample.taps[*code as usize])
            }) {
                self.capture.binding = Some(
                    Binding {
                        code,
                        modifiers: sample.modifiers(),
                    }
                    .label(),
                );
                self.capture.reason = None;
                self.capture.status = "captured";
                self.release_guard = true;
            }
            self.previous = sample;
            return;
        }
        if self.release_guard {
            self.held = [false; COUNT];
            self.overlay_pending = None;
            if !sample.any() {
                self.release_guard = false;
            }
            self.previous = sample;
            return;
        }
        let previous = self.held;
        for (index, binding) in self.bindings.iter().enumerate() {
            let code = binding.code as usize;
            let edge = code != 0
                && !self.previous.down[code]
                && sample.modifiers() == binding.modifiers
                && (sample.down[code] || sample.taps[code]);
            self.held[index] = binding.held(&sample) && (previous[index] || edge);
            let (key, _, alias) = DEFINITIONS[index];
            if edge && alias.is_empty() && self.overlay_pending.is_none() {
                // Foreground and battle sampling share one latch until the UI poll consumes it.
                self.overlay_pending = Some(key);
            }
        }
        self.previous = sample;
    }
}
fn runtime() -> &'static Mutex<Runtime> {
    static RUNTIME: OnceLock<Mutex<Runtime>> = OnceLock::new();
    RUNTIME.get_or_init(|| Mutex::new(Runtime::default()))
}
pub fn configure(value: &Value) {
    if let Ok(bindings) = compile(value) {
        let mut state = runtime().lock().unwrap_or_else(|p| p.into_inner());
        if state.bindings != bindings {
            state.bindings = bindings;
            state.suppress();
        }
    }
}
/// Release input ownership when the Lua UI that acquired it is replaced.
/// Saved bindings stay intact, and held keys must be released before reuse.
pub fn release_ui() {
    let mut state = runtime().lock().unwrap_or_else(|p| p.into_inner());
    state.editing = false;
    state.cancel("界面运行时已重载，快捷键录制已取消");
}
pub fn dispatch(action: &str, payload: Value) -> Result<Value> {
    let fields = payload.as_object().context("快捷键参数必须为对象")?;
    if cfg!(target_os = "android") && action == "capture" {
        bail!("Android 使用触屏控制，不支持 Windows 快捷键录制");
    }
    let mut state = runtime().lock().unwrap_or_else(|p| p.into_inner());
    match action {
        "capture" => {
            if fields.keys().any(|key| key != "key") {
                bail!("未知快捷键录制参数");
            }
            if state.editing {
                bail!("请先关闭作业代码编辑窗口再录制快捷键");
            }
            let key = payload["key"].as_str().context("缺少要录制的快捷键动作")?;
            let key = DEFINITIONS
                .iter()
                .find(|def| def.0 == key)
                .map(|def| def.0)
                .context("未知快捷键动作")?;
            state.capture = Capture {
                id: state.capture.id.wrapping_add(1),
                key: Some(key),
                status: "listening",
                ..Default::default()
            };
            state.suppress();
        }
        "status" => {
            if !fields.is_empty() {
                bail!("status 不接受参数");
            }
        }
        "cancel" => {
            if fields.keys().any(|key| key != "id") {
                bail!("未知快捷键取消参数");
            }
            if let Some(id) = payload.get("id") {
                if id.as_u64() != Some(state.capture.id) {
                    bail!("快捷键录制已被替换");
                }
            }
            state.cancel("已取消快捷键录制");
        }
        "editing" => {
            if fields.keys().any(|key| key != "active") {
                bail!("未知编辑窗口参数");
            }
            let active = payload["active"].as_bool().context("active 必须为布尔值")?;
            if active && state.capture.status == "listening" {
                bail!("请先完成或取消快捷键录制");
            }
            if state.editing != active {
                state.editing = active;
                state.suppress();
            }
        }
        _ => bail!("未知快捷键操作"),
    }
    let mut status = state.status();
    status["supported"] = cfg!(windows).into();
    Ok(status)
}

#[cfg(windows)]
pub fn sample_native(focused: bool) {
    super::config::initialize();
    #[link(name = "user32")]
    extern "system" {
        fn GetAsyncKeyState(key: i32) -> i16;
    }
    let mut state = runtime().lock().unwrap_or_else(|p| p.into_inner());
    let mut sample = Sample::default();
    if focused {
        let mut wanted = [false; 256];
        for key in [
            0x10, 0x11, 0x12, 0x5b, 0x5c, 0xa0, 0xa1, 0xa2, 0xa3, 0xa4, 0xa5,
        ] {
            wanted[key] = true;
        }
        if state.capture.status == "listening" || state.release_guard || state.editing {
            for code in 1..=255 {
                if key_name(code).is_some() || code == 27 {
                    wanted[code as usize] = true;
                }
            }
        } else {
            for binding in state.bindings {
                wanted[binding.code as usize] = binding.code != 0;
            }
        }
        for (key, wanted) in wanted.iter().enumerate() {
            if *wanted {
                let value = unsafe { GetAsyncKeyState(key as i32) };
                sample.down[key] = value < 0;
                sample.taps[key] = value & 1 != 0;
            }
        }
    }
    state.update(focused, sample);
}
#[cfg(windows)]
pub fn take_overlay_action() -> Option<&'static str> {
    let mut state = runtime().lock().unwrap_or_else(|p| p.into_inner());
    state.overlay_pending.take()
}
#[cfg(windows)]
pub fn legacy_keys() -> Value {
    let state = runtime().lock().unwrap_or_else(|p| p.into_inner());
    let mut value = json!({});
    for (index, (_, _, alias)) in DEFINITIONS.iter().enumerate() {
        if !alias.is_empty() {
            value[*alias] = state.held[index].into();
        }
    }
    value
}

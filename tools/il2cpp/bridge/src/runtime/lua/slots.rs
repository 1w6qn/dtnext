use super::managed::{capture_arg, CaptureKind};
use super::*;

pub(super) const LUA_TFUNCTION: c_int = 6;

pub(super) const LUA_TSTRING: c_int = 4;

const LUA_HOOK_SLOTS: usize = 32;

pub(super) struct HookSlot {
    pub(super) filter_log: bool,
    pub(super) filter_battle: bool,
    pub(super) battle_clock: Option<usize>,
    // Published native dispatchers keep this slot's signature for process life.
    // This prevents a late retired callback from interpreting a new target's arguments.
    pub(super) code: usize,
    pub(super) kinds: [CaptureKind; 4],
    pub(super) bindings: HashMap<usize, u64>,
    pub(super) managed: std::collections::HashSet<usize>,
}

pub(super) static HOOK_SLOTS: Mutex<[Option<HookSlot>; LUA_HOOK_SLOTS]> =
    Mutex::new([const { None }; LUA_HOOK_SLOTS]);

pub(super) unsafe fn arg_str(ffi: &LuaFfi, state: LuaState, index: c_int) -> Option<String> {
    let mut len = 0usize;
    let ptr = (ffi.tolstring)(state, index, &mut len);
    if ptr.is_null() {
        return None;
    }
    Some(String::from_utf8_lossy(std::slice::from_raw_parts(ptr as *const u8, len)).into_owned())
}

pub(super) unsafe fn arg_int(ffi: &LuaFfi, state: LuaState, index: c_int) -> Option<i64> {
    let mut isnum: c_int = 0;
    let value = (ffi.tointegerx)(state, index, &mut isnum);
    if isnum == 0 { None } else { Some(value) }
}

pub(super) fn binding_current(slot: usize, owner: usize, binding: u64) -> bool {
    HOOK_SLOTS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(slot)
        .and_then(Option::as_ref)
        .and_then(|slot| slot.bindings.get(&owner))
        == Some(&binding)
}

fn dispatch_slot(slot: usize, a: usize, b: usize, c: usize, d: usize) {
    if !environment::running() {
        return;
    }
    let identity = environment::identity();
    let owner = identity.state;
    let (kinds, binding, filter_log, filter_battle, battle_clock) = {
        let slots = HOOK_SLOTS
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let Some(meta) = slots[slot].as_ref() else {
            return;
        };
        let Some(binding) = meta.bindings.get(&owner) else {
            return;
        };
        (
            meta.kinds,
            *binding,
            meta.filter_log,
            meta.filter_battle,
            meta.battle_clock,
        )
    };
    if filter_log && !crate::plugin::config::accepts_log(c) {
        return;
    }
    if filter_battle {
        let Some(api) = api() else { return };
        let Some(url) = (unsafe { super::super::read_string_with_api(&api, b as Ptr) }) else {
            return;
        };
        let path = url.split('?').next().unwrap_or("");
        if !path.ends_with("/quest/battleStart") && !path.ends_with("/quest/battleFinish") {
            return;
        }
        #[cfg(windows)]
        let oversized = c == 0 || unsafe { *((c as *const u8).add(16) as *const i32) } > 256 * 1024;
        #[cfg(target_os = "android")]
        let oversized =
            c == 0 || !(0..=256 * 1024).contains(&unsafe { (api.string_length)(c as Ptr) });
        if oversized {
            diagnostics::dropped(1);
            return;
        }
    }
    if !queue::accepts_callback() {
        return;
    }
    let battle_time = battle_clock.and_then(|field| {
        let api = api()?;
        let mut raw: i64 = 0;
        unsafe { (api.field_static_get_value)(field as Ptr, (&mut raw as *mut i64).cast()) };
        // Torappu.FP is one signed Q32.32 value.
        let time = raw as f64 / 4_294_967_296.0;
        (0.0..86_400.0).contains(&time).then_some(time)
    });
    let [Some(a), Some(b), Some(c), Some(d)] = [
        capture_arg(kinds[0], a),
        capture_arg(kinds[1], b),
        capture_arg(kinds[2], c),
        capture_arg(kinds[3], d),
    ] else {
        diagnostics::dropped(1);
        return;
    };
    queue::enqueue_callback(
        slot,
        owner,
        binding,
        identity.generation,
        battle_time,
        [a, b, c, d],
    );
}

unsafe extern "C" fn lua_hook_slot_0(a: usize, b: usize, c: usize, d: usize) {
    dispatch_slot(0, a, b, c, d);
}

unsafe extern "C" fn lua_hook_slot_1(a: usize, b: usize, c: usize, d: usize) {
    dispatch_slot(1, a, b, c, d);
}

unsafe extern "C" fn lua_hook_slot_2(a: usize, b: usize, c: usize, d: usize) {
    dispatch_slot(2, a, b, c, d);
}

unsafe extern "C" fn lua_hook_slot_3(a: usize, b: usize, c: usize, d: usize) {
    dispatch_slot(3, a, b, c, d);
}

unsafe extern "C" fn lua_hook_slot_4(a: usize, b: usize, c: usize, d: usize) {
    dispatch_slot(4, a, b, c, d);
}

unsafe extern "C" fn lua_hook_slot_5(a: usize, b: usize, c: usize, d: usize) {
    dispatch_slot(5, a, b, c, d);
}

unsafe extern "C" fn lua_hook_slot_6(a: usize, b: usize, c: usize, d: usize) {
    dispatch_slot(6, a, b, c, d);
}

unsafe extern "C" fn lua_hook_slot_7(a: usize, b: usize, c: usize, d: usize) {
    dispatch_slot(7, a, b, c, d);
}

unsafe extern "C" fn lua_hook_slot<const N: usize>(a: usize, b: usize, c: usize, d: usize) {
    dispatch_slot(N, a, b, c, d);
}

pub(super) static SLOT_DISPATCHERS: [super::super::TraceHook; LUA_HOOK_SLOTS] = [
    lua_hook_slot_0,
    lua_hook_slot_1,
    lua_hook_slot_2,
    lua_hook_slot_3,
    lua_hook_slot_4,
    lua_hook_slot_5,
    lua_hook_slot_6,
    lua_hook_slot_7,
    lua_hook_slot::<8>,
    lua_hook_slot::<9>,
    lua_hook_slot::<10>,
    lua_hook_slot::<11>,
    lua_hook_slot::<12>,
    lua_hook_slot::<13>,
    lua_hook_slot::<14>,
    lua_hook_slot::<15>,
    lua_hook_slot::<16>,
    lua_hook_slot::<17>,
    lua_hook_slot::<18>,
    lua_hook_slot::<19>,
    lua_hook_slot::<20>,
    lua_hook_slot::<21>,
    lua_hook_slot::<22>,
    lua_hook_slot::<23>,
    lua_hook_slot::<24>,
    lua_hook_slot::<25>,
    lua_hook_slot::<26>,
    lua_hook_slot::<27>,
    lua_hook_slot::<28>,
    lua_hook_slot::<29>,
    lua_hook_slot::<30>,
    lua_hook_slot::<31>,
];

pub(super) fn hook_signature(
    class: Ptr,
    method: &str,
    argc: c_int,
    call_original: bool,
) -> Result<(usize, [CaptureKind; 4])> {
    let api = api().context("IL2CPP API 尚未就绪")?;
    let managed = managed_ffi()?;
    let method = unsafe { (api.class_get_method_from_name)(class, cstr(method)?.as_ptr(), argc) };
    if method.is_null() {
        bail!("找不到 trace hook 目标方法");
    }
    let ret = unsafe { (api.method_get_return_type)(method) };
    if !call_original {
        let name = unsafe { (api.type_get_name)(ret) };
        let is_void =
            !name.is_null() && unsafe { CStr::from_ptr(name) }.to_bytes() == b"System.Void";
        if let Some(free) = api.free {
            if !name.is_null() {
                unsafe { free(name as Ptr) };
            }
        }
        if !is_void {
            bail!("非 void trace 必须保留原方法，不能返回未定义寄存器值");
        }
    }
    let ret_class = unsafe { (api.class_from_type)(ret) };
    if !ret_class.is_null()
        && unsafe { (api.class_is_valuetype)(ret_class) }
        && unsafe { (api.class_value_size)(ret_class, std::ptr::null_mut()) } > 8
    {
        bail!("trace 不支持隐藏返回缓冲区的结构体返回值");
    }
    let code = unsafe { *(method as *const usize) };
    if code == 0 {
        bail!("trace hook 方法入口为空");
    }
    let flags = api
        .method_get_flags
        .context("缺少 il2cpp_method_get_flags，无法安全识别参数")?;
    let mut impl_flags = 0;
    let is_static = unsafe { flags(method, &mut impl_flags) } & super::super::METHOD_STATIC != 0;
    let mut kinds = [CaptureKind::Raw; 4];
    let offset = if is_static {
        0
    } else {
        if unsafe { (api.class_is_valuetype)(class) } {
            bail!("异步 trace 暂不支持值类型实例的 this 指针");
        }
        kinds[0] = CaptureKind::Object;
        1
    };
    let count = unsafe { (api.method_get_param_count)(method) } as usize;
    for index in 0..count.min(4 - offset) {
        let ty = unsafe { (managed.method_get_param)(method, index as u32) };
        if ty.is_null() {
            bail!("无法识别 trace 参数类型");
        }
        let byref = unsafe { (managed.type_is_byref)(ty) };
        let name_ptr = unsafe { (api.type_get_name)(ty) };
        if name_ptr.is_null() {
            bail!("无法解析 trace 参数类型");
        }
        let name = unsafe { CStr::from_ptr(name_ptr) }
            .to_string_lossy()
            .into_owned();
        if let Some(free) = api.free {
            unsafe { free(name_ptr as Ptr) };
        }
        let name = name.trim_end_matches('&');
        if name.contains('*') {
            bail!("异步 trace 暂不支持裸指针参数");
        }
        if byref {
            let class = unsafe { (api.class_from_type)(ty) };
            if class.is_null()
                || !unsafe { (api.class_is_valuetype)(class) }
                || unsafe { (managed.class_is_enum)(class) }
                || name.starts_with("System.")
            {
                bail!("异步 trace 仅支持按引用传递的自定义值类型快照");
            }
            let size = unsafe { (api.class_value_size)(class, std::ptr::null_mut()) };
            if size == 0 || size > 65536 {
                bail!("trace 值类型大小异常");
            }
            kinds[index + offset] = CaptureKind::Value {
                class: class as usize,
                size,
                indirect: true,
            };
            continue;
        }
        kinds[index + offset] = if name == "System.String" {
            CaptureKind::String
        } else {
            let parameter_class = unsafe { (api.class_from_type)(ty) };
            if parameter_class.is_null() {
                bail!("无法识别 trace 参数的托管类型");
            }
            if matches!(name, "System.Single" | "System.Double") {
                bail!("trace 不支持 XMM 浮点参数");
            } else if unsafe { (api.class_is_valuetype)(parameter_class) } {
                let enum_type = if unsafe { (managed.class_is_enum)(parameter_class) } {
                    let ty = unsafe { (managed.enum_basetype)(parameter_class) };
                    let ptr = unsafe { (api.type_get_name)(ty) };
                    if ptr.is_null() {
                        bail!("无法识别枚举基础类型");
                    }
                    let name = unsafe { CStr::from_ptr(ptr) }
                        .to_string_lossy()
                        .into_owned();
                    if let Some(free) = api.free {
                        unsafe { free(ptr as Ptr) };
                    }
                    Some(name)
                } else {
                    None
                };
                if let Some(scalar) = scalar_kind(enum_type.as_deref().unwrap_or(name)) {
                    scalar
                } else {
                    if cfg!(target_os = "android") {
                        // AAPCS64 aggregates may consume several X registers or
                        // SIMD registers. The four-scalar callback cannot decode
                        // them using the Windows x64 by-value/indirect rule.
                        bail!("Android trace 不支持按值结构体参数，请使用托管对象或标量目标");
                    }
                    let size =
                        unsafe { (api.class_value_size)(parameter_class, std::ptr::null_mut()) };
                    if size == 0 || size > 65536 {
                        bail!("trace 值类型大小异常");
                    }
                    CaptureKind::Value {
                        class: parameter_class as usize,
                        size,
                        indirect: !matches!(size, 1 | 2 | 4 | 8),
                    }
                }
            } else {
                CaptureKind::Object
            }
        };
    }
    Ok((code, kinds))
}

fn scalar_kind(name: &str) -> Option<CaptureKind> {
    let (bits, signed) = match name {
        "System.Boolean" | "System.Byte" => (8, false),
        "System.SByte" => (8, true),
        "System.Char" | "System.UInt16" => (16, false),
        "System.Int16" => (16, true),
        "System.UInt32" => (32, false),
        "System.Int32" => (32, true),
        "System.Int64" | "System.UInt64" | "System.IntPtr" | "System.UIntPtr" => {
            return Some(CaptureKind::Raw);
        }
        _ => return None,
    };
    Some(CaptureKind::Scalar { bits, signed })
}

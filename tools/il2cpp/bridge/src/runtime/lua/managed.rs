use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CaptureKind {
    Raw,
    Scalar {
        bits: u8,
        signed: bool,
    },
    String,
    Object,
    Value {
        class: usize,
        size: u32,
        indirect: bool,
    },
}

#[derive(Clone, Copy)]
pub(super) struct ManagedFfi {
    pub(super) method_get_param: unsafe extern "C" fn(Ptr, u32) -> Ptr,
    pub(super) type_is_byref: unsafe extern "C" fn(Ptr) -> bool,
    pub(super) class_is_enum: unsafe extern "C" fn(Ptr) -> bool,
    class_get_methods: unsafe extern "C" fn(Ptr, *mut Ptr) -> Ptr,
    method_get_name: unsafe extern "C" fn(Ptr) -> *const c_char,
    pub(super) enum_basetype: unsafe extern "C" fn(Ptr) -> Ptr,
    value_box: unsafe extern "C" fn(Ptr, Ptr) -> Ptr,
    pub(super) gchandle_new: unsafe extern "C" fn(Ptr, bool) -> u32,
    pub(super) gchandle_target: unsafe extern "C" fn(u32) -> Ptr,
    gchandle_free: unsafe extern "C" fn(u32),
}

static MANAGED_FFI: OnceLock<ManagedFfi> = OnceLock::new();

pub(super) fn managed_ffi() -> Result<ManagedFfi> {
    if let Some(ffi) = MANAGED_FFI.get() {
        return Ok(*ffi);
    }
    let module = il2cpp_module()?;
    if module.is_null() {
        bail!("GameAssembly.dll 尚未加载");
    }
    let ffi = unsafe {
        ManagedFfi {
            method_get_param: std::mem::transmute(proc(module, "il2cpp_method_get_param")?),
            type_is_byref: std::mem::transmute(proc(module, "il2cpp_type_is_byref")?),
            class_is_enum: std::mem::transmute(proc(module, "il2cpp_class_is_enum")?),
            class_get_methods: std::mem::transmute(proc(module, "il2cpp_class_get_methods")?),
            method_get_name: std::mem::transmute(proc(module, "il2cpp_method_get_name")?),
            enum_basetype: std::mem::transmute(proc(module, "il2cpp_class_enum_basetype")?),
            value_box: std::mem::transmute(proc(module, "il2cpp_value_box")?),
            gchandle_new: std::mem::transmute(proc(module, "il2cpp_gchandle_new")?),
            gchandle_target: std::mem::transmute(proc(module, "il2cpp_gchandle_get_target")?),
            gchandle_free: std::mem::transmute(proc(module, "il2cpp_gchandle_free")?),
        }
    };
    let _ = MANAGED_FFI.set(ffi);
    Ok(ffi)
}

pub(super) struct GcRoot {
    pub(super) handle: u32,
    pub(super) ffi: ManagedFfi,
}

impl Drop for GcRoot {
    fn drop(&mut self) {
        unsafe { (self.ffi.gchandle_free)(self.handle) };
    }
}

pub(super) enum CapturedArg {
    Raw(usize),
    Null,
    String(Option<String>),
    Object(GcRoot),
}

pub(super) fn capture_arg(kind: CaptureKind, value: usize) -> Option<CapturedArg> {
    match kind {
        CaptureKind::Raw => Some(CapturedArg::Raw(value)),
        CaptureKind::Scalar { bits, signed } => {
            let shift = 64 - bits;
            let v = if signed {
                (((value as i64) << shift) >> shift) as usize
            } else {
                (value << shift) >> shift
            };
            Some(CapturedArg::Raw(v))
        }
        CaptureKind::String if value == 0 => Some(CapturedArg::String(None)),
        CaptureKind::String => {
            let api = api()?;
            unsafe { super::super::read_string_with_api(&api, value as Ptr) }
                .map(|text| CapturedArg::String(Some(text)))
        }
        CaptureKind::Object if value == 0 => Some(CapturedArg::Null),
        CaptureKind::Value {
            class,
            size,
            indirect,
        } => {
            let ffi = managed_ffi().ok()?;
            // Win64 passes 1/2/4/8 byte structures in the register itself;
            // larger structures are caller-owned temporaries. Copy before returning.
            let mut inline = value;
            let data = if !indirect && matches!(size, 1 | 2 | 4 | 8) {
                &mut inline as *mut usize as Ptr
            } else {
                if value == 0 {
                    return None;
                }
                value as Ptr
            };
            let boxed = unsafe { (ffi.value_box)(class as Ptr, data) };
            root_object(ffi, boxed)
        }
        CaptureKind::Object => {
            let ffi = managed_ffi().ok()?;
            root_object(ffi, value as Ptr)
        }
    }
}

fn root_object(ffi: ManagedFfi, object: Ptr) -> Option<CapturedArg> {
    if object.is_null() {
        return None;
    }
    let handle = unsafe { (ffi.gchandle_new)(object, false) };
    (handle != 0).then_some(CapturedArg::Object(GcRoot { handle, ffi }))
}

#[derive(Clone, Copy)]
struct TranslatorMethods {
    instance: usize,
    find: usize,
    push: usize,
}

static TRANSLATOR: OnceLock<TranslatorMethods> = OnceLock::new();

// Use xLua's own translator; never manufacture userdata from an unmanaged address.
pub(super) fn push_managed(state: LuaState, object: Ptr) -> Result<()> {
    let api = api().context("IL2CPP API 尚未就绪")?;
    let methods = if let Some(m) = TRANSLATOR.get() {
        *m
    } else {
        let method = |class, name: &str, argc| -> Result<usize> {
            let m = unsafe { (api.class_get_method_from_name)(class, cstr(name)?.as_ptr(), argc) };
            if m.is_null() {
                bail!("缺少 xLua translator 方法 {name}");
            }
            Ok(m as usize)
        };
        let pool = find_class("XLua", "ObjectTranslatorPool")?;
        let managed = managed_ffi()?;
        let translator_class = find_class("XLua", "ObjectTranslator")?;
        let mut iter = std::ptr::null_mut();
        let mut push = 0;
        loop {
            let candidate = unsafe { (managed.class_get_methods)(translator_class, &mut iter) };
            if candidate.is_null() {
                break;
            }
            if unsafe { CStr::from_ptr((managed.method_get_name)(candidate)) }.to_bytes() != b"Push"
                || unsafe { (api.method_get_param_count)(candidate) } != 2
            {
                continue;
            }
            let ty = unsafe { (managed.method_get_param)(candidate, 1) };
            let name = unsafe { (api.type_get_name)(ty) };
            let matches =
                !name.is_null() && unsafe { CStr::from_ptr(name) }.to_bytes() == b"System.Object";
            if let Some(free) = api.free {
                unsafe { free(name as Ptr) };
            }
            if matches {
                push = candidate as usize;
                break;
            }
        }
        if push == 0 {
            bail!("缺少 xLua Push(IntPtr, Object)");
        }
        let m = TranslatorMethods {
            instance: method(pool, "get_Instance", 0)?,
            find: method(pool, "Find", 1)?,
            push,
        };
        let _ = TRANSLATOR.set(m);
        m
    };
    unsafe {
        let invoke = |method: usize, this: Ptr, args: &mut [Ptr]| -> Result<Ptr> {
            let mut exception = std::ptr::null_mut();
            let result =
                (api.runtime_invoke)(method as Ptr, this, args.as_mut_ptr(), &mut exception);
            if !exception.is_null() {
                bail!("xLua translator 调用失败");
            }
            Ok(result)
        };
        let pool = invoke(methods.instance, std::ptr::null_mut(), &mut [])?;
        if pool.is_null() {
            bail!("xLua translator pool 未初始化");
        }
        let mut l = state;
        let translator = invoke(methods.find, pool, &mut [&mut l as *mut LuaState as Ptr])?;
        if translator.is_null() {
            bail!("Lua 状态没有匹配的 xLua translator");
        }
        let ffi = resolve_ffi()?;
        let top = (ffi.gettop)(state);
        if let Err(e) = invoke(
            methods.push,
            translator,
            &mut [&mut l as *mut LuaState as Ptr, object],
        ) {
            (ffi.settop)(state, top);
            return Err(e);
        }
        if (ffi.gettop)(state) != top + 1 {
            (ffi.settop)(state, top);
            bail!("xLua translator 栈增量异常");
        }
    }
    Ok(())
}

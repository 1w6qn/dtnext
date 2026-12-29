use super::*;

#[cfg(any(windows, target_os = "android"))]
impl Host for RuntimeHost {
    fn info(&self) -> HostInfo {
        // 不要在 `info` 里调 `il2cpp_domain_get`：进程还没走 `il2cpp_init`（例如刚
        // LoadLibrary 完、游戏主循环没起来）时调用会直接崩。这里只报告「已解析到 API」
        // 与「本桥是否已经做过 il2cpp_thread_attach」。
        HostInfo {
            game_assembly_base: self.module as u64,
            api_count: self.api_count,
            domain_ready: self.attached.get().is_some(),
            detail: format!(
                "{} @ {:#x}",
                if cfg!(target_os = "android") {
                    "Android ARM64 libil2cpp.so"
                } else {
                    "GameAssembly.dll"
                },
                self.module as u64
            ),
        }
    }

    fn find_class(&self, image: Option<&str>, namespace: &str, name: &str) -> Result<Option<u64>> {
        #[cfg(windows)]
        let _registration = self.attach_scope()?;
        Ok(self.class_iterate(namespace, name, image).map(|p| p as u64))
    }

    fn list_fields(&self, class: u64) -> Result<Vec<FieldInfo>> {
        #[cfg(target_os = "android")]
        self.domain()?;
        #[cfg(windows)]
        let _registration = self.attach_scope()?;
        let class = class as Ptr;
        let mut out = Vec::new();
        let mut iter: Ptr = std::ptr::null_mut();
        loop {
            let field = unsafe { (self.api.class_get_fields)(class, &mut iter) };
            if field.is_null() {
                break;
            }
            out.push(self.field_info(field));
        }
        Ok(out)
    }

    fn find_field(&self, class: u64, name: &str) -> Result<Option<(u64, FieldInfo)>> {
        #[cfg(target_os = "android")]
        self.domain()?;
        #[cfg(windows)]
        let _registration = self.attach_scope()?;
        let class = class as Ptr;
        let Some(field) = self.field_pointer(class, name)? else {
            return Ok(None);
        };
        Ok(Some((field as u64, self.field_info(field))))
    }

    fn read_field(
        &self,
        class: u64,
        field: &str,
        object: Option<u64>,
    ) -> Result<Option<FieldValue>> {
        #[cfg(target_os = "android")]
        self.domain()?;
        #[cfg(windows)]
        let _registration = self.attach_scope()?;
        let class = class as Ptr;
        let Some(field) = self.field_pointer(class, field)? else {
            return Ok(None);
        };
        let info = self.field_info(field);
        let bytes = match object {
            Some(object) if !info.is_static => self.instance_value(field, object as Ptr)?,
            _ => self.static_value(field)?,
        };
        let mut text = decode_scalar(info.kind, &bytes);
        let mut object_ptr = None;
        if info.kind.size() == Some(8) || info.kind.is_reference() {
            if bytes.len() >= 8 {
                let pointer = u64::from_le_bytes(bytes[..8].try_into().expect("8 bytes"));
                if pointer != 0 {
                    object_ptr = Some(pointer);
                    if info.kind == TypeKind::String {
                        text = self.read_il2cpp_string(pointer as Ptr).ok();
                    }
                }
            }
        }
        Ok(Some(FieldValue {
            bytes,
            kind: info.kind,
            text,
            object: object_ptr,
        }))
    }

    fn write_field(
        &self,
        class: u64,
        field: &str,
        object: Option<u64>,
        bytes: &[u8],
    ) -> Result<Option<usize>> {
        #[cfg(target_os = "android")]
        self.domain()?;
        #[cfg(windows)]
        let _registration = self.attach_scope()?;
        let class = class as Ptr;
        let Some(field) = self.field_pointer(class, field)? else {
            return Ok(None);
        };
        let info = self.field_info(field);
        let written = match object {
            Some(object) if !info.is_static => self.instance_store(field, object as Ptr, bytes)?,
            _ => self.static_store(field, bytes)?,
        };
        Ok(Some(written))
    }

    fn find_method(&self, class: u64, name: &str, argc: i32) -> Result<Option<MethodInfo>> {
        #[cfg(target_os = "android")]
        self.domain()?;
        #[cfg(windows)]
        let _registration = self.attach_scope()?;
        let method = unsafe {
            (self.api.class_get_method_from_name)(class as Ptr, cstr(name)?.as_ptr(), argc)
        };
        if method.is_null() {
            return Ok(None);
        }
        let param_count = unsafe { (self.api.method_get_param_count)(method) };
        let flags = match self.api.method_get_flags {
            Some(get) => unsafe { get(method, std::ptr::null_mut()) },
            None => 0,
        };
        Ok(Some(MethodInfo {
            name: name.to_string(),
            param_count,
            pointer: method as u64,
            is_static: flags & METHOD_STATIC != 0,
        }))
    }

    fn invoke(
        &self,
        class: u64,
        method: &str,
        argc: i32,
        object: Option<u64>,
        args: &[Arg],
    ) -> Result<Option<InvokeResult>> {
        #[cfg(target_os = "android")]
        self.domain()?;
        #[cfg(windows)]
        let _registration = self.attach_scope()?;
        let method_ptr = unsafe {
            (self.api.class_get_method_from_name)(class as Ptr, cstr(method)?.as_ptr(), argc)
        };
        if method_ptr.is_null() {
            return Ok(None);
        }
        if args.len() != argc as usize {
            bail!("参数个数不匹配：方法需要 {argc} 个，给了 {}", args.len());
        }

        trace_debug(&format!(
            "invoke {method}: methodPtr={method_ptr:p} code={:#x} argc={argc}",
            unsafe { *(method_ptr as *const usize) }
        ));
        // `il2cpp_runtime_invoke` 的约定：`params[i]` 对**值类型/标量**是「指向值的
        // 指针」，对**引用类型**则直接就是对象指针（不再一层间接）。所以字符串、对象
        // 指针直接放进 params；只有标量/布尔才分配 16 字节槽并把槽地址放进去。
        let mut slots: Vec<Box<[u8; 16]>> = Vec::with_capacity(args.len());
        let mut params: Vec<Ptr> = Vec::with_capacity(args.len());
        for arg in args {
            match arg {
                Arg::Null => params.push(std::ptr::null_mut()),
                Arg::Ptr(v) => params.push(*v as Ptr),
                Arg::Str(text) => {
                    let c = cstr(text)?;
                    let object = unsafe { (self.api.string_new)(c.as_ptr()) };
                    trace_debug(&format!("  arg str {text:?} -> {object:p}"));
                    params.push(object);
                }
                scalar => {
                    let mut slot = Box::new([0u8; 16]);
                    match scalar {
                        Arg::Bool(b) => slot[0] = u8::from(*b),
                        Arg::I4(v) => slot[..4].copy_from_slice(&v.to_le_bytes()),
                        Arg::I8(v) => slot[..8].copy_from_slice(&v.to_le_bytes()),
                        Arg::U8(v) => slot[..8].copy_from_slice(&v.to_le_bytes()),
                        Arg::R4(v) => slot[..4].copy_from_slice(&v.to_le_bytes()),
                        Arg::R8(v) => slot[..8].copy_from_slice(&v.to_le_bytes()),
                        _ => unreachable!("引用类型已在上面处理"),
                    }
                    params.push(slot.as_mut_ptr() as Ptr);
                    slots.push(slot);
                }
            }
        }
        let mut exception: Ptr = std::ptr::null_mut();
        let result = unsafe {
            (self.api.runtime_invoke)(
                method_ptr,
                object.unwrap_or(0) as Ptr,
                params.as_mut_ptr(),
                &mut exception,
            )
        };

        if !exception.is_null() {
            let exception_class = unsafe { *(exception as *const Ptr) };
            let name = self.class_name(exception_class);
            return Ok(Some(InvokeResult {
                object: None,
                text: None,
                exception: Some(format!("{name} @ {:#x}", exception as u64)),
            }));
        }
        let mut text = None;
        let mut object_pointer = None;
        if !result.is_null() {
            // `il2cpp_runtime_invoke` 对引用类型返回对象指针；对值类型返回的是
            // **装箱对象**（klass@0、monitor@8、值在 GC 头之后），不能直接当值读。
            let return_type = unsafe { (self.api.method_get_return_type)(method_ptr) };
            let return_kind = self.type_kind(return_type);
            object_pointer = Some(result as u64);
            if return_kind.is_reference() || return_kind == TypeKind::String {
                let klass = unsafe { *(result as *const Ptr) };
                if !klass.is_null() && self.class_name(klass) == "System.String" {
                    text = self.read_il2cpp_string(result).ok();
                }
            } else {
                // 值类型：先 unbox 拿数据指针，再按类型大小解码（标量转文本，
                // 结构体回 hex 字节）。
                if let Ok(size) = self.size_of_type(return_type) {
                    let data = unsafe { (self.api.object_unbox)(result) };
                    if !data.is_null() {
                        let bytes = self.read_bytes(data, size);
                        text =
                            decode_scalar(return_kind, &bytes).or_else(|| Some(hex_encode(&bytes)));
                    }
                }
            }
        }
        Ok(Some(InvokeResult {
            object: object_pointer,
            text,
            exception: None,
        }))
    }

    #[cfg(windows)]
    fn hook_method(
        &self,
        class: u64,
        method: &str,
        argc: i32,
        text: &str,
        call_original: bool,
    ) -> Result<Option<u64>> {
        let _registration = self.attach_scope()?;
        if call_original && argc != 0 {
            bail!(
                "call_original 跳板目前只支持 0 参数方法（{method} 需要 {argc} 个参数）；\
                 仅替换返回值（不带 --call-original）可以 hook 任意参数个数"
            );
        }
        let method_ptr = unsafe {
            (self.api.class_get_method_from_name)(class as Ptr, cstr(method)?.as_ptr(), argc)
        };
        if method_ptr.is_null() {
            return Ok(None);
        }
        // 桩返回的是字符串对象指针，只对引用类型返回值安全（值类型会把它当值用）。
        let return_type = unsafe { (self.api.method_get_return_type)(method_ptr) };
        let kind = self.type_kind(return_type);
        if !(kind.is_reference() || kind == TypeKind::String) {
            bail!("hook 只支持返回引用类型的方法（{method} 返回 {kind:?}）");
        }
        // Il2CppMethodInfo 的第一个字段就是 `methodPointer`：直接调用代码地址。
        let code = unsafe { *(method_ptr as *const usize) };
        if code == 0 {
            bail!("方法 {method} 的 methodPointer 是空指针");
        }

        let mut hooks = self
            .hooks
            .lock()
            .map_err(|_| anyhow::anyhow!("hook 表锁中毒"))?;
        if hooks.contains_key(&code) {
            bail!("方法 {method}（{code:#x}）已经 hook 过，先 unhook_method");
        }
        let flags = match self.api.method_get_flags {
            Some(get) => unsafe { get(method_ptr, std::ptr::null_mut()) },
            None => 0,
        };
        let stub = if flags & METHOD_STATIC != 0 {
            hook_string_static as *const () as usize
        } else {
            hook_string_instance as *const () as usize
        };
        *HOOK_TEXT
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = text.to_string();
        HOOK_STRING_NEW.store(self.api.string_new as usize, Ordering::Relaxed);

        // `mov rax, imm64; jmp rax` 补丁。
        let mut jump = Vec::with_capacity(HOOK_LEN);
        jump.push(0x48);
        jump.push(0xB8);
        jump.extend_from_slice(&(stub as u64).to_le_bytes());
        jump.extend_from_slice(&[0xFF, 0xE0]);

        let (original, trampoline_address, patch) = if call_original {
            // 先把入口字节抄出来，按跳板地址重定位（rip 相对/相对跳转都要改），
            // 再把跳板写进可执行内存，最后用补丁覆盖 `consumed` 字节。
            let mut head = [0u8; 32];
            unsafe {
                std::ptr::copy_nonoverlapping(code as *const u8, head.as_mut_ptr(), head.len());
            }
            let trampoline_address = match unsafe { Self::alloc_near(code, 128) } {
                Some(address) => address,
                None => bail!("VirtualAlloc 跳板内存失败"),
            };
            let memory = trampoline_address as *mut c_void;
            let relocated =
                match crate::hook::relocate_prologue(&head, code, trampoline_address, HOOK_LEN) {
                    Ok(relocated) => relocated,
                    Err(err) => {
                        unsafe {
                            VirtualFree(memory, 0, MEM_RELEASE);
                        }
                        return Err(err.context(format!(
                            "方法 {method} 的入口指令无法搬移，不能 call 原方法"
                        )));
                    }
                };
            if relocated.bytes.len() > 128 {
                unsafe {
                    VirtualFree(memory, 0, MEM_RELEASE);
                }
                bail!("跳板需要 {} 字节，超过 128 字节上限", relocated.bytes.len());
            }
            unsafe {
                std::ptr::copy_nonoverlapping(
                    relocated.bytes.as_ptr(),
                    memory as *mut u8,
                    relocated.bytes.len(),
                );
            }
            let mut original = vec![0u8; relocated.consumed];
            unsafe {
                std::ptr::copy_nonoverlapping(
                    code as *const u8,
                    original.as_mut_ptr(),
                    relocated.consumed,
                );
            }
            let mut patch = vec![0x90u8; relocated.consumed];
            patch[..jump.len()].copy_from_slice(&jump);
            HOOK_TRAMPOLINE.store(trampoline_address, Ordering::Relaxed);
            HOOK_MODE.store(1, Ordering::Relaxed);
            (original, trampoline_address, patch)
        } else {
            let mut original = vec![0u8; HOOK_LEN];
            unsafe {
                std::ptr::copy_nonoverlapping(code as *const u8, original.as_mut_ptr(), HOOK_LEN);
            }
            HOOK_TRAMPOLINE.store(0, Ordering::Relaxed);
            HOOK_MODE.store(0, Ordering::Relaxed);
            (original, 0, jump)
        };

        unsafe {
            self.write_code(code, &patch)?;
        }
        hooks.insert(
            code,
            HookRecord {
                original,
                trampoline: trampoline_address,
            },
        );
        Ok(Some(code as u64))
    }

    #[cfg(windows)]
    fn unhook_method(&self, class: u64, method: &str, argc: i32) -> Result<bool> {
        let _registration = self.attach_scope()?;
        let method_ptr = unsafe {
            (self.api.class_get_method_from_name)(class as Ptr, cstr(method)?.as_ptr(), argc)
        };
        if method_ptr.is_null() {
            return Ok(false);
        }
        let code = unsafe { *(method_ptr as *const usize) };

        let mut hooks = self
            .hooks
            .lock()
            .map_err(|_| anyhow::anyhow!("hook 表锁中毒"))?;
        let Some(record) = hooks.remove(&code) else {
            return Ok(false);
        };
        unsafe {
            self.write_code(code, &record.original)?;
            if record.trampoline != 0 {
                VirtualFree(record.trampoline as *mut c_void, 0, MEM_RELEASE);
            }
        }
        if hooks.is_empty() {
            HOOK_TRAMPOLINE.store(0, Ordering::Relaxed);
            HOOK_MODE.store(0, Ordering::Relaxed);
        }
        Ok(true)
    }

    #[cfg(target_os = "android")]
    fn hook_method(
        &self,
        _class: u64,
        _method: &str,
        _argc: i32,
        _text: &str,
        _call_original: bool,
    ) -> Result<Option<u64>> {
        bail!("Android 不支持固定字符串替换；请使用具有独立生命周期的 Lua trace hook")
    }

    #[cfg(target_os = "android")]
    fn unhook_method(&self, _class: u64, _method: &str, _argc: i32) -> Result<bool> {
        bail!("Android 不支持固定字符串替换；请使用 Lua trace hook")
    }

    fn read_string(&self, object: u64) -> Result<String> {
        #[cfg(target_os = "android")]
        self.domain()?;
        #[cfg(windows)]
        let _registration = self.attach_scope()?;
        self.read_il2cpp_string(object as Ptr)
    }

    fn new_object(&self, class: u64) -> Result<u64> {
        #[cfg(target_os = "android")]
        self.domain()?;
        #[cfg(windows)]
        let _registration = self.attach_scope()?;
        // 类初始化（cctor）由 il2cpp_object_new 自己负责。
        let object = unsafe { (self.api.object_new)(class as Ptr) };
        if object.is_null() {
            bail!("il2cpp_object_new 返回空（类指针 {class:#x}）");
        }
        Ok(object as u64)
    }

    fn new_string(&self, text: &str) -> Result<u64> {
        #[cfg(target_os = "android")]
        self.domain()?;
        #[cfg(windows)]
        let _registration = self.attach_scope()?;
        let c = cstr(text)?;
        let object = unsafe { (self.api.string_new)(c.as_ptr()) };
        if object.is_null() {
            bail!("il2cpp_string_new 返回空");
        }
        Ok(object as u64)
    }
}

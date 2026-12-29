use super::*;

#[cfg(any(windows, target_os = "android"))]
macro_rules! api_fn {
    ($module:expr, $name:literal, $ty:ty) => {{
        let p = unsafe { resolve($module, $name)? };
        // SAFETY: 导出签名与 il2cpp C API 一致，由 `il2cpp-metadata api` 子命令核对过。
        unsafe { std::mem::transmute::<*mut c_void, $ty>(p) }
    }};
}

#[cfg(any(windows, target_os = "android"))]
impl RuntimeHost {
    /// 在**当前进程**里查找已加载的 `GameAssembly.dll` 并解析 C API。
    ///
    /// 不在游戏进程里时返回错误（`GameAssembly.dll` 未加载）。
    #[cfg(any(windows, target_os = "android"))]
    pub fn attach() -> Result<RuntimeHost> {
        #[cfg(windows)]
        let module = unsafe { GetModuleHandleW(wide("GameAssembly.dll").as_ptr()) };
        #[cfg(target_os = "android")]
        let module = crate::android_native::loaded_module("libil2cpp.so")?;
        if module.is_null() {
            bail!("当前进程没有加载 GameAssembly.dll（本程序必须注入到游戏进程里运行）");
        }
        let mut api_count = 0;
        macro_rules! count {
            () => {
                api_count += 1;
            };
        }
        let api = Api {
            domain_get: {
                count!();
                api_fn!(module, "il2cpp_domain_get", FnDomainGet)
            },
            domain_assembly_open: {
                count!();
                api_fn!(module, "il2cpp_domain_assembly_open", FnDomainAssemblyOpen)
            },
            domain_get_assemblies: {
                count!();
                api_fn!(
                    module,
                    "il2cpp_domain_get_assemblies",
                    FnDomainGetAssemblies
                )
            },
            assembly_get_image: {
                count!();
                api_fn!(module, "il2cpp_assembly_get_image", FnAssemblyGetImage)
            },
            image_get_name: {
                count!();
                api_fn!(module, "il2cpp_image_get_name", FnImageGetName)
            },
            class_from_name: {
                count!();
                api_fn!(module, "il2cpp_class_from_name", FnClassFromName)
            },
            class_get_name: {
                count!();
                api_fn!(module, "il2cpp_class_get_name", FnClassGetName)
            },
            class_get_namespace: {
                count!();
                api_fn!(module, "il2cpp_class_get_namespace", FnClassGetNamespace)
            },
            class_get_fields: {
                count!();
                api_fn!(module, "il2cpp_class_get_fields", FnClassGetFields)
            },
            class_get_type: {
                count!();
                api_fn!(module, "il2cpp_class_get_type", FnClassGetType)
            },
            class_get_method_from_name: {
                count!();
                api_fn!(
                    module,
                    "il2cpp_class_get_method_from_name",
                    FnClassGetMethodFromName
                )
            },
            field_get_name: {
                count!();
                api_fn!(module, "il2cpp_field_get_name", FnFieldGetName)
            },
            field_get_offset: {
                count!();
                api_fn!(module, "il2cpp_field_get_offset", FnFieldGetOffset)
            },
            field_get_flags: {
                count!();
                api_fn!(module, "il2cpp_field_get_flags", FnFieldGetFlags)
            },
            field_get_type: {
                count!();
                api_fn!(module, "il2cpp_field_get_type", FnFieldGetType)
            },
            type_get_name: {
                count!();
                api_fn!(module, "il2cpp_type_get_name", FnTypeGetName)
            },
            field_get_value: {
                count!();
                api_fn!(module, "il2cpp_field_get_value", FnFieldGetValue)
            },
            field_set_value: {
                count!();
                api_fn!(module, "il2cpp_field_set_value", FnFieldSetValue)
            },
            field_static_get_value: {
                count!();
                api_fn!(
                    module,
                    "il2cpp_field_static_get_value",
                    FnFieldStaticGetValue
                )
            },
            field_static_set_value: {
                count!();
                api_fn!(
                    module,
                    "il2cpp_field_static_set_value",
                    FnFieldStaticSetValue
                )
            },
            runtime_invoke: {
                count!();
                api_fn!(module, "il2cpp_runtime_invoke", FnRuntimeInvoke)
            },
            method_get_param_count: {
                count!();
                api_fn!(
                    module,
                    "il2cpp_method_get_param_count",
                    FnMethodGetParamCount
                )
            },
            method_get_return_type: {
                count!();
                api_fn!(
                    module,
                    "il2cpp_method_get_return_type",
                    FnMethodGetReturnType
                )
            },
            method_get_flags: unsafe { resolve(module, "il2cpp_method_get_flags") }
                .ok()
                .map(|p| unsafe { std::mem::transmute::<*mut c_void, FnMethodGetFlags>(p) }),
            string_new: {
                count!();
                api_fn!(module, "il2cpp_string_new", FnStringNew)
            },
            object_new: {
                count!();
                api_fn!(module, "il2cpp_object_new", FnObjectNew)
            },
            class_from_type: {
                count!();
                api_fn!(module, "il2cpp_class_from_type", FnClassFromType)
            },
            class_value_size: {
                count!();
                api_fn!(module, "il2cpp_class_value_size", FnClassValueSize)
            },
            class_is_valuetype: {
                count!();
                api_fn!(module, "il2cpp_class_is_valuetype", FnClassIsValueType)
            },
            object_unbox: {
                count!();
                api_fn!(module, "il2cpp_object_unbox", FnObjectUnbox)
            },
            string_chars: {
                count!();
                api_fn!(module, "il2cpp_string_chars", FnStringChars)
            },
            #[cfg(target_os = "android")]
            string_length: {
                count!();
                api_fn!(module, "il2cpp_string_length", FnStringLength)
            },
            #[cfg(target_os = "android")]
            type_get_type: {
                count!();
                api_fn!(module, "il2cpp_type_get_type", FnTypeGetType)
            },
            thread_attach: {
                count!();
                api_fn!(module, "il2cpp_thread_attach", FnThreadAttach)
            },
            thread_current: {
                count!();
                api_fn!(module, "il2cpp_thread_current", FnThreadCurrent)
            },
            thread_detach: {
                count!();
                api_fn!(module, "il2cpp_thread_detach", FnThreadDetach)
            },
            free: unsafe { resolve(module, "il2cpp_free") }
                .ok()
                .map(|p| unsafe { std::mem::transmute::<*mut c_void, FnFree>(p) }),
        };
        #[cfg(target_os = "android")]
        if unsafe { (api.domain_get)() }.is_null() {
            bail!("IL2CPP domain 尚未初始化；请等待客户端自身初始化完成");
        }
        let _ = API.set(api);
        let host = RuntimeHost {
            #[cfg(windows)]
            module,
            #[cfg(target_os = "android")]
            module: crate::android_native::module_base(module)? as Ptr,
            api,
            api_count,
            attached: OnceLock::new(),
            #[cfg(windows)]
            hooks: Mutex::new(HashMap::new()),
        };
        #[cfg(target_os = "android")]
        host.domain()?;
        Ok(host)
    }

    /// 当前进程里没有 Windows 实现。
    #[cfg(not(any(windows, target_os = "android")))]
    pub fn attach() -> Result<RuntimeHost> {
        bail!("RuntimeHost 只在 Windows 上实现")
    }

    /// 关键一步是 `il2cpp_set_data_dir`：单独加载时 GameAssembly 默认去
    /// `<cwd>\Data\Metadata\global-metadata.dat` 找元数据，不设置会 init 失败。
    ///
    /// 必须在最终会持续服务管道的那个线程上调用（`il2cpp_init` 会把当前线程当成
    /// 主线程）。
    #[cfg(windows)]
    pub fn load_and_init(dll: &std::path::Path) -> Result<RuntimeHost> {
        let dir = dll
            .parent()
            .with_context(|| format!("{} 没有父目录", dll.display()))?;
        let dir_wide = wide(&dir.to_string_lossy());
        unsafe {
            SetDllDirectoryW(dir_wide.as_ptr());
        }
        let dll_wide = wide(&dll.to_string_lossy());
        let module = unsafe { LoadLibraryW(dll_wide.as_ptr()) };
        if module.is_null() {
            bail!(
                "LoadLibraryW({}) 失败：{}",
                dll.display(),
                std::io::Error::last_os_error()
            );
        }
        let host = RuntimeHost::attach()?;

        // 官方客户端布局：<游戏目录>\Arknights_Data\il2cpp_data\Metadata\global-metadata.dat
        let il2cpp_data = dir.join("Arknights_Data").join("il2cpp_data");
        let data_dir = if il2cpp_data.is_dir() {
            il2cpp_data
        } else {
            dir.to_path_buf()
        };
        let set_data_dir: unsafe extern "system" fn(*const c_char) =
            unsafe { std::mem::transmute(resolve(module, "il2cpp_set_data_dir")?) };
        let init: unsafe extern "system" fn(*const c_char) =
            unsafe { std::mem::transmute(resolve(module, "il2cpp_init")?) };
        let data = cstr(&data_dir.to_string_lossy())?;
        let version = cstr("v4.0.30319")?;
        unsafe {
            set_data_dir(data.as_ptr());
            init(version.as_ptr());
        }
        if unsafe { (host.api.domain_get)() }.is_null() {
            bail!(
                "il2cpp_init 之后 domain 仍为空（元数据路径：{}）",
                data_dir.display()
            );
        }
        Ok(host)
    }

    #[cfg(not(any(windows, target_os = "android")))]
    pub fn load_and_init(_dll: &std::path::Path) -> Result<RuntimeHost> {
        bail!("RuntimeHost 只在 Windows 上实现")
    }

    /// 把桥 DLL 加载进当前进程：`DllMain` 会起自己的服务线程（验证注入载体路径）。
    ///
    /// 调用前当前进程必须已经加载 `GameAssembly.dll`（`load_and_init` 之后即可）；
    /// 管道名用环境变量 `DTNEXT_IL2CPP_PIPE` 指定，未设置时用 [`crate::DEFAULT_PIPE`]。
    #[cfg(windows)]
    pub fn load_bridge_dll(dll: &std::path::Path) -> Result<()> {
        let path = wide(&dll.to_string_lossy());
        let module = unsafe { LoadLibraryW(path.as_ptr()) };
        if module.is_null() {
            bail!("加载桥 DLL 失败：{}", dll.display());
        }
        Ok(())
    }

    #[cfg(not(any(windows, target_os = "android")))]
    pub fn load_bridge_dll(_dll: &std::path::Path) -> Result<()> {
        bail!("RuntimeHost 只在 Windows 上实现")
    }

    #[cfg(target_os = "android")]
    pub fn load_and_init(_dll: &std::path::Path) -> Result<RuntimeHost> {
        bail!("Android 桥仅附着游戏已初始化的 libil2cpp.so，不支持独立初始化")
    }

    #[cfg(target_os = "android")]
    pub fn load_bridge_dll(_dll: &std::path::Path) -> Result<()> {
        bail!("Android 桥应由授权载体加载 libil2cpp_bridge.so")
    }

    /// 在 `near` 附近分配可执行内存：搬移 RIP 相对指令要求跳板离原方法 < 2 GiB。
    #[cfg(windows)]
    pub(super) unsafe fn alloc_near(near: usize, size: usize) -> Option<usize> {
        const GRANULARITY: usize = 0x10000;
        for step in 1..=32i64 {
            for delta in [step * 0x1000000, -step * 0x1000000] {
                let hint = near as i64 + delta;
                if hint < 0x10000 {
                    continue;
                }
                let hint = (hint as usize) & !(GRANULARITY - 1);
                let memory = unsafe {
                    VirtualAlloc(
                        hint as *mut c_void,
                        size,
                        MEM_COMMIT | MEM_RESERVE,
                        PAGE_EXECUTE_READWRITE,
                    )
                };
                if memory.is_null() {
                    continue;
                }
                if (memory as usize).abs_diff(near) < 0x7000_0000 {
                    return Some(memory as usize);
                }
                unsafe {
                    VirtualFree(memory, 0, MEM_RELEASE);
                }
            }
        }
        let memory = unsafe {
            VirtualAlloc(
                std::ptr::null_mut(),
                size,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_EXECUTE_READWRITE,
            )
        };
        (!memory.is_null()).then_some(memory as usize)
    }

    pub(super) fn domain(&self) -> Result<Ptr> {
        let domain = unsafe { (self.api.domain_get)() };
        if domain.is_null() {
            bail!("il2cpp_domain_get() 返回空（IL2CPP 还没初始化）");
        }
        // Android serves more than one native thread. thread_attach is per-thread,
        // so an instance-wide OnceLock cannot stand in for a thread attachment.
        #[cfg(target_os = "android")]
        attach_current_thread(&self.api, domain)?;
        #[cfg(target_os = "android")]
        self.attached.get_or_init(|| ());
        Ok(domain)
    }

    #[cfg(windows)]
    pub(super) fn attach_scope(&self) -> Result<owned_thread::Scope> {
        let registration = scope_api(&self.api)?;
        self.attached.get_or_init(|| ());
        Ok(registration)
    }

    /// 往代码页写字节（见 [`patch_code`]）。
    #[cfg(windows)]
    pub(super) unsafe fn write_code(&self, address: usize, bytes: &[u8]) -> Result<()> {
        unsafe { patch_code(address, bytes) }
    }

    fn image_name(&self, image: Ptr) -> String {
        unsafe {
            let p = (self.api.image_get_name)(image);
            if p.is_null() {
                String::new()
            } else {
                std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        }
    }

    pub(super) fn class_name(&self, class: Ptr) -> String {
        unsafe {
            let name = (self.api.class_get_name)(class);
            let ns = (self.api.class_get_namespace)(class);
            let name = if name.is_null() {
                "?".to_string()
            } else {
                std::ffi::CStr::from_ptr(name)
                    .to_string_lossy()
                    .into_owned()
            };
            let ns = if ns.is_null() {
                String::new()
            } else {
                std::ffi::CStr::from_ptr(ns).to_string_lossy().into_owned()
            };
            if ns.is_empty() {
                name
            } else {
                format!("{ns}.{name}")
            }
        }
    }

    pub(super) fn type_kind(&self, ty: Ptr) -> TypeKind {
        if ty.is_null() {
            return TypeKind::Unknown;
        }
        // Il2CppType v29 x64：data u64 @0、attrs u16 @8、type u8 @10。
        #[cfg(windows)]
        let raw = unsafe { *(ty as *const u8).add(10) };
        #[cfg(target_os = "android")]
        let raw = unsafe { (self.api.type_get_type)(ty) as u8 };
        kind_from_il2cpp(raw)
    }

    /// `Il2CppType*` → 类指针（引用类型与值类型都适用）。
    fn class_of_type(&self, ty: Ptr) -> Result<Ptr> {
        let class = unsafe { (self.api.class_from_type)(ty) };
        if class.is_null() {
            bail!("无法从 Il2CppType {ty:p} 解析出类");
        }
        Ok(class)
    }

    /// 值类型的实例字节数（`il2cpp_class_value_size` 只回大小，对齐值丢弃）。
    fn value_class_size(&self, class: Ptr) -> Result<usize> {
        let mut align = 0u32;
        let size = unsafe { (self.api.class_value_size)(class, &mut align) } as usize;
        if size == 0 || size > (1 << 20) {
            bail!("值类型 {} 的大小异常：{size}", self.class_name(class));
        }
        Ok(size)
    }

    /// 字段/返回值类型的字节数：基础类型查表，值类型与泛型实例去运行时问。
    pub(super) fn size_of_type(&self, ty: Ptr) -> Result<usize> {
        let kind = self.type_kind(ty);
        if let Some(size) = kind.size() {
            return Ok(size);
        }
        let class = self.class_of_type(ty)?;
        if unsafe { (self.api.class_is_valuetype)(class) } {
            self.value_class_size(class)
        } else {
            // 泛型实例可能是引用类型（`List<int>` 等），按对象指针处理。
            Ok(8)
        }
    }

    fn type_name(&self, ty: Ptr) -> String {
        if ty.is_null() {
            return "?".to_string();
        }
        unsafe {
            let p = (self.api.type_get_name)(ty);
            if p.is_null() {
                return "?".to_string();
            }
            let name = std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned();
            if let Some(free) = self.api.free {
                free(p as Ptr);
            }
            name
        }
    }

    pub(super) fn read_bytes(&self, address: Ptr, len: usize) -> Vec<u8> {
        let mut bytes = vec![0u8; len];
        if !address.is_null() && len > 0 {
            unsafe {
                std::ptr::copy_nonoverlapping(address as *const u8, bytes.as_mut_ptr(), len);
            }
        }
        bytes
    }

    pub(super) fn read_il2cpp_string(&self, object: Ptr) -> Result<String> {
        if object.is_null() {
            bail!("字符串对象指针为空");
        }
        // Il2CppString: Il2CppObject(16B) + length i32 @16 + chars @20。
        #[cfg(windows)]
        let length = {
            let len = self.read_bytes(object, 20);
            i32::from_le_bytes(len[16..20].try_into().expect("4 bytes"))
        };
        #[cfg(target_os = "android")]
        let length = unsafe { (self.api.string_length)(object) };
        if !(0..=1_000_000).contains(&length) {
            bail!("字符串长度异常：{length}");
        }
        let chars = unsafe { (self.api.string_chars)(object) };
        if chars.is_null() {
            return Ok(String::new());
        }
        let mut buffer = vec![0u16; length as usize];
        unsafe {
            std::ptr::copy_nonoverlapping(chars, buffer.as_mut_ptr(), length as usize);
        }
        Ok(String::from_utf16_lossy(&buffer))
    }

    pub(super) fn class_iterate(&self, namespace: &str, name: &str, image: Option<&str>) -> Option<Ptr> {
        let domain = self.domain().ok()?;
        let ns = cstr(namespace).ok()?;
        let cn = cstr(name).ok()?;
        if let Some(image_filter) = image {
            let mut count = 0usize;
            let assemblies = unsafe { (self.api.domain_get_assemblies)(domain, &mut count) };
            if !assemblies.is_null() {
                for i in 0..count {
                    let assembly = unsafe { *assemblies.add(i) };
                    if assembly.is_null() {
                        continue;
                    }
                    let img = unsafe { (self.api.assembly_get_image)(assembly) };
                    if img.is_null() {
                        continue;
                    }
                    let image_name = self.image_name(img);
                    if !image_name
                        .to_ascii_lowercase()
                        .starts_with(&image_filter.to_ascii_lowercase())
                    {
                        continue;
                    }
                    let class =
                        unsafe { (self.api.class_from_name)(img, ns.as_ptr(), cn.as_ptr()) };
                    if !class.is_null() {
                        return Some(class);
                    }
                }
            }
            let trimmed = image_filter.trim_end_matches(".dll");
            let asm_name = cstr(trimmed).ok()?;
            let assembly = unsafe { (self.api.domain_assembly_open)(domain, asm_name.as_ptr()) };
            if !assembly.is_null() {
                let img = unsafe { (self.api.assembly_get_image)(assembly) };
                if !img.is_null() {
                    let class =
                        unsafe { (self.api.class_from_name)(img, ns.as_ptr(), cn.as_ptr()) };
                    if !class.is_null() {
                        return Some(class);
                    }
                }
            }
            None
        } else {
            let mut count = 0usize;
            let assemblies = unsafe { (self.api.domain_get_assemblies)(domain, &mut count) };
            if !assemblies.is_null() {
                for i in 0..count {
                    let assembly = unsafe { *assemblies.add(i) };
                    if assembly.is_null() {
                        continue;
                    }
                    let img = unsafe { (self.api.assembly_get_image)(assembly) };
                    if img.is_null() {
                        continue;
                    }
                    let class =
                        unsafe { (self.api.class_from_name)(img, ns.as_ptr(), cn.as_ptr()) };
                    if !class.is_null() {
                        return Some(class);
                    }
                }
            }
            None
        }
    }

    pub(super) fn field_info(&self, field: Ptr) -> FieldInfo {
        let ty = unsafe { (self.api.field_get_type)(field) };
        let name = unsafe {
            let p = (self.api.field_get_name)(field);
            if p.is_null() {
                String::new()
            } else {
                std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        };
        let flags = unsafe { (self.api.field_get_flags)(field) };
        FieldInfo {
            name,
            offset: unsafe { (self.api.field_get_offset)(field) },
            is_static: flags & FIELD_STATIC != 0,
            kind: self.type_kind(ty),
            type_name: self.type_name(ty),
        }
    }

    pub(super) fn field_pointer(&self, class: Ptr, name: &str) -> Result<Option<Ptr>> {
        let mut iter: Ptr = std::ptr::null_mut();
        loop {
            let field = unsafe { (self.api.class_get_fields)(class, &mut iter) };
            if field.is_null() {
                return Ok(None);
            }
            let field_name = unsafe {
                let p = (self.api.field_get_name)(field);
                if p.is_null() {
                    String::new()
                } else {
                    std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
                }
            };
            if field_name == name {
                return Ok(Some(field));
            }
        }
    }

    pub(super) fn instance_value(&self, field: Ptr, object: Ptr) -> Result<Vec<u8>> {
        let ty = unsafe { (self.api.field_get_type)(field) };
        let size = self
            .size_of_type(ty)
            .with_context(|| format!("字段类型 {} 的大小无法确定", self.type_name(ty)))?;
        #[cfg(target_os = "android")]
        {
            let mut bytes = vec![0u8; size];
            unsafe { (self.api.field_get_value)(object, field, bytes.as_mut_ptr().cast()) };
            return Ok(bytes);
        }
        #[cfg(windows)]
        {
            // 与写路径同理：`il2cpp_field_get_value` 在独立宿主里同样会 ACCESS_VIOLATION，
            // 直接按 `object + field_get_offset` 读内存。Boehm GC 不移动对象，读是安全的。
            let offset = unsafe { (self.api.field_get_offset)(field) };
            if offset < 0 {
                bail!("字段 {field:p} 的 offset 是负数（{offset}），不能按实例字段读");
            }
            let address = (object as usize)
                .checked_add(offset as usize)
                .with_context(|| format!("对象 {object:p} + offset {offset:#x} 溢出"))?;
            let mut bytes = vec![0u8; size];
            unsafe {
                std::ptr::copy_nonoverlapping(address as *const u8, bytes.as_mut_ptr(), size);
            }
            Ok(bytes)
        }
    }

    pub(super) fn instance_store(&self, field: Ptr, object: Ptr, bytes: &[u8]) -> Result<usize> {
        let ty = unsafe { (self.api.field_get_type)(field) };
        let size = self
            .size_of_type(ty)
            .with_context(|| format!("字段类型 {} 的大小无法确定", self.type_name(ty)))?;
        if bytes.len() != size {
            bail!("字节数不匹配：字段需要 {size} 字节，给了 {}", bytes.len());
        }
        #[cfg(target_os = "android")]
        {
            // Use IL2CPP's field API so managed references receive the runtime's
            // GC write barrier. Never infer GC safety from a non-moving collector.
            let mut value = bytes.to_vec();
            unsafe { (self.api.field_set_value)(object, field, value.as_mut_ptr().cast()) };
            return Ok(size);
        }
        #[cfg(windows)]
        {
            // 不走 `il2cpp_field_set_value`：它会调用 GC 的写屏障，而在「独立宿主」
            // （LoadLibrary + il2cpp_init，没有游戏主循环/Unity 线程上下文）里实测会
            // ACCESS_VIOLATION（0xC0000005）。IL2CPP 用的 Boehm GC 不移动对象，直接按
            // `object + field_get_offset` 写内存是安全的，也是同类工具（Il2CppDumper/
            // MelonLoader 一类）常用做法。静态字段仍走 `field_static_set_value`。
            let offset = unsafe { (self.api.field_get_offset)(field) };
            if offset < 0 {
                bail!("字段 {field:p} 的 offset 是负数（{offset}），不能按实例字段写");
            }
            let address = (object as usize)
                .checked_add(offset as usize)
                .with_context(|| format!("对象 {object:p} + offset {offset:#x} 溢出"))?;
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), address as *mut u8, size);
            }
            Ok(size)
        }
    }

    pub(super) fn static_value(&self, field: Ptr) -> Result<Vec<u8>> {
        let ty = unsafe { (self.api.field_get_type)(field) };
        let size = self
            .size_of_type(ty)
            .with_context(|| format!("静态字段类型 {} 的大小无法确定", self.type_name(ty)))?;
        let mut bytes = vec![0u8; size.max(8)];
        unsafe {
            (self.api.field_static_get_value)(field, bytes.as_mut_ptr() as *mut c_void);
        }
        bytes.truncate(size);
        Ok(bytes)
    }

    pub(super) fn static_store(&self, field: Ptr, bytes: &[u8]) -> Result<usize> {
        let ty = unsafe { (self.api.field_get_type)(field) };
        let size = self
            .size_of_type(ty)
            .with_context(|| format!("静态字段类型 {} 的大小无法确定", self.type_name(ty)))?;
        if bytes.len() != size {
            bail!("字节数不匹配：字段需要 {size} 字节，给了 {}", bytes.len());
        }
        let mut buffer = vec![0u8; size.max(8)];
        buffer[..size].copy_from_slice(bytes);
        unsafe {
            (self.api.field_static_set_value)(field, buffer.as_mut_ptr() as *mut c_void);
        }
        Ok(size)
    }
}

use super::*;

impl<H: Host> Bridge<H> {
    pub(super) fn find_class(&self, request: &Request) -> Result<serde_json::Value> {
        let name = request.name.as_deref().context("缺少 name（类型名）")?;
        let namespace = request.namespace.as_deref().unwrap_or("");
        let image = request.image.as_deref();
        match self.host.find_class(image, namespace, name)? {
            Some(class) => Ok(json!({
                "class": format!("{class:#x}"),
                "namespace": namespace,
                "name": name,
            })),
            None => bail!("找不到类型 {namespace}.{name}（image={image:?}）"),
        }
    }

    pub(super) fn fields(&self, request: &Request) -> Result<serde_json::Value> {
        let class = self.class_arg(request)?;
        let fields = self.host.list_fields(class)?;
        Ok(json!({
            "class": format!("{class:#x}"),
            "count": fields.len(),
            "fields": fields.iter().map(field_json).collect::<Vec<_>>(),
        }))
    }

    pub(super) fn find_field(&self, request: &Request) -> Result<serde_json::Value> {
        let class = self.class_arg(request)?;
        let field = request.field.as_deref().context("缺少 field")?;
        match self.host.find_field(class, field)? {
            Some((pointer, info)) => {
                let mut value = field_json(&info);
                if let Some(obj) = value.as_object_mut() {
                    obj.insert("pointer".into(), json!(format!("{pointer:#x}")));
                }
                Ok(value)
            }
            None => bail!("类 {class:#x} 上找不到字段 {field}"),
        }
    }

    pub(super) fn read_field(&self, request: &Request) -> Result<serde_json::Value> {
        let class = self.class_arg(request)?;
        let field = request.field.as_deref().context("缺少 field")?;
        match self.host.read_field(class, field, request.object)? {
            Some(value) => {
                let mut out = json!({
                    "class": format!("{class:#x}"),
                    "field": field,
                    "static": request.object.is_none(),
                    "kind": value.kind,
                    "bytes": hex_encode(&value.bytes),
                    "size": value.bytes.len(),
                });
                if let Some(text) = value.text {
                    out["value"] = json!(text);
                }
                if let Some(object) = value.object {
                    out["object"] = json!(format!("{object:#x}"));
                }
                Ok(out)
            }
            None => bail!("类 {class:#x} 上找不到字段 {field}"),
        }
    }

    pub(super) fn write_field(&self, request: &Request) -> Result<serde_json::Value> {
        let class = self.class_arg(request)?;
        let field = request.field.as_deref().context("缺少 field")?;
        let hex = request.hex.as_deref().context("缺少 hex（十六进制字节）")?;
        let bytes = hex_decode(hex)?;
        match self
            .host
            .write_field(class, field, request.object, &bytes)?
        {
            Some(written) => Ok(json!({
                "class": format!("{class:#x}"),
                "field": field,
                "static": request.object.is_none(),
                "written": written,
            })),
            None => bail!("类 {class:#x} 上找不到字段 {field}"),
        }
    }

    pub(super) fn find_method(&self, request: &Request) -> Result<serde_json::Value> {
        let class = self.class_arg(request)?;
        let method = request.method.as_deref().context("缺少 method")?;
        let argc = request.argc.unwrap_or(0);
        match self.host.find_method(class, method, argc)? {
            Some(info) => Ok(json!({
                "class": format!("{class:#x}"),
                "method": info.name,
                "paramCount": info.param_count,
                "pointer": format!("{:#x}", info.pointer),
                "static": info.is_static,
            })),
            None => bail!("类 {class:#x} 上找不到方法 {method}/{argc}"),
        }
    }

    pub(super) fn invoke(&self, request: &Request) -> Result<serde_json::Value> {
        let class = self.class_arg(request)?;
        let method = request.method.as_deref().context("缺少 method")?;
        let args = request.parse_args()?;
        let argc = request.argc.unwrap_or(args.len() as i32);
        match self
            .host
            .invoke(class, method, argc, request.object, &args)?
        {
            Some(result) => {
                let mut out = json!({
                    "class": format!("{class:#x}"),
                    "method": method,
                    "static": request.object.is_none(),
                });
                if let Some(object) = result.object {
                    out["object"] = json!(format!("{object:#x}"));
                }
                if let Some(text) = result.text {
                    out["value"] = json!(text);
                }
                if let Some(exception) = result.exception {
                    bail!("调用 {method} 抛出托管异常：{exception}");
                }
                Ok(out)
            }
            None => bail!("类 {class:#x} 上找不到方法 {method}/{argc}"),
        }
    }

    pub(super) fn read_string(&self, request: &Request) -> Result<serde_json::Value> {
        let object = request
            .object
            .or(request.class)
            .context("缺少 object 指针")?;
        let text = self.host.read_string(object)?;
        Ok(json!({ "object": format!("{object:#x}"), "value": text }))
    }

    pub(super) fn object_new(&self, request: &Request) -> Result<serde_json::Value> {
        let class = self.class_arg(request)?;
        let object = self.host.new_object(class)?;
        Ok(json!({
            "class": format!("{class:#x}"),
            "object": format!("{object:#x}"),
        }))
    }

    pub(super) fn string_new(&self, request: &Request) -> Result<serde_json::Value> {
        // `string_new` 用 `name` 字段承载文本（缺省空串）。
        let text = request.name.as_deref().unwrap_or("");
        let object = self.host.new_string(text)?;
        Ok(json!({
            "text": text,
            "object": format!("{object:#x}"),
        }))
    }

    /// 读一个对象的全部字段（标量给值、字符串给文本、引用给指针）。
    ///
    /// 典型用法：`hook_capture` 拿到 `PlayerData` 实例后，一次读出 30 个字段；
    /// 再把 `m_data` 的指针传给下一条 `read_object` 读 `PlayerDataModel`。
    pub(super) fn read_object(&self, request: &Request) -> Result<serde_json::Value> {
        let class = self.class_arg(request)?;
        let object = request.object;
        let fields = self.host.list_fields(class)?;
        let mut rows = Vec::with_capacity(fields.len());
        for field in &fields {
            let value = self.host.read_field(class, &field.name, object)?;
            rows.push(json!({
                "name": field.name,
                "offset": format!("{:#x}", field.offset),
                "static": field.is_static,
                "kind": field.kind,
                "type": field.type_name,
                "bytes": value.as_ref().map(|value| hex_encode(&value.bytes)),
                "value": value.as_ref().and_then(|value| value.text.clone()),
                "object": value
                    .as_ref()
                    .and_then(|value| value.object)
                    .map(|pointer| format!("{pointer:#x}")),
            }));
        }
        Ok(json!({
            "class": format!("{class:#x}"),
            "object": object.map(|pointer| format!("{pointer:#x}")),
            "count": rows.len(),
            "fields": rows,
        }))
    }

    pub(super) fn enemy_hp(&self, enabled: bool) -> Result<serde_json::Value> {
        #[cfg(any(windows, target_os = "android"))]
        {
            let action = if enabled { "enable" } else { "disable" };
            let code = format!(
                r#"local m=assert(DTNEXT_MANAGER_READY==1 and DTNEXT_MANAGER,'插件管理器尚未加载')
if {enabled} then assert(m:Get('battle').enabled,'请先开启战斗辅助总开关') end
local ok,err=m:SetEnabled('enemy-hp',{enabled})
assert(ok,err)
return 'enemy-hp {action}'"#
            );
            crate::runtime::lua::install(true)?;
            let pending = crate::runtime::lua::enqueue_user(code, format!("enemy-hp:{action}"))?;
            Ok(json!({"queued":true,"pending":pending,"enabledRequested":enabled}))
        }
        #[cfg(not(any(windows, target_os = "android")))]
        {
            let _ = enabled;
            bail!("enemy-hp 需要 Windows 或 Android 游戏运行时")
        }
    }
}

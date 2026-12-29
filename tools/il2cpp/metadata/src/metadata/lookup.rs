use super::*;

impl Metadata {
    pub fn type_name(&self, ty: &TypeDef) -> &str {
        self.strings()
            .get_opt(ty.name_index)
            .unwrap_or("<bad string>")
    }

    pub fn type_full_name(&self, ty: &TypeDef) -> String {
        let name = self.strings().get_lossy(ty.name_index);
        let ns = self.strings().get_lossy(ty.namespace_index);
        if ns.is_empty() {
            name
        } else {
            format!("{ns}.{name}")
        }
    }

    pub fn image_of_type_index(&self, type_index: usize) -> Option<&Image> {
        let idx = i32::try_from(type_index).ok()?;
        self.images.iter().find(|img| {
            img.type_start >= 0
                && idx >= img.type_start
                && ((idx - img.type_start) as u32) < img.type_count
        })
    }

    pub fn image_by_name(&self, name: &str) -> Option<&Image> {
        self.images
            .iter()
            .find(|img| self.strings().get_lossy(img.name_index) == name)
    }

    pub fn assembly_name(&self, asm: &Assembly) -> String {
        self.strings().get_lossy(asm.name.name_index)
    }

    /// 类型定义的字段（空区间返回空切片）。
    pub fn fields_of(&self, ty: &TypeDef) -> &[FieldDef] {
        if ty.field_count == 0 || ty.field_start < 0 {
            return &[];
        }
        let start = ty.field_start as usize;
        let end = start + ty.field_count as usize;
        &self.fields[start..end]
    }

    /// 类型定义的方法（空区间返回空切片）。
    pub fn methods_of(&self, ty: &TypeDef) -> &[MethodDef] {
        if ty.method_count == 0 || ty.method_start < 0 {
            return &[];
        }
        let start = ty.method_start as usize;
        let end = start + ty.method_count as usize;
        &self.methods[start..end]
    }

    pub fn parameters_of(&self, method: &MethodDef) -> &[ParameterDef] {
        if method.parameter_count == 0 || method.parameter_start < 0 {
            return &[];
        }
        let start = method.parameter_start as usize;
        let end = start + method.parameter_count as usize;
        &self.parameters[start.min(self.parameters.len())..end.min(self.parameters.len())]
    }

    pub fn properties_of(&self, ty: &TypeDef) -> &[PropertyDef] {
        if ty.property_count == 0 || ty.property_start < 0 {
            return &[];
        }
        let start = ty.property_start as usize;
        let end = start + ty.property_count as usize;
        &self.properties[start.min(self.properties.len())..end.min(self.properties.len())]
    }

    pub fn events_of(&self, ty: &TypeDef) -> &[EventDef] {
        if ty.event_count == 0 || ty.event_start < 0 {
            return &[];
        }
        let start = ty.event_start as usize;
        let end = start + ty.event_count as usize;
        &self.events[start.min(self.events.len())..end.min(self.events.len())]
    }

    fn full_name_index(&self) -> &NameIndex {
        self.by_full_name
            .get_or_init(|| full_names(self.strings(), &self.types, None))
    }

    pub fn find_type(&self, full_name: &str) -> Option<&TypeDef> {
        self.find_type_index(full_name).map(|i| &self.types[i])
    }

    pub fn find_type_index(&self, full_name: &str) -> Option<usize> {
        if let Some(cache) = &self.persistent {
            return cache.lookup(self, full_name).into_iter().next();
        }
        self.full_name_index()
            .get(full_name)
            .and_then(|idxs| idxs.first().copied())
    }

    pub fn find_types_exact(&self, full_name: &str) -> Vec<&TypeDef> {
        if let Some(cache) = &self.persistent {
            return cache
                .lookup(self, full_name)
                .into_iter()
                .map(|i| &self.types[i])
                .collect();
        }
        self.full_name_index()
            .get(full_name)
            .map(|idxs| idxs.iter().map(|&i| &self.types[i]).collect())
            .unwrap_or_default()
    }

    pub fn find_types(&self, needle: &str) -> Vec<&TypeDef> {
        let needle = needle.to_ascii_lowercase();
        self.types
            .iter()
            .filter(|ty| {
                self.type_full_name(ty)
                    .to_ascii_lowercase()
                    .contains(&needle)
            })
            .collect()
    }

    pub fn find_methods<'a>(&'a self, needle: &str, ty: Option<&'a TypeDef>) -> Vec<MethodRef<'a>> {
        let needle = needle.to_ascii_lowercase();
        let mut out = Vec::new();
        match ty {
            Some(declaring_type) => {
                for method in self.methods_of(declaring_type) {
                    if self
                        .method_name(method)
                        .to_ascii_lowercase()
                        .contains(&needle)
                    {
                        out.push(MethodRef {
                            declaring_type,
                            method,
                        });
                    }
                }
            }
            None => {
                for declaring_type in &self.types {
                    for method in self.methods_of(declaring_type) {
                        if self
                            .method_name(method)
                            .to_ascii_lowercase()
                            .contains(&needle)
                        {
                            out.push(MethodRef {
                                declaring_type,
                                method,
                            });
                        }
                    }
                }
            }
        }
        out
    }

    pub fn find_fields<'a>(&'a self, needle: &str, ty: Option<&'a TypeDef>) -> Vec<FieldRef<'a>> {
        let needle = needle.to_ascii_lowercase();
        let mut out = Vec::new();
        match ty {
            Some(declaring_type) => {
                for field in self.fields_of(declaring_type) {
                    if self
                        .field_name(field)
                        .to_ascii_lowercase()
                        .contains(&needle)
                    {
                        out.push(FieldRef {
                            declaring_type,
                            field,
                        });
                    }
                }
            }
            None => {
                for declaring_type in &self.types {
                    for field in self.fields_of(declaring_type) {
                        if self
                            .field_name(field)
                            .to_ascii_lowercase()
                            .contains(&needle)
                        {
                            out.push(FieldRef {
                                declaring_type,
                                field,
                            });
                        }
                    }
                }
            }
        }
        out
    }

    pub fn method_name(&self, method: &MethodDef) -> &str {
        self.strings()
            .get_opt(method.name_index)
            .unwrap_or("<bad string>")
    }

    pub fn field_name(&self, field: &FieldDef) -> &str {
        self.strings()
            .get_opt(field.name_index)
            .unwrap_or("<bad string>")
    }

    pub fn parameter_name(&self, param: &ParameterDef) -> &str {
        self.strings()
            .get_opt(param.name_index)
            .unwrap_or("<bad string>")
    }

    pub fn property_name(&self, prop: &PropertyDef) -> &str {
        self.strings()
            .get_opt(prop.name_index)
            .unwrap_or("<bad string>")
    }

    pub fn event_name(&self, event: &EventDef) -> &str {
        self.strings()
            .get_opt(event.name_index)
            .unwrap_or("<bad string>")
    }
}

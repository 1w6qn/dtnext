use super::*;

impl<'a> RuntimeView<'a> {
    pub fn type_name(&self, metadata: &Metadata, type_index: i32) -> String {
        self.resolved_name(metadata, type_index)
            .unwrap_or_else(|_| "<unresolved>".into())
    }

    /// 未解析的复合类型保留具体原因，不用占位文本填充缺失的泛型实参。
    pub fn resolved_name(&self, metadata: &Metadata, index: i32) -> NameResult {
        self.resolved_name_ref(metadata, index).map(str::to_owned)
    }

    /// 借用当前视图缓存的名字，批量查询和序列化时无需复制字符串。
    pub fn resolved_name_ref(
        &self,
        metadata: &Metadata,
        index: i32,
    ) -> std::result::Result<&str, &'static str> {
        let slot = usize::try_from(index).map_err(|_| "invalid_type_index")?;
        self.type_name_cache
            .get(slot)
            .ok_or("type_unreadable")?
            .get_or_init(|| self.type_name_inner(metadata, index, 0, &mut 4096, false))
            .as_deref()
            .map_err(|&reason| reason)
    }

    /// Include declaring classes for nested data records with the same short name.
    pub fn declaration_name(
        &self,
        md: &Metadata,
        def: &crate::TypeDef,
        depth: usize,
    ) -> NameResult {
        if depth > 32 {
            return Err("declaring_type_depth");
        }
        if def.declaring_type_index < 0 {
            return Ok(md.type_full_name(def));
        }
        let parent = self
            .read_type(def.declaring_type_index as u32)
            .ok()
            .and_then(|ty| ty.type_definition_index())
            .and_then(|idx| md.types().get(idx))
            .ok_or("missing_declaring_type")?;
        Ok(format!(
            "{}.{}",
            self.declaration_name(md, parent, depth + 1)?,
            md.type_name(def)
        ))
    }

    pub fn qualified_type_name(&self, metadata: &Metadata, index: i32) -> NameResult {
        self.type_name_inner(metadata, index, 0, &mut 4096, true)
    }

    fn type_name_inner(
        &self,
        md: &Metadata,
        index: i32,
        depth: usize,
        budget: &mut usize,
        qualified: bool,
    ) -> NameResult {
        *budget = budget.checked_sub(1).ok_or("type_complexity")?;
        if depth > 16 {
            return Err("type_depth");
        }
        let ty = self
            .read_type(u32::try_from(index).map_err(|_| "invalid_type_index")?)
            .map_err(|_| "type_unreadable")?;
        let mut nested = |ptr| {
            self.type_name_inner(
                md,
                self.type_index_from_pointer(ptr)
                    .ok_or("nested_type_missing")?,
                depth + 1,
                budget,
                qualified,
            )
        };
        let pointer = |rva: u32, offset: u32| {
            self.pe
                .read_pointer_at_rva(rva.checked_add(offset).ok_or("type_overflow")?)
                .map_err(|_| "type_unreadable")
        };
        let address = |ptr| self.pe.pointer_to_rva(ptr).ok_or("invalid_type_address");
        Ok(match ty.kind {
            type_kind::CLASS | type_kind::VALUETYPE => {
                let def = ty
                    .type_definition_index()
                    .and_then(|idx| md.types().get(idx))
                    .ok_or("definition_missing")?;
                if qualified {
                    return self.declaration_name(md, def, depth);
                }
                let name = md.string(def.name_index).map_err(|_| "invalid_name")?;
                let namespace = md
                    .string(def.namespace_index)
                    .map_err(|_| "invalid_namespace")?;
                if namespace.is_empty() {
                    name.to_owned()
                } else {
                    let mut full = String::with_capacity(namespace.len() + 1 + name.len());
                    full.push_str(namespace);
                    full.push('.');
                    full.push_str(name);
                    full
                }
            }
            type_kind::VAR | type_kind::MVAR => {
                let param = md
                    .generic_parameters()
                    .get(ty.data as u32 as usize)
                    .ok_or("generic_parameter_missing")?;
                md.string(param.name_index)
                    .map_err(|_| "invalid_name")?
                    .to_owned()
            }
            type_kind::SZARRAY => format!("{}[]", nested(ty.data)?),
            type_kind::PTR => format!("{}*", nested(ty.data)?),
            type_kind::BYREF => format!("{}&", nested(ty.data)?),
            type_kind::ARRAY => {
                let array = address(ty.data)?;
                let rank = self
                    .pe
                    .read_at_rva(array.checked_add(8).ok_or("type_overflow")?, 1)
                    .map_err(|_| "array_rank")?[0];
                if !(1..=32).contains(&rank) {
                    return Err("array_rank");
                }
                let shape = if rank == 1 {
                    "*".to_owned()
                } else {
                    ",".repeat(rank as usize - 1)
                };
                format!("{}[{shape}]", nested(pointer(array, 0)?)?)
            }
            type_kind::GENERICINST => {
                let generic = address(ty.data)?;
                let base = nested(pointer(generic, 0)?)?;
                let instance = address(pointer(generic, 8)?)?;
                let argc = self
                    .pe
                    .read_u32_at_rva(instance)
                    .map_err(|_| "generic_arity")?;
                if !(1..=255).contains(&argc) {
                    return Err("generic_arity");
                }
                let argv = address(pointer(instance, 8)?)?;
                let mut name = base;
                name.push('<');
                for i in 0..argc {
                    if i > 0 {
                        name.push_str(", ");
                    }
                    name.push_str(&nested(pointer(argv, i * 8)?)?);
                }
                name.push('>');
                name
            }
            type_kind::FNPTR | type_kind::CMOD_REQD | type_kind::CMOD_OPT | type_kind::INTERNAL => {
                return Err("unsupported_type")
            }
            kind => type_kind::name(kind).ok_or("unknown_type")?.to_owned(),
        })
    }
}

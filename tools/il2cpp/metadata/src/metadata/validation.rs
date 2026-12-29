use super::*;

impl Metadata {
    /// 元数据里引用到的最大 `Il2CppType` 下标 + 1（即 `types` 表大小的下界）。
    pub fn max_type_index_plus_one(&self) -> i32 {
        let mut max = 0i32;
        for ty in &self.types {
            for idx in [
                ty.byval_type_index,
                ty.declaring_type_index,
                ty.parent_type_index,
                ty.element_type_index,
            ] {
                max = max.max(idx.saturating_add(1));
            }
        }
        for field in &self.fields {
            max = max.max(field.type_index.saturating_add(1));
        }
        for method in &self.methods {
            max = max.max(method.return_type.saturating_add(1));
        }
        for param in &self.parameters {
            max = max.max(param.type_index.saturating_add(1));
        }
        for event in &self.events {
            max = max.max(event.type_index.saturating_add(1));
        }
        max
    }

    pub fn summary(&self) -> Summary {
        Summary {
            version: self.version(),
            file_size: self.data.len(),
            header_size: 8 + self.header.sections.len() * 8,
            images: self.images.len(),
            assemblies: self.assemblies.len(),
            types: self.types.len(),
            methods: self.methods.len(),
            fields: self.fields.len(),
            parameters: self.parameters.len(),
            properties: self.properties.len(),
            events: self.events.len(),
            generic_containers: self.generic_containers.len(),
            generic_parameters: self.generic_parameters.len(),
            string_pool_bytes: self.strings().len(),
        }
    }

    pub fn validate(&self) -> Vec<String> {
        let mut issues = Vec::new();
        let field_sum: usize = self.types.iter().map(|t| t.field_count as usize).sum();
        let method_sum: usize = self.types.iter().map(|t| t.method_count as usize).sum();
        if field_sum != self.fields.len() {
            issues.push(format!(
                "字段计数总和 {field_sum} != fields 区段记录数 {}",
                self.fields.len()
            ));
        }
        if method_sum != self.methods.len() {
            issues.push(format!(
                "方法计数总和 {method_sum} != methods 区段记录数 {}",
                self.methods.len()
            ));
        }
        let mut bad_table = 0usize;
        let mut bad_row = 0usize;
        // 每个镜像内 token 低位应互不重复且落在 1..=type_count。
        let mut rows_by_image: Vec<std::collections::HashSet<u32>> = (0..self.images.len())
            .map(|_| std::collections::HashSet::new())
            .collect();
        for (idx, ty) in self.types.iter().enumerate() {
            if (ty.token >> 24) != 0x02 {
                bad_table += 1;
                continue;
            }
            let Some(img_pos) = self.images.iter().position(|img| {
                img.type_start >= 0
                    && idx as i32 >= img.type_start
                    && ((idx as i32 - img.type_start) as u32) < img.type_count
            }) else {
                continue;
            };
            let row = ty.token & 0x00ff_ffff;
            let count = self.images[img_pos].type_count;
            if row == 0 || row > count {
                bad_row += 1;
            } else if !rows_by_image[img_pos].insert(row) {
                bad_row += 1;
            }
        }
        if bad_table > 0 {
            issues.push(format!("{bad_table} 个类型的 token 高字节不是 0x02"));
        }
        if bad_row > 0 {
            issues.push(format!(
                "{bad_row} 个类型的 token 低位越界或在同一镜像内重复"
            ));
        }
        issues
    }
}

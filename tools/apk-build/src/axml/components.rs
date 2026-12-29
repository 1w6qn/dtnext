use super::*;

pub(super) fn build_component(
    pool: &mut StringPool,
    android_namespace: u32,
    component: &ComponentSpec,
) -> Vec<Vec<u8>> {
    let tag_index = pool.add(component.kind.tag()) as u32;

    let mut attributes: Vec<(u32, &'static str, AttrValue)> = vec![
        (ATTR_NAME, "name", AttrValue::String(component.name.clone())),
        (
            ATTR_EXPORTED,
            "exported",
            AttrValue::Bool(component.exported),
        ),
    ];
    if let Some(authorities) = &component.authorities {
        attributes.push((
            ATTR_AUTHORITIES,
            "authorities",
            AttrValue::String(authorities.clone()),
        ));
    }
    if let Some(init_order) = component.init_order {
        attributes.push((ATTR_INIT_ORDER, "initOrder", AttrValue::Int(init_order)));
    }
    if let Some(theme) = component.theme {
        attributes.push((ATTR_THEME, "theme", AttrValue::Reference(theme)));
    }
    // Reference implementation sorts attributes by resource id (theme sorts
    // before name, which is why activities put `theme` first).
    attributes.sort_by_key(|(resource_id, _, _)| *resource_id);

    let mut encoded_attributes: Vec<Vec<u8>> = Vec::with_capacity(attributes.len());
    for (_, attribute_name, value) in &attributes {
        let name_index = pool.add(attribute_name) as u32;
        let (raw_value, type_byte, data) = match value {
            AttrValue::String(text) => {
                let index = pool.add(text) as u32;
                (index, data_type::STRING, index)
            }
            AttrValue::Reference(id) => (NO_INDEX, data_type::REFERENCE, *id),
            AttrValue::Int(value) => (NO_INDEX, data_type::INT_DEC, *value),
            AttrValue::Bool(value) => (NO_INDEX, data_type::INT_BOOLEAN, u32::from(*value)),
        };
        let mut attribute = Vec::with_capacity(20);
        attribute.extend_from_slice(&android_namespace.to_le_bytes());
        attribute.extend_from_slice(&name_index.to_le_bytes());
        attribute.extend_from_slice(&raw_value.to_le_bytes());
        attribute.extend_from_slice(&8u16.to_le_bytes());
        attribute.push(0); // res0
        attribute.push(type_byte);
        attribute.extend_from_slice(&data.to_le_bytes());
        encoded_attributes.push(attribute);
    }

    let count = encoded_attributes.len();
    let mut start = Vec::with_capacity(36 + 20 * count);
    start.extend_from_slice(&RES_XML_START_ELEMENT_TYPE.to_le_bytes());
    start.extend_from_slice(&16u16.to_le_bytes());
    start.extend_from_slice(&((36 + 20 * count) as u32).to_le_bytes());
    start.extend_from_slice(&0u32.to_le_bytes()); // lineNumber
    start.extend_from_slice(&NO_INDEX.to_le_bytes()); // comment
    start.extend_from_slice(&NO_INDEX.to_le_bytes()); // namespace
    start.extend_from_slice(&tag_index.to_le_bytes());
    start.extend_from_slice(&20u16.to_le_bytes()); // attributeStart
    start.extend_from_slice(&20u16.to_le_bytes()); // attributeSize
    start.extend_from_slice(&(count as u16).to_le_bytes());
    start.extend_from_slice(&0u16.to_le_bytes()); // idIndex
    start.extend_from_slice(&0u16.to_le_bytes()); // classIndex
    start.extend_from_slice(&0u16.to_le_bytes()); // styleIndex
    for attribute in encoded_attributes {
        start.extend_from_slice(&attribute);
    }

    let mut end = Vec::with_capacity(24);
    end.extend_from_slice(&RES_XML_END_ELEMENT_TYPE.to_le_bytes());
    end.extend_from_slice(&16u16.to_le_bytes());
    end.extend_from_slice(&24u32.to_le_bytes());
    end.extend_from_slice(&0u32.to_le_bytes()); // lineNumber
    end.extend_from_slice(&NO_INDEX.to_le_bytes()); // comment
    end.extend_from_slice(&NO_INDEX.to_le_bytes()); // namespace
    end.extend_from_slice(&tag_index.to_le_bytes());

    vec![start, end]
}

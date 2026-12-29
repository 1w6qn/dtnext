use serde::Serialize;

#[derive(Default)]
pub struct Catalog {
    pub content_hash: Option<String>,
    pub activities: Vec<CatalogEntry>,
    pub pools: Vec<CatalogEntry>,
    pub pool_image_index: Option<serde_json::Value>,
    pub items: Vec<CatalogEntry>,
}

impl Catalog {
    pub(crate) fn entries(&self, module: &str) -> Option<&[CatalogEntry]> {
        match module {
            "activities" => Some(&self.activities),
            "pools" => Some(&self.pools),
            "items" => Some(&self.items),
            _ => None,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogEntry {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub starts_at: Option<i64>,
    pub ends_at: Option<i64>,
    pub rewards_until: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pool_data: Option<serde_json::Value>,
}

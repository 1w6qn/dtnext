use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserAccountsConfig {
    pub store_path: String,
    pub pepper_env: String,
    #[serde(default)]
    pub provisioned_only: bool,
    #[serde(default)]
    pub gateway_url: String,
    #[serde(default)]
    pub gateway_token_env: String,
    pub agreement_version: u64,
    #[serde(default = "managed_identity_required")]
    pub require_identity: bool,
}
fn managed_identity_required() -> bool {
    true
}

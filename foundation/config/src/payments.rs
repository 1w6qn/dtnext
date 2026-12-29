use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalPayConfig {
    pub notify_base_url: String,
    pub access_token_env: String,
    /// 键为商品位 ID；值为经营者明确核准的 CNY 分。
    pub prices_cents: std::collections::BTreeMap<String, i64>,
    pub wechat: Option<WechatPayConfig>,
    pub alipay: Option<AlipayConfig>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WechatPayConfig {
    pub app_id: String,
    pub mch_id: String,
    pub merchant_serial: String,
    pub private_key_file: String,
    pub platform_key_id: String,
    pub platform_public_key_file: String,
    pub api_v3_key_env: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlipayConfig {
    pub app_id: String,
    pub seller_id: String,
    pub private_key_file: String,
    pub alipay_public_key_file: String,
    #[serde(default)]
    pub sandbox: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PurchaseRestrictions {
    pub shop: std::collections::BTreeSet<String>,
    pub gacha: std::collections::BTreeSet<String>,
}

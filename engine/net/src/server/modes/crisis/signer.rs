use std::sync::LazyLock;
use std::time::Duration;

use dtnext_contract::request::CrisisV1BattleStartRequest;
use serde::Deserialize;
use url::{Host, Url};
use zeroize::Zeroizing;

static SIGNER: LazyLock<Result<Signer, &'static str>> = LazyLock::new(Signer::open);

struct Signer {
    client: reqwest::Client,
    endpoint: Url,
    token: Zeroizing<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SignedBattle {
    result: i64,
    battle_id: String,
    sign: String,
}

impl Signer {
    fn open() -> Result<Self, &'static str> {
        const MISSING: &str = "未配置危机合约 V1 战斗签名服务";
        const INVALID: &str = "危机合约 V1 战斗签名服务配置无效";
        let endpoint = std::env::var("DTNEXT_CRISIS_V1_SIGNER_URL").map_err(|_| MISSING)?;
        let endpoint = Url::parse(&endpoint).map_err(|_| INVALID)?;
        let loopback = match endpoint.host() {
            Some(Host::Ipv4(ip)) => ip.is_loopback(),
            Some(Host::Ipv6(ip)) => ip.is_loopback(),
            _ => false,
        };
        if !(endpoint.scheme() == "https" || (endpoint.scheme() == "http" && loopback))
            || !endpoint.has_host()
            || !endpoint.username().is_empty()
            || endpoint.password().is_some()
            || endpoint.query().is_some()
            || endpoint.fragment().is_some()
        {
            return Err(INVALID);
        }
        let token = Zeroizing::new(
            std::env::var("DTNEXT_CRISIS_V1_SIGNER_TOKEN").map_err(|_| MISSING)?,
        );
        if !(32..=512).contains(&token.len()) || !token.bytes().all(|c| c.is_ascii_graphic()) {
            return Err(INVALID);
        }
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(8))
            .build()
            .map_err(|_| INVALID)?;
        Ok(Self { client, endpoint, token })
    }
}

// 由授权服务按对应版本签名。必须先取得本次战斗号的签名，再向分片投递开战命令。
pub(super) async fn sign(
    battle_id: &str,
    seed: &str,
    req: &CrisisV1BattleStartRequest,
) -> Result<String, &'static str> {
    const UNAVAILABLE: &str = "危机合约 V1 战斗签名服务不可用";
    const INVALID: &str = "危机合约 V1 战斗签名响应无效";
    let signer = SIGNER.as_ref().map_err(|&msg| msg)?;
    let mut response = signer
        .client
        .post(signer.endpoint.clone())
        .bearer_auth(signer.token.as_str())
        .json(&serde_json::json!({
            "battleId": battle_id,
            "seed": seed,
            "stageId": req.stage_id,
            "stageType": req.stage_type,
            "startTs": req.start_ts,
            "rune": req.rune,
        }))
        .send()
        .await
        .map_err(|_| UNAVAILABLE)?;
    if !response.status().is_success() {
        return Err(UNAVAILABLE);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| UNAVAILABLE)? {
        if body.len().saturating_add(chunk.len()) > 16 * 1024 {
            return Err(INVALID);
        }
        body.extend_from_slice(&chunk);
    }
    let reply: SignedBattle = serde_json::from_slice(&body).map_err(|_| INVALID)?;
    if reply.result != 0 || reply.battle_id != battle_id || reply.sign.trim().is_empty() {
        return Err(INVALID);
    }
    Ok(reply.sign)
}

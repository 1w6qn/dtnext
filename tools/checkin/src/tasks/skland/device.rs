use super::{md5, request, Account, Client};
use aes::cipher::{block_padding::Pkcs7, BlockEncrypt, BlockEncryptMut, KeyInit, KeyIvInit};
use anyhow::{ensure, Context as _, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use chrono::Local;
use des::Des;
use flate2::{write::GzEncoder, Compression};
use rsa::{pkcs8::DecodePublicKey, Pkcs1v15Encrypt, RsaPublicKey};
use serde_json::{json, Value};
use std::{env, io::Write, time::Duration};

pub(super) fn id(
    account: &Account,
    state: &mut Value,
    notes: &mut Vec<String>,
    http: &Client,
) -> Result<String> {
    let configured = env::var("CHECKIN_SKLAND_DID")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            account.config["skland"]["deviceId"]
                .as_str()
                .map(str::to_owned)
        });
    if let Some(id) = configured.filter(|s| !s.trim().is_empty()) {
        return Ok(id.trim().to_owned());
    }
    let online = env::var("CHECKIN_SKLAND_SM").as_deref() != Ok("0");
    let cached = state["sklandDeviceId"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if let Some(id) = &cached {
        if !online || state["sklandDeviceIdSource"] != "fallback" {
            return Ok(id.clone());
        }
    }
    let mut issued = None;
    if online {
        match register(http) {
            Ok(id) => issued = Some(id),
            Err(e) => notes.push(format!("森空岛设备注册失败，使用本地固定 ID（{e}）")),
        }
    }
    state["sklandDeviceIdSource"] = json!(if issued.is_some() { "sm" } else { "fallback" });
    let id = issued.or(cached).unwrap_or_else(|| {
        format!(
            "B{}",
            md5(format!("skland-did:{}:{}", account.salt, account.key))
        )
    });
    state["sklandDeviceId"] = json!(id);
    Ok(id)
}

fn uuid() -> String {
    let mut b = rand::random::<[u8; 16]>();
    b[6] = (b[6] & 15) | 64;
    b[8] = (b[8] & 63) | 128;
    let s = hex::encode(b);
    format!(
        "{}-{}-{}-{}-{}",
        &s[..8],
        &s[8..12],
        &s[12..16],
        &s[16..20],
        &s[20..]
    )
}

fn fields(profile: &Value) -> Value {
    let mut data = json!({});
    for (name, v) in profile.as_object().unwrap() {
        let (alias, key): (&str, &[u8; 8]) = match name.as_str() {
            "appId" => ("xx", b"uy7mzc4h"),
            "canvas" => ("yk", b"snrn887t"),
            "clientSize" => ("zx", b"cpmjjgsu"),
            "organization" => ("dp", b"78moqjfc"),
            "os" => ("pj", b"je6vk6t4"),
            "platform" => ("gm", b"pakxhcd2"),
            "plugins" => ("kq", b"v51m3pzl"),
            "pmf" => ("vw", b"2mdeslu3"),
            "referer" => ("ab", b"y7bmrjlc"),
            "res" => ("hf", b"whxqm2a7"),
            "rtype" => ("lo", b"x8o2h2bl"),
            "sdkver" => ("sc", b"9q3dcxp2"),
            "status" => ("an", b"2jbrxxw4"),
            "subVersion" => ("ns", b"eo3i2puh"),
            "svm" => ("qr", b"fzj3kaeh"),
            "time" => ("nb", b"q2t3odsk"),
            "timezone" => ("as", b"1uv05lj5"),
            "tn" => ("py", b"x9nzj1bp"),
            "trees" => ("pi", b"acfs0xo4"),
            "ua" => ("bj", b"k92crp1t"),
            "url" => ("cf", b"y95hjkoo"),
            "vpw" => ("ca", b"r9924ab5"),
            _ => {
                data[name] = v.clone();
                continue;
            }
        };
        let mut bytes = super::text(v).into_bytes();
        bytes.resize(bytes.len() + 8 - bytes.len() % 8, 0);
        let cipher = Des::new(key.into());
        for block in bytes.chunks_exact_mut(8) {
            cipher.encrypt_block(block.into());
        }
        data[alias] = json!(STANDARD.encode(bytes));
    }
    data
}

fn register(http: &Client) -> Result<String> {
    const ORG: &str = "UWXspnCCJN4sfYlNfqps";
    let now = Local::now();
    let id = uuid();
    let rsa=RsaPublicKey::from_public_key_der(&STANDARD.decode("MIGfMA0GCSqGSIb3DQEBAQUAA4GNADCBiQKBgQCmxMNr7n8ZeT0tE1R9j/mPixoinPkeM+k4VGIn/s0k7N5rJAfnZ0eMER+QhwFvshzo0LNmeUkpR8uIlU/GEVr8mN28sKmwd2gpygqj0ePnBmOW4v0ZVwbSYK+izkhVFk2V/doLoMbWy6b+UnA8mkjvg0iYWRByfRsK2gdl7llqCwIDAQAB")?)?;
    let ep =
        STANDARD.encode(rsa.encrypt(&mut rand::rngs::OsRng, Pkcs1v15Encrypt, id.as_bytes())?);
    let value = format!("{}{}00", now.format("%Y%m%d%H%M%S"), md5(&id));
    let smid = format!("{value}{}0", &md5(format!("smsk_web_{value}"))[..14]);
    let mut profile = json!({
        "plugins":"","ua":format!("DoctorateNext/{}",env!("CARGO_PKG_VERSION")),"canvas":"",
        "timezone":-now.offset().local_minus_utc()/60,"platform":env::consts::OS,
        "url":"https://www.skland.com/","referer":"","res":"","clientSize":"","status":"0011",
        "vpw":uuid(),"svm":now.timestamp_millis(),"trees":uuid(),"pmf":now.timestamp_millis(),
        "protocol":102,"organization":ORG,"appId":"default","os":"web","version":"3.0.0",
        "sdkver":"3.0.0","box":"","rtype":"all","smid":smid,"subVersion":"1.0.0","time":0
    });
    let mut keys: Vec<_> = profile.as_object().unwrap().keys().collect();
    keys.sort();
    let tn = keys
        .into_iter()
        .map(|k| {
            profile[k]
                .as_i64()
                .map(|n| (n * 10000).to_string())
                .unwrap_or_else(|| super::text(&profile[k]))
        })
        .collect::<String>();
    profile["tn"] = json!(md5(tn));
    let plain = fields(&profile)
        .to_string()
        .replace("\":", "\": ")
        .replace("\",\"", "\", \"");
    let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
    gzip.write_all(plain.as_bytes())?;
    let mut packed = gzip.finish()?;
    packed[9] = 19;
    let mut bytes = STANDARD.encode(packed).into_bytes();
    let n = bytes.len();
    bytes.resize(n + 16, 0);
    let key = md5(&id);
    let aes =
        cbc::Encryptor::<aes::Aes128>::new_from_slices(&key.as_bytes()[..16], b"0102030405060708")?;
    let data = hex::encode(
        aes.encrypt_padded_mut::<Pkcs7>(&mut bytes, n)
            .map_err(|_| anyhow::anyhow!("设备注册编码失败"))?,
    );
    let r=request(http.post("https://fp-it.portal101.cn/deviceprofile/v4").timeout(Duration::from_secs(10))
        .json(&json!({"appId":"default","compress":2,"data":data,"encode":5,"ep":ep,"organization":ORG,"os":"web"})),"森空岛设备注册")?;
    ensure!(r["code"] == 1100, "未获得森空岛设备 ID");
    let issued = r["detail"]["deviceId"]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("缺少设备 ID")?;
    Ok(format!("B{issued}"))
}

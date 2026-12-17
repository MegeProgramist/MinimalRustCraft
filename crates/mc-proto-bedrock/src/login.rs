//! Bedrock Login connection-request parsing (offline mode, no signature
//! verification). Extracts display name, UUID, client P-384 public key and
//! device info from the JWT chain / OIDC token / client-data token.

#[cfg(test)]
use base64::Engine;
use serde_json::Value;
use thiserror::Error;
use uuid::Uuid;

use crate::crypto::decode_jwt;
use crate::handshake::parse_client_public_key;

#[derive(Debug, Error)]
pub enum LoginError {
    #[error("login request is malformed: {0}")]
    Malformed(&'static str),
    #[error("login request JSON error: {0}")]
    Json(String),
    #[error("client public key is invalid: {0}")]
    PublicKey(String),
}

#[derive(Debug, Clone)]
pub struct BedrockLogin {
    pub name: String,
    pub uuid: [u8; 16],
    pub public_key_der: Vec<u8>,
    pub xuid: String,
    pub device_id: String,
    pub device_os: i32,
    pub skin_width: i32,
    pub skin_height: i32,
}

#[cfg(test)]
fn b64_json(value: &Value) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(value.to_string())
}

fn parse_chain(chain_json: &[u8]) -> Result<(Vec<String>, Option<String>), LoginError> {
    let root: Value =
        serde_json::from_slice(chain_json).map_err(|e| LoginError::Json(e.to_string()))?;
    let mut tokens = Vec::new();
    let mut oidc_token = None;
    let certificate = match root.get("Certificate") {
        Some(Value::String(inner)) => {
            serde_json::from_str::<Value>(inner).map_err(|e| LoginError::Json(e.to_string()))?
        }
        Some(Value::Object(obj)) => Value::Object(obj.clone()),
        _ => root.clone(),
    };
    if let Some(Value::Array(chain)) = certificate.get("chain") {
        for token in chain {
            if let Some(s) = token.as_str() {
                tokens.push(s.to_owned());
            }
        }
    }
    if let Some(Value::String(token)) = root.get("Token") {
        if !token.is_empty() {
            oidc_token = Some(token.clone());
        }
    }
    Ok((tokens, oidc_token))
}

fn payloads_for(tokens: &[String]) -> Vec<(Value, Value)> {
    let mut out = Vec::new();
    for token in tokens {
        if let Ok(jwt) = decode_jwt(token) {
            out.push(jwt);
        }
    }
    out
}

fn find_key_string(
    oidc: &Option<Value>,
    chain: &[(Value, Value)],
    raw: &Option<Value>,
) -> Option<String> {
    let non_empty = |v: Option<&Value>| -> Option<String> {
        v.and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    if let Some(oidc) = oidc {
        if let Some(cpk) = non_empty(oidc.get("cpk")) {
            return Some(cpk);
        }
    }
    let mut key = None;
    if let Some((header, _)) = chain.first() {
        if let Some(x5u) = non_empty(header.get("x5u")) {
            key = Some(x5u);
        }
    }
    for (_, payload) in chain {
        if let Some(k) = non_empty(payload.get("identityPublicKey")) {
            key = Some(k);
        }
    }
    if let Some(raw) = raw {
        if let Some(k) = non_empty(raw.get("identityPublicKey")) {
            key = Some(k);
        }
        if let Some(k) = non_empty(raw.get("cpk")) {
            key = Some(k);
        }
        if let Some(k) = non_empty(raw.get("ClientPublicKey")) {
            key = Some(k);
        }
    }
    key
}

fn extract_name(raw: &Option<Value>, chain: &[(Value, Value)], oidc: &Option<Value>) -> String {
    let mut name = None;
    if let Some(raw) = raw {
        if let Some(s) = raw.get("ThirdPartyName").and_then(Value::as_str) {
            if !s.trim().is_empty() {
                name = Some(s.to_owned());
            }
        }
    }
    if name.is_none() {
        for (_, payload) in chain.iter().rev() {
            if let Some(s) = payload
                .get("extraData")
                .and_then(|e| e.get("DisplayName"))
                .and_then(Value::as_str)
            {
                if !s.trim().is_empty() {
                    name = Some(s.to_owned());
                    break;
                }
            }
        }
    }
    if name.is_none() {
        if let Some(oidc) = oidc {
            if let Some(s) = oidc.get("xname").and_then(Value::as_str) {
                if !s.trim().is_empty() {
                    name = Some(s.to_owned());
                }
            }
        }
    }
    let raw_name = name.unwrap_or_else(|| "Player".to_owned());
    let cleaned: String = raw_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(16)
        .collect();
    if cleaned.is_empty() {
        "Player".to_owned()
    } else {
        cleaned
    }
}

fn parse_uuid_str(value: Option<&str>) -> Option<[u8; 16]> {
    value
        .and_then(|s| Uuid::parse_str(s.trim()).ok())
        .map(|u| u.into_bytes())
}

/// Parse the `Connection Request` blob from a `Login` packet.
pub fn parse_login_request(data: &[u8]) -> Result<BedrockLogin, LoginError> {
    if data.is_empty() {
        return Err(LoginError::Malformed("empty connection request"));
    }
    // Modern format: int32 LE chain_len, chain JSON, int32 LE raw_len, raw token.
    let mut chain_json: Option<&[u8]> = None;
    let mut raw_token = String::new();
    if data.len() >= 8 {
        let chain_len = i32::from_le_bytes(data[0..4].try_into().expect("4 bytes"));
        if chain_len > 0 {
            let chain_end = 4usize + chain_len as usize;
            if chain_end + 4 <= data.len() {
                let raw_len =
                    i32::from_le_bytes(data[chain_end..chain_end + 4].try_into().expect("4 bytes"));
                if raw_len > 0 && chain_end + 4 + raw_len as usize <= data.len() {
                    chain_json = Some(&data[4..chain_end]);
                    raw_token = String::from_utf8_lossy(
                        &data[chain_end + 4..chain_end + 4 + raw_len as usize],
                    )
                    .into_owned();
                }
            }
        }
    }
    // Fallback: the whole request is JSON (legacy variants).
    if chain_json.is_none() {
        if data.iter().copied().next() == Some(b'{') {
            chain_json = Some(data);
        } else {
            return Err(LoginError::Malformed("invalid connection request framing"));
        }
    }

    let (tokens, oidc_token_str) = parse_chain(chain_json.expect("chain set"))?;
    let chain = payloads_for(&tokens);
    if chain.is_empty() && oidc_token_str.is_none() {
        return Err(LoginError::Malformed("login request has no JWT chain"));
    }
    let oidc = oidc_token_str.and_then(|t| decode_jwt(&t).ok().map(|(_, p)| p));
    let raw_payload = if raw_token.is_empty() {
        None
    } else {
        decode_jwt(&raw_token).ok().map(|(_, p)| p)
    };

    let key_string = find_key_string(&oidc, &chain, &raw_payload)
        .ok_or(LoginError::Malformed("no client public key found"))?;
    let public_key_der =
        parse_client_public_key(&key_string).map_err(|e| LoginError::PublicKey(e.to_string()))?;

    let name = extract_name(&raw_payload, &chain, &oidc);

    let mut uuid = None;
    if let Some(raw) = &raw_payload {
        uuid = parse_uuid_str(raw.get("SelfSignedId").and_then(Value::as_str));
    }
    if uuid.is_none() {
        for (_, payload) in chain.iter().rev() {
            if let Some(extra) = payload.get("extraData") {
                uuid = parse_uuid_str(extra.get("Identity").and_then(Value::as_str));
                if uuid.is_some() {
                    break;
                }
            }
            if let Some(oidc) = &oidc {
                uuid = parse_uuid_str(oidc.get("leguuid").and_then(Value::as_str));
            }
        }
    }
    let uuid = uuid.unwrap_or_else(|| mc_core_offline_uuid(&name));

    let device_id = raw_payload
        .as_ref()
        .and_then(|raw| raw.get("DeviceId"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let device_os = raw_payload
        .as_ref()
        .and_then(|raw| raw.get("DeviceOS"))
        .and_then(Value::as_i64)
        .unwrap_or(0) as i32;
    let skin_width = raw_payload
        .as_ref()
        .and_then(|raw| raw.get("SkinImageWidth"))
        .and_then(Value::as_i64)
        .unwrap_or(0) as i32;
    let skin_height = raw_payload
        .as_ref()
        .and_then(|raw| raw.get("SkinImageHeight"))
        .and_then(Value::as_i64)
        .unwrap_or(0) as i32;
    let mut xuid = String::new();
    if let Some(raw) = &raw_payload {
        if let Some(v) = raw.get("XUID").and_then(Value::as_str) {
            xuid = v.to_owned();
        }
    }
    if xuid.is_empty() {
        if let Some(oidc) = &oidc {
            if let Some(v) = oidc.get("xid").and_then(Value::as_str) {
                xuid = v.to_owned();
            }
        }
    }

    Ok(BedrockLogin {
        name,
        uuid,
        public_key_der,
        xuid,
        device_id,
        device_os,
        skin_width,
        skin_height,
    })
}

/// Offline UUID for Bedrock players without a self-signed identity: MD5 v3 of
/// "Bedrock:<name>" (same construction as Java offline UUIDs).
fn mc_core_offline_uuid(name: &str) -> [u8; 16] {
    let mut input = Vec::with_capacity(8 + name.len());
    input.extend_from_slice(b"Bedrock:");
    input.extend_from_slice(name.as_bytes());
    let mut hash = md5(&input);
    hash[6] = (hash[6] & 0x0f) | 0x30;
    hash[8] = (hash[8] & 0x3f) | 0x80;
    hash
}

fn md5(input: &[u8]) -> [u8; 16] {
    // Small self-contained MD5 (Bedrock offline UUIDs only).
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];
    let mut message = input.to_vec();
    let bit_len = (input.len() as u64).wrapping_mul(8);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_le_bytes());
    let (mut a0, mut b0, mut c0, mut d0) =
        (0x67452301u32, 0xefcdab89u32, 0x98badcfeu32, 0x10325476u32);
    for chunk in message.as_chunks::<64>().0 {
        let mut m = [0u32; 16];
        for (i, word) in m.iter_mut().enumerate() {
            *word = u32::from_le_bytes(chunk[i * 4..i * 4 + 4].try_into().unwrap());
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | (!b & d), i),
                16..=31 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let f = f.wrapping_add(a).wrapping_add(K[i]).wrapping_add(m[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(f.rotate_left(S[i]));
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&a0.to_le_bytes());
    out[4..8].copy_from_slice(&b0.to_le_bytes());
    out[8..12].copy_from_slice(&c0.to_le_bytes());
    out[12..16].copy_from_slice(&d0.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::handshake::HandshakeKeys;
    use p384::elliptic_curve::rand_core::OsRng;
    use p384::pkcs8::EncodePublicKey;
    use p384::SecretKey;

    fn fake_jwt(header: Value, payload: Value) -> String {
        format!("{}.{}.{}", b64_json(&header), b64_json(&payload), "c2ln")
    }

    #[test]
    fn parses_framed_legacy_login() {
        let client_secret = SecretKey::random(&mut OsRng);
        let der = client_secret
            .public_key()
            .to_public_key_der()
            .unwrap()
            .as_bytes()
            .to_vec();
        let key_b64 = base64::engine::general_purpose::STANDARD.encode(&der);
        let chain_token = fake_jwt(
            serde_json::json!({"alg": "ES384", "x5u": key_b64}),
            serde_json::json!({
                "identityPublicKey": key_b64,
                "extraData": {"DisplayName": "Steve", "Identity": "11111111-2222-3333-4444-555555555555"}
            }),
        );
        let chain = serde_json::json!({"chain": [chain_token]});
        let chain_bytes = serde_json::to_vec(&chain).unwrap();
        let uid = Uuid::parse_str("aaaaaaaa-bbbb-3ccc-8ddd-eeeeeeeeeeee").unwrap();
        let raw = fake_jwt(
            serde_json::json!({"alg": "ES384"}),
            serde_json::json!({
                "ThirdPartyName": "Alex_99",
                "SelfSignedId": uid.to_string(),
                "DeviceId": "device-1",
                "DeviceOS": 7,
                "SkinImageWidth": 64,
                "SkinImageHeight": 32
            }),
        );
        let mut data = Vec::new();
        data.extend_from_slice(&(chain_bytes.len() as i32).to_le_bytes());
        data.extend_from_slice(&chain_bytes);
        data.extend_from_slice(&(raw.len() as i32).to_le_bytes());
        data.extend_from_slice(raw.as_bytes());
        let login = parse_login_request(&data).unwrap();
        assert_eq!(login.name, "Alex_99");
        assert_eq!(login.uuid, uid.into_bytes());
        assert_eq!(login.public_key_der, der);
        assert_eq!(login.device_id, "device-1");
        assert_eq!(login.device_os, 7);
        assert_eq!(login.skin_width, 64);
    }

    #[test]
    fn parses_oidc_cpk_login() {
        let client_secret = SecretKey::random(&mut OsRng);
        let der = client_secret
            .public_key()
            .to_public_key_der()
            .unwrap()
            .as_bytes()
            .to_vec();
        let key_b64 = base64::engine::general_purpose::STANDARD.encode(&der);
        let oidc = fake_jwt(
            serde_json::json!({"alg": "ES384"}),
            serde_json::json!({"cpk": key_b64, "xname": "OidcPlayer", "xid": "12345", "leguuid": "aaaaaaaa-bbbb-3ccc-8ddd-eeeeeeeeeeee"}),
        );
        let chain_token = fake_jwt(serde_json::json!({"alg":"ES384"}), serde_json::json!({}));
        let chain = serde_json::json!({
            "Certificate": serde_json::json!({"chain": [chain_token]}).to_string(),
            "AuthenticationType": 0,
            "Token": oidc
        });
        let chain_bytes = serde_json::to_vec(&chain).unwrap();
        let raw = fake_jwt(
            serde_json::json!({}),
            serde_json::json!({"ThirdPartyName": "OidcPlayer"}),
        );
        let mut data = Vec::new();
        data.extend_from_slice(&(chain_bytes.len() as i32).to_le_bytes());
        data.extend_from_slice(&chain_bytes);
        data.extend_from_slice(&(raw.len() as i32).to_le_bytes());
        data.extend_from_slice(raw.as_bytes());
        let login = parse_login_request(&data).unwrap();
        assert_eq!(login.name, "OidcPlayer");
        assert_eq!(login.xuid, "12345");
        assert_eq!(login.public_key_der, der);
        let _ = HandshakeKeys::generate().unwrap();
    }
}

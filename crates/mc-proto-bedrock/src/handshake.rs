//! Bedrock encryption handshake: P-384 ECDH + ES384 JWT + SHA-256 key
//! derivation. Signature verification of client chains is intentionally
//! skipped: this core runs in offline mode only.

use base64::Engine;
use p384::ecdsa::signature::Signer;
use p384::ecdsa::{Signature, SigningKey};
use p384::elliptic_curve::rand_core::OsRng;
use p384::pkcs8::{DecodePublicKey, EncodePublicKey};
use p384::{PublicKey, SecretKey};
use sha2::{Digest, Sha256};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum HandshakeError {
    #[error("crypto error: {0}")]
    Crypto(String),
    #[error("invalid base64 public key: {0}")]
    Base64(String),
    #[error("invalid client public key")]
    InvalidPublicKey,
    #[error("JWT serialization failed")]
    Jwt,
}

fn b64_url(data: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(data)
}

pub struct HandshakeKeys {
    secret: SecretKey,
    salt: [u8; 16],
}

impl HandshakeKeys {
    pub fn generate() -> Result<Self, HandshakeError> {
        let secret = SecretKey::random(&mut OsRng);
        let mut salt = [0u8; 16];
        use rand_core::RngCore;
        OsRng.fill_bytes(&mut salt);
        Ok(Self { secret, salt })
    }

    pub fn salt(&self) -> &[u8; 16] {
        &self.salt
    }

    /// Public key as base64 (standard alphabet with padding) DER SPKI, the
    /// format used in Bedrock JWT `x5u` / `identityPublicKey` fields.
    pub fn public_key_base64(&self) -> Result<String, HandshakeError> {
        let der = self
            .secret
            .public_key()
            .to_public_key_der()
            .map_err(|_| HandshakeError::Crypto("encode public key".into()))?;
        Ok(base64::engine::general_purpose::STANDARD.encode(der.as_bytes()))
    }

    /// Build the signed `ServerToClientHandshake` JWT.
    pub fn server_jwt(&self) -> Result<String, HandshakeError> {
        let public_b64 = self.public_key_base64()?;
        let header = serde_json::json!({
            "alg": "ES384",
            "x5u": public_b64,
        });
        let payload = serde_json::json!({
            "salt": base64::engine::general_purpose::STANDARD_NO_PAD.encode(self.salt),
        });
        let header_b64 = b64_url(header.to_string().as_bytes());
        let payload_b64 = b64_url(payload.to_string().as_bytes());
        let signing_input = format!("{header_b64}.{payload_b64}");
        let signing_key = SigningKey::from(&self.secret);
        let signature: Signature = signing_key.sign(signing_input.as_bytes());
        let sig_b64 = b64_url(&signature.to_bytes());
        Ok(format!("{signing_input}.{sig_b64}"))
    }

    /// Derive the 32-byte AES key: SHA-256(salt || ECDH_X(server, client)).
    pub fn derive_key(&self, client_public_der: &[u8]) -> Result<[u8; 32], HandshakeError> {
        let client_public = PublicKey::from_public_key_der(client_public_der)
            .or_else(|_| PublicKey::from_sec1_bytes(client_public_der))
            .map_err(|_| HandshakeError::InvalidPublicKey)?;
        let shared =
            p384::ecdh::diffie_hellman(self.secret.to_nonzero_scalar(), client_public.as_affine());
        let mut hasher = Sha256::new();
        hasher.update(self.salt);
        hasher.update(shared.raw_secret_bytes());
        let digest = hasher.finalize();
        let mut key = [0u8; 32];
        key.copy_from_slice(&digest);
        Ok(key)
    }
}

/// Decode a base64 public key string from Bedrock login claims. Accepts both
/// padded standard base64 (vanilla) and unpadded/url-safe variants.
pub fn decode_public_key_base64(text: &str) -> Result<Vec<u8>, HandshakeError> {
    let trimmed = text.trim();
    if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(trimmed) {
        return Ok(bytes);
    }
    if let Ok(bytes) = base64::engine::general_purpose::STANDARD_NO_PAD.decode(trimmed) {
        return Ok(bytes);
    }
    if let Ok(bytes) = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(trimmed) {
        return Ok(bytes);
    }
    if let Ok(bytes) = base64::engine::general_purpose::URL_SAFE.decode(trimmed) {
        return Ok(bytes);
    }
    Err(HandshakeError::Base64(trimmed.chars().take(32).collect()))
}

/// Parse a public key string and return its canonical DER SPKI bytes.
pub fn parse_client_public_key(text: &str) -> Result<Vec<u8>, HandshakeError> {
    let der = decode_public_key_base64(text)?;
    let key = PublicKey::from_public_key_der(&der)
        .or_else(|_| PublicKey::from_sec1_bytes(&der))
        .map_err(|_| HandshakeError::InvalidPublicKey)?;
    Ok(key
        .to_public_key_der()
        .map_err(|_| HandshakeError::InvalidPublicKey)?
        .as_bytes()
        .to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use p384::ecdsa::signature::Verifier;

    #[test]
    fn handshake_jwt_signs_and_derives_shared_key() {
        let server = HandshakeKeys::generate().unwrap();
        let client_secret = SecretKey::random(&mut OsRng);
        let client_der = client_secret
            .public_key()
            .to_public_key_der()
            .unwrap()
            .as_bytes()
            .to_vec();
        let server_key = server.derive_key(&client_der).unwrap();

        // Client side computation: ECDH(client_private, server_public).
        let server_public = server.secret.public_key();
        let shared = p384::ecdh::diffie_hellman(
            client_secret.to_nonzero_scalar(),
            server_public.as_affine(),
        );
        let mut hasher = Sha256::new();
        hasher.update(server.salt());
        hasher.update(shared.raw_secret_bytes());
        let expected: [u8; 32] = hasher.finalize().into();
        assert_eq!(server_key, expected);

        let jwt = server.server_jwt().unwrap();
        let (header, payload) = crate::crypto::decode_jwt(&jwt).unwrap();
        assert_eq!(header["alg"], "ES384");
        assert_eq!(
            payload["salt"],
            base64::engine::general_purpose::STANDARD_NO_PAD.encode(server.salt())
        );
        let x5u = header["x5u"].as_str().unwrap();
        let der = decode_public_key_base64(x5u).unwrap();
        let pubkey = PublicKey::from_public_key_der(&der).unwrap();
        assert_eq!(pubkey, server_public);

        // Verify the ES384 signature using the embedded key.
        let mut parts = jwt.split('.');
        let signing_input = format!("{}.{}", parts.next().unwrap(), parts.next().unwrap());
        let sig_bytes = decode_public_key_base64(parts.next().unwrap()).unwrap();
        let sig = Signature::from_slice(&sig_bytes).unwrap();
        let verifying = p384::ecdsa::VerifyingKey::from(&pubkey);
        verifying.verify(signing_input.as_bytes(), &sig).unwrap();

        // Public key roundtrip through login claim encoding.
        let parsed =
            parse_client_public_key(&base64::engine::general_purpose::STANDARD.encode(&client_der))
                .unwrap();
        assert_eq!(parsed, client_der);
    }
}

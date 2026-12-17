//! Bedrock application-layer security and batch framing after NetworkSettings.
//!
//! Wire facts (protocol 2259 / RakNet transport):
//! - every game batch starts with 0xFE (not compressed/encrypted);
//! - when compression is enabled the next byte is the algorithm marker
//!   (0x00 = raw DEFLATE, 0x01 = Snappy, 0xFF = uncompressed), followed by the
//!   concatenated `varuint32 length + packet` records;
//! - when encryption is enabled the bytes after 0xFE (marker + data) have an
//!   8-byte checksum appended and are XOR-ed with a continuous AES-256-CTR
//!   stream (key, IV = key[0..12] || 00 00 00 02);
//! - checksum = SHA-256(counter_le_u64 || data_after_0xfe_before_checksum || key)[0..8];
//! - both directions use the same key, with independent counters/streams.

use aes::cipher::{KeyIvInit, StreamCipher};
use aes::Aes256;
use ctr::Ctr128BE;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::Compression;
use sha2::{Digest, Sha256};
use thiserror::Error;

type Aes256Ctr = Ctr128BE<Aes256>;

pub const BATCH_HEADER: u8 = 0xFE;
pub const MARKER_DEFLATE: u8 = 0x00;
pub const MARKER_SNAPPY: u8 = 0x01;
pub const MARKER_UNCOMPRESSED: u8 = 0xFF;
const MAX_DECOMPRESSED: usize = 16 * 1024 * 1024;
const MAX_PACKETS_PER_BATCH: usize = 812;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum BatchError {
    #[error("batch is missing the 0xFE header")]
    MissingHeader,
    #[error("batch is empty")]
    EmptyBatch,
    #[error("batch is truncated")]
    Truncated,
    #[error("batch checksum mismatch")]
    BadChecksum,
    #[error("unsupported compression marker {0:#04x}")]
    UnsupportedCompression(u8),
    #[error("decompression failed: {0}")]
    Decompress(String),
    #[error("decompressed batch exceeds limit ({0} bytes)")]
    TooLarge(usize),
    #[error("batch contains too many packets")]
    TooManyPackets,
    #[error("packet length exceeds batch")]
    BadPacketLength,
    #[error("VarInt is too long")]
    VarIntTooLong,
}

pub fn encode_varuint(mut value: u32, out: &mut Vec<u8>) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

pub fn decode_varuint(data: &[u8], pos: &mut usize) -> Result<u32, BatchError> {
    let mut result: u32 = 0;
    for shift in (0..35).step_by(7) {
        let byte = *data.get(*pos).ok_or(BatchError::Truncated)?;
        *pos += 1;
        result |= u32::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(result);
        }
    }
    Err(BatchError::VarIntTooLong)
}

pub fn encode_varint(value: i32, out: &mut Vec<u8>) {
    let zigzag = ((value << 1) ^ (value >> 31)) as u32;
    encode_varuint(zigzag, out);
}

pub fn decode_varint(data: &[u8], pos: &mut usize) -> Result<i32, BatchError> {
    let raw = decode_varuint(data, pos)?;
    Ok(((raw >> 1) as i32) ^ (-((raw & 1) as i32)))
}

/// Encode a Bedrock packet (id + body) with its packet header VarUInt. Sub
/// client IDs are zero for normal clients/servers.
pub fn encode_packet_header(packet_id: u32) -> u32 {
    packet_id & 0x3ff
}

/// Encrypts/decrypts one direction of a Bedrock connection.
struct DirectionCrypto {
    stream: Aes256Ctr,
    key: [u8; 32],
    counter: u64,
}

impl DirectionCrypto {
    fn new(key: [u8; 32]) -> Self {
        let mut iv = [0u8; 16];
        iv[..12].copy_from_slice(&key[..12]);
        iv[15] = 0x02;
        Self {
            stream: Aes256Ctr::new(&key.into(), &iv.into()),
            key,
            counter: 0,
        }
    }

    fn checksum(&self, counter: u64, data: &[u8]) -> [u8; 8] {
        let mut hasher = Sha256::new();
        hasher.update(counter.to_le_bytes());
        hasher.update(data);
        hasher.update(self.key);
        let digest = hasher.finalize();
        let mut out = [0u8; 8];
        out.copy_from_slice(&digest[..8]);
        out
    }

    fn seal(&mut self, data: &mut Vec<u8>) {
        let counter = self.counter;
        self.counter = self.counter.wrapping_add(1);
        let sum = self.checksum(counter, data);
        data.extend_from_slice(&sum);
        self.stream.apply_keystream(data);
    }

    fn open(&mut self, data: &mut Vec<u8>) -> Result<(), BatchError> {
        self.stream.apply_keystream(data);
        if data.len() < 8 {
            return Err(BatchError::Truncated);
        }
        let counter = self.counter;
        self.counter = self.counter.wrapping_add(1);
        let split = data.len() - 8;
        let expected = self.checksum(counter, &data[..split]);
        if data[split..] != expected {
            return Err(BatchError::BadChecksum);
        }
        data.truncate(split);
        Ok(())
    }
}

/// Per-connection Bedrock batch codec (compression + optional encryption).
pub struct BatchCodec {
    compression_enabled: bool,
    compression_threshold: u16,
    encrypt_send: Option<DirectionCrypto>,
    encrypt_recv: Option<DirectionCrypto>,
}

impl Default for BatchCodec {
    fn default() -> Self {
        Self::new()
    }
}

impl BatchCodec {
    pub fn new() -> Self {
        Self {
            compression_enabled: false,
            compression_threshold: 256,
            encrypt_send: None,
            encrypt_recv: None,
        }
    }

    pub fn enable_compression(&mut self, threshold: u16) {
        self.compression_enabled = true;
        self.compression_threshold = threshold;
    }

    pub fn enable_encryption(&mut self, key: [u8; 32]) {
        self.encrypt_send = Some(DirectionCrypto::new(key));
        self.encrypt_recv = Some(DirectionCrypto::new(key));
    }

    pub fn encryption_enabled(&self) -> bool {
        self.encrypt_send.is_some()
    }

    /// Encode packets into one RakNet payload starting with 0xFE.
    pub fn encode(&mut self, packets: &[&[u8]]) -> Result<Vec<u8>, BatchError> {
        if packets.is_empty() {
            return Err(BatchError::EmptyBatch);
        }
        let mut batch = Vec::new();
        for packet in packets {
            encode_varuint(packet.len() as u32, &mut batch);
            batch.extend_from_slice(packet);
        }
        let mut data = Vec::with_capacity(batch.len() + 16);
        if self.compression_enabled {
            if batch.len() < usize::from(self.compression_threshold) {
                data.push(MARKER_UNCOMPRESSED);
                data.extend_from_slice(&batch);
            } else {
                data.push(MARKER_DEFLATE);
                data.extend_from_slice(&deflate(&batch)?);
            }
        } else {
            data.extend_from_slice(&batch);
        }
        if let Some(crypto) = &mut self.encrypt_send {
            crypto.seal(&mut data);
        }
        let mut wire = Vec::with_capacity(data.len() + 1);
        wire.push(BATCH_HEADER);
        wire.extend_from_slice(&data);
        Ok(wire)
    }

    /// Decode one RakNet payload (must start with 0xFE) into packet bytes.
    pub fn decode(&mut self, payload: &[u8]) -> Result<Vec<Vec<u8>>, BatchError> {
        if payload.first() != Some(&BATCH_HEADER) {
            return Err(BatchError::MissingHeader);
        }
        let mut data = payload[1..].to_vec();
        if let Some(crypto) = &mut self.encrypt_recv {
            crypto.open(&mut data)?;
        }
        let batch: Vec<u8>;
        let body: &[u8] = if self.compression_enabled {
            let (&marker, rest) = data.split_first().ok_or(BatchError::Truncated)?;
            match marker {
                MARKER_UNCOMPRESSED => &data[1..],
                MARKER_DEFLATE => {
                    batch = inflate(rest)?;
                    &batch
                }
                MARKER_SNAPPY => return Err(BatchError::UnsupportedCompression(marker)),
                other => return Err(BatchError::UnsupportedCompression(other)),
            }
        } else {
            &data
        };
        let mut packets = Vec::new();
        let mut pos = 0usize;
        while pos < body.len() {
            if packets.len() >= MAX_PACKETS_PER_BATCH {
                return Err(BatchError::TooManyPackets);
            }
            let len = decode_varuint(body, &mut pos)? as usize;
            if len == 0 || pos + len > body.len() {
                return Err(BatchError::BadPacketLength);
            }
            packets.push(body[pos..pos + len].to_vec());
            pos += len;
        }
        Ok(packets)
    }
}

fn deflate(data: &[u8]) -> Result<Vec<u8>, BatchError> {
    use std::io::Write;
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::new(6));
    encoder
        .write_all(data)
        .map_err(|e| BatchError::Decompress(e.to_string()))?;
    encoder
        .finish()
        .map_err(|e| BatchError::Decompress(e.to_string()))
}

fn inflate(data: &[u8]) -> Result<Vec<u8>, BatchError> {
    use std::io::Read;
    let decoder = DeflateDecoder::new(data);
    let mut limited = decoder.take((MAX_DECOMPRESSED + 1) as u64);
    let mut out = Vec::new();
    limited
        .read_to_end(&mut out)
        .map_err(|e| BatchError::Decompress(e.to_string()))?;
    if out.len() > MAX_DECOMPRESSED {
        return Err(BatchError::TooLarge(out.len()));
    }
    Ok(out)
}

/// Parse a Bedrock JWT into its header and payload JSON objects (no signature
/// verification; only used to extract offline identity and keys).
pub fn decode_jwt(token: &str) -> Result<(serde_json::Value, serde_json::Value), String> {
    let mut parts = token.split('.');
    let header = parts.next().ok_or("JWT missing header")?;
    let payload = parts.next().ok_or("JWT missing payload")?;
    let decode = |part: &str| -> Result<serde_json::Value, String> {
        use base64::Engine;
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(part)
            .map_err(|e| format!("base64url: {e}"))?;
        serde_json::from_slice(&bytes).map_err(|e| format!("json: {e}"))
    };
    Ok((decode(header)?, decode(payload)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varint_and_varuint_roundtrip() {
        for value in [0i32, 1, -1, 64, 300, -300, i32::MAX, i32::MIN] {
            let mut buf = Vec::new();
            encode_varint(value, &mut buf);
            let mut pos = 0;
            assert_eq!(decode_varint(&buf, &mut pos).unwrap(), value);
            assert_eq!(pos, buf.len());
        }
        for value in [0u32, 1, 127, 128, 16384, u32::MAX] {
            let mut buf = Vec::new();
            encode_varuint(value, &mut buf);
            let mut pos = 0;
            assert_eq!(decode_varuint(&buf, &mut pos).unwrap(), value);
            assert_eq!(pos, buf.len());
        }
    }

    #[test]
    fn batch_roundtrip_uncompressed_then_compressed_and_encrypted() {
        let mut sender = BatchCodec::new();
        let mut receiver = BatchCodec::new();
        let packet = [0xC1u8, 0, 0, 0x08, 0xD3]; // header 193 + BE 2259
        let wire = sender.encode(&[&packet]).unwrap();
        assert_eq!(wire[0], 0xFE);
        let decoded = receiver.decode(&wire).unwrap();
        assert_eq!(decoded, vec![packet.to_vec()]);

        // Enable compression (threshold 5 bytes).
        sender.enable_compression(5);
        receiver.enable_compression(5);
        let big = vec![7u8; 200];
        let wire = sender.encode(&[&packet, &big]).unwrap();
        assert_eq!(wire[0], 0xFE);
        assert_eq!(wire[1], MARKER_DEFLATE);
        let decoded = receiver.decode(&wire).unwrap();
        assert_eq!(decoded, vec![packet.to_vec(), big.clone()]);
        let small_wire = sender.encode(&[&[1u8, 2, 3]]).unwrap();
        assert_eq!(small_wire[1], MARKER_UNCOMPRESSED);

        // Enable encryption (same key both ways, separate directions).
        let key = [0x42u8; 32];
        sender.enable_encryption(key);
        receiver.enable_encryption(key);
        for i in 0..3u8 {
            let msg = vec![i; 64 + i as usize];
            let wire = sender.encode(&[&msg]).unwrap();
            assert_eq!(wire[0], 0xFE);
            assert_eq!(receiver.decode(&wire).unwrap(), vec![msg]);
        }
        // Tampering fails the checksum.
        let mut wire = sender.encode(&[&packet]).unwrap();
        let last = wire.len() - 1;
        wire[last] ^= 1;
        assert_eq!(receiver.decode(&wire), Err(BatchError::BadChecksum));
    }

    #[test]
    fn jwt_roundtrip_decode() {
        let mut buf = Vec::new();
        encode_varuint(1, &mut buf);
        // Just test base64url decode of hand-built token.
        use base64::Engine;
        let header =
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b"{\"alg\":\"ES384\"}");
        let payload =
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b"{\"salt\":\"abc\"}");
        let token = format!("{header}.{payload}.sig");
        let (h, p) = decode_jwt(&token).unwrap();
        assert_eq!(h["alg"], "ES384");
        assert_eq!(p["salt"], "abc");
    }
}

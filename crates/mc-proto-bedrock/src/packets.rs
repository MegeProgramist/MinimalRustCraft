//! Hand-written Bedrock 1.26.70 (protocol 2259) packet encoders/decoders for
//! the login/resource-pack phase. Field orders follow the official protocol
//! schemas for protocol 2259.

use crate::crypto::{decode_varuint, encode_varuint};

pub const ID_LOGIN: u32 = 0x01;
pub const ID_PLAY_STATUS: u32 = 0x02;
pub const ID_SERVER_TO_CLIENT_HANDSHAKE: u32 = 0x03;
pub const ID_CLIENT_TO_SERVER_HANDSHAKE: u32 = 0x04;
pub const ID_DISCONNECT: u32 = 0x05;
pub const ID_RESOURCE_PACKS_INFO: u32 = 0x06;
pub const ID_RESOURCE_PACK_STACK: u32 = 0x07;
pub const ID_RESOURCE_PACK_CLIENT_RESPONSE: u32 = 0x08;
pub const ID_REQUEST_NETWORK_SETTINGS: u32 = 193;
pub const ID_NETWORK_SETTINGS: u32 = 143;

pub const PLAY_STATUS_LOGIN_SUCCESS: i32 = 0;
pub const PLAY_STATUS_LOGIN_FAILED_CLIENT_OLD: i32 = 1;
pub const PLAY_STATUS_LOGIN_FAILED_SERVER_OLD: i32 = 2;
pub const PLAY_STATUS_PLAYER_SPAWN: i32 = 3;

pub fn put_uint16_le(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}
pub fn put_uint32_le(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}
pub fn put_int32_le(out: &mut Vec<u8>, v: i32) {
    out.extend_from_slice(&v.to_le_bytes());
}
pub fn put_int32_be(out: &mut Vec<u8>, v: i32) {
    out.extend_from_slice(&v.to_be_bytes());
}
pub fn put_uint64_le(out: &mut Vec<u8>, v: u64) {
    out.extend_from_slice(&v.to_le_bytes());
}
pub fn put_float_le(out: &mut Vec<u8>, v: f32) {
    out.extend_from_slice(&v.to_le_bytes());
}
pub fn put_double_le(out: &mut Vec<u8>, v: f64) {
    out.extend_from_slice(&v.to_le_bytes());
}
pub fn put_string(out: &mut Vec<u8>, s: &str) {
    encode_varuint(s.len() as u32, out);
    out.extend_from_slice(s.as_bytes());
}
pub fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    encode_varuint(bytes.len() as u32, out);
    out.extend_from_slice(bytes);
}

/// Build a Bedrock packet: VarUInt packet header + payload bytes.
pub fn packet(packet_id: u32, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 4);
    encode_varuint(packet_id, &mut out);
    out.extend_from_slice(body);
    out
}

/// Split a packet into its 10-bit id (plus sub-client bits) and body.
pub fn split_packet(packet: &[u8]) -> Option<(u32, &[u8])> {
    let mut pos = 0;
    let header = decode_varuint(packet, &mut pos).ok()?;
    Some((header & 0x3ff, &packet[pos..]))
}

pub fn read_string(body: &[u8], pos: &mut usize) -> Option<String> {
    let len = decode_varuint(body, pos).ok()? as usize;
    let end = pos.checked_add(len)?;
    let slice = body.get(*pos..end)?;
    *pos = end;
    std::str::from_utf8(slice).ok().map(str::to_owned)
}

pub fn encode_network_settings(threshold: u16) -> Vec<u8> {
    let mut body = Vec::new();
    put_uint16_le(&mut body, threshold);
    put_uint16_le(&mut body, 0); // algorithm: ZLib / raw DEFLATE
    body.push(0); // client throttle enabled
    body.push(0); // client throttle threshold
    put_float_le(&mut body, 0.0); // client throttle scalar
    body.push(0); // SCTP recovery profile
    packet(ID_NETWORK_SETTINGS, &body)
}

pub fn encode_server_to_client_handshake(jwt: &str) -> Vec<u8> {
    let mut body = Vec::new();
    put_string(&mut body, jwt);
    packet(ID_SERVER_TO_CLIENT_HANDSHAKE, &body)
}

pub fn encode_play_status(status: i32) -> Vec<u8> {
    let mut body = Vec::new();
    put_int32_be(&mut body, status);
    packet(ID_PLAY_STATUS, &body)
}

pub fn encode_resource_packs_info() -> Vec<u8> {
    // Required, addon packs, scripts, vibrant visuals all false.
    let mut body = vec![0u8; 4];
    // World template id and version: zero UUID + empty semver.
    put_uint64_le(&mut body, 0);
    put_uint64_le(&mut body, 0);
    put_string(&mut body, "");
    // Resource packs array.
    encode_varuint(0, &mut body);
    packet(ID_RESOURCE_PACKS_INFO, &body)
}

pub fn encode_resource_pack_stack() -> Vec<u8> {
    let mut body = Vec::new();
    body.push(0); // texture pack required
    encode_varuint(0, &mut body); // texture pack list
    put_string(&mut body, "*"); // base game version
                                // Experiments { ExperimentsEverToggled: bool, Toggles: array with uint32 size }
    body.push(0);
    put_uint32_le(&mut body, 0);
    body.push(0); // editor pack types
    packet(ID_RESOURCE_PACK_STACK, &body)
}

/// Decode a `Login` packet body: BE protocol version + connection request bytes.
pub fn decode_login_body(body: &[u8]) -> Option<(i32, &[u8])> {
    if body.len() < 5 {
        return None;
    }
    let protocol = i32::from_be_bytes(body[0..4].try_into().ok()?);
    let mut pos = 4usize;
    let len = decode_varuint(body, &mut pos).ok()? as usize;
    let end = pos.checked_add(len)?;
    let data = body.get(pos..end)?;
    Some((protocol, data))
}

/// Decode a `RequestNetworkSettings` body (protocol version BE).
pub fn decode_request_network_settings(body: &[u8]) -> Option<i32> {
    if body.len() < 4 {
        return None;
    }
    Some(i32::from_be_bytes(body[0..4].try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::encode_varint;

    #[test]
    fn handshake_packet_layouts() {
        let net = encode_network_settings(256);
        let (id, body) = split_packet(&net).unwrap();
        assert_eq!(id, ID_NETWORK_SETTINGS);
        assert_eq!(body.len(), 2 + 2 + 1 + 1 + 4 + 1);
        assert_eq!(u16::from_le_bytes([body[0], body[1]]), 256);
        assert_eq!(u16::from_le_bytes([body[2], body[3]]), 0);

        let ps = encode_play_status(PLAY_STATUS_LOGIN_SUCCESS);
        let (id, body) = split_packet(&ps).unwrap();
        assert_eq!(id, ID_PLAY_STATUS);
        assert_eq!(body, &[0, 0, 0, 0]);

        let info = encode_resource_packs_info();
        let (id, _) = split_packet(&info).unwrap();
        assert_eq!(id, ID_RESOURCE_PACKS_INFO);

        let stack = encode_resource_pack_stack();
        let (id, _) = split_packet(&stack).unwrap();
        assert_eq!(id, ID_RESOURCE_PACK_STACK);

        let login = encode_login_body_for_test(2259, b"chain-bytes");
        let (proto, data) = decode_login_body(&login).unwrap();
        assert_eq!(proto, 2259);
        assert_eq!(data, b"chain-bytes");
        assert_eq!(
            decode_request_network_settings(&2259i32.to_be_bytes()),
            Some(2259)
        );
    }

    fn encode_login_body_for_test(proto: i32, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        put_int32_be(&mut out, proto);
        put_bytes(&mut out, data);
        out
    }

    #[test]
    fn varint_roundtrip_packet_header_with_subclients() {
        let p = packet(193, &[1, 2, 3]);
        let (id, body) = split_packet(&p).unwrap();
        assert_eq!(id, 193);
        assert_eq!(body, &[1, 2, 3]);
        let mut v = Vec::new();
        encode_varint(-5, &mut v);
        let mut pos = 0;
        // sanity: signed varint helper is available for later play codecs
        assert!(crate::crypto::decode_varint(&v, &mut pos).is_ok());
    }
}

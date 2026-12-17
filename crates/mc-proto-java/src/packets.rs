//! Packet definitions for the handshake, status and login states.

use crate::codec::{split_packet, Reader, Writer};
use crate::error::{ProtocolError, Result};

pub const HANDSHAKE_SERVERBOUND_ID: i32 = 0;
pub const STATUS_REQUEST_ID: i32 = 0;
pub const STATUS_RESPONSE_ID: i32 = 0;
pub const STATUS_PING_ID: i32 = 1;
pub const STATUS_PONG_ID: i32 = 1;
pub const LOGIN_START_ID: i32 = 0;
pub const LOGIN_DISCONNECT_ID: i32 = 0;
pub const LOGIN_SUCCESS_ID: i32 = 2;
pub const LOGIN_ACKNOWLEDGED_ID: i32 = 3;

/// Why a client opened a Java connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandshakeIntent {
    Status,
    Login,
    Transfer,
}

impl TryFrom<i32> for HandshakeIntent {
    type Error = ProtocolError;

    fn try_from(value: i32) -> Result<Self> {
        match value {
            1 => Ok(Self::Status),
            2 => Ok(Self::Login),
            3 => Ok(Self::Transfer),
            other => Err(ProtocolError::UnknownIntent(other)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handshake {
    pub protocol_version: i32,
    pub server_address: String,
    pub server_port: u16,
    pub intent: HandshakeIntent,
}

impl Handshake {
    pub fn decode(body: &[u8]) -> Result<Self> {
        let (id, payload) = split_packet(body)?;
        if id != HANDSHAKE_SERVERBOUND_ID {
            return Err(ProtocolError::UnknownPacket {
                state: "handshake",
                packet_id: id,
            });
        }
        let mut reader = Reader::new(payload);
        let protocol_version = reader.read_varint()?;
        let server_address = reader.read_string(255)?;
        let server_port = reader.read_u16()?;
        let intent = HandshakeIntent::try_from(reader.read_varint()?)?;
        reader.finish()?;
        Ok(Self {
            protocol_version,
            server_address,
            server_port,
            intent,
        })
    }
}

/// Serverbound `status_request`: no fields.
pub fn decode_status_request(body: &[u8]) -> Result<()> {
    let (id, payload) = split_packet(body)?;
    if id != STATUS_REQUEST_ID {
        return Err(ProtocolError::UnknownPacket {
            state: "status",
            packet_id: id,
        });
    }
    Reader::new(payload).finish()
}

/// Serverbound `ping_request`: carries an opaque 64-bit timestamp.
pub fn decode_ping_request(body: &[u8]) -> Result<i64> {
    let (id, payload) = split_packet(body)?;
    if id != STATUS_PING_ID {
        return Err(ProtocolError::UnknownPacket {
            state: "status",
            packet_id: id,
        });
    }
    let mut reader = Reader::new(payload);
    let timestamp = reader.read_i64()?;
    reader.finish()?;
    Ok(timestamp)
}

/// Clientbound `status_response`, packet id 0.
pub fn encode_status_response(json: &str) -> Vec<u8> {
    let mut writer = Writer::with_capacity(json.len() + 8);
    writer.write_varint(STATUS_RESPONSE_ID);
    writer.write_string(json);
    writer.into_inner()
}

/// Clientbound `pong_response`, status packet id 1.
pub fn encode_pong_response(timestamp: i64) -> Vec<u8> {
    let mut writer = Writer::with_capacity(9);
    writer.write_varint(STATUS_PONG_ID);
    writer.write_i64(timestamp);
    writer.into_inner()
}

/// Clientbound login disconnect, login packet id 0. Reason is a JSON component.
pub fn encode_login_disconnect(reason_json: &str) -> Vec<u8> {
    let mut writer = Writer::with_capacity(reason_json.len() + 8);
    writer.write_varint(LOGIN_DISCONNECT_ID);
    writer.write_string(reason_json);
    writer.into_inner()
}

/// Serverbound `Login Start` (login id 0).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginStart {
    pub name: String,
    pub uuid: [u8; 16],
}

impl LoginStart {
    /// Decode and validate a Login Start packet.
    pub fn decode(body: &[u8]) -> Result<Self> {
        let (id, payload) = split_packet(body)?;
        if id != LOGIN_START_ID {
            return Err(ProtocolError::UnknownPacket {
                state: "login",
                packet_id: id,
            });
        }
        let mut reader = Reader::new(payload);
        let name = reader.read_string(16)?;
        let uuid = reader.read_uuid()?;
        reader.finish()?;
        if name.chars().any(char::is_control) {
            return Err(ProtocolError::InvalidPlayerName(
                "name contains control characters",
            ));
        }
        Ok(Self { name, uuid })
    }
}

/// Serverbound `Login Acknowledged` (login id 3), switches to configuration.
pub fn decode_login_acknowledged(body: &[u8]) -> Result<()> {
    let (id, payload) = split_packet(body)?;
    if id != LOGIN_ACKNOWLEDGED_ID {
        return Err(ProtocolError::UnknownPacket {
            state: "login",
            packet_id: id,
        });
    }
    Reader::new(payload).finish()
}

/// Clientbound `Login Success` (login id 2): game profile without properties
/// followed by the session UUID.
pub fn encode_login_success(uuid: &[u8; 16], name: &str, session_uuid: &[u8; 16]) -> Vec<u8> {
    let mut writer = Writer::with_capacity(64);
    writer.write_varint(LOGIN_SUCCESS_ID);
    writer.write_uuid(uuid);
    writer.write_string(name);
    writer.write_varint(0);
    writer.write_uuid(session_uuid);
    writer.into_inner()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::write_frame;

    fn handshake_body(protocol: i32, address: &str, port: u16, intent: i32) -> Vec<u8> {
        let mut writer = Writer::new();
        writer.write_varint(HANDSHAKE_SERVERBOUND_ID);
        writer.write_varint(protocol);
        writer.write_string(address);
        writer.write_u16(port);
        writer.write_varint(intent);
        writer.into_inner()
    }

    #[test]
    fn decodes_handshake() {
        let body = handshake_body(777, "localhost", 25565, 1);
        let handshake = Handshake::decode(&body).unwrap();
        assert_eq!(handshake.protocol_version, 777);
        assert_eq!(handshake.server_address, "localhost");
        assert_eq!(handshake.server_port, 25565);
        assert_eq!(handshake.intent, HandshakeIntent::Status);
    }

    #[test]
    fn rejects_trailing_handshake_data() {
        let mut body = handshake_body(777, "localhost", 25565, 2);
        body.push(0);
        assert!(matches!(
            Handshake::decode(&body),
            Err(ProtocolError::TrailingData(1))
        ));
    }

    #[test]
    fn rejects_unknown_intent() {
        let body = handshake_body(777, "localhost", 25565, 99);
        assert!(matches!(
            Handshake::decode(&body),
            Err(ProtocolError::UnknownIntent(99))
        ));
    }

    #[test]
    fn status_packets_roundtrip() {
        let request = encode_packet_for_test(STATUS_REQUEST_ID);
        decode_status_request(&request).unwrap();

        let mut ping = Writer::new();
        ping.write_varint(STATUS_PING_ID);
        ping.write_i64(0x0102_0304_0506_0708);
        assert_eq!(
            decode_ping_request(ping.as_slice()).unwrap(),
            0x0102_0304_0506_0708
        );

        let response = encode_status_response("{\"ok\":true}");
        let (id, payload) = split_packet(&response).unwrap();
        assert_eq!(id, STATUS_RESPONSE_ID);
        let mut reader = Reader::new(payload);
        assert_eq!(reader.read_string(32767).unwrap(), "{\"ok\":true}");

        let pong = encode_pong_response(-7);
        let (id, payload) = split_packet(&pong).unwrap();
        assert_eq!(id, STATUS_PONG_ID);
        let mut reader = Reader::new(payload);
        assert_eq!(reader.read_i64().unwrap(), -7);
    }

    fn encode_packet_for_test(id: i32) -> Vec<u8> {
        let mut writer = Writer::new();
        writer.write_varint(id);
        writer.into_inner()
    }

    #[tokio::test]
    async fn status_frame_is_compatible_with_codec() {
        let (mut a, mut b) = tokio::io::duplex(256);
        let frame = encode_status_response("{\"description\":{\"text\":\"hi\"}}");
        write_frame(&mut a, &frame).await.unwrap();
        let read = crate::codec::read_frame(&mut b).await.unwrap();
        assert_eq!(read, frame);
    }
}

//! RakNet offline (unconnected) discovery packets used by Bedrock clients.
//!
//! This module deliberately implements the handful of wire formats needed by
//! the discovery phase before the reliable RakNet session layer is added.

use thiserror::Error;

/// RakNet offline magic shared by all unconnected packets.
pub const RAKNET_MAGIC: [u8; 16] = [
    0x00, 0xff, 0xff, 0x00, 0xfe, 0xfe, 0xfe, 0xfe, 0xfd, 0xfd, 0xfd, 0xfd, 0x12, 0x34, 0x56, 0x78,
];

pub const ID_UNCONNECTED_PING: u8 = 0x01;
pub const ID_UNCONNECTED_PONG: u8 = 0x1c;
const UNCONNECTED_PING_LEN: usize = 1 + 8 + 16 + 8;
const MAX_MOTD_BYTES: usize = u16::MAX as usize;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum RakNetError {
    #[error("unconnected ping has {actual} bytes, expected {expected}")]
    InvalidUnconnectedPingLen { actual: usize, expected: usize },
    #[error("unconnected ping has invalid RakNet magic")]
    InvalidMagic,
    #[error("packet id {0:#04x} is not an unconnected ping")]
    UnexpectedPacketId(u8),
}

/// A RakNet `Unconnected Ping` sent by a client discovering servers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnconnectedPing {
    /// Client uptime in milliseconds; echoed back in the pong.
    pub time: u64,
    /// Opaque client identifier.
    pub client_guid: u64,
}

/// Parse an `Unconnected Ping` datagram (id `0x01`).
pub fn parse_unconnected_ping(packet: &[u8]) -> Result<UnconnectedPing, RakNetError> {
    let id = *packet
        .first()
        .ok_or(RakNetError::InvalidUnconnectedPingLen {
            actual: 0,
            expected: UNCONNECTED_PING_LEN,
        })?;
    if id != ID_UNCONNECTED_PING {
        return Err(RakNetError::UnexpectedPacketId(id));
    }
    if packet.len() != UNCONNECTED_PING_LEN {
        return Err(RakNetError::InvalidUnconnectedPingLen {
            actual: packet.len(),
            expected: UNCONNECTED_PING_LEN,
        });
    }
    if packet[9..25] != RAKNET_MAGIC {
        return Err(RakNetError::InvalidMagic);
    }
    let time = u64::from_be_bytes(packet[1..9].try_into().expect("slice length checked"));
    let client_guid = u64::from_be_bytes(packet[25..33].try_into().expect("slice length checked"));
    Ok(UnconnectedPing { time, client_guid })
}

/// Encode an `Unconnected Pong` (id `0x1c`) answering an unconnected ping.
///
/// The MOTD is truncated on a UTF-8 boundary if it would exceed the protocol's
/// 16-bit length field.
pub fn encode_unconnected_pong(ping_time: u64, server_guid: u64, motd: &str) -> Vec<u8> {
    let motd = if motd.len() > MAX_MOTD_BYTES {
        let mut end = MAX_MOTD_BYTES;
        while !motd.is_char_boundary(end) {
            end -= 1;
        }
        &motd[..end]
    } else {
        motd
    };

    let mut out = Vec::with_capacity(35 + motd.len());
    out.push(ID_UNCONNECTED_PONG);
    out.extend_from_slice(&ping_time.to_be_bytes());
    out.extend_from_slice(&server_guid.to_be_bytes());
    out.extend_from_slice(&RAKNET_MAGIC);
    out.extend_from_slice(&(motd.len() as u16).to_be_bytes());
    out.extend_from_slice(motd.as_bytes());
    out
}

/// Description of the semicolon-delimited Bedrock server advertisement.
#[derive(Debug, Clone)]
pub struct BedrockAdvertisement {
    pub edition: String,
    pub motd_line_1: String,
    pub protocol: i32,
    pub version: String,
    pub online_players: u32,
    pub max_players: u32,
    pub server_id: u64,
    pub motd_line_2: String,
    pub gamemode: String,
    pub gamemode_id: u32,
    pub port_v4: u16,
    pub port_v6: u16,
}

impl BedrockAdvertisement {
    /// Render the classic 12-field `MCPE;...;` server list string.
    pub fn to_motd(&self) -> String {
        let fields = [
            sanitize(&self.edition),
            sanitize(&self.motd_line_1),
            self.protocol.to_string(),
            sanitize(&self.version),
            self.online_players.to_string(),
            self.max_players.to_string(),
            self.server_id.to_string(),
            sanitize(&self.motd_line_2),
            sanitize(&self.gamemode),
            self.gamemode_id.to_string(),
            self.port_v4.to_string(),
            self.port_v6.to_string(),
        ];
        let mut out = fields.join(";");
        out.push(';');
        out
    }
}

fn sanitize(value: &str) -> String {
    value
        .chars()
        .map(|c| match c {
            ';' | '\r' | '\n' | '\0' => ' ',
            other => other,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ping(time: u64, guid: u64) -> Vec<u8> {
        let mut out = vec![ID_UNCONNECTED_PING];
        out.extend_from_slice(&time.to_be_bytes());
        out.extend_from_slice(&RAKNET_MAGIC);
        out.extend_from_slice(&guid.to_be_bytes());
        out
    }

    #[test]
    fn parses_unconnected_ping() {
        let raw = ping(0x0102_0304_0506_0708, 0x1112_1314_1516_1718);
        let parsed = parse_unconnected_ping(&raw).unwrap();
        assert_eq!(parsed.time, 0x0102_0304_0506_0708);
        assert_eq!(parsed.client_guid, 0x1112_1314_1516_1718);
    }

    #[test]
    fn rejects_wrong_size_id_and_magic() {
        let mut raw = ping(1, 2);
        raw.push(0);
        assert!(matches!(
            parse_unconnected_ping(&raw),
            Err(RakNetError::InvalidUnconnectedPingLen { .. })
        ));

        let mut raw = ping(1, 2);
        raw[0] = 0x02;
        assert_eq!(
            parse_unconnected_ping(&raw),
            Err(RakNetError::UnexpectedPacketId(0x02))
        );

        let mut raw = ping(1, 2);
        raw[10] ^= 0xff;
        assert_eq!(parse_unconnected_ping(&raw), Err(RakNetError::InvalidMagic));
    }

    #[test]
    fn builds_pong_with_echoed_time_and_motd() {
        let pong = encode_unconnected_pong(
            42,
            99,
            "MCPE;Test;2259;1.26.70;0;20;99;World;Survival;1;19132;19132;",
        );
        assert_eq!(pong[0], ID_UNCONNECTED_PONG);
        assert_eq!(u64::from_be_bytes(pong[1..9].try_into().unwrap()), 42);
        assert_eq!(u64::from_be_bytes(pong[9..17].try_into().unwrap()), 99);
        assert_eq!(pong[17..33], RAKNET_MAGIC);
        let len = u16::from_be_bytes(pong[33..35].try_into().unwrap()) as usize;
        assert_eq!(len, pong.len() - 35);
        assert_eq!(
            std::str::from_utf8(&pong[35..]).unwrap(),
            "MCPE;Test;2259;1.26.70;0;20;99;World;Survival;1;19132;19132;"
        );
    }

    #[test]
    fn advertisement_fields_are_sanitized() {
        let adv = BedrockAdvertisement {
            edition: "MCPE".into(),
            motd_line_1: "Hello; world\nnext".into(),
            protocol: 2259,
            version: "1.26.70".into(),
            online_players: 3,
            max_players: 20,
            server_id: 123,
            motd_line_2: "Second".into(),
            gamemode: "Survival".into(),
            gamemode_id: 1,
            port_v4: 19132,
            port_v6: 19133,
        };
        assert_eq!(
            adv.to_motd(),
            "MCPE;Hello  world next;2259;1.26.70;3;20;123;Second;Survival;1;19132;19133;"
        );
    }

    #[test]
    fn pong_handles_very_long_motd() {
        let motd = "я".repeat(40_000); // 80,000 bytes
        let pong = encode_unconnected_pong(1, 2, &motd);
        let len = u16::from_be_bytes(pong[33..35].try_into().unwrap()) as usize;
        assert_eq!(len, pong.len() - 35);
        assert!(len <= MAX_MOTD_BYTES);
        assert!(std::str::from_utf8(&pong[35..]).is_ok());
    }
}

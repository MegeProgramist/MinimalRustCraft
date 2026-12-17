use std::io;

use thiserror::Error;

/// Largest uncompressed packet frame accepted from a peer.
///
/// Status packets are tiny; keeping a hard cap here prevents a malicious
/// length prefix from causing a large allocation.
pub const MAX_FRAME_LEN: usize = 2 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("unexpected end of packet")]
    UnexpectedEof,
    #[error("VarInt is longer than 5 bytes")]
    VarIntTooLong,
    #[error("VarInt overflows a signed 32-bit integer")]
    VarIntOverflow,
    #[error("VarLong is longer than 10 bytes")]
    VarLongTooLong,
    #[error("packet frame is empty")]
    EmptyFrame,
    #[error("packet frame length {0} is invalid")]
    InvalidFrameLen(i32),
    #[error("packet frame length {len} exceeds limit of {max} bytes")]
    FrameTooLarge { len: usize, max: usize },
    #[error("string is not valid UTF-8: {0}")]
    InvalidUtf8(#[from] std::str::Utf8Error),
    #[error("string grows beyond {max_bytes} bytes")]
    StringTooLong { max_bytes: usize },
    #[error("negative string length {0}")]
    NegativeStringLen(i32),
    #[error("packet payload has {0} trailing byte(s)")]
    TrailingData(usize),
    #[error("array length {got} exceeds limit of {max}")]
    ArrayTooLong { got: usize, max: usize },
    #[error("negative array length {0}")]
    NegativeArrayLen(i32),
    #[error("unknown handshake intent {0}")]
    UnknownIntent(i32),
    #[error("unknown packet id {packet_id} in state {state}")]
    UnknownPacket { state: &'static str, packet_id: i32 },
    #[error("unsupported Java protocol version {got} (server supports {supported})")]
    UnsupportedProtocol { got: i32, supported: i32 },
    #[error("invalid player name: {0}")]
    InvalidPlayerName(&'static str),
    #[error("invalid field: {0}")]
    InvalidField(&'static str),
    #[error("non-finite {0}")]
    NonFinite(&'static str),
}

pub type Result<T> = std::result::Result<T, ProtocolError>;

//! Bedrock Edition 1.26.70 (protocol 2259) transport and packet codecs.
//!
//! RakNet offline discovery, the reliable session layer, Bedrock batch
//! framing/compression/encryption and login-request parsing are implemented
//! here. Game packet codecs live in the sibling modules added as the play
//! milestone progresses.

pub mod crypto;
pub mod handshake;
pub mod login;
pub mod packets;
pub mod raknet;
pub mod session;

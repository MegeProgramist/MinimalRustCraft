//! Java Edition 26.3 (protocol 777) wire primitives and packets.
//!
//! This crate contains only protocol code. Server policy and world logic live
//! in the server/core crates.

pub mod codec;
pub mod configuration;
pub mod error;
pub mod packets;
pub mod play;
pub mod vanilla_data;

pub use error::{ProtocolError, Result};

//! Java 26.3 (protocol 777) configuration-state packets.

use crate::codec::{split_packet, Reader, Writer};
use crate::error::{ProtocolError, Result};
use crate::vanilla_data;

pub const CONFIG_CLIENTBOUND_CUSTOM_PAYLOAD: i32 = 0x01;
pub const CONFIG_CLIENTBOUND_DISCONNECT: i32 = 0x02;
pub const CONFIG_CLIENTBOUND_FINISH_CONFIGURATION: i32 = 0x03;
pub const CONFIG_CLIENTBOUND_KEEP_ALIVE: i32 = 0x04;
pub const CONFIG_CLIENTBOUND_PING: i32 = 0x05;
pub const CONFIG_CLIENTBOUND_REGISTRY_DATA: i32 = 0x07;
pub const CONFIG_CLIENTBOUND_UPDATE_ENABLED_FEATURES: i32 = 0x0D;
pub const CONFIG_CLIENTBOUND_UPDATE_TAGS: i32 = 0x0E;
pub const CONFIG_CLIENTBOUND_SELECT_KNOWN_PACKS: i32 = 0x0F;

pub const CONFIG_SERVERBOUND_CLIENT_INFORMATION: i32 = 0x00;
pub const CONFIG_SERVERBOUND_COOKIE_RESPONSE: i32 = 0x01;
pub const CONFIG_SERVERBOUND_CUSTOM_PAYLOAD: i32 = 0x02;
pub const CONFIG_SERVERBOUND_FINISH_CONFIGURATION: i32 = 0x03;
pub const CONFIG_SERVERBOUND_KEEP_ALIVE: i32 = 0x04;
pub const CONFIG_SERVERBOUND_PONG: i32 = 0x05;
pub const CONFIG_SERVERBOUND_SELECT_KNOWN_PACKS: i32 = 0x07;

/// The data pack version negotiated with a 26.3 client.
pub const CORE_PACK_NAMESPACE: &str = "minecraft";
pub const CORE_PACK_ID: &str = "core";
pub const CORE_PACK_VERSION: &str = "26.3";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownPack {
    pub namespace: String,
    pub id: String,
    pub version: String,
}

impl KnownPack {
    pub fn core_26_3() -> Self {
        Self {
            namespace: CORE_PACK_NAMESPACE.to_owned(),
            id: CORE_PACK_ID.to_owned(),
            version: CORE_PACK_VERSION.to_owned(),
        }
    }

    pub fn is_core_26_3(&self) -> bool {
        self.namespace == CORE_PACK_NAMESPACE
            && self.id == CORE_PACK_ID
            && self.version == CORE_PACK_VERSION
    }
}

/// Settings sent by the client in `Client Information` (also used in play).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientInformation {
    pub locale: String,
    pub view_distance: i8,
    pub chat_mode: i32,
    pub chat_colors: bool,
    pub displayed_skin_parts: u8,
    pub main_hand: i32,
    pub enable_text_filtering: bool,
    pub allow_server_listings: bool,
    pub particle_status: i32,
}

impl ClientInformation {
    pub fn decode_payload(reader: &mut Reader<'_>) -> Result<Self> {
        let locale = reader.read_string(16)?;
        let view_distance = reader.read_i8()?;
        let chat_mode = reader.read_varint()?;
        let chat_colors = reader.read_bool()?;
        let displayed_skin_parts = reader.read_u8()?;
        let main_hand = reader.read_varint()?;
        let enable_text_filtering = reader.read_bool()?;
        let allow_server_listings = reader.read_bool()?;
        let particle_status = reader.read_varint()?;
        Ok(Self {
            locale,
            view_distance,
            chat_mode,
            chat_colors,
            displayed_skin_parts,
            main_hand,
            enable_text_filtering,
            allow_server_listings,
            particle_status,
        })
    }
}

/// Decode serverbound `Client Information` (configuration id 0x00).
pub fn decode_client_information(body: &[u8]) -> Result<ClientInformation> {
    let (id, payload) = split_packet(body)?;
    if id != CONFIG_SERVERBOUND_CLIENT_INFORMATION {
        return Err(ProtocolError::UnknownPacket {
            state: "configuration",
            packet_id: id,
        });
    }
    let mut reader = Reader::new(payload);
    let info = ClientInformation::decode_payload(&mut reader)?;
    reader.finish()?;
    Ok(info)
}

/// Decode serverbound `Select Known Packs` (configuration id 0x07).
pub fn decode_select_known_packs(body: &[u8]) -> Result<Vec<KnownPack>> {
    let (id, payload) = split_packet(body)?;
    if id != CONFIG_SERVERBOUND_SELECT_KNOWN_PACKS {
        return Err(ProtocolError::UnknownPacket {
            state: "configuration",
            packet_id: id,
        });
    }
    let mut reader = Reader::new(payload);
    let count = reader.read_count(64)?;
    let mut packs = Vec::with_capacity(count);
    for _ in 0..count {
        let namespace = reader.read_string(32767)?;
        let id = reader.read_string(32767)?;
        let version = reader.read_string(32767)?;
        packs.push(KnownPack {
            namespace,
            id,
            version,
        });
    }
    reader.finish()?;
    Ok(packs)
}

/// Decode `Acknowledge Finish Configuration` (configuration id 0x03).
pub fn decode_finish_configuration_ack(body: &[u8]) -> Result<()> {
    let (id, payload) = split_packet(body)?;
    if id != CONFIG_SERVERBOUND_FINISH_CONFIGURATION {
        return Err(ProtocolError::UnknownPacket {
            state: "configuration",
            packet_id: id,
        });
    }
    Reader::new(payload).finish()
}

/// Generic clientbound `Custom Payload` (configuration 0x01 / play 0x18).
pub fn encode_custom_payload_with_id(packet_id: i32, channel: &str, data: &[u8]) -> Vec<u8> {
    let mut writer = Writer::with_capacity(channel.len() + data.len() + 8);
    writer.write_varint(packet_id);
    writer.write_string(channel);
    writer.write_bytes(data);
    writer.into_inner()
}

/// Clientbound `Plugin Message` carrying the server brand string.
pub fn encode_brand_payload_with_id(packet_id: i32, brand: &str) -> Vec<u8> {
    let mut data = Writer::with_capacity(brand.len() + 4);
    data.write_string(brand);
    encode_custom_payload_with_id(packet_id, "minecraft:brand", data.as_slice())
}

/// Clientbound configuration disconnect. The reason is a Text Component
/// (network NBT string tag), unlike login-state disconnects which use JSON.
pub fn encode_config_disconnect(reason: &str) -> Vec<u8> {
    let mut writer = Writer::with_capacity(reason.len() + 16);
    writer.write_varint(CONFIG_CLIENTBOUND_DISCONNECT);
    writer.write_nbt_text_component(reason);
    writer.into_inner()
}

pub fn encode_finish_configuration() -> Vec<u8> {
    let mut writer = Writer::with_capacity(2);
    writer.write_varint(CONFIG_CLIENTBOUND_FINISH_CONFIGURATION);
    writer.into_inner()
}

pub fn encode_config_keep_alive(id: i64) -> Vec<u8> {
    let mut writer = Writer::with_capacity(10);
    writer.write_varint(CONFIG_CLIENTBOUND_KEEP_ALIVE);
    writer.write_i64(id);
    writer.into_inner()
}

pub fn encode_config_ping(id: i32) -> Vec<u8> {
    let mut writer = Writer::with_capacity(6);
    writer.write_varint(CONFIG_CLIENTBOUND_PING);
    writer.write_i32(id);
    writer.into_inner()
}

/// Clientbound `Feature Flags` (configuration 0x0D).
pub fn encode_feature_flags(flags: &[&str]) -> Vec<u8> {
    let mut writer = Writer::with_capacity(16);
    writer.write_varint(CONFIG_CLIENTBOUND_UPDATE_ENABLED_FEATURES);
    writer.write_varint(flags.len() as i32);
    for flag in flags {
        writer.write_string(flag);
    }
    writer.into_inner()
}

/// Clientbound `Select Known Packs` (configuration 0x0F).
pub fn encode_select_known_packs(packs: &[KnownPack]) -> Vec<u8> {
    let mut writer = Writer::with_capacity(32);
    writer.write_varint(CONFIG_CLIENTBOUND_SELECT_KNOWN_PACKS);
    writer.write_varint(packs.len() as i32);
    for pack in packs {
        writer.write_string(&pack.namespace);
        writer.write_string(&pack.id);
        writer.write_string(&pack.version);
    }
    writer.into_inner()
}

/// Clientbound `Registry Data` (configuration 0x07) for one synchronized
/// registry. NBT is omitted, so the client must have acknowledged the
/// `minecraft:core` data pack.
pub fn encode_registry_data(registry: &str, entries: &[&str]) -> Vec<u8> {
    let mut writer = Writer::with_capacity(64 + entries.len() * 32);
    writer.write_varint(CONFIG_CLIENTBOUND_REGISTRY_DATA);
    writer.write_string(registry);
    writer.write_varint(entries.len() as i32);
    for entry in entries {
        writer.write_string(entry);
        writer.write_bool(false);
    }
    writer.into_inner()
}

/// Encode all default synchronized registries, in vanilla order, as a batch of
/// `Registry Data` packets.
pub fn encode_default_registry_data_packets() -> Vec<Vec<u8>> {
    vanilla_data::SYNCED_REGISTRIES
        .iter()
        .map(|registry| encode_registry_data(registry.name, registry.entries))
        .collect()
}

/// Clientbound `Update Tags` (configuration 0x0E) with the full 26.3 vanilla
/// tag tables.
pub fn encode_update_tags() -> Vec<u8> {
    let mut writer = Writer::with_capacity(60_000);
    writer.write_varint(CONFIG_CLIENTBOUND_UPDATE_TAGS);
    writer.write_varint(vanilla_data::TAGS.len() as i32);
    for registry in vanilla_data::TAGS {
        writer.write_string(registry.name);
        writer.write_varint(registry.tags.len() as i32);
        for tag in registry.tags {
            writer.write_string(tag.name);
            writer.write_varint(tag.ids.len() as i32);
            for id in tag.ids {
                writer.write_varint(*id);
            }
        }
    }
    writer.into_inner()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::write_frame;

    #[test]
    fn client_information_roundtrip() {
        let mut payload = Writer::new();
        payload.write_varint(CONFIG_SERVERBOUND_CLIENT_INFORMATION);
        payload.write_string("en_us");
        payload.write_u8(12);
        payload.write_varint(0);
        payload.write_bool(true);
        payload.write_u8(0x7f);
        payload.write_varint(1);
        payload.write_bool(false);
        payload.write_bool(true);
        payload.write_varint(0);
        let info = decode_client_information(payload.as_slice()).unwrap();
        assert_eq!(info.locale, "en_us");
        assert_eq!(info.view_distance, 12);
        assert!(info.chat_colors);
        assert_eq!(info.displayed_skin_parts, 0x7f);
        assert_eq!(info.main_hand, 1);
        assert!(info.allow_server_listings);
    }

    #[test]
    fn known_packs_roundtrip() {
        let pack = KnownPack::core_26_3();
        let mut writer = Writer::new();
        writer.write_varint(CONFIG_SERVERBOUND_SELECT_KNOWN_PACKS);
        writer.write_varint(1);
        writer.write_string(&pack.namespace);
        writer.write_string(&pack.id);
        writer.write_string(&pack.version);
        let decoded = decode_select_known_packs(writer.as_slice()).unwrap();
        assert_eq!(decoded, vec![pack.clone()]);
        assert!(decoded[0].is_core_26_3());

        let encoded = encode_select_known_packs(&[pack]);
        let (id, payload) = split_packet(&encoded).unwrap();
        assert_eq!(id, CONFIG_CLIENTBOUND_SELECT_KNOWN_PACKS);
        let mut reader = Reader::new(payload);
        assert_eq!(reader.read_count(64).unwrap(), 1);
        assert_eq!(reader.read_string(32767).unwrap(), "minecraft");
        assert_eq!(reader.read_string(32767).unwrap(), "core");
        assert_eq!(reader.read_string(32767).unwrap(), "26.3");
    }

    #[test]
    fn tags_packet_contains_required_vanilla_tables() {
        let packet = encode_update_tags();
        let (id, payload) = split_packet(&packet).unwrap();
        assert_eq!(id, CONFIG_CLIENTBOUND_UPDATE_TAGS);
        let mut reader = Reader::new(payload);
        assert_eq!(reader.read_count(64).unwrap(), 15);
        let mut total_tags = 0;
        for _ in 0..15 {
            let _registry = reader.read_string(32767).unwrap();
            let tags = reader.read_count(2048).unwrap();
            total_tags += tags;
            for _ in 0..tags {
                let _name = reader.read_string(32767).unwrap();
                let count = reader.read_count(65536).unwrap();
                for _ in 0..count {
                    let _ = reader.read_varint().unwrap();
                }
            }
        }
        reader.finish().unwrap();
        assert_eq!(total_tags, 773);
    }

    #[test]
    fn registry_data_batch_is_complete() {
        let packets = encode_default_registry_data_packets();
        assert_eq!(packets.len(), 32);
        let total_entries: usize = vanilla_data::SYNCED_REGISTRIES
            .iter()
            .map(|r| r.entries.len())
            .sum();
        assert_eq!(total_entries, 432);
        for (packet, registry) in packets.iter().zip(vanilla_data::SYNCED_REGISTRIES) {
            assert!(packet.len() < 16 * 1024);
            let (id, payload) = split_packet(packet).unwrap();
            assert_eq!(id, CONFIG_CLIENTBOUND_REGISTRY_DATA);
            let mut reader = Reader::new(payload);
            assert_eq!(reader.read_string(32767).unwrap(), registry.name);
            assert_eq!(reader.read_count(4096).unwrap(), registry.entries.len());
            for entry in registry.entries {
                assert_eq!(reader.read_string(32767).unwrap(), *entry);
                assert!(!reader.read_bool().unwrap());
            }
            reader.finish().unwrap();
        }
    }

    #[tokio::test]
    async fn configuration_packets_fit_frames() {
        let (mut a, mut b) = tokio::io::duplex(128 * 1024);
        let packet = encode_update_tags();
        write_frame(&mut a, &packet).await.unwrap();
        let read = crate::codec::read_frame(&mut b).await.unwrap();
        assert_eq!(read, packet);
    }
}

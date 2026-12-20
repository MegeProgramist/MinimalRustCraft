//! Java 26.3 (protocol 777) play-state packets needed for joining, chunks,
//! movement and chat.

use crate::codec::{split_packet, Reader, Writer};
use crate::configuration::ClientInformation;
use crate::error::{ProtocolError, Result};

// Clientbound play packet IDs (26.3).
pub const PLAY_CLIENTBOUND_ADD_ENTITY: i32 = 0x01;
pub const PLAY_CLIENTBOUND_BLOCK_CHANGED_ACK: i32 = 0x04;
pub const PLAY_CLIENTBOUND_BLOCK_UPDATE: i32 = 0x08;
pub const PLAY_CLIENTBOUND_CHANGE_DIFFICULTY: i32 = 0x0A;
pub const PLAY_CLIENTBOUND_CHUNK_BATCH_FINISHED: i32 = 0x0B;
pub const PLAY_CLIENTBOUND_CHUNK_BATCH_START: i32 = 0x0C;
pub const PLAY_CLIENTBOUND_COMMANDS: i32 = 0x10;
pub const PLAY_CLIENTBOUND_SET_CONTAINER_CONTENT: i32 = 0x12;
pub const PLAY_CLIENTBOUND_SET_CONTAINER_SLOT: i32 = 0x14;
pub const PLAY_CLIENTBOUND_CUSTOM_PAYLOAD: i32 = 0x18;
pub const PLAY_CLIENTBOUND_DAMAGE_EVENT: i32 = 0x19;
pub const PLAY_CLIENTBOUND_DISCONNECT: i32 = 0x20;
pub const PLAY_CLIENTBOUND_ENTITY_POSITION_SYNC: i32 = 0x23;
pub const PLAY_CLIENTBOUND_FORGET_LEVEL_CHUNK: i32 = 0x26;
pub const PLAY_CLIENTBOUND_GAME_EVENT: i32 = 0x27;
pub const PLAY_CLIENTBOUND_HURT_ANIMATION: i32 = 0x2B;
pub const PLAY_CLIENTBOUND_KEEP_ALIVE: i32 = 0x2D;
pub const PLAY_CLIENTBOUND_LEVEL_CHUNK_WITH_LIGHT: i32 = 0x2E;
pub const PLAY_CLIENTBOUND_LOGIN: i32 = 0x32;
pub const PLAY_CLIENTBOUND_PONG_RESPONSE: i32 = 0x3F;
pub const PLAY_CLIENTBOUND_PLAYER_ABILITIES: i32 = 0x41;
pub const PLAY_CLIENTBOUND_PLAYER_INFO_REMOVE: i32 = 0x46;
pub const PLAY_CLIENTBOUND_PLAYER_INFO_UPDATE: i32 = 0x47;
pub const PLAY_CLIENTBOUND_COMBAT_DEATH: i32 = 0x45;
pub const PLAY_CLIENTBOUND_PLAYER_POSITION: i32 = 0x49;
pub const PLAY_CLIENTBOUND_PLAYER_ROTATION: i32 = 0x4A;
pub const PLAY_CLIENTBOUND_REMOVE_ENTITIES: i32 = 0x4E;
pub const PLAY_CLIENTBOUND_RESPAWN: i32 = 0x54;
pub const PLAY_CLIENTBOUND_ROTATE_HEAD: i32 = 0x55;
pub const PLAY_CLIENTBOUND_SET_CHUNK_CACHE_CENTER: i32 = 0x60;
pub const PLAY_CLIENTBOUND_SET_CHUNK_CACHE_RADIUS: i32 = 0x61;
pub const PLAY_CLIENTBOUND_SET_DEFAULT_SPAWN_POSITION: i32 = 0x63;
pub const PLAY_CLIENTBOUND_SET_ENTITY_DATA: i32 = 0x65;
pub const PLAY_CLIENTBOUND_SET_EQUIPMENT: i32 = 0x68;
pub const PLAY_CLIENTBOUND_SET_EXPERIENCE: i32 = 0x69;
pub const PLAY_CLIENTBOUND_SET_HEALTH: i32 = 0x6A;
pub const PLAY_CLIENTBOUND_SET_HELD_SLOT: i32 = 0x6B;
pub const PLAY_CLIENTBOUND_SET_SIMULATION_DISTANCE: i32 = 0x71;
pub const PLAY_CLIENTBOUND_SET_TIME: i32 = 0x73;
pub const PLAY_CLIENTBOUND_SWING_ANIMATION: i32 = 0x7B;
pub const PLAY_CLIENTBOUND_SYSTEM_CHAT: i32 = 0x7C;
pub const PLAY_CLIENTBOUND_TICKING_STATE: i32 = 0x82;
pub const PLAY_CLIENTBOUND_TICKING_STEP: i32 = 0x83;
pub const PLAY_CLIENTBOUND_UPDATE_ATTRIBUTES: i32 = 0x86;

// Serverbound play packet IDs (26.3).
pub const PLAY_SERVERBOUND_ACCEPT_TELEPORTATION: i32 = 0x00;
pub const PLAY_SERVERBOUND_ATTACK: i32 = 0x01;
pub const PLAY_SERVERBOUND_CHAT_COMMAND: i32 = 0x07;
pub const PLAY_SERVERBOUND_CHAT_COMMAND_SIGNED: i32 = 0x08;
pub const PLAY_SERVERBOUND_CHAT_MESSAGE: i32 = 0x09;
pub const PLAY_SERVERBOUND_CHUNK_BATCH_RECEIVED: i32 = 0x0B;
pub const PLAY_SERVERBOUND_CLIENT_COMMAND: i32 = 0x0C;
pub const PLAY_SERVERBOUND_CLIENT_TICK_END: i32 = 0x0D;
pub const PLAY_SERVERBOUND_CLIENT_INFORMATION: i32 = 0x0E;
pub const PLAY_SERVERBOUND_CONFIGURATION_ACKNOWLEDGED: i32 = 0x10;
pub const PLAY_SERVERBOUND_CONTAINER_CLICK: i32 = 0x12;
pub const PLAY_SERVERBOUND_CUSTOM_PAYLOAD: i32 = 0x16;
pub const PLAY_SERVERBOUND_KEEP_ALIVE: i32 = 0x1C;
pub const PLAY_SERVERBOUND_MOVE_PLAYER_POS: i32 = 0x1E;
pub const PLAY_SERVERBOUND_MOVE_PLAYER_POS_ROT: i32 = 0x1F;
pub const PLAY_SERVERBOUND_MOVE_PLAYER_ROT: i32 = 0x20;
pub const PLAY_SERVERBOUND_MOVE_PLAYER_STATUS_ONLY: i32 = 0x21;
pub const PLAY_SERVERBOUND_PING_REQUEST: i32 = 0x26;
pub const PLAY_SERVERBOUND_PLAYER_ABILITIES: i32 = 0x28;
pub const PLAY_SERVERBOUND_PLAYER_ACTION: i32 = 0x29;
pub const PLAY_SERVERBOUND_PLAYER_COMMAND: i32 = 0x2A;
pub const PLAY_SERVERBOUND_PLAYER_INPUT: i32 = 0x2B;
pub const PLAY_SERVERBOUND_PLAYER_LOADED: i32 = 0x2C;
pub const PLAY_SERVERBOUND_PONG: i32 = 0x2D;
pub const PLAY_SERVERBOUND_PUNCH: i32 = 0x2E;
pub const PLAY_SERVERBOUND_SET_CARRIED_ITEM: i32 = 0x36;
pub const PLAY_SERVERBOUND_SET_CREATIVE_MODE_SLOT: i32 = 0x39;
pub const PLAY_SERVERBOUND_USE_ITEM_ON: i32 = 0x42;
pub const PLAY_SERVERBOUND_USE_ITEM: i32 = 0x43;

// Serverbound Player Action status IDs (26.3 enum ordinals).
pub const PLAYER_ACTION_START_DESTROY_BLOCK: i32 = 0;
pub const PLAYER_ACTION_CHANGE_DESTROY_DIRECTION: i32 = 1;
pub const PLAYER_ACTION_ABORT_DESTROY_BLOCK: i32 = 2;
pub const PLAYER_ACTION_STOP_DESTROY_BLOCK: i32 = 3;
pub const PLAYER_ACTION_DROP_ALL_ITEMS: i32 = 4;
pub const PLAYER_ACTION_DROP_ITEM: i32 = 5;
pub const PLAYER_ACTION_RELEASE_USE_ITEM: i32 = 6;
pub const PLAYER_ACTION_SWAP_ITEM_WITH_OFFHAND: i32 = 7;
pub const PLAYER_ACTION_STAB: i32 = 8;

fn unexpected(state: &'static str, packet_id: i32) -> ProtocolError {
    ProtocolError::UnknownPacket { state, packet_id }
}

fn ensure_finite(name: &'static str, value: f64) -> Result<f64> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ProtocolError::NonFinite(name))
    }
}

fn ensure_finite_f32(name: &'static str, value: f32) -> Result<f32> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ProtocolError::NonFinite(name))
    }
}

/// Decode a packed block position (x: 26 bits, z: 26 bits, y: 12 bits).
pub fn unpack_block_position(packed: i64) -> (i32, i32, i32) {
    let x = (packed >> 38) as i32;
    let y = ((packed << 52) >> 52) as i32;
    let z = ((packed << 26) >> 38) as i32;
    (x, y, z)
}

#[derive(Debug, Clone)]
pub struct LoginPlay {
    pub entity_id: i32,
    pub hardcore: bool,
    pub dimension_names: Vec<String>,
    pub max_players: i32,
    pub view_distance: i32,
    pub simulation_distance: i32,
    pub reduced_debug_info: bool,
    pub enable_respawn_screen: bool,
    pub limited_crafting: bool,
    pub dimension_type: i32,
    pub dimension_name: String,
    pub hashed_seed: i64,
    pub game_mode: u8,
    pub previous_game_mode: u8,
    pub is_debug: bool,
    pub is_flat: bool,
    pub portal_cooldown: i32,
    pub sea_level: i32,
    pub online_mode: bool,
    pub enforces_secure_chat: bool,
}

/// Clientbound `Login (play)` (0x32).
pub fn encode_login_play(login: &LoginPlay) -> Vec<u8> {
    let mut w = Writer::with_capacity(128);
    w.write_varint(PLAY_CLIENTBOUND_LOGIN);
    w.write_i32(login.entity_id);
    w.write_bool(login.hardcore);
    w.write_varint(login.dimension_names.len() as i32);
    for name in &login.dimension_names {
        w.write_string(name);
    }
    w.write_varint(login.max_players);
    w.write_varint(login.view_distance);
    w.write_varint(login.simulation_distance);
    w.write_bool(login.reduced_debug_info);
    w.write_bool(login.enable_respawn_screen);
    w.write_bool(login.limited_crafting);
    w.write_varint(login.dimension_type);
    w.write_string(&login.dimension_name);
    w.write_i64(login.hashed_seed);
    w.write_varint(i32::from(login.game_mode));
    w.write_varint(i32::from(login.previous_game_mode));
    w.write_bool(login.is_debug);
    w.write_bool(login.is_flat);
    // No death location.
    w.write_bool(false);
    w.write_varint(login.portal_cooldown);
    w.write_varint(login.sea_level);
    w.write_bool(login.online_mode);
    w.write_bool(login.enforces_secure_chat);
    w.into_inner()
}

/// Convert degrees to a Java protocol Angle byte.
pub fn angle(degrees: f32) -> u8 {
    ((degrees.rem_euclid(360.0) * 256.0) / 360.0).floor() as u8
}

/// A non-empty item stack with default components.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemStack {
    pub item_id: i32,
    pub count: i32,
}

/// Parameters for clientbound `Add Entity`.
pub struct AddEntity {
    pub entity_id: i32,
    pub uuid: [u8; 16],
    pub entity_type: i32,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub head_yaw: f32,
}

/// Clientbound `Add Entity` (0x01) with zero velocity (LpVec3 = 0x00) and
/// object data 0. Used for remote players and dropped item entities.
pub fn encode_add_entity(entity: &AddEntity) -> Vec<u8> {
    let mut w = Writer::with_capacity(64);
    w.write_varint(PLAY_CLIENTBOUND_ADD_ENTITY);
    w.write_varint(entity.entity_id);
    w.write_uuid(&entity.uuid);
    w.write_varint(entity.entity_type);
    w.write_f64(entity.x);
    w.write_f64(entity.y);
    w.write_f64(entity.z);
    w.write_u8(0); // LpVec3(0, 0, 0)
    w.write_u8(angle(entity.pitch));
    w.write_u8(angle(entity.yaw));
    w.write_u8(angle(entity.head_yaw));
    w.write_varint(0); // object data
    w.into_inner()
}

/// Clientbound `Block Changed Ack` (0x04).
pub fn encode_block_changed_ack(sequence: i32) -> Vec<u8> {
    let mut w = Writer::with_capacity(6);
    w.write_varint(PLAY_CLIENTBOUND_BLOCK_CHANGED_ACK);
    w.write_varint(sequence);
    w.into_inner()
}

/// Clientbound `Block Update` (0x08).
pub fn encode_block_update(x: i32, y: i32, z: i32, block_state: i32) -> Vec<u8> {
    let mut w = Writer::with_capacity(16);
    w.write_varint(PLAY_CLIENTBOUND_BLOCK_UPDATE);
    w.write_block_position(x, y, z);
    w.write_varint(block_state);
    w.into_inner()
}

/// Clientbound `Set Entity Data` (0x65) setting an item entity's Item (index
/// 8, Slot metadata type 7) stack with default components.
pub fn encode_set_item_entity_data(entity_id: i32, item_id: i32, count: i32) -> Vec<u8> {
    let mut w = Writer::with_capacity(24);
    w.write_varint(PLAY_CLIENTBOUND_SET_ENTITY_DATA);
    w.write_varint(entity_id);
    w.write_u8(8); // Item metadata index
    w.write_varint(7); // Slot metadata type
    w.write_varint(count);
    w.write_varint(item_id);
    w.write_varint(0); // components to add
    w.write_varint(0); // components to remove
    w.write_u8(0xff); // end of metadata
    w.into_inner()
}

/// Clientbound `Entity Position Sync` (0x23) using a linear absolute path.
pub fn encode_entity_position_sync(
    entity_id: i32,
    x: f64,
    y: f64,
    z: f64,
    yaw: f32,
    pitch: f32,
    on_ground: bool,
) -> Vec<u8> {
    let mut w = Writer::with_capacity(48);
    w.write_varint(PLAY_CLIENTBOUND_ENTITY_POSITION_SYNC);
    w.write_varint(entity_id);
    w.write_varint(0); // path type: linear
    w.write_f64(x);
    w.write_f64(y);
    w.write_f64(z);
    w.write_f32(yaw);
    w.write_f32(pitch);
    w.write_bool(on_ground);
    w.into_inner()
}

/// Clientbound `Rotate Head` (0x55).
pub fn encode_rotate_head(entity_id: i32, head_yaw: f32) -> Vec<u8> {
    let mut w = Writer::with_capacity(8);
    w.write_varint(PLAY_CLIENTBOUND_ROTATE_HEAD);
    w.write_varint(entity_id);
    w.write_u8(angle(head_yaw));
    w.into_inner()
}

/// Clientbound `Remove Entities` (0x4E).
pub fn encode_remove_entities(entity_ids: &[i32]) -> Vec<u8> {
    let mut w = Writer::with_capacity(8 + entity_ids.len() * 2);
    w.write_varint(PLAY_CLIENTBOUND_REMOVE_ENTITIES);
    w.write_varint(entity_ids.len() as i32);
    for id in entity_ids {
        w.write_varint(*id);
    }
    w.into_inner()
}

/// Clientbound `Forget Level Chunk` (0x26). Field order is Z then X.
pub fn encode_forget_level_chunk(chunk_x: i32, chunk_z: i32) -> Vec<u8> {
    let mut w = Writer::with_capacity(12);
    w.write_varint(PLAY_CLIENTBOUND_FORGET_LEVEL_CHUNK);
    w.write_i32(chunk_z);
    w.write_i32(chunk_x);
    w.into_inner()
}

pub fn encode_change_difficulty(difficulty: u8, locked: bool) -> Vec<u8> {
    let mut w = Writer::with_capacity(4);
    w.write_varint(PLAY_CLIENTBOUND_CHANGE_DIFFICULTY);
    w.write_u8(difficulty);
    w.write_bool(locked);
    w.into_inner()
}

pub fn encode_player_abilities(flags: i8, flying_speed: f32, fov_modifier: f32) -> Vec<u8> {
    let mut w = Writer::with_capacity(12);
    w.write_varint(PLAY_CLIENTBOUND_PLAYER_ABILITIES);
    w.write_u8(flags as u8);
    w.write_f32(flying_speed);
    w.write_f32(fov_modifier);
    w.into_inner()
}

fn write_slot(w: &mut Writer, item: Option<ItemStack>) {
    match item {
        Some(stack) if stack.count > 0 && stack.item_id > 0 => {
            w.write_varint(stack.count);
            w.write_varint(stack.item_id);
            w.write_varint(0); // components to add
            w.write_varint(0); // components to remove
        }
        _ => w.write_varint(0),
    }
}

/// Clientbound `Set Container Content` (0x12). Use window 0 for the player
/// inventory; `slots` must contain all 46 player inventory slots.
pub fn encode_set_container_content(
    window_id: i32,
    state_id: i32,
    slots: &[Option<ItemStack>],
) -> Vec<u8> {
    let mut w = Writer::with_capacity(8 + slots.len() * 4);
    w.write_varint(PLAY_CLIENTBOUND_SET_CONTAINER_CONTENT);
    w.write_varint(window_id);
    w.write_varint(state_id);
    w.write_varint(slots.len() as i32);
    for item in slots {
        write_slot(&mut w, *item);
    }
    write_slot(&mut w, None); // carried item
    w.into_inner()
}

/// Clientbound `Set Container Slot` (0x14).
pub fn encode_set_container_slot(
    window_id: i32,
    state_id: i32,
    slot: i16,
    item: Option<ItemStack>,
) -> Vec<u8> {
    let mut w = Writer::with_capacity(12);
    w.write_varint(PLAY_CLIENTBOUND_SET_CONTAINER_SLOT);
    w.write_varint(window_id);
    w.write_varint(state_id);
    w.write_i16(slot);
    write_slot(&mut w, item);
    w.into_inner()
}

/// Clientbound `Set Equipment` (0x68) updating the main hand (slot 0) only.
pub fn encode_set_equipment_main_hand(entity_id: i32, item: Option<ItemStack>) -> Vec<u8> {
    let mut w = Writer::with_capacity(16);
    w.write_varint(PLAY_CLIENTBOUND_SET_EQUIPMENT);
    w.write_varint(entity_id);
    w.write_u8(0); // equipment slot: main hand, no continuation bit
    write_slot(&mut w, item);
    w.into_inner()
}

/// Clientbound `Swing Animation` (0x7B).
pub fn encode_swing_animation(
    entity_id: i32,
    hand: i32,
    animation_type: i32,
    duration: i32,
) -> Vec<u8> {
    let mut w = Writer::with_capacity(12);
    w.write_varint(PLAY_CLIENTBOUND_SWING_ANIMATION);
    w.write_varint(entity_id);
    w.write_varint(hand);
    w.write_varint(animation_type);
    w.write_varint(duration);
    w.into_inner()
}

/// Clientbound `Damage Event` (0x19). Source cause/direct are entity IDs;
/// `None` is encoded as absent (0 on the wire).
pub fn encode_damage_event(
    entity_id: i32,
    source_type: i32,
    source_cause: Option<i32>,
    source_direct: Option<i32>,
    source_position: Option<[f64; 3]>,
) -> Vec<u8> {
    let mut w = Writer::with_capacity(24);
    w.write_varint(PLAY_CLIENTBOUND_DAMAGE_EVENT);
    w.write_varint(entity_id);
    w.write_varint(source_type);
    w.write_varint(source_cause.map_or(0, |id| id + 1));
    w.write_varint(source_direct.map_or(0, |id| id + 1));
    match source_position {
        Some([x, y, z]) => {
            w.write_bool(true);
            w.write_f64(x);
            w.write_f64(y);
            w.write_f64(z);
        }
        None => w.write_bool(false),
    }
    w.into_inner()
}

/// Clientbound `Hurt Animation` (0x2B).
pub fn encode_hurt_animation(entity_id: i32, yaw: f32) -> Vec<u8> {
    let mut w = Writer::with_capacity(8);
    w.write_varint(PLAY_CLIENTBOUND_HURT_ANIMATION);
    w.write_varint(entity_id);
    w.write_f32(yaw);
    w.into_inner()
}

/// Clientbound `Combat Death` (0x45): shows the respawn screen.
pub fn encode_combat_death(player_id: i32, message: &str) -> Vec<u8> {
    let mut w = Writer::with_capacity(24 + message.len());
    w.write_varint(PLAY_CLIENTBOUND_COMBAT_DEATH);
    w.write_varint(player_id);
    w.write_nbt_text_component(message);
    w.into_inner()
}

/// Parameters for clientbound `Respawn` (0x54).
pub struct Respawn {
    pub dimension_type: i32,
    pub dimension_name: String,
    pub hashed_seed: i64,
    pub game_mode: u8,
    pub previous_game_mode: u8,
    pub is_debug: bool,
    pub is_flat: bool,
    pub portal_cooldown: i32,
    pub sea_level: i32,
    pub data_kept: u8,
}

pub fn encode_respawn(respawn: &Respawn) -> Vec<u8> {
    let mut w = Writer::with_capacity(64);
    w.write_varint(PLAY_CLIENTBOUND_RESPAWN);
    w.write_varint(respawn.dimension_type);
    w.write_string(&respawn.dimension_name);
    w.write_i64(respawn.hashed_seed);
    w.write_varint(i32::from(respawn.game_mode));
    w.write_varint(i32::from(respawn.previous_game_mode));
    w.write_bool(respawn.is_debug);
    w.write_bool(respawn.is_flat);
    // No death location.
    w.write_bool(false);
    w.write_varint(respawn.portal_cooldown);
    w.write_varint(respawn.sea_level);
    w.write_u8(respawn.data_kept);
    w.into_inner()
}

pub fn encode_set_held_slot(slot: i32) -> Vec<u8> {
    let mut w = Writer::with_capacity(4);
    w.write_varint(PLAY_CLIENTBOUND_SET_HELD_SLOT);
    w.write_varint(slot);
    w.into_inner()
}

pub fn encode_set_default_spawn_position(
    dimension: &str,
    x: i32,
    y: i32,
    z: i32,
    yaw: f32,
    pitch: f32,
) -> Vec<u8> {
    let mut w = Writer::with_capacity(32);
    w.write_varint(PLAY_CLIENTBOUND_SET_DEFAULT_SPAWN_POSITION);
    w.write_string(dimension);
    w.write_block_position(x, y, z);
    w.write_f32(yaw);
    w.write_f32(pitch);
    w.into_inner()
}

pub fn encode_set_chunk_cache_center(chunk_x: i32, chunk_z: i32) -> Vec<u8> {
    let mut w = Writer::with_capacity(8);
    w.write_varint(PLAY_CLIENTBOUND_SET_CHUNK_CACHE_CENTER);
    w.write_varint(chunk_x);
    w.write_varint(chunk_z);
    w.into_inner()
}

pub fn encode_set_chunk_cache_radius(view_distance: i32) -> Vec<u8> {
    let mut w = Writer::with_capacity(4);
    w.write_varint(PLAY_CLIENTBOUND_SET_CHUNK_CACHE_RADIUS);
    w.write_varint(view_distance);
    w.into_inner()
}

pub fn encode_set_simulation_distance(distance: i32) -> Vec<u8> {
    let mut w = Writer::with_capacity(4);
    w.write_varint(PLAY_CLIENTBOUND_SET_SIMULATION_DISTANCE);
    w.write_varint(distance);
    w.into_inner()
}

pub fn encode_game_event(event: u8, value: f32) -> Vec<u8> {
    let mut w = Writer::with_capacity(8);
    w.write_varint(PLAY_CLIENTBOUND_GAME_EVENT);
    w.write_u8(event);
    w.write_f32(value);
    w.into_inner()
}

pub fn encode_keep_alive(id: i64) -> Vec<u8> {
    let mut w = Writer::with_capacity(10);
    w.write_varint(PLAY_CLIENTBOUND_KEEP_ALIVE);
    w.write_i64(id);
    w.into_inner()
}

/// Clientbound play disconnect. The reason is a Text Component (network NBT).
pub fn encode_disconnect(reason: &str) -> Vec<u8> {
    let mut w = Writer::with_capacity(reason.len() + 16);
    w.write_varint(PLAY_CLIENTBOUND_DISCONNECT);
    w.write_nbt_text_component(reason);
    w.into_inner()
}

pub fn encode_pong_response(id: i32) -> Vec<u8> {
    let mut w = Writer::with_capacity(6);
    w.write_varint(PLAY_CLIENTBOUND_PONG_RESPONSE);
    w.write_i32(id);
    w.into_inner()
}

/// Clientbound `System Chat Message` (0x7C). Content is a Text Component
/// (network NBT string tag for plain text).
pub fn encode_system_chat(text: &str, overlay: bool) -> Vec<u8> {
    let mut w = Writer::with_capacity(text.len() + 16);
    w.write_varint(PLAY_CLIENTBOUND_SYSTEM_CHAT);
    w.write_nbt_text_component(text);
    w.write_bool(overlay);
    w.into_inner()
}

#[derive(Debug, Clone)]
pub struct SynchronizePosition {
    pub teleport_id: i32,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub velocity_x: f64,
    pub velocity_y: f64,
    pub velocity_z: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub flags: i32,
}

pub fn encode_synchronize_position(pos: &SynchronizePosition) -> Vec<u8> {
    let mut w = Writer::with_capacity(72);
    w.write_varint(PLAY_CLIENTBOUND_PLAYER_POSITION);
    w.write_varint(pos.teleport_id);
    w.write_f64(pos.x);
    w.write_f64(pos.y);
    w.write_f64(pos.z);
    w.write_f64(pos.velocity_x);
    w.write_f64(pos.velocity_y);
    w.write_f64(pos.velocity_z);
    w.write_f32(pos.yaw);
    w.write_f32(pos.pitch);
    w.write_i32(pos.flags);
    w.into_inner()
}

pub fn encode_player_rotation(yaw: f32, pitch: f32) -> Vec<u8> {
    let mut w = Writer::with_capacity(12);
    w.write_varint(PLAY_CLIENTBOUND_PLAYER_ROTATION);
    w.write_f32(yaw);
    w.write_bool(false);
    w.write_f32(pitch);
    w.write_bool(false);
    w.into_inner()
}

/// Add (or refresh) a player entry in the tab list with all action fields
/// populated the same way the vanilla 26.3 server does (actions 0xFF).
pub fn encode_player_info_add(
    uuid: &[u8; 16],
    name: &str,
    game_mode: i32,
    latency: i32,
    listed: bool,
) -> Vec<u8> {
    let mut w = Writer::with_capacity(48);
    w.write_varint(PLAY_CLIENTBOUND_PLAYER_INFO_UPDATE);
    w.write_u8(0xFF);
    w.write_varint(1);
    w.write_uuid(uuid);
    // Add Player
    w.write_string(name);
    w.write_varint(0); // profile properties
                       // Initialize Chat: no signature data
    w.write_bool(false);
    // Update Game Mode
    w.write_varint(game_mode);
    // Update Listed
    w.write_bool(listed);
    // Update Latency
    w.write_varint(latency);
    // Update Display Name: absent
    w.write_bool(false);
    // Update List Priority
    w.write_varint(0);
    // Update Hat
    w.write_bool(true);
    w.into_inner()
}

pub fn encode_player_info_remove(uuids: &[[u8; 16]]) -> Vec<u8> {
    let mut w = Writer::with_capacity(8 + uuids.len() * 16);
    w.write_varint(PLAY_CLIENTBOUND_PLAYER_INFO_REMOVE);
    w.write_varint(uuids.len() as i32);
    for uuid in uuids {
        w.write_uuid(uuid);
    }
    w.into_inner()
}

/// Update one player's game mode in the tab list (action 0x04).
pub fn encode_player_info_game_mode(uuid: &[u8; 16], game_mode: i32) -> Vec<u8> {
    let mut w = Writer::with_capacity(32);
    w.write_varint(PLAY_CLIENTBOUND_PLAYER_INFO_UPDATE);
    w.write_u8(0x04);
    w.write_varint(1);
    w.write_uuid(uuid);
    w.write_varint(game_mode);
    w.into_inner()
}

/// Minimal command tree declaring `/gamemode <mode>` so vanilla clients send
/// the chat command packet instead of rejecting it locally.
pub fn encode_declare_commands() -> Vec<u8> {
    let mut w = Writer::with_capacity(64);
    w.write_varint(PLAY_CLIENTBOUND_COMMANDS);
    w.write_varint(3); // nodes: root, "gamemode", argument "mode"

    // Node 0: root, one child (node 1).
    w.write_u8(0x00);
    w.write_varint(1);
    w.write_varint(1);

    // Node 1: literal "gamemode" (executable), one child (node 2).
    w.write_u8(0x01 | 0x04);
    w.write_varint(1);
    w.write_varint(2);
    w.write_string("gamemode");

    // Node 2: argument "mode" (brigadier:string, SINGLE_WORD), executable.
    w.write_u8(0x02 | 0x04);
    w.write_varint(0);
    w.write_string("mode");
    w.write_varint(5); // parser id: brigadier:string
    w.write_varint(0); // SINGLE_WORD

    w.write_varint(0); // root node index
    w.into_inner()
}

/// Broadcast game mode change: event 3 with the new mode as float value.
pub fn encode_change_game_mode_event(game_mode: u8) -> Vec<u8> {
    encode_game_event(3, f32::from(game_mode))
}

pub fn encode_update_time(age: i64, clocks: &[(i32, i64, f32, f32)]) -> Vec<u8> {
    let mut w = Writer::with_capacity(32 + clocks.len() * 16);
    w.write_varint(PLAY_CLIENTBOUND_SET_TIME);
    w.write_i64(age);
    w.write_varint(clocks.len() as i32);
    for (id, ticks, partial, rate) in clocks {
        w.write_varint(*id);
        w.write_varlong(*ticks);
        w.write_f32(*partial);
        w.write_f32(*rate);
    }
    w.into_inner()
}

pub fn encode_set_health(health: f32, food: i32, saturation: f32) -> Vec<u8> {
    let mut w = Writer::with_capacity(16);
    w.write_varint(PLAY_CLIENTBOUND_SET_HEALTH);
    w.write_f32(health);
    w.write_varint(food);
    w.write_f32(saturation);
    w.into_inner()
}

pub fn encode_set_experience(bar: f32, level: i32, total: i32) -> Vec<u8> {
    let mut w = Writer::with_capacity(16);
    w.write_varint(PLAY_CLIENTBOUND_SET_EXPERIENCE);
    w.write_f32(bar);
    w.write_varint(level);
    w.write_varint(total);
    w.into_inner()
}

pub fn encode_ticking_state(tick_rate: f32, frozen: bool) -> Vec<u8> {
    let mut w = Writer::with_capacity(8);
    w.write_varint(PLAY_CLIENTBOUND_TICKING_STATE);
    w.write_f32(tick_rate);
    w.write_bool(frozen);
    w.into_inner()
}

pub fn encode_ticking_step(steps: i32) -> Vec<u8> {
    let mut w = Writer::with_capacity(4);
    w.write_varint(PLAY_CLIENTBOUND_TICKING_STEP);
    w.write_varint(steps);
    w.into_inner()
}

#[derive(Debug, Clone)]
pub struct AttributeModifier<'a> {
    pub id: &'a str,
    pub amount: f64,
    pub operation: i32,
}

#[derive(Debug, Clone)]
pub struct AttributeEntry<'a> {
    pub id: i32,
    pub value: f64,
    pub modifiers: Vec<AttributeModifier<'a>>,
}

pub fn encode_update_attributes(entity_id: i32, attributes: &[AttributeEntry<'_>]) -> Vec<u8> {
    let mut w = Writer::with_capacity(64 + attributes.len() * 32);
    w.write_varint(PLAY_CLIENTBOUND_UPDATE_ATTRIBUTES);
    w.write_varint(entity_id);
    w.write_varint(attributes.len() as i32);
    for attr in attributes {
        w.write_varint(attr.id);
        w.write_f64(attr.value);
        w.write_varint(attr.modifiers.len() as i32);
        for modifier in &attr.modifiers {
            w.write_string(modifier.id);
            w.write_f64(modifier.amount);
            w.write_varint(modifier.operation);
        }
    }
    w.into_inner()
}

pub fn encode_chunk_batch_start() -> Vec<u8> {
    let mut w = Writer::with_capacity(2);
    w.write_varint(PLAY_CLIENTBOUND_CHUNK_BATCH_START);
    w.into_inner()
}

pub fn encode_chunk_batch_finished(count: i32) -> Vec<u8> {
    let mut w = Writer::with_capacity(6);
    w.write_varint(PLAY_CLIENTBOUND_CHUNK_BATCH_FINISHED);
    w.write_varint(count);
    w.into_inner()
}

/// 26.3 light data block: four `BitSet`s encoded as VarInt-prefixed byte
/// arrays of little-endian bits, then prefixed arrays of 2048-byte layers.
#[derive(Debug, Clone, Copy)]
pub struct LightData<'a> {
    pub sky_mask: &'a [u8],
    pub block_mask: &'a [u8],
    pub empty_sky_mask: &'a [u8],
    pub empty_block_mask: &'a [u8],
    pub sky_arrays: &'a [&'a [u8]],
    pub block_arrays: &'a [&'a [u8]],
}

pub fn encode_level_chunk_with_light(
    chunk_x: i32,
    chunk_z: i32,
    heightmaps: &[(i32, &[i64])],
    data: &[u8],
    light: &LightData<'_>,
) -> Vec<u8> {
    let mut w = Writer::with_capacity(64 + data.len() + 4096 + 256);
    w.write_varint(PLAY_CLIENTBOUND_LEVEL_CHUNK_WITH_LIGHT);
    w.write_i32(chunk_x);
    w.write_i32(chunk_z);
    w.write_varint(heightmaps.len() as i32);
    for (kind, longs) in heightmaps {
        w.write_varint(*kind);
        w.write_varint(longs.len() as i32);
        for value in *longs {
            w.write_i64(*value);
        }
    }
    w.write_byte_array(data);
    w.write_varint(0); // block entities
    w.write_byte_array(light.sky_mask);
    w.write_byte_array(light.block_mask);
    w.write_byte_array(light.empty_sky_mask);
    w.write_byte_array(light.empty_block_mask);
    w.write_varint(light.sky_arrays.len() as i32);
    for layer in light.sky_arrays {
        w.write_byte_array(layer);
    }
    w.write_varint(light.block_arrays.len() as i32);
    for layer in light.block_arrays {
        w.write_byte_array(layer);
    }
    w.into_inner()
}

// ---------------------------------------------------------------------------
// Serverbound decoders
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AcceptTeleportation {
    pub teleport_id: i32,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
}

pub fn decode_accept_teleportation(body: &[u8]) -> Result<AcceptTeleportation> {
    let (id, payload) = split_packet(body)?;
    if id != PLAY_SERVERBOUND_ACCEPT_TELEPORTATION {
        return Err(unexpected("play", id));
    }
    let mut r = Reader::new(payload);
    let teleport_id = r.read_varint()?;
    let x = ensure_finite("x", r.read_f64()?)?;
    let y = ensure_finite("y", r.read_f64()?)?;
    let z = ensure_finite("z", r.read_f64()?)?;
    let yaw = ensure_finite_f32("yaw", r.read_f32()?)?;
    let pitch = ensure_finite_f32("pitch", r.read_f32()?)?;
    r.finish()?;
    Ok(AcceptTeleportation {
        teleport_id,
        x,
        y,
        z,
        yaw,
        pitch,
    })
}

pub fn decode_keep_alive(body: &[u8]) -> Result<i64> {
    let (id, payload) = split_packet(body)?;
    if id != PLAY_SERVERBOUND_KEEP_ALIVE {
        return Err(unexpected("play", id));
    }
    let mut r = Reader::new(payload);
    let value = r.read_i64()?;
    r.finish()?;
    Ok(value)
}

pub fn decode_pong(body: &[u8]) -> Result<i32> {
    let (id, payload) = split_packet(body)?;
    if id != PLAY_SERVERBOUND_PONG {
        return Err(unexpected("play", id));
    }
    let mut r = Reader::new(payload);
    let value = r.read_i32()?;
    r.finish()?;
    Ok(value)
}

pub fn decode_chunk_batch_received(body: &[u8]) -> Result<f32> {
    let (id, payload) = split_packet(body)?;
    if id != PLAY_SERVERBOUND_CHUNK_BATCH_RECEIVED {
        return Err(unexpected("play", id));
    }
    let mut r = Reader::new(payload);
    let value = r.read_f32()?;
    r.finish()?;
    ensure_finite_f32("chunks_per_tick", value)
}

pub fn decode_client_command(body: &[u8]) -> Result<i32> {
    let (id, payload) = split_packet(body)?;
    if id != PLAY_SERVERBOUND_CLIENT_COMMAND {
        return Err(unexpected("play", id));
    }
    let mut r = Reader::new(payload);
    let action = r.read_varint()?;
    r.finish()?;
    Ok(action)
}

pub fn decode_client_tick_end(body: &[u8]) -> Result<()> {
    let (id, payload) = split_packet(body)?;
    if id != PLAY_SERVERBOUND_CLIENT_TICK_END {
        return Err(unexpected("play", id));
    }
    Reader::new(payload).finish()
}

pub fn decode_client_information(body: &[u8]) -> Result<ClientInformation> {
    let (id, payload) = split_packet(body)?;
    if id != PLAY_SERVERBOUND_CLIENT_INFORMATION {
        return Err(unexpected("play", id));
    }
    let mut r = Reader::new(payload);
    let info = ClientInformation::decode_payload(&mut r)?;
    r.finish()?;
    Ok(info)
}

pub fn decode_configuration_acknowledged(body: &[u8]) -> Result<()> {
    let (id, payload) = split_packet(body)?;
    if id != PLAY_SERVERBOUND_CONFIGURATION_ACKNOWLEDGED {
        return Err(unexpected("play", id));
    }
    Reader::new(payload).finish()
}

pub fn decode_ping_request(body: &[u8]) -> Result<i32> {
    let (id, payload) = split_packet(body)?;
    if id != PLAY_SERVERBOUND_PING_REQUEST {
        return Err(unexpected("play", id));
    }
    let mut r = Reader::new(payload);
    let value = r.read_i32()?;
    r.finish()?;
    Ok(value)
}

pub fn decode_attack(body: &[u8]) -> Result<i32> {
    let (id, payload) = split_packet(body)?;
    if id != PLAY_SERVERBOUND_ATTACK {
        return Err(unexpected("play", id));
    }
    let mut r = Reader::new(payload);
    let entity_id = r.read_varint()?;
    r.finish()?;
    Ok(entity_id)
}

pub fn decode_punch(body: &[u8]) -> Result<()> {
    let (id, payload) = split_packet(body)?;
    if id != PLAY_SERVERBOUND_PUNCH {
        return Err(unexpected("play", id));
    }
    Reader::new(payload).finish()
}

pub fn decode_set_carried_item(body: &[u8]) -> Result<i16> {
    let (id, payload) = split_packet(body)?;
    if id != PLAY_SERVERBOUND_SET_CARRIED_ITEM {
        return Err(unexpected("play", id));
    }
    let mut r = Reader::new(payload);
    let slot = r.read_i16()?;
    r.finish()?;
    Ok(slot)
}

fn read_simple_slot(r: &mut Reader<'_>) -> Result<Option<ItemStack>> {
    let count = r.read_varint()?;
    if count <= 0 {
        return Ok(None);
    }
    let item_id = r.read_varint()?;
    let added = r.read_varint()?;
    if added != 0 {
        return Err(ProtocolError::InvalidField(
            "item stack components are not supported",
        ));
    }
    let removed = r.read_varint()?;
    if removed != 0 {
        return Err(ProtocolError::InvalidField(
            "removed item stack components are not supported",
        ));
    }
    if item_id <= 0 {
        return Ok(None);
    }
    Ok(Some(ItemStack { item_id, count }))
}

pub fn decode_set_creative_mode_slot(body: &[u8]) -> Result<(i16, Option<ItemStack>)> {
    let (id, payload) = split_packet(body)?;
    if id != PLAY_SERVERBOUND_SET_CREATIVE_MODE_SLOT {
        return Err(unexpected("play", id));
    }
    let mut r = Reader::new(payload);
    let slot = r.read_i16()?;
    let item = read_simple_slot(&mut r)?;
    r.finish()?;
    Ok((slot, item))
}

/// Serverbound `Click Container` (0x12): only the action header is needed;
/// client-predicted changed slots and carried item are validated as hashed
/// slots and discarded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContainerClick {
    pub window_id: i32,
    pub state_id: i32,
    pub slot: i16,
    pub button: i8,
    pub mode: i32,
}

fn skip_hashed_slot(r: &mut Reader<'_>) -> Result<()> {
    if !r.read_bool()? {
        return Ok(());
    }
    let _item_id = r.read_varint()?;
    let _count = r.read_varint()?;
    let added = r.read_count(128)?;
    for _ in 0..added {
        let _component = r.read_varint()?;
        let _hash = r.read_i32()?;
    }
    let removed = r.read_count(128)?;
    for _ in 0..removed {
        let _component = r.read_varint()?;
    }
    Ok(())
}

pub fn decode_container_click(body: &[u8]) -> Result<ContainerClick> {
    let (id, payload) = split_packet(body)?;
    if id != PLAY_SERVERBOUND_CONTAINER_CLICK {
        return Err(unexpected("play", id));
    }
    let mut r = Reader::new(payload);
    let window_id = r.read_varint()?;
    let state_id = r.read_varint()?;
    let slot = r.read_i16()?;
    let button = r.read_i8()?;
    let mode = r.read_varint()?;
    let changed_slots = r.read_count(128)?;
    for _ in 0..changed_slots {
        let _slot = r.read_i16()?;
        skip_hashed_slot(&mut r)?;
    }
    skip_hashed_slot(&mut r)?; // carried item
    r.finish()?;
    Ok(ContainerClick {
        window_id,
        state_id,
        slot,
        button,
        mode,
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UseItemOn {
    pub hand: i32,
    pub location: i64,
    pub face: i32,
    pub cursor_x: f32,
    pub cursor_y: f32,
    pub cursor_z: f32,
    pub inside_block: bool,
    pub world_border_hit: bool,
    pub sequence: i32,
}

pub fn decode_use_item_on(body: &[u8]) -> Result<UseItemOn> {
    let (id, payload) = split_packet(body)?;
    if id != PLAY_SERVERBOUND_USE_ITEM_ON {
        return Err(unexpected("play", id));
    }
    let mut r = Reader::new(payload);
    let hand = r.read_varint()?;
    let location = r.read_i64()?;
    let face = r.read_varint()?;
    let cursor_x = ensure_finite_f32("cursor_x", r.read_f32()?)?;
    let cursor_y = ensure_finite_f32("cursor_y", r.read_f32()?)?;
    let cursor_z = ensure_finite_f32("cursor_z", r.read_f32()?)?;
    let inside_block = r.read_bool()?;
    let world_border_hit = r.read_bool()?;
    let sequence = r.read_varint()?;
    r.finish()?;
    Ok(UseItemOn {
        hand,
        location,
        face,
        cursor_x,
        cursor_y,
        cursor_z,
        inside_block,
        world_border_hit,
        sequence,
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UseItem {
    pub hand: i32,
    pub sequence: i32,
}

pub fn decode_use_item(body: &[u8]) -> Result<UseItem> {
    let (id, payload) = split_packet(body)?;
    if id != PLAY_SERVERBOUND_USE_ITEM {
        return Err(unexpected("play", id));
    }
    let mut r = Reader::new(payload);
    let hand = r.read_varint()?;
    let sequence = r.read_varint()?;
    let _yaw = ensure_finite_f32("yaw", r.read_f32()?)?;
    let _pitch = ensure_finite_f32("pitch", r.read_f32()?)?;
    r.finish()?;
    Ok(UseItem { hand, sequence })
}

pub fn decode_player_abilities(body: &[u8]) -> Result<i8> {
    let (id, payload) = split_packet(body)?;
    if id != PLAY_SERVERBOUND_PLAYER_ABILITIES {
        return Err(unexpected("play", id));
    }
    let mut r = Reader::new(payload);
    let flags = r.read_i8()?;
    r.finish()?;
    Ok(flags)
}

pub fn decode_player_input(body: &[u8]) -> Result<u8> {
    let (id, payload) = split_packet(body)?;
    if id != PLAY_SERVERBOUND_PLAYER_INPUT {
        return Err(unexpected("play", id));
    }
    let mut r = Reader::new(payload);
    let flags = r.read_u8()?;
    r.finish()?;
    Ok(flags)
}

pub fn decode_player_command(body: &[u8]) -> Result<(i32, i32, i32)> {
    let (id, payload) = split_packet(body)?;
    if id != PLAY_SERVERBOUND_PLAYER_COMMAND {
        return Err(unexpected("play", id));
    }
    let mut r = Reader::new(payload);
    let entity_id = r.read_varint()?;
    let action = r.read_varint()?;
    let jump_boost = r.read_varint()?;
    r.finish()?;
    Ok((entity_id, action, jump_boost))
}

pub fn decode_player_action(body: &[u8]) -> Result<(i32, i64, u8, i32)> {
    let (id, payload) = split_packet(body)?;
    if id != PLAY_SERVERBOUND_PLAYER_ACTION {
        return Err(unexpected("play", id));
    }
    let mut r = Reader::new(payload);
    let status = r.read_varint()?;
    let location = r.read_i64()?;
    let face = r.read_u8()?;
    let sequence = r.read_varint()?;
    r.finish()?;
    Ok((status, location, face, sequence))
}

pub fn decode_player_loaded(body: &[u8]) -> Result<()> {
    let (id, payload) = split_packet(body)?;
    if id != PLAY_SERVERBOUND_PLAYER_LOADED {
        return Err(unexpected("play", id));
    }
    Reader::new(payload).finish()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MovePlayerPos {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub flags: u8,
}

pub fn decode_move_player_pos(body: &[u8]) -> Result<MovePlayerPos> {
    let (id, payload) = split_packet(body)?;
    if id != PLAY_SERVERBOUND_MOVE_PLAYER_POS {
        return Err(unexpected("play", id));
    }
    let mut r = Reader::new(payload);
    let x = ensure_finite("x", r.read_f64()?)?;
    let y = ensure_finite("y", r.read_f64()?)?;
    let z = ensure_finite("z", r.read_f64()?)?;
    let flags = r.read_u8()?;
    r.finish()?;
    Ok(MovePlayerPos { x, y, z, flags })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MovePlayerPosRot {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub flags: u8,
}

pub fn decode_move_player_pos_rot(body: &[u8]) -> Result<MovePlayerPosRot> {
    let (id, payload) = split_packet(body)?;
    if id != PLAY_SERVERBOUND_MOVE_PLAYER_POS_ROT {
        return Err(unexpected("play", id));
    }
    let mut r = Reader::new(payload);
    let x = ensure_finite("x", r.read_f64()?)?;
    let y = ensure_finite("y", r.read_f64()?)?;
    let z = ensure_finite("z", r.read_f64()?)?;
    let yaw = ensure_finite_f32("yaw", r.read_f32()?)?;
    let pitch = ensure_finite_f32("pitch", r.read_f32()?)?;
    let flags = r.read_u8()?;
    r.finish()?;
    Ok(MovePlayerPosRot {
        x,
        y,
        z,
        yaw,
        pitch,
        flags,
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MovePlayerRot {
    pub yaw: f32,
    pub pitch: f32,
    pub flags: u8,
}

pub fn decode_move_player_rot(body: &[u8]) -> Result<MovePlayerRot> {
    let (id, payload) = split_packet(body)?;
    if id != PLAY_SERVERBOUND_MOVE_PLAYER_ROT {
        return Err(unexpected("play", id));
    }
    let mut r = Reader::new(payload);
    let yaw = ensure_finite_f32("yaw", r.read_f32()?)?;
    let pitch = ensure_finite_f32("pitch", r.read_f32()?)?;
    let flags = r.read_u8()?;
    r.finish()?;
    Ok(MovePlayerRot { yaw, pitch, flags })
}

pub fn decode_move_player_status_only(body: &[u8]) -> Result<u8> {
    let (id, payload) = split_packet(body)?;
    if id != PLAY_SERVERBOUND_MOVE_PLAYER_STATUS_ONLY {
        return Err(unexpected("play", id));
    }
    let mut r = Reader::new(payload);
    let flags = r.read_u8()?;
    r.finish()?;
    Ok(flags)
}

/// Decode a plain or signed chat command. Only the command text is needed by
/// the server core; signed command payload fields are validated leniently.
pub fn decode_chat_command(body: &[u8]) -> Result<(bool, String)> {
    let (id, payload) = split_packet(body)?;
    let signed = match id {
        PLAY_SERVERBOUND_CHAT_COMMAND => false,
        PLAY_SERVERBOUND_CHAT_COMMAND_SIGNED => true,
        other => return Err(unexpected("play", other)),
    };
    let mut r = Reader::new(payload);
    let command = r.read_string(32767)?;
    if !signed {
        r.finish()?;
    }
    Ok((signed, command))
}

pub fn decode_chat_message(body: &[u8]) -> Result<String> {
    let (id, payload) = split_packet(body)?;
    if id != PLAY_SERVERBOUND_CHAT_MESSAGE {
        return Err(unexpected("play", id));
    }
    let mut r = Reader::new(payload);
    let message = r.read_string(256)?;
    let _timestamp = r.read_i64()?;
    let _salt = r.read_i64()?;
    if r.read_bool()? {
        let mut signature = [0u8; 256];
        r.read_exact(&mut signature)?;
    }
    let _message_count = r.read_varint()?;
    let mut acknowledged = [0u8; 3];
    r.read_exact(&mut acknowledged)?;
    let _checksum = r.read_u8()?;
    r.finish()?;
    Ok(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_action_status_ids_match_26_3_ordinals() {
        assert_eq!(PLAYER_ACTION_START_DESTROY_BLOCK, 0);
        assert_eq!(PLAYER_ACTION_CHANGE_DESTROY_DIRECTION, 1);
        assert_eq!(PLAYER_ACTION_ABORT_DESTROY_BLOCK, 2);
        assert_eq!(PLAYER_ACTION_STOP_DESTROY_BLOCK, 3);
        assert_eq!(PLAYER_ACTION_DROP_ALL_ITEMS, 4);
        assert_eq!(PLAYER_ACTION_DROP_ITEM, 5);
        assert_eq!(PLAYER_ACTION_RELEASE_USE_ITEM, 6);
        assert_eq!(PLAYER_ACTION_SWAP_ITEM_WITH_OFFHAND, 7);
        assert_eq!(PLAYER_ACTION_STAB, 8);

        let mut w = Writer::new();
        w.write_varint(PLAY_SERVERBOUND_PLAYER_ACTION);
        w.write_varint(PLAYER_ACTION_DROP_ITEM);
        w.write_i64(-1);
        w.write_u8(1);
        w.write_varint(42);
        let (action, location, face, sequence) = decode_player_action(w.as_slice()).unwrap();
        assert_eq!(action, PLAYER_ACTION_DROP_ITEM);
        assert_eq!(location, -1);
        assert_eq!(face, 1);
        assert_eq!(sequence, 42);
    }

    #[test]
    fn login_play_matches_vanilla_shape() {
        let login = LoginPlay {
            entity_id: 1,
            hardcore: false,
            dimension_names: vec![
                "minecraft:overworld".to_owned(),
                "minecraft:the_nether".to_owned(),
                "minecraft:the_end".to_owned(),
            ],
            max_players: 20,
            view_distance: 8,
            simulation_distance: 8,
            reduced_debug_info: false,
            enable_respawn_screen: true,
            limited_crafting: false,
            dimension_type: 0,
            dimension_name: "minecraft:overworld".to_owned(),
            hashed_seed: 0,
            game_mode: 0,
            previous_game_mode: 0,
            is_debug: false,
            is_flat: true,
            portal_cooldown: 0,
            sea_level: -63,
            online_mode: false,
            enforces_secure_chat: false,
        };
        let packet = encode_login_play(&login);
        let (id, payload) = split_packet(&packet).unwrap();
        assert_eq!(id, PLAY_CLIENTBOUND_LOGIN);
        let mut r = Reader::new(payload);
        assert_eq!(r.read_i32().unwrap(), 1);
        assert!(!r.read_bool().unwrap());
        assert_eq!(r.read_count(64).unwrap(), 3);
        assert_eq!(r.read_string(32767).unwrap(), "minecraft:overworld");
        assert_eq!(r.read_string(32767).unwrap(), "minecraft:the_nether");
        assert_eq!(r.read_string(32767).unwrap(), "minecraft:the_end");
        assert_eq!(r.read_varint().unwrap(), 20);
        assert_eq!(r.read_varint().unwrap(), 8);
        assert_eq!(r.read_varint().unwrap(), 8);
        assert!(!r.read_bool().unwrap());
        assert!(r.read_bool().unwrap());
        assert!(!r.read_bool().unwrap());
        assert_eq!(r.read_varint().unwrap(), 0);
        assert_eq!(r.read_string(32767).unwrap(), "minecraft:overworld");
        assert_eq!(r.read_i64().unwrap(), 0);
        assert_eq!(r.read_varint().unwrap(), 0);
        assert_eq!(r.read_varint().unwrap(), 0);
        assert!(!r.read_bool().unwrap());
        assert!(r.read_bool().unwrap());
        assert!(!r.read_bool().unwrap());
        assert_eq!(r.read_varint().unwrap(), 0);
        assert_eq!(r.read_varint().unwrap(), -63);
        assert!(!r.read_bool().unwrap());
        assert!(!r.read_bool().unwrap());
        r.finish().unwrap();
    }

    #[test]
    fn player_info_add_layout() {
        let uuid = [7u8; 16];
        let packet = encode_player_info_add(&uuid, "Steve", 0, 12, true);
        let (id, payload) = split_packet(&packet).unwrap();
        assert_eq!(id, PLAY_CLIENTBOUND_PLAYER_INFO_UPDATE);
        let mut r = Reader::new(payload);
        assert_eq!(r.read_u8().unwrap(), 0xff);
        assert_eq!(r.read_count(64).unwrap(), 1);
        assert_eq!(r.read_uuid().unwrap(), uuid);
        assert_eq!(r.read_string(16).unwrap(), "Steve");
        assert_eq!(r.read_count(64).unwrap(), 0);
        assert!(!r.read_bool().unwrap());
        assert_eq!(r.read_varint().unwrap(), 0);
        assert!(r.read_bool().unwrap());
        assert_eq!(r.read_varint().unwrap(), 12);
        assert!(!r.read_bool().unwrap());
        assert_eq!(r.read_varint().unwrap(), 0);
        assert!(r.read_bool().unwrap());
        r.finish().unwrap();
    }

    #[test]
    fn command_tree_and_game_mode_packets() {
        let packet = encode_declare_commands();
        let (id, payload) = split_packet(&packet).unwrap();
        assert_eq!(id, PLAY_CLIENTBOUND_COMMANDS);
        let mut r = Reader::new(payload);
        assert_eq!(r.read_count(64).unwrap(), 3);
        // root
        assert_eq!(r.read_u8().unwrap(), 0x00);
        assert_eq!(r.read_count(64).unwrap(), 1);
        assert_eq!(r.read_varint().unwrap(), 1);
        // literal gamemode
        assert_eq!(r.read_u8().unwrap(), 0x05);
        assert_eq!(r.read_count(64).unwrap(), 1);
        assert_eq!(r.read_varint().unwrap(), 2);
        assert_eq!(r.read_string(128).unwrap(), "gamemode");
        // argument mode
        assert_eq!(r.read_u8().unwrap(), 0x06);
        assert_eq!(r.read_count(64).unwrap(), 0);
        assert_eq!(r.read_string(128).unwrap(), "mode");
        assert_eq!(r.read_varint().unwrap(), 5);
        assert_eq!(r.read_varint().unwrap(), 0);
        assert_eq!(r.read_varint().unwrap(), 0);
        r.finish().unwrap();

        let packet = encode_player_info_game_mode(&[9u8; 16], 3);
        let (id, payload) = split_packet(&packet).unwrap();
        assert_eq!(id, PLAY_CLIENTBOUND_PLAYER_INFO_UPDATE);
        let mut r = Reader::new(payload);
        assert_eq!(r.read_u8().unwrap(), 0x04);
        assert_eq!(r.read_count(64).unwrap(), 1);
        assert_eq!(r.read_uuid().unwrap(), [9u8; 16]);
        assert_eq!(r.read_varint().unwrap(), 3);
        r.finish().unwrap();

        let event = encode_change_game_mode_event(1);
        let (id, payload) = split_packet(&event).unwrap();
        assert_eq!(id, PLAY_CLIENTBOUND_GAME_EVENT);
        let mut r = Reader::new(payload);
        assert_eq!(r.read_u8().unwrap(), 3);
        assert_eq!(r.read_f32().unwrap(), 1.0);
        r.finish().unwrap();
    }

    #[test]
    fn block_update_and_item_entity_packets() {
        let add = encode_add_entity(&AddEntity {
            entity_id: 42,
            uuid: [3u8; 16],
            entity_type: 72,
            x: 1.5,
            y: 64.25,
            z: -2.5,
            yaw: 0.0,
            pitch: 0.0,
            head_yaw: 0.0,
        });
        let (id, payload) = split_packet(&add).unwrap();
        assert_eq!(id, PLAY_CLIENTBOUND_ADD_ENTITY);
        let mut r = Reader::new(payload);
        assert_eq!(r.read_varint().unwrap(), 42);
        assert_eq!(r.read_uuid().unwrap(), [3u8; 16]);
        assert_eq!(r.read_varint().unwrap(), 72);
        assert_eq!(r.read_f64().unwrap(), 1.5);
        assert_eq!(r.read_f64().unwrap(), 64.25);
        assert_eq!(r.read_f64().unwrap(), -2.5);
        assert_eq!(r.read_u8().unwrap(), 0); // zero LpVec3
        assert_eq!(r.read_u8().unwrap(), 0);
        assert_eq!(r.read_u8().unwrap(), 0);
        assert_eq!(r.read_u8().unwrap(), 0);
        assert_eq!(r.read_varint().unwrap(), 0);
        r.finish().unwrap();

        let meta = encode_set_item_entity_data(42, 55, 1);
        let (id, payload) = split_packet(&meta).unwrap();
        assert_eq!(id, PLAY_CLIENTBOUND_SET_ENTITY_DATA);
        let mut r = Reader::new(payload);
        assert_eq!(r.read_varint().unwrap(), 42);
        assert_eq!(r.read_u8().unwrap(), 8); // Item metadata index
        assert_eq!(r.read_varint().unwrap(), 7); // ITEM_STACK serializer
        assert_eq!(r.read_varint().unwrap(), 1); // item count
        assert_eq!(r.read_varint().unwrap(), 55); // item id
        assert_eq!(r.read_varint().unwrap(), 0); // components added
        assert_eq!(r.read_varint().unwrap(), 0); // components removed
        assert_eq!(r.read_u8().unwrap(), 0xff);
        r.finish().unwrap();

        let block = encode_block_update(1, -60, -2, 0);
        let (id, payload) = split_packet(&block).unwrap();
        assert_eq!(id, PLAY_CLIENTBOUND_BLOCK_UPDATE);
        let mut r = Reader::new(payload);
        let packed = r.read_i64().unwrap();
        assert_eq!(unpack_block_position(packed), (1, -60, -2));
        assert_eq!(r.read_varint().unwrap(), 0);
        r.finish().unwrap();

        let ack = encode_block_changed_ack(9);
        let (id, payload) = split_packet(&ack).unwrap();
        assert_eq!(id, PLAY_CLIENTBOUND_BLOCK_CHANGED_ACK);
        let mut r = Reader::new(payload);
        assert_eq!(r.read_varint().unwrap(), 9);
        r.finish().unwrap();
    }

    #[test]
    fn inventory_packets_layout() {
        let item = Some(ItemStack {
            item_id: 55,
            count: 3,
        });
        let mut slots = vec![None; 46];
        slots[36] = item;
        let packet = encode_set_container_content(0, 1, &slots);
        let (id, payload) = split_packet(&packet).unwrap();
        assert_eq!(id, PLAY_CLIENTBOUND_SET_CONTAINER_CONTENT);
        let mut r = Reader::new(payload);
        assert_eq!(r.read_varint().unwrap(), 0);
        assert_eq!(r.read_varint().unwrap(), 1);
        assert_eq!(r.read_count(64).unwrap(), 46);
        for index in 0..46 {
            if index == 36 {
                assert_eq!(r.read_varint().unwrap(), 3);
                assert_eq!(r.read_varint().unwrap(), 55);
                assert_eq!(r.read_varint().unwrap(), 0);
                assert_eq!(r.read_varint().unwrap(), 0);
            } else {
                assert_eq!(r.read_varint().unwrap(), 0);
            }
        }
        assert_eq!(r.read_varint().unwrap(), 0); // carried
        r.finish().unwrap();

        let packet = encode_set_container_slot(0, 1, 36, item);
        let (id, payload) = split_packet(&packet).unwrap();
        assert_eq!(id, PLAY_CLIENTBOUND_SET_CONTAINER_SLOT);
        let mut r = Reader::new(payload);
        assert_eq!(r.read_varint().unwrap(), 0);
        assert_eq!(r.read_varint().unwrap(), 1);
        assert_eq!(r.read_i16().unwrap(), 36);
        assert_eq!(r.read_varint().unwrap(), 3);
        assert_eq!(r.read_varint().unwrap(), 55);
        assert_eq!(r.read_varint().unwrap(), 0);
        assert_eq!(r.read_varint().unwrap(), 0);
        r.finish().unwrap();

        let mut w = Writer::new();
        w.write_varint(PLAY_SERVERBOUND_SET_CREATIVE_MODE_SLOT);
        w.write_i16(36);
        w.write_varint(1);
        w.write_varint(1); // stone
        w.write_varint(0);
        w.write_varint(0);
        let (slot, decoded) = decode_set_creative_mode_slot(w.as_slice()).unwrap();
        assert_eq!(slot, 36);
        assert_eq!(
            decoded,
            Some(ItemStack {
                item_id: 1,
                count: 1
            })
        );

        let mut w = Writer::new();
        w.write_varint(PLAY_SERVERBOUND_USE_ITEM_ON);
        w.write_varint(0);
        w.write_block_position(1, 64, -2);
        w.write_varint(1);
        w.write_f32(0.5);
        w.write_f32(0.75);
        w.write_f32(0.25);
        w.write_bool(false);
        w.write_bool(false);
        w.write_varint(7);
        let action = decode_use_item_on(w.as_slice()).unwrap();
        assert_eq!(action.hand, 0);
        assert_eq!(unpack_block_position(action.location), (1, 64, -2));
        assert_eq!(action.face, 1);
        assert_eq!(action.cursor_y, 0.75);
        assert_eq!(action.sequence, 7);

        let mut w = Writer::new();
        w.write_varint(PLAY_SERVERBOUND_USE_ITEM);
        w.write_varint(0);
        w.write_varint(9);
        w.write_f32(12.0);
        w.write_f32(-30.0);
        let use_item = decode_use_item(w.as_slice()).unwrap();
        assert_eq!(use_item.sequence, 9);

        let mut w = Writer::new();
        w.write_varint(PLAY_SERVERBOUND_CONTAINER_CLICK);
        w.write_varint(0);
        w.write_varint(1);
        w.write_i16(36);
        w.write_u8(1);
        w.write_varint(4);
        w.write_varint(1);
        w.write_i16(37);
        w.write_bool(true);
        w.write_varint(55);
        w.write_varint(2);
        w.write_varint(1);
        w.write_varint(7);
        w.write_i32(0x1234_5678);
        w.write_varint(0);
        w.write_bool(false);
        let click = decode_container_click(w.as_slice()).unwrap();
        assert_eq!(
            click,
            ContainerClick {
                window_id: 0,
                state_id: 1,
                slot: 36,
                button: 1,
                mode: 4,
            }
        );
    }

    #[test]
    fn pvp_and_equipment_packets_layout() {
        let packet = encode_set_equipment_main_hand(
            7,
            Some(ItemStack {
                item_id: 55,
                count: 3,
            }),
        );
        let (id, payload) = split_packet(&packet).unwrap();
        assert_eq!(id, PLAY_CLIENTBOUND_SET_EQUIPMENT);
        let mut r = Reader::new(payload);
        assert_eq!(r.read_varint().unwrap(), 7);
        assert_eq!(r.read_u8().unwrap(), 0);
        assert_eq!(r.read_varint().unwrap(), 3);
        assert_eq!(r.read_varint().unwrap(), 55);
        assert_eq!(r.read_varint().unwrap(), 0);
        assert_eq!(r.read_varint().unwrap(), 0);
        r.finish().unwrap();

        let empty = encode_set_equipment_main_hand(7, None);
        let (_, payload) = split_packet(&empty).unwrap();
        let mut r = Reader::new(payload);
        assert_eq!(r.read_varint().unwrap(), 7);
        assert_eq!(r.read_u8().unwrap(), 0);
        assert_eq!(r.read_varint().unwrap(), 0);
        r.finish().unwrap();

        let swing = encode_swing_animation(3, 0, 1, 6);
        let (id, payload) = split_packet(&swing).unwrap();
        assert_eq!(id, PLAY_CLIENTBOUND_SWING_ANIMATION);
        let mut r = Reader::new(payload);
        assert_eq!(r.read_varint().unwrap(), 3);
        assert_eq!(r.read_varint().unwrap(), 0);
        assert_eq!(r.read_varint().unwrap(), 1);
        assert_eq!(r.read_varint().unwrap(), 6);
        r.finish().unwrap();

        let damage = encode_damage_event(5, 34, Some(3), Some(3), None);
        let (id, payload) = split_packet(&damage).unwrap();
        assert_eq!(id, PLAY_CLIENTBOUND_DAMAGE_EVENT);
        let mut r = Reader::new(payload);
        assert_eq!(r.read_varint().unwrap(), 5);
        assert_eq!(r.read_varint().unwrap(), 34);
        assert_eq!(r.read_varint().unwrap(), 4); // entity id 3 + 1
        assert_eq!(r.read_varint().unwrap(), 4);
        assert!(!r.read_bool().unwrap());
        r.finish().unwrap();

        let hurt = encode_hurt_animation(5, 45.0);
        let (id, payload) = split_packet(&hurt).unwrap();
        assert_eq!(id, PLAY_CLIENTBOUND_HURT_ANIMATION);
        let mut r = Reader::new(payload);
        assert_eq!(r.read_varint().unwrap(), 5);
        assert_eq!(r.read_f32().unwrap(), 45.0);
        r.finish().unwrap();

        let death = encode_combat_death(5, "Bob was slain by Alice");
        let (id, payload) = split_packet(&death).unwrap();
        assert_eq!(id, PLAY_CLIENTBOUND_COMBAT_DEATH);
        let mut r = Reader::new(payload);
        assert_eq!(r.read_varint().unwrap(), 5);
        assert_eq!(r.read_u8().unwrap(), 8); // TAG_String
        let len = r.read_u16().unwrap() as usize;
        let mut text = vec![0u8; len];
        r.read_exact(&mut text).unwrap();
        assert_eq!(text, b"Bob was slain by Alice");
        r.finish().unwrap();

        let respawn = encode_respawn(&Respawn {
            dimension_type: 0,
            dimension_name: "minecraft:overworld".to_owned(),
            hashed_seed: 42,
            game_mode: 0,
            previous_game_mode: 0,
            is_debug: false,
            is_flat: false,
            portal_cooldown: 0,
            sea_level: 63,
            data_kept: 0,
        });
        let (id, payload) = split_packet(&respawn).unwrap();
        assert_eq!(id, PLAY_CLIENTBOUND_RESPAWN);
        let mut r = Reader::new(payload);
        assert_eq!(r.read_varint().unwrap(), 0);
        assert_eq!(r.read_string(32767).unwrap(), "minecraft:overworld");
        assert_eq!(r.read_i64().unwrap(), 42);
        assert_eq!(r.read_varint().unwrap(), 0);
        assert_eq!(r.read_varint().unwrap(), 0);
        assert!(!r.read_bool().unwrap());
        assert!(!r.read_bool().unwrap());
        assert!(!r.read_bool().unwrap());
        assert_eq!(r.read_varint().unwrap(), 0);
        assert_eq!(r.read_varint().unwrap(), 63);
        assert_eq!(r.read_u8().unwrap(), 0);
        r.finish().unwrap();

        let mut w = Writer::new();
        w.write_varint(PLAY_SERVERBOUND_ATTACK);
        w.write_varint(9);
        assert_eq!(decode_attack(w.as_slice()).unwrap(), 9);
        let mut w = Writer::new();
        w.write_varint(PLAY_SERVERBOUND_PUNCH);
        decode_punch(w.as_slice()).unwrap();
    }

    #[test]
    fn nbt_text_components_match_vanilla_layout() {
        // System chat: id 0x7C + anonymous TAG_String("hi") + overlay false.
        let packet = encode_system_chat("hi", false);
        assert_eq!(packet, [0x7c, 8, 0, 2, b'h', b'i', 0]);
        // Disconnect: id 0x20 + anonymous TAG_String("bye").
        let packet = encode_disconnect("bye");
        assert_eq!(packet, [0x20, 8, 0, 3, b'b', b'y', b'e']);
        // Multi-byte BMP characters keep their UTF-8 bytes in Modified UTF-8.
        let packet = encode_system_chat("да", false);
        assert_eq!(&packet[..4], &[0x7c, 8, 0, 4]);
        assert_eq!(packet.len(), 1 + 1 + 2 + 4 + 1);
        // Supplementary characters become a UTF-16 surrogate pair (6 bytes).
        let packet = encode_system_chat("😀", false);
        assert_eq!(
            &packet[..10],
            &[0x7c, 8, 0, 6, 0xED, 0xA0, 0xBD, 0xED, 0xB8, 0x80]
        );
        assert_eq!(packet[10], 0); // overlay
        assert_eq!(packet.len(), 1 + 1 + 2 + 6 + 1);
    }

    #[test]
    fn movement_packets_decode() {
        let mut w = Writer::new();
        w.write_varint(PLAY_SERVERBOUND_MOVE_PLAYER_POS_ROT);
        w.write_f64(1.5);
        w.write_f64(-60.0);
        w.write_f64(2.5);
        w.write_f32(90.0);
        w.write_f32(-15.0);
        w.write_u8(1);
        let decoded = decode_move_player_pos_rot(w.as_slice()).unwrap();
        assert_eq!(decoded.x, 1.5);
        assert_eq!(decoded.y, -60.0);
        assert_eq!(decoded.z, 2.5);
        assert_eq!(decoded.yaw, 90.0);
        assert_eq!(decoded.pitch, -15.0);
        assert_eq!(decoded.flags, 1);

        let mut w = Writer::new();
        w.write_varint(PLAY_SERVERBOUND_ACCEPT_TELEPORTATION);
        w.write_varint(1);
        w.write_f64(0.5);
        w.write_f64(-60.0);
        w.write_f64(0.5);
        w.write_f32(0.0);
        w.write_f32(0.0);
        let teleport = decode_accept_teleportation(w.as_slice()).unwrap();
        assert_eq!(teleport.teleport_id, 1);
        assert_eq!(teleport.y, -60.0);

        let mut w = Writer::new();
        w.write_varint(PLAY_SERVERBOUND_MOVE_PLAYER_POS);
        w.write_f64(f64::NAN);
        w.write_f64(0.0);
        w.write_f64(0.0);
        w.write_u8(0);
        assert!(matches!(
            decode_move_player_pos(w.as_slice()),
            Err(ProtocolError::NonFinite("x"))
        ));
    }

    #[test]
    fn chunk_packet_structure() {
        let heightmap = [0i64; 37];
        let data = vec![0u8; 32];
        let sky = [0xffu8; 2048];
        let light = LightData {
            sky_mask: &[0x06],
            block_mask: &[],
            empty_sky_mask: &[0x01],
            empty_block_mask: &[0x07],
            sky_arrays: &[&sky],
            block_arrays: &[],
        };
        let packet = encode_level_chunk_with_light(0, 0, &[(1, &heightmap)], &data, &light);
        let (id, payload) = split_packet(&packet).unwrap();
        assert_eq!(id, PLAY_CLIENTBOUND_LEVEL_CHUNK_WITH_LIGHT);
        let mut r = Reader::new(payload);
        assert_eq!(r.read_i32().unwrap(), 0);
        assert_eq!(r.read_i32().unwrap(), 0);
        assert_eq!(r.read_count(16).unwrap(), 1);
        assert_eq!(r.read_varint().unwrap(), 1);
        assert_eq!(r.read_count(1024).unwrap(), 37);
        for _ in 0..37 {
            assert_eq!(r.read_i64().unwrap(), 0);
        }
        assert_eq!(r.read_byte_array(1 << 20).unwrap(), data);
        assert_eq!(r.read_count(1024).unwrap(), 0);
        assert_eq!(r.read_byte_array(16).unwrap(), vec![0x06]);
        assert!(r.read_byte_array(16).unwrap().is_empty());
        assert_eq!(r.read_byte_array(16).unwrap(), vec![0x01]);
        assert_eq!(r.read_byte_array(16).unwrap(), vec![0x07]);
        assert_eq!(r.read_count(64).unwrap(), 1);
        assert_eq!(r.read_byte_array(2048).unwrap(), sky);
        assert_eq!(r.read_count(64).unwrap(), 0);
        r.finish().unwrap();
    }
}

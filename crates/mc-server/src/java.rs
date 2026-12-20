//! Java Edition frontend: status ping, offline login, configuration and play.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use mc_core::{offline_uuid, JAVA_PROTOCOL, JAVA_VERSION};
use mc_proto_java::codec::{read_frame, split_packet, write_frame};
use mc_proto_java::configuration::{
    self, KnownPack, CONFIG_CLIENTBOUND_CUSTOM_PAYLOAD, CONFIG_SERVERBOUND_CLIENT_INFORMATION,
    CONFIG_SERVERBOUND_COOKIE_RESPONSE, CONFIG_SERVERBOUND_CUSTOM_PAYLOAD,
    CONFIG_SERVERBOUND_FINISH_CONFIGURATION, CONFIG_SERVERBOUND_KEEP_ALIVE,
    CONFIG_SERVERBOUND_PONG, CONFIG_SERVERBOUND_SELECT_KNOWN_PACKS,
};
use mc_proto_java::packets::{
    decode_login_acknowledged, decode_ping_request, decode_status_request, encode_login_disconnect,
    encode_login_success, encode_pong_response, encode_status_response, Handshake, HandshakeIntent,
    LoginStart,
};
use mc_proto_java::play::{
    self, AttributeEntry, AttributeModifier, LoginPlay, SynchronizePosition,
};
use mc_proto_java::vanilla_data::{
    ATTRIBUTE_BLOCK_INTERACTION_RANGE, ATTRIBUTE_ENTITY_INTERACTION_RANGE,
    ATTRIBUTE_MOVEMENT_SPEED, BLOCK_STATE_AIR, DAMAGE_TYPE_PLAYER_ATTACK, DIMENSION_TYPE_OVERWORLD,
    ENTITY_TYPE_ITEM, ENTITY_TYPE_PLAYER, WORLD_CLOCK_OVERWORLD, WORLD_CLOCK_THE_END,
};
use mc_proto_java::ProtocolError;
use serde_json::json;
use thiserror::Error;
use tokio::io::AsyncWriteExt;
use tokio::net::tcp::OwnedWriteHalf;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, mpsc, watch};
use tokio::time::{timeout, MissedTickBehavior};
use uuid::Uuid;

use crate::inventory::{Inventory, PLAYER_INVENTORY_SLOTS};
use crate::shutdown::wait_for_shutdown;
use crate::state::{
    ChatBroadcast, Edition, OnlineGuard, Outbound, PlayerEntry, PlayerMovement, PlayerView,
    ServerState,
};
use crate::world::{block_drop_item, java_block_state_id, placeable_block_for_item};
use crate::ServerError;
use mc_world::{Block, WORLD_HEIGHT, WORLD_MIN_Y};

const IO_TIMEOUT: Duration = Duration::from_secs(5);
const CONFIG_TIMEOUT: Duration = Duration::from_secs(20);
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(10);
const KEEPALIVE_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Error)]
enum ConnectionError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("protocol error: {0}")]
    Protocol(#[from] ProtocolError),
    #[error("timed out waiting for {0}")]
    Timeout(&'static str),
}

impl ConnectionError {
    fn is_clean_close(&self) -> bool {
        match self {
            ConnectionError::Protocol(ProtocolError::Io(io)) => matches!(
                io.kind(),
                std::io::ErrorKind::UnexpectedEof
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::ConnectionAborted
            ),
            ConnectionError::Io(io) => matches!(
                io.kind(),
                std::io::ErrorKind::UnexpectedEof
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::ConnectionAborted
            ),
            _ => false,
        }
    }
}

/// Accept Java TCP connections until shutdown.
pub async fn serve(
    listener: TcpListener,
    state: Arc<ServerState>,
    mut shutdown: watch::Receiver<bool>,
) -> Result<(), ServerError> {
    let local_addr = listener.local_addr()?;
    tracing::info!(
        address = %local_addr,
        edition = "java",
        protocol = JAVA_PROTOCOL,
        version = JAVA_VERSION,
        "listening"
    );

    loop {
        tokio::select! {
            _ = wait_for_shutdown(&mut shutdown) => {
                tracing::info!("Java listener stopping");
                return Ok(());
            }
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, peer)) => {
                        let state = Arc::clone(&state);
                        let mut conn_shutdown = shutdown.clone();
                        tokio::spawn(async move {
                            tokio::select! {
                                _ = wait_for_shutdown(&mut conn_shutdown) => {}
                                result = handle_connection(stream, Arc::clone(&state)) => {
                                    match result {
                                        Ok(()) => tracing::debug!(%peer, "Java connection closed"),
                                        Err(error) if error.is_clean_close() => {
                                            tracing::debug!(%peer, %error, "Java connection closed");
                                        }
                                        Err(error) => tracing::debug!(%peer, %error, "Java connection ended"),
                                    }
                                }
                            }
                        });
                    }
                    Err(error) => {
                        tracing::warn!(%error, "Java accept failed");
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                }
            }
        }
    }
}

async fn read_frame_timeout(
    stream: &mut TcpStream,
    duration: Duration,
    what: &'static str,
) -> Result<Vec<u8>, ConnectionError> {
    match timeout(duration, read_frame(stream)).await {
        Ok(result) => result.map_err(ConnectionError::from),
        Err(_) => Err(ConnectionError::Timeout(what)),
    }
}

async fn write_frame_timeout(
    stream: &mut TcpStream,
    body: &[u8],
    what: &'static str,
) -> Result<(), ConnectionError> {
    match timeout(IO_TIMEOUT, write_frame(stream, body)).await {
        Ok(result) => result.map_err(ConnectionError::from),
        Err(_) => Err(ConnectionError::Timeout(what)),
    }
}

async fn send_play_frame(
    writer: &mut OwnedWriteHalf,
    body: &[u8],
    what: &'static str,
) -> Result<(), ConnectionError> {
    match timeout(IO_TIMEOUT, write_frame(writer, body)).await {
        Ok(result) => result.map_err(ConnectionError::from),
        Err(_) => Err(ConnectionError::Timeout(what)),
    }
}

async fn handle_connection(
    mut stream: TcpStream,
    state: Arc<ServerState>,
) -> Result<(), ConnectionError> {
    let _ = stream.set_nodelay(true);
    let peer = stream.peer_addr().ok();

    let first = read_frame_timeout(&mut stream, IO_TIMEOUT, "handshake").await?;
    let handshake = Handshake::decode(&first)?;
    tracing::debug!(
        ?peer,
        protocol = handshake.protocol_version,
        intent = ?handshake.intent,
        address = %handshake.server_address,
        port = handshake.server_port,
        "Java handshake"
    );

    match handshake.intent {
        HandshakeIntent::Status => handle_status(&mut stream, &state).await,
        HandshakeIntent::Login | HandshakeIntent::Transfer => {
            if handshake.protocol_version != JAVA_PROTOCOL {
                let reason = format!(
                    "Incompatible Java client: protocol {}, server supports {} ({})",
                    handshake.protocol_version, JAVA_PROTOCOL, JAVA_VERSION
                );
                send_login_disconnect(&mut stream, &reason).await?;
                return Ok(());
            }
            handle_login(stream, &state).await
        }
    }
}

async fn handle_status(stream: &mut TcpStream, state: &ServerState) -> Result<(), ConnectionError> {
    let request = read_frame_timeout(stream, IO_TIMEOUT, "status request").await?;
    decode_status_request(&request)?;

    let cfg = &state.config.server;
    let payload = json!({
        "version": {
            "name": JAVA_VERSION,
            "protocol": JAVA_PROTOCOL,
        },
        "players": {
            "max": cfg.max_players,
            "online": state.java_online(),
            "sample": [],
        },
        "description": {
            "text": cfg.motd,
        },
    });
    let rendered = payload.to_string();
    let response = encode_status_response(&rendered);
    write_frame_timeout(stream, &response, "status response").await?;
    tracing::debug!(bytes = rendered.len(), "sent Java status response");

    // A client normally follows up with one ping and expects the same payload
    // back. A clean EOF here is also acceptable for minimal probe clients.
    let ping_body = match read_frame_timeout(stream, IO_TIMEOUT, "ping request").await {
        Ok(body) => body,
        Err(ConnectionError::Protocol(ProtocolError::Io(error)))
            if error.kind() == std::io::ErrorKind::UnexpectedEof =>
        {
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    let timestamp = decode_ping_request(&ping_body)?;
    let pong = encode_pong_response(timestamp);
    write_frame_timeout(stream, &pong, "pong response").await?;
    Ok(())
}

async fn send_login_disconnect(
    stream: &mut TcpStream,
    reason: &str,
) -> Result<(), ConnectionError> {
    let component = json!({ "text": reason }).to_string();
    let packet = encode_login_disconnect(&component);
    write_frame_timeout(stream, &packet, "login disconnect").await?;
    let _ = stream.shutdown().await;
    Ok(())
}

async fn handle_login(stream: TcpStream, state: &Arc<ServerState>) -> Result<(), ConnectionError> {
    let mut stream = stream;
    let frame = read_frame_timeout(&mut stream, IO_TIMEOUT, "login start").await?;
    let login = match LoginStart::decode(&frame) {
        Ok(login) => login,
        Err(error) => {
            tracing::warn!(%error, "invalid Java login start");
            send_login_disconnect(&mut stream, "Invalid login start packet").await?;
            return Ok(());
        }
    };
    let login_name = sanitize_player_name(&login.name).unwrap_or_else(|| {
        // Geyser can forward an empty Bedrock username for offline/self-signed
        // clients; assign a unique valid Java name instead of disconnecting.
        let suffix = Uuid::new_v4().as_u128() as u16;
        format!("Player{suffix:04X}")
    });

    let Some(guard) = state.try_add_java() else {
        let reason = format!(
            "The server is full ({} of {} players)",
            state.java_online(),
            state.config.server.max_players
        );
        send_login_disconnect(&mut stream, &reason).await?;
        return Ok(());
    };

    let uuid = Uuid::from_bytes(offline_uuid(&login_name));
    let session_uuid = Uuid::new_v4();
    let success = encode_login_success(uuid.as_bytes(), &login_name, session_uuid.as_bytes());
    write_frame_timeout(&mut stream, &success, "login success").await?;

    let ack = read_frame_timeout(&mut stream, IO_TIMEOUT, "login acknowledged").await?;
    decode_login_acknowledged(&ack)?;
    tracing::debug!(player = %login_name, raw_name = %login.name, %uuid, "Java login acknowledged, entering configuration");

    match run_configuration(&mut stream).await? {
        ConfigOutcome::Disconnected => return Ok(()),
        ConfigOutcome::Ready => {}
    }

    run_play(stream, Arc::clone(state), guard, uuid, login_name).await
}

enum ConfigOutcome {
    Ready,
    Disconnected,
}

async fn run_configuration(stream: &mut TcpStream) -> Result<ConfigOutcome, ConnectionError> {
    // Announce the server brand, vanilla feature set and data pack.
    let brand =
        configuration::encode_brand_payload_with_id(CONFIG_CLIENTBOUND_CUSTOM_PAYLOAD, "Rust core");
    write_frame_timeout(stream, &brand, "brand payload").await?;
    write_frame_timeout(
        stream,
        &configuration::encode_feature_flags(&["minecraft:vanilla"]),
        "feature flags",
    )
    .await?;
    write_frame_timeout(
        stream,
        &configuration::encode_select_known_packs(&[KnownPack::core_26_3()]),
        "select known packs",
    )
    .await?;

    let mut registries_sent = false;
    loop {
        let frame = read_frame_timeout(stream, CONFIG_TIMEOUT, "configuration packet").await?;
        let (id, _) = split_packet(&frame)?;
        match id {
            CONFIG_SERVERBOUND_CLIENT_INFORMATION => {
                let info = configuration::decode_client_information(&frame)?;
                tracing::debug!(
                    locale = %info.locale,
                    view_distance = info.view_distance,
                    "Java client information"
                );
            }
            CONFIG_SERVERBOUND_SELECT_KNOWN_PACKS => {
                let packs = configuration::decode_select_known_packs(&frame)?;
                if !packs.iter().any(KnownPack::is_core_26_3) {
                    tracing::warn!("Java client does not know the minecraft:core 26.3 data pack");
                    let reason =
                        "This server requires the vanilla 26.3 data pack (minecraft:core 26.3)";
                    let packet = configuration::encode_config_disconnect(reason);
                    let _ = write_frame_timeout(stream, &packet, "configuration disconnect").await;
                    let _ = stream.shutdown().await;
                    return Ok(ConfigOutcome::Disconnected);
                }
                if !registries_sent {
                    for packet in configuration::encode_default_registry_data_packets() {
                        write_frame_timeout(stream, &packet, "registry data").await?;
                    }
                    write_frame_timeout(
                        stream,
                        &configuration::encode_update_tags(),
                        "update tags",
                    )
                    .await?;
                    write_frame_timeout(
                        stream,
                        &configuration::encode_finish_configuration(),
                        "finish configuration",
                    )
                    .await?;
                    registries_sent = true;
                }
            }
            CONFIG_SERVERBOUND_FINISH_CONFIGURATION => {
                configuration::decode_finish_configuration_ack(&frame)?;
                if !registries_sent {
                    return Err(ConnectionError::Protocol(ProtocolError::InvalidField(
                        "finish configuration acknowledged before registries were sent",
                    )));
                }
                tracing::debug!("Java client acknowledged finish configuration");
                return Ok(ConfigOutcome::Ready);
            }
            CONFIG_SERVERBOUND_CUSTOM_PAYLOAD
            | CONFIG_SERVERBOUND_COOKIE_RESPONSE
            | CONFIG_SERVERBOUND_KEEP_ALIVE
            | CONFIG_SERVERBOUND_PONG => {
                tracing::debug!(packet_id = id, "ignoring configuration packet");
            }
            other => {
                tracing::debug!(packet_id = other, "ignoring unknown configuration packet");
            }
        }
    }
}

fn gamemode_id(name: &str) -> u8 {
    match name {
        "creative" => 1,
        "adventure" => 2,
        "spectator" => 3,
        _ => 0,
    }
}

fn abilities_flags(gamemode: u8) -> i8 {
    match gamemode {
        1 => 0x0D, // invulnerable | allow flying | creative instant break
        3 => 0x07, // invulnerable | flying | allow flying
        _ => 0x00,
    }
}

fn sanitize_player_name(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(16)
        .collect();
    if cleaned.trim_matches('_').is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

fn gamemode_name(gamemode: u8) -> &'static str {
    match gamemode {
        1 => "Creative",
        2 => "Adventure",
        3 => "Spectator",
        _ => "Survival",
    }
}

fn parse_gamemode(value: &str) -> Option<u8> {
    match value.to_ascii_lowercase().as_str() {
        "survival" | "s" | "0" => Some(0),
        "creative" | "c" | "1" => Some(1),
        "adventure" | "a" | "2" => Some(2),
        "spectator" | "sp" | "spec" | "3" => Some(3),
        _ => None,
    }
}

const PICKUP_TICK_INTERVAL: Duration = Duration::from_millis(100);
const PICKUP_RADIUS_SQ: f64 = 2.5 * 2.5;
const DROP_PICKUP_DELAY: Duration = Duration::from_millis(2000);
const PLAYER_ATTACK_DAMAGE: f32 = 2.0;
const ATTACK_COOLDOWN: Duration = Duration::from_millis(400);
const SWING_DEDUPE: Duration = Duration::from_millis(100);

struct PlayState {
    entity_id: i32,
    position: (f64, f64, f64),
    yaw: f32,
    pitch: f32,
    on_ground: bool,
    game_mode: u8,
    inventory: Inventory,
    awaiting_teleport: Option<i32>,
    pending_keepalive: Option<(i64, tokio::time::Instant)>,
    keepalive_counter: i64,
    next_teleport_id: i32,
    loaded: bool,
    chunk_x: i32,
    chunk_z: i32,
    view_distance: i32,
    sent_chunks: HashSet<(i32, i32)>,
    last_attack: Option<Instant>,
    last_swing: Option<Instant>,
}

async fn run_play(
    stream: TcpStream,
    state: Arc<ServerState>,
    _guard: OnlineGuard,
    uuid: Uuid,
    name: String,
) -> Result<(), ConnectionError> {
    let (mut read_half, mut write_half) = stream.into_split();
    let (tx, mut rx) = mpsc::channel::<Result<Vec<u8>, ConnectionError>>(64);
    let reader_task = tokio::spawn(async move {
        loop {
            match read_frame(&mut read_half).await {
                Ok(frame) => {
                    if tx.send(Ok(frame)).await.is_err() {
                        break;
                    }
                }
                Err(error) => {
                    let _ = tx.send(Err(ConnectionError::Protocol(error))).await;
                    break;
                }
            }
        }
    });

    let spawn = state.spawn;
    let entity_id = state.allocate_entity_id();
    let gamemode = gamemode_id(&state.config.world.gamemode);
    let view_distance = i32::from(state.config.world.view_distance);
    let simulation_distance = view_distance;
    let spawn_chunk_x = state.spawn_chunk_x;
    let spawn_chunk_z = state.spawn_chunk_z;
    let inventory = Inventory::new();

    // ----- Play login sequence -----
    let login = LoginPlay {
        entity_id,
        hardcore: false,
        dimension_names: vec![
            "minecraft:overworld".to_owned(),
            "minecraft:the_nether".to_owned(),
            "minecraft:the_end".to_owned(),
        ],
        max_players: state.config.server.max_players as i32,
        view_distance,
        simulation_distance,
        reduced_debug_info: false,
        enable_respawn_screen: true,
        limited_crafting: false,
        dimension_type: DIMENSION_TYPE_OVERWORLD,
        dimension_name: "minecraft:overworld".to_owned(),
        hashed_seed: state.world.seed(),
        game_mode: gamemode,
        previous_game_mode: 0,
        is_debug: false,
        is_flat: false,
        portal_cooldown: 0,
        sea_level: 63,
        online_mode: false,
        enforces_secure_chat: false,
    };
    send_play_frame(
        &mut write_half,
        &play::encode_login_play(&login),
        "login play",
    )
    .await?;
    send_play_frame(
        &mut write_half,
        &play::encode_declare_commands(),
        "declare commands",
    )
    .await?;
    send_play_frame(
        &mut write_half,
        &play::encode_change_difficulty(0, false),
        "change difficulty",
    )
    .await?;
    send_play_frame(
        &mut write_half,
        &play::encode_player_abilities(abilities_flags(gamemode), 0.05, 0.1),
        "player abilities",
    )
    .await?;
    send_play_frame(
        &mut write_half,
        &play::encode_set_held_slot(0),
        "set held slot",
    )
    .await?;
    send_play_frame(
        &mut write_half,
        &play::encode_set_container_content(0, 1, inventory.slots()),
        "inventory content",
    )
    .await?;
    let attributes = [
        AttributeEntry {
            id: ATTRIBUTE_MOVEMENT_SPEED,
            value: 0.1,
            modifiers: Vec::new(),
        },
        AttributeEntry {
            id: ATTRIBUTE_ENTITY_INTERACTION_RANGE,
            value: 3.0,
            modifiers: vec![AttributeModifier {
                id: "minecraft:creative_mode_entity_range",
                amount: 2.0,
                operation: 0,
            }],
        },
        AttributeEntry {
            id: ATTRIBUTE_BLOCK_INTERACTION_RANGE,
            value: 4.5,
            modifiers: vec![AttributeModifier {
                id: "minecraft:creative_mode_block_range",
                amount: 0.5,
                operation: 0,
            }],
        },
    ];
    send_play_frame(
        &mut write_half,
        &play::encode_update_attributes(entity_id, &attributes),
        "update attributes",
    )
    .await?;

    let teleport = SynchronizePosition {
        teleport_id: 1,
        x: spawn.x,
        y: spawn.y,
        z: spawn.z,
        velocity_x: 0.0,
        velocity_y: 0.0,
        velocity_z: 0.0,
        yaw: spawn.yaw,
        pitch: spawn.pitch,
        flags: 0,
    };
    send_play_frame(
        &mut write_half,
        &play::encode_synchronize_position(&teleport),
        "synchronize position",
    )
    .await?;
    send_play_frame(
        &mut write_half,
        &play::encode_player_info_add(uuid.as_bytes(), &name, i32::from(gamemode), 0, true),
        "player info update",
    )
    .await?;
    let time_clocks = [
        (WORLD_CLOCK_OVERWORLD, 1000i64, 0.0f32, 1.0f32),
        (WORLD_CLOCK_THE_END, 1000, 0.0, 1.0),
    ];
    send_play_frame(
        &mut write_half,
        &play::encode_update_time(0, &time_clocks),
        "update time",
    )
    .await?;
    send_play_frame(
        &mut write_half,
        &play::encode_set_default_spawn_position(
            "minecraft:overworld",
            state.spawn.x.floor() as i32,
            state.spawn.y.floor() as i32,
            state.spawn.z.floor() as i32,
            0.0,
            0.0,
        ),
        "default spawn position",
    )
    .await?;
    send_play_frame(
        &mut write_half,
        &play::encode_game_event(13, 0.0),
        "game event",
    )
    .await?;
    send_play_frame(
        &mut write_half,
        &play::encode_ticking_state(20.0, false),
        "ticking state",
    )
    .await?;
    send_play_frame(
        &mut write_half,
        &play::encode_ticking_step(0),
        "ticking step",
    )
    .await?;
    send_play_frame(
        &mut write_half,
        &play::encode_set_chunk_cache_center(spawn_chunk_x, spawn_chunk_z),
        "chunk cache center",
    )
    .await?;
    send_play_frame(
        &mut write_half,
        &play::encode_set_chunk_cache_radius(view_distance),
        "chunk cache radius",
    )
    .await?;
    send_play_frame(
        &mut write_half,
        &play::encode_set_simulation_distance(simulation_distance),
        "simulation distance",
    )
    .await?;
    send_play_frame(
        &mut write_half,
        &play::encode_set_health(20.0, 20, 5.0),
        "set health",
    )
    .await?;
    send_play_frame(
        &mut write_half,
        &play::encode_set_experience(0.0, 0, 0),
        "set experience",
    )
    .await?;

    // ----- Initial chunk batch around spawn -----
    let mut sent_chunks = HashSet::new();
    let mut chunks_sent = 0i32;
    send_play_frame(
        &mut write_half,
        &play::encode_chunk_batch_start(),
        "chunk batch start",
    )
    .await?;
    for dx in -view_distance..=view_distance {
        for dz in -view_distance..=view_distance {
            let cx = spawn_chunk_x + dx;
            let cz = spawn_chunk_z + dz;
            let chunk = state.world.java_chunk(cx, cz);
            send_play_frame(&mut write_half, &chunk, "chunk data").await?;
            sent_chunks.insert((cx, cz));
            chunks_sent += 1;
        }
    }
    send_play_frame(
        &mut write_half,
        &play::encode_chunk_batch_finished(chunks_sent),
        "chunk batch finished",
    )
    .await?;

    // ----- Register session in the shared player list -----
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Outbound>();
    let view = PlayerView {
        uuid,
        name: name.clone(),
        entity_id,
        game_mode: gamemode,
        edition: Edition::Java,
        x: spawn.x,
        y: spawn.y,
        z: spawn.z,
        yaw: spawn.yaw,
        pitch: spawn.pitch,
        on_ground: false,
        held_item: None,
    };
    let existing = state
        .register_player(PlayerEntry {
            view: view.clone(),
            outbound: out_tx.clone(),
            health: 20.0,
        })
        .await;
    let remote_players: Vec<PlayerView> = existing
        .into_iter()
        .filter(|p| p.edition == Edition::Java)
        .collect();
    // Send existing players' tab-list entries and entities to the newcomer.
    for remote in &remote_players {
        let _ = out_tx.send(Outbound::Java(play::encode_player_info_add(
            remote.uuid.as_bytes(),
            &remote.name,
            i32::from(remote.game_mode),
            0,
            true,
        )));
    }
    for remote in &remote_players {
        let _ = out_tx.send(Outbound::Java(play::encode_add_entity(&play::AddEntity {
            entity_id: remote.entity_id,
            uuid: remote.uuid.into_bytes(),
            entity_type: ENTITY_TYPE_PLAYER,
            x: remote.x,
            y: remote.y,
            z: remote.z,
            yaw: remote.yaw,
            pitch: remote.pitch,
            head_yaw: remote.yaw,
        })));
    }
    for remote in &remote_players {
        let _ = out_tx.send(Outbound::Java(play::encode_set_equipment_main_hand(
            remote.entity_id,
            remote.held_item,
        )));
    }
    // Existing dropped items are visible to players joining later.
    for item in state.dropped_items().await {
        let _ = out_tx.send(Outbound::Java(play::encode_add_entity(&play::AddEntity {
            entity_id: item.entity_id,
            uuid: item.uuid.into_bytes(),
            entity_type: ENTITY_TYPE_ITEM,
            x: item.x,
            y: item.y,
            z: item.z,
            yaw: 0.0,
            pitch: 0.0,
            head_yaw: 0.0,
        })));
        let _ = out_tx.send(Outbound::Java(play::encode_set_item_entity_data(
            item.entity_id,
            item.item_id,
            item.count,
        )));
    }
    // Announce the newcomer to everyone already online.
    state
        .send_java_to_others(
            uuid,
            play::encode_player_info_add(uuid.as_bytes(), &name, i32::from(gamemode), 0, true),
        )
        .await;
    state
        .send_java_to_others(
            uuid,
            play::encode_add_entity(&play::AddEntity {
                entity_id,
                uuid: *uuid.as_bytes(),
                entity_type: ENTITY_TYPE_PLAYER,
                x: spawn.x,
                y: spawn.y,
                z: spawn.z,
                yaw: spawn.yaw,
                pitch: spawn.pitch,
                head_yaw: spawn.yaw,
            }),
        )
        .await;

    tracing::info!(
        player = %name,
        %uuid,
        entity_id,
        gamemode = %state.config.world.gamemode,
        chunks = chunks_sent,
        online = state.java_online(),
        spawn = ?(spawn.x, spawn.y, spawn.z),
        "Java player joined"
    );

    // ----- Play loop -----
    let mut chat_rx = state.subscribe_chat();
    let mut play_state = PlayState {
        entity_id,
        position: (spawn.x, spawn.y, spawn.z),
        yaw: spawn.yaw,
        pitch: spawn.pitch,
        on_ground: false,
        game_mode: gamemode,
        inventory,
        awaiting_teleport: Some(teleport.teleport_id),
        pending_keepalive: None,
        keepalive_counter: 1,
        next_teleport_id: teleport.teleport_id + 1,
        loaded: false,
        chunk_x: spawn_chunk_x,
        chunk_z: spawn_chunk_z,
        view_distance,
        sent_chunks,
        last_attack: None,
        last_swing: None,
    };
    let mut out_rx_open = true;

    let mut keepalive_tick = tokio::time::interval(KEEPALIVE_INTERVAL);
    keepalive_tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    keepalive_tick.tick().await; // consume the immediate first tick
    let mut pickup_tick = tokio::time::interval(PICKUP_TICK_INTERVAL);
    pickup_tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    pickup_tick.tick().await; // consume the immediate first tick

    let result: Result<(), ConnectionError> = loop {
        tokio::select! {
            incoming = rx.recv() => {
                match incoming {
                    None => break Ok(()),
                    Some(Err(error)) => break Err(error),
                    Some(Ok(frame)) => {
                        match handle_play_packet(&frame, &state, &mut play_state, &uuid, &name, &mut write_half).await {
                            Ok(true) => {
                                if let Err(error) = stream_chunks_if_needed(&state, &mut play_state, &mut write_half, view_distance).await {
                                    break Err(error);
                                }
                            }
                            Ok(false) => break Ok(()), // server-initiated disconnect sent
                            Err(error) => break Err(error),
                        }
                    }
                }
            }
            outbound = out_rx.recv(), if out_rx_open => {
                match outbound {
                    Some(Outbound::Java(packet)) => {
                        if let Err(error) = send_play_frame(&mut write_half, &packet, "outbound packet").await {
                            break Err(error);
                        }
                    }
                    None => {
                        out_rx_open = false;
                    }
                }
            }
            chat = chat_rx.recv() => {
                match chat {
                    Ok(message) => {
                        let rendered = render_chat(&message);
                        let packet = play::encode_system_chat(&rendered, false);
                        if send_play_frame(&mut write_half, &packet, "system chat").await.is_err() {
                            break Ok(());
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => {}
                }
            }
            _ = pickup_tick.tick() => {
                if let Err(error) = pickup_nearby_items(&state, &mut play_state, &uuid, &mut write_half).await {
                    break Err(error);
                }
            }
            _ = keepalive_tick.tick() => {
                if let Some((_, sent_at)) = play_state.pending_keepalive {
                    if sent_at.elapsed() >= KEEPALIVE_TIMEOUT {
                        tracing::info!(player = %name, "Java player timed out");
                        let _ = send_play_frame(&mut write_half, &play::encode_disconnect("Timed out"), "disconnect").await;
                        break Ok(());
                    }
                } else {
                    let id = keepalive_id(play_state.keepalive_counter);
                    play_state.keepalive_counter = play_state.keepalive_counter.wrapping_add(1);
                    if let Err(error) = send_play_frame(&mut write_half, &play::encode_keep_alive(id), "keep alive").await {
                        break Err(error);
                    }
                    play_state.pending_keepalive = Some((id, tokio::time::Instant::now()));
                }
            }
        }
    };

    // ----- Cleanup shared player state -----
    if let Some(removed) = state.unregister_player(&uuid).await {
        if removed.edition == Edition::Java {
            state
                .send_java_to_others(uuid, play::encode_remove_entities(&[removed.entity_id]))
                .await;
            state
                .send_java_to_others(
                    uuid,
                    play::encode_player_info_remove(&[removed.uuid.into_bytes()]),
                )
                .await;
        }
    }

    reader_task.abort();
    tracing::info!(
        player = %name,
        %uuid,
        loaded = play_state.loaded,
        position = ?play_state.position,
        "Java player left"
    );
    result
}

async fn stream_chunks_if_needed(
    state: &ServerState,
    play_state: &mut PlayState,
    writer: &mut OwnedWriteHalf,
    view_distance: i32,
) -> Result<(), ConnectionError> {
    let (x, _y, z) = play_state.position;
    let new_chunk_x = (x.floor() as i32).div_euclid(16);
    let new_chunk_z = (z.floor() as i32).div_euclid(16);
    if new_chunk_x == play_state.chunk_x && new_chunk_z == play_state.chunk_z {
        return Ok(());
    }
    play_state.chunk_x = new_chunk_x;
    play_state.chunk_z = new_chunk_z;
    send_play_frame(
        writer,
        &play::encode_set_chunk_cache_center(new_chunk_x, new_chunk_z),
        "chunk cache center",
    )
    .await?;

    let mut desired = HashSet::new();
    for dx in -view_distance..=view_distance {
        for dz in -view_distance..=view_distance {
            desired.insert((new_chunk_x + dx, new_chunk_z + dz));
        }
    }
    let dropped: Vec<(i32, i32)> = play_state
        .sent_chunks
        .iter()
        .filter(|coord| !desired.contains(*coord))
        .copied()
        .collect();
    for (cx, cz) in dropped {
        play_state.sent_chunks.remove(&(cx, cz));
        send_play_frame(
            writer,
            &play::encode_forget_level_chunk(cx, cz),
            "forget chunk",
        )
        .await?;
    }
    let new_chunks: Vec<(i32, i32)> = desired
        .into_iter()
        .filter(|coord| !play_state.sent_chunks.contains(coord))
        .collect();
    if new_chunks.is_empty() {
        return Ok(());
    }
    send_play_frame(
        writer,
        &play::encode_chunk_batch_start(),
        "chunk batch start",
    )
    .await?;
    for (cx, cz) in &new_chunks {
        let chunk = state.world.java_chunk(*cx, *cz);
        send_play_frame(writer, &chunk, "chunk data").await?;
        play_state.sent_chunks.insert((*cx, *cz));
    }
    send_play_frame(
        writer,
        &play::encode_chunk_batch_finished(new_chunks.len() as i32),
        "chunk batch finished",
    )
    .await?;
    Ok(())
}

async fn sync_held_item(state: &ServerState, play_state: &PlayState, uuid: &Uuid) {
    let item = play_state
        .inventory
        .hand_slot(0)
        .and_then(|slot| play_state.inventory.slot(slot));
    state.update_player_held_item(uuid, item).await;
}

async fn broadcast_swing(state: &ServerState, play_state: &mut PlayState, uuid: &Uuid, hand: i32) {
    let now = Instant::now();
    if let Some(last) = play_state.last_swing {
        if now.duration_since(last) < SWING_DEDUPE {
            return;
        }
    }
    play_state.last_swing = Some(now);
    let packet = play::encode_swing_animation(play_state.entity_id, hand, 1, 6);
    state.send_java_to_others(*uuid, packet).await;
}

async fn spawn_player_drop(
    state: &ServerState,
    play_state: &PlayState,
    item_id: i32,
    count: i32,
    pickup_delay: Duration,
) {
    if item_id <= 0 || count <= 0 {
        return;
    }
    let (px, py, pz) = play_state.position;
    let yaw_rad = f64::from(play_state.yaw).to_radians();
    let drop_x = px - yaw_rad.sin() * 0.7;
    let drop_z = pz + yaw_rad.cos() * 0.7;
    state
        .spawn_dropped_item_delayed(item_id, count, drop_x, py + 0.25, drop_z, pickup_delay)
        .await;
}

async fn drop_from_slot(
    slot_idx: usize,
    all: bool,
    state: &ServerState,
    play_state: &mut PlayState,
    uuid: &Uuid,
    player_name: &str,
    writer: &mut OwnedWriteHalf,
) -> Result<(), ConnectionError> {
    if play_state.game_mode == 3 {
        return Ok(());
    }
    let Some(stack) = play_state.inventory.slot(slot_idx) else {
        return Ok(());
    };
    let count = if all { stack.count } else { 1 };
    let Some(removed) = play_state.inventory.take_from_slot(slot_idx, count) else {
        return Ok(());
    };
    let updated = play_state.inventory.slot(slot_idx);
    send_play_frame(
        writer,
        &play::encode_set_container_slot(0, 1, slot_idx as i16, updated),
        "inventory slot",
    )
    .await?;
    sync_held_item(state, play_state, uuid).await;
    spawn_player_drop(
        state,
        play_state,
        removed.item_id,
        removed.count,
        DROP_PICKUP_DELAY,
    )
    .await;
    tracing::info!(
        player = %player_name,
        slot = slot_idx,
        item_id = removed.item_id,
        count = removed.count,
        "item dropped"
    );
    Ok(())
}

async fn handle_drop_item(
    all: bool,
    state: &ServerState,
    play_state: &mut PlayState,
    uuid: &Uuid,
    player_name: &str,
    writer: &mut OwnedWriteHalf,
) -> Result<(), ConnectionError> {
    let Some(slot_idx) = play_state.inventory.hand_slot(0) else {
        return Ok(());
    };
    drop_from_slot(slot_idx, all, state, play_state, uuid, player_name, writer).await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlayerActionOutcome {
    DropAllItems,
    DropItem,
    BreakBlock,
    BlockAction,
    Ignore,
}

fn classify_player_action(action: i32, game_mode: u8) -> PlayerActionOutcome {
    match action {
        play::PLAYER_ACTION_DROP_ALL_ITEMS => PlayerActionOutcome::DropAllItems,
        play::PLAYER_ACTION_DROP_ITEM => PlayerActionOutcome::DropItem,
        play::PLAYER_ACTION_START_DESTROY_BLOCK
        | play::PLAYER_ACTION_CHANGE_DESTROY_DIRECTION
        | play::PLAYER_ACTION_ABORT_DESTROY_BLOCK
        | play::PLAYER_ACTION_STOP_DESTROY_BLOCK => {
            // Creative breaks instantly on Start Destroy Block; survival on
            // Stop Destroy Block. Adventure and spectator cannot break.
            let breaks = match action {
                play::PLAYER_ACTION_START_DESTROY_BLOCK => game_mode == 1,
                play::PLAYER_ACTION_STOP_DESTROY_BLOCK => game_mode == 0,
                _ => false,
            };
            if breaks {
                PlayerActionOutcome::BreakBlock
            } else {
                PlayerActionOutcome::BlockAction
            }
        }
        _ => PlayerActionOutcome::Ignore,
    }
}

async fn handle_container_click(
    click: play::ContainerClick,
    state: &ServerState,
    play_state: &mut PlayState,
    uuid: &Uuid,
    player_name: &str,
    writer: &mut OwnedWriteHalf,
) -> Result<(), ConnectionError> {
    if click.window_id != 0 || click.mode != 4 {
        return Ok(());
    }
    if !matches!(click.button, 0 | 1) || !(0..PLAYER_INVENTORY_SLOTS as i16).contains(&click.slot) {
        return Ok(());
    }
    drop_from_slot(
        click.slot as usize,
        click.button == 1,
        state,
        play_state,
        uuid,
        player_name,
        writer,
    )
    .await
}

async fn handle_attack(
    target_entity_id: i32,
    state: &ServerState,
    play_state: &mut PlayState,
    uuid: &Uuid,
    player_name: &str,
) {
    if play_state.game_mode == 3 {
        return;
    }
    let now = Instant::now();
    if let Some(last) = play_state.last_attack {
        if now.duration_since(last) < ATTACK_COOLDOWN {
            return;
        }
    }
    let Some(target) = state.find_player_by_entity_id(target_entity_id).await else {
        return;
    };
    if target.uuid == *uuid || matches!(target.game_mode, 1 | 3) {
        return;
    }
    let (px, py, pz) = play_state.position;
    let dx = target.x - px;
    let dy = target.y - py;
    let dz = target.z - pz;
    if dx * dx + dy * dy + dz * dz > 25.0 {
        return;
    }
    play_state.last_attack = Some(now);
    broadcast_swing(state, play_state, uuid, 0).await;
    let Some(outcome) = state.apply_damage(&target.uuid, PLAYER_ATTACK_DAMAGE).await else {
        return;
    };
    let attacker_entity_id = play_state.entity_id;
    state
        .send_java_to_all(play::encode_damage_event(
            outcome.entity_id,
            DAMAGE_TYPE_PLAYER_ATTACK,
            Some(attacker_entity_id),
            Some(attacker_entity_id),
            None,
        ))
        .await;
    let xd = px - target.x;
    let zd = pz - target.z;
    let hurt_yaw = (zd.atan2(xd).to_degrees() as f32) - target.yaw;
    state
        .send_java_to_all(play::encode_hurt_animation(outcome.entity_id, hurt_yaw))
        .await;
    state
        .send_java_to_player(
            &target.uuid,
            play::encode_set_health(outcome.health, 20, 5.0),
        )
        .await;
    if outcome.killed {
        let message = format!("{} was slain by {}", target.name, player_name);
        state
            .send_java_to_player(
                &target.uuid,
                play::encode_combat_death(outcome.entity_id, &message),
            )
            .await;
        state.broadcast_chat(ChatBroadcast {
            sender: None,
            text: message,
        });
        tracing::info!(
            attacker = %player_name,
            target = %target.name,
            "player killed"
        );
    } else {
        tracing::info!(
            attacker = %player_name,
            target = %target.name,
            health = outcome.health,
            "player hit"
        );
    }
}

async fn handle_respawn(
    state: &ServerState,
    play_state: &mut PlayState,
    uuid: &Uuid,
    player_name: &str,
    writer: &mut OwnedWriteHalf,
) -> Result<(), ConnectionError> {
    state.reset_player_health(uuid, 20.0).await;
    let spawn = state.spawn;
    let teleport_id = play_state.next_teleport_id;
    play_state.next_teleport_id = play_state.next_teleport_id.wrapping_add(1);
    play_state.position = (spawn.x, spawn.y, spawn.z);
    play_state.yaw = spawn.yaw;
    play_state.pitch = spawn.pitch;
    play_state.on_ground = false;
    play_state.awaiting_teleport = Some(teleport_id);
    play_state.last_attack = None;

    let respawn = play::Respawn {
        dimension_type: DIMENSION_TYPE_OVERWORLD,
        dimension_name: "minecraft:overworld".to_owned(),
        hashed_seed: state.world.seed(),
        game_mode: play_state.game_mode,
        previous_game_mode: 0,
        is_debug: false,
        is_flat: false,
        portal_cooldown: 0,
        sea_level: 63,
        data_kept: 0,
    };
    send_play_frame(writer, &play::encode_respawn(&respawn), "respawn").await?;
    let position = SynchronizePosition {
        teleport_id,
        x: spawn.x,
        y: spawn.y,
        z: spawn.z,
        velocity_x: 0.0,
        velocity_y: 0.0,
        velocity_z: 0.0,
        yaw: spawn.yaw,
        pitch: spawn.pitch,
        flags: 0,
    };
    send_play_frame(
        writer,
        &play::encode_synchronize_position(&position),
        "respawn position",
    )
    .await?;
    send_play_frame(
        writer,
        &play::encode_set_default_spawn_position(
            "minecraft:overworld",
            spawn.x.floor() as i32,
            spawn.y.floor() as i32,
            spawn.z.floor() as i32,
            0.0,
            0.0,
        ),
        "default spawn position",
    )
    .await?;
    send_play_frame(
        writer,
        &play::encode_change_difficulty(0, false),
        "change difficulty",
    )
    .await?;
    send_play_frame(
        writer,
        &play::encode_set_experience(0.0, 0, 0),
        "set experience",
    )
    .await?;
    send_play_frame(
        writer,
        &play::encode_set_health(20.0, 20, 5.0),
        "set health",
    )
    .await?;
    send_play_frame(
        writer,
        &play::encode_player_abilities(abilities_flags(play_state.game_mode), 0.05, 0.1),
        "player abilities",
    )
    .await?;
    send_play_frame(
        writer,
        &play::encode_set_held_slot(play_state.inventory.selected_hotbar() as i32),
        "set held slot",
    )
    .await?;
    let inventory_packet = play::encode_set_container_content(0, 1, play_state.inventory.slots());
    send_play_frame(writer, &inventory_packet, "inventory content").await?;

    let spawn_chunk_x = state.spawn_chunk_x;
    let spawn_chunk_z = state.spawn_chunk_z;
    play_state.chunk_x = spawn_chunk_x;
    play_state.chunk_z = spawn_chunk_z;
    play_state.sent_chunks.clear();
    send_play_frame(
        writer,
        &play::encode_set_chunk_cache_center(spawn_chunk_x, spawn_chunk_z),
        "chunk cache center",
    )
    .await?;
    send_play_frame(
        writer,
        &play::encode_set_chunk_cache_radius(play_state.view_distance),
        "chunk cache radius",
    )
    .await?;
    let time_clocks = [
        (WORLD_CLOCK_OVERWORLD, 1000i64, 0.0f32, 1.0f32),
        (WORLD_CLOCK_THE_END, 1000, 0.0, 1.0),
    ];
    send_play_frame(
        writer,
        &play::encode_update_time(0, &time_clocks),
        "update time",
    )
    .await?;
    send_play_frame(
        writer,
        &play::encode_chunk_batch_start(),
        "chunk batch start",
    )
    .await?;
    let mut chunks_sent = 0i32;
    for dx in -play_state.view_distance..=play_state.view_distance {
        for dz in -play_state.view_distance..=play_state.view_distance {
            let cx = spawn_chunk_x + dx;
            let cz = spawn_chunk_z + dz;
            let chunk = state.world.java_chunk(cx, cz);
            send_play_frame(writer, &chunk, "chunk data").await?;
            play_state.sent_chunks.insert((cx, cz));
            chunks_sent += 1;
        }
    }
    send_play_frame(
        writer,
        &play::encode_chunk_batch_finished(chunks_sent),
        "chunk batch finished",
    )
    .await?;
    state
        .update_player_movement(
            uuid,
            &PlayerMovement {
                x: spawn.x,
                y: spawn.y,
                z: spawn.z,
                yaw: spawn.yaw,
                pitch: spawn.pitch,
                on_ground: false,
            },
        )
        .await;
    tracing::info!(player = %player_name, "Java player respawned");
    Ok(())
}

fn face_offset(face: i32) -> Option<(i32, i32, i32)> {
    match face {
        0 => Some((0, -1, 0)),
        1 => Some((0, 1, 0)),
        2 => Some((0, 0, -1)),
        3 => Some((0, 0, 1)),
        4 => Some((-1, 0, 0)),
        5 => Some((1, 0, 0)),
        _ => None,
    }
}

fn block_overlaps_player(bx: i32, by: i32, bz: i32, px: f64, py: f64, pz: f64) -> bool {
    let block_min_x = f64::from(bx);
    let block_max_x = block_min_x + 1.0;
    let block_min_y = f64::from(by);
    let block_max_y = block_min_y + 1.0;
    let block_min_z = f64::from(bz);
    let block_max_z = block_min_z + 1.0;
    px + 0.3 > block_min_x
        && px - 0.3 < block_max_x
        && py + 1.8 > block_min_y
        && py < block_max_y
        && pz + 0.3 > block_min_z
        && pz - 0.3 < block_max_z
}

async fn handle_use_item_on(
    action: play::UseItemOn,
    state: &ServerState,
    play_state: &mut PlayState,
    player_name: &str,
    writer: &mut OwnedWriteHalf,
) -> Result<(), ConnectionError> {
    let ack = action.sequence != 0;
    let result: Result<(), ConnectionError> = async {
        if matches!(play_state.game_mode, 2 | 3) {
            return Ok(());
        }
        let Some((ox, oy, oz)) = face_offset(action.face) else {
            return Ok(());
        };
        let (bx, by, bz) = play::unpack_block_position(action.location);
        let (tx, ty, tz) = (bx + ox, by + oy, bz + oz);
        let Some(slot_idx) = play_state.inventory.hand_slot(action.hand) else {
            return Ok(());
        };
        let Some(item) = play_state.inventory.slot(slot_idx) else {
            return Ok(());
        };
        let Some(block) = placeable_block_for_item(item.item_id) else {
            return Ok(());
        };
        let (px, py, pz) = play_state.position;
        let dx = f64::from(bx) + 0.5 - px;
        let dy = f64::from(by) + 0.5 - py;
        let dz = f64::from(bz) + 0.5 - pz;
        let in_reach = dx * dx + dy * dy + dz * dz <= 36.0;
        let within_world = (WORLD_MIN_Y..WORLD_MIN_Y + WORLD_HEIGHT).contains(&ty);
        let clicked = state.world.block_at(bx, by, bz);
        let existing = if within_world {
            state.world.block_at(tx, ty, tz)
        } else {
            Block::Air
        };
        let can_place = in_reach
            && within_world
            && !matches!(clicked, Block::Air | Block::Water)
            && matches!(existing, Block::Air | Block::Water)
            && !block_overlaps_player(tx, ty, tz, px, py, pz);
        if can_place {
            state.world.set_block(tx, ty, tz, block);
            state
                .send_java_to_all(play::encode_block_update(
                    tx,
                    ty,
                    tz,
                    java_block_state_id(block),
                ))
                .await;
            if play_state.game_mode != 1 {
                let updated = play_state.inventory.consume_one(slot_idx);
                send_play_frame(
                    writer,
                    &play::encode_set_container_slot(0, 1, slot_idx as i16, updated),
                    "inventory slot",
                )
                .await?;
            }
            tracing::info!(
                player = %player_name,
                x = tx,
                y = ty,
                z = tz,
                ?block,
                "block placed"
            );
        } else {
            // Revert any client-side placement prediction.
            let current = if within_world {
                state.world.block_at(tx, ty, tz)
            } else {
                Block::Air
            };
            send_play_frame(
                writer,
                &play::encode_block_update(tx, ty, tz, java_block_state_id(current)),
                "block update revert",
            )
            .await?;
        }
        Ok(())
    }
    .await;
    result?;
    if ack {
        send_play_frame(
            writer,
            &play::encode_block_changed_ack(action.sequence),
            "block changed ack",
        )
        .await?;
    }
    Ok(())
}

async fn pickup_nearby_items(
    state: &ServerState,
    play_state: &mut PlayState,
    uuid: &Uuid,
    writer: &mut OwnedWriteHalf,
) -> Result<(), ConnectionError> {
    let (px, py, pz) = play_state.position;
    let mut drops = state.dropped_items().await;
    drops.retain(|item| item.spawned_at.elapsed() >= item.pickup_delay);
    drops.sort_by(|a, b| {
        let da = (a.x - px).powi(2) + (a.y - py).powi(2) + (a.z - pz).powi(2);
        let db = (b.x - px).powi(2) + (b.y - py).powi(2) + (b.z - pz).powi(2);
        da.total_cmp(&db)
    });
    for drop in drops {
        let dx = drop.x - px;
        let dy = drop.y - py;
        let dz = drop.z - pz;
        if dx * dx + dy * dy + dz * dz > PICKUP_RADIUS_SQ {
            continue;
        }
        if !play_state.inventory.can_add(drop.item_id, drop.count) {
            continue;
        }
        let Some(taken) = state.take_dropped_item(drop.entity_id).await else {
            continue;
        };
        let changed = play_state.inventory.add_item(taken.item_id, taken.count);
        let remove = play::encode_remove_entities(&[taken.entity_id]);
        send_play_frame(writer, &remove, "remove picked item").await?;
        state.send_java_to_others(*uuid, remove).await;
        for slot_idx in changed {
            let item = play_state.inventory.slot(slot_idx);
            send_play_frame(
                writer,
                &play::encode_set_container_slot(0, 1, slot_idx as i16, item),
                "inventory slot",
            )
            .await?;
        }
        sync_held_item(state, play_state, uuid).await;
        tracing::info!(
            player = %uuid,
            entity_id = taken.entity_id,
            item_id = taken.item_id,
            count = taken.count,
            "item picked up"
        );
    }
    Ok(())
}

fn keepalive_id(counter: i64) -> i64 {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    millis.wrapping_mul(31).wrapping_add(counter)
}

fn render_chat(message: &ChatBroadcast) -> String {
    match &message.sender {
        Some(sender) => format!("<{}> {}", sender, message.text),
        None => message.text.clone(),
    }
}

/// Returns Ok(true) to continue, Ok(false) after sending a disconnect.
async fn handle_play_packet(
    frame: &[u8],
    state: &ServerState,
    play_state: &mut PlayState,
    uuid: &Uuid,
    player_name: &str,
    writer: &mut OwnedWriteHalf,
) -> Result<bool, ConnectionError> {
    let (id, _) = split_packet(frame)?;
    match id {
        play::PLAY_SERVERBOUND_ACCEPT_TELEPORTATION => {
            let confirm = play::decode_accept_teleportation(frame)?;
            if play_state.awaiting_teleport == Some(confirm.teleport_id) {
                play_state.awaiting_teleport = None;
                play_state.position = (confirm.x, confirm.y, confirm.z);
                play_state.yaw = confirm.yaw;
                play_state.pitch = confirm.pitch;
                state
                    .update_player_movement(
                        uuid,
                        &PlayerMovement {
                            x: confirm.x,
                            y: confirm.y,
                            z: confirm.z,
                            yaw: confirm.yaw,
                            pitch: confirm.pitch,
                            on_ground: false,
                        },
                    )
                    .await;
            } else {
                tracing::debug!(
                    player = %player_name,
                    teleport_id = confirm.teleport_id,
                    "ignoring stale teleport confirmation"
                );
            }
        }
        play::PLAY_SERVERBOUND_MOVE_PLAYER_POS => {
            if play_state.awaiting_teleport.is_none() {
                let m = play::decode_move_player_pos(frame)?;
                play_state.position = (m.x, m.y, m.z);
                play_state.on_ground = m.flags & 0x01 != 0;
                state
                    .update_player_movement(
                        uuid,
                        &PlayerMovement {
                            x: m.x,
                            y: m.y,
                            z: m.z,
                            yaw: play_state.yaw,
                            pitch: play_state.pitch,
                            on_ground: play_state.on_ground,
                        },
                    )
                    .await;
            }
        }
        play::PLAY_SERVERBOUND_MOVE_PLAYER_POS_ROT => {
            if play_state.awaiting_teleport.is_none() {
                let m = play::decode_move_player_pos_rot(frame)?;
                play_state.position = (m.x, m.y, m.z);
                play_state.yaw = m.yaw;
                play_state.pitch = m.pitch;
                play_state.on_ground = m.flags & 0x01 != 0;
                state
                    .update_player_movement(
                        uuid,
                        &PlayerMovement {
                            x: m.x,
                            y: m.y,
                            z: m.z,
                            yaw: m.yaw,
                            pitch: m.pitch,
                            on_ground: play_state.on_ground,
                        },
                    )
                    .await;
            }
        }
        play::PLAY_SERVERBOUND_MOVE_PLAYER_ROT => {
            if play_state.awaiting_teleport.is_none() {
                let m = play::decode_move_player_rot(frame)?;
                play_state.yaw = m.yaw;
                play_state.pitch = m.pitch;
                play_state.on_ground = m.flags & 0x01 != 0;
                let (x, y, z) = play_state.position;
                state
                    .update_player_movement(
                        uuid,
                        &PlayerMovement {
                            x,
                            y,
                            z,
                            yaw: m.yaw,
                            pitch: m.pitch,
                            on_ground: play_state.on_ground,
                        },
                    )
                    .await;
            }
        }
        play::PLAY_SERVERBOUND_MOVE_PLAYER_STATUS_ONLY => {
            if play_state.awaiting_teleport.is_none() {
                let flags = play::decode_move_player_status_only(frame)?;
                play_state.on_ground = flags & 0x01 != 0;
                let (x, y, z) = play_state.position;
                state
                    .update_player_movement(
                        uuid,
                        &PlayerMovement {
                            x,
                            y,
                            z,
                            yaw: play_state.yaw,
                            pitch: play_state.pitch,
                            on_ground: play_state.on_ground,
                        },
                    )
                    .await;
            }
        }
        play::PLAY_SERVERBOUND_KEEP_ALIVE => {
            let value = play::decode_keep_alive(frame)?;
            if let Some((pending, _)) = play_state.pending_keepalive {
                if pending == value {
                    play_state.pending_keepalive = None;
                }
            }
        }
        play::PLAY_SERVERBOUND_CHUNK_BATCH_RECEIVED => {
            let _ = play::decode_chunk_batch_received(frame)?;
        }
        play::PLAY_SERVERBOUND_CLIENT_TICK_END => {
            play::decode_client_tick_end(frame)?;
        }
        play::PLAY_SERVERBOUND_CLIENT_INFORMATION => {
            let info = play::decode_client_information(frame)?;
            tracing::debug!(
                player = %player_name,
                locale = %info.locale,
                view_distance = info.view_distance,
                "Java client updated information"
            );
        }
        play::PLAY_SERVERBOUND_CLIENT_COMMAND => {
            let action = play::decode_client_command(frame)?;
            if action == 0 {
                let health = state.get_player_health(uuid).await.unwrap_or(20.0);
                if health <= 0.0 {
                    handle_respawn(state, play_state, uuid, player_name, writer).await?;
                }
            } else {
                tracing::debug!(player = %player_name, action, "Java client command");
            }
        }
        play::PLAY_SERVERBOUND_PLAYER_LOADED => {
            play::decode_player_loaded(frame)?;
            play_state.loaded = true;
            tracing::debug!(player = %player_name, "Java client finished loading terrain");
        }
        play::PLAY_SERVERBOUND_PING_REQUEST => {
            let token = play::decode_ping_request(frame)?;
            send_play_frame(writer, &play::encode_pong_response(token), "pong response").await?;
        }
        play::PLAY_SERVERBOUND_PONG => {
            let _ = play::decode_pong(frame)?;
        }
        play::PLAY_SERVERBOUND_SET_CARRIED_ITEM => {
            let slot = play::decode_set_carried_item(frame)?;
            if !(0..=8).contains(&slot) {
                tracing::debug!(player = %player_name, slot, "ignoring out-of-range held slot");
            }
            play_state.inventory.set_selected(slot);
            sync_held_item(state, play_state, uuid).await;
        }
        play::PLAY_SERVERBOUND_SET_CREATIVE_MODE_SLOT => {
            match play::decode_set_creative_mode_slot(frame) {
                Ok((slot, item)) => {
                    if play_state.game_mode == 1 {
                        if slot == -1 {
                            if let Some(item) = item {
                                spawn_player_drop(
                                    state,
                                    play_state,
                                    item.item_id,
                                    item.count,
                                    DROP_PICKUP_DELAY,
                                )
                                .await;
                                tracing::info!(
                                    player = %player_name,
                                    item_id = item.item_id,
                                    count = item.count,
                                    "creative item dropped"
                                );
                            }
                        } else if (0..PLAYER_INVENTORY_SLOTS as i16).contains(&slot) {
                            let index = slot as usize;
                            play_state.inventory.set_slot(index, item);
                            send_play_frame(
                                writer,
                                &play::encode_set_container_slot(0, 1, slot, item),
                                "creative inventory slot",
                            )
                            .await?;
                            sync_held_item(state, play_state, uuid).await;
                        }
                    }
                }
                Err(error) => {
                    tracing::warn!(player = %player_name, %error, "ignored unsupported creative slot update");
                }
            }
        }
        play::PLAY_SERVERBOUND_USE_ITEM_ON => {
            let action = play::decode_use_item_on(frame)?;
            handle_use_item_on(action, state, play_state, player_name, writer).await?;
            sync_held_item(state, play_state, uuid).await;
        }
        play::PLAY_SERVERBOUND_USE_ITEM => {
            let action = play::decode_use_item(frame)?;
            if action.sequence != 0 {
                send_play_frame(
                    writer,
                    &play::encode_block_changed_ack(action.sequence),
                    "block changed ack",
                )
                .await?;
            }
        }
        play::PLAY_SERVERBOUND_ATTACK => {
            let target_entity_id = play::decode_attack(frame)?;
            handle_attack(target_entity_id, state, play_state, uuid, player_name).await;
        }
        play::PLAY_SERVERBOUND_PUNCH => {
            play::decode_punch(frame)?;
            broadcast_swing(state, play_state, uuid, 0).await;
        }
        play::PLAY_SERVERBOUND_PLAYER_ABILITIES => {
            let _ = play::decode_player_abilities(frame)?;
        }
        play::PLAY_SERVERBOUND_PLAYER_INPUT => {
            let _ = play::decode_player_input(frame)?;
        }
        play::PLAY_SERVERBOUND_PLAYER_COMMAND => {
            let _ = play::decode_player_command(frame)?;
        }
        play::PLAY_SERVERBOUND_PLAYER_ACTION => {
            let (status, location, _face, sequence) = play::decode_player_action(frame)?;
            let action = classify_player_action(status, play_state.game_mode);
            match action {
                PlayerActionOutcome::DropAllItems | PlayerActionOutcome::DropItem => {
                    let all = action == PlayerActionOutcome::DropAllItems;
                    handle_drop_item(all, state, play_state, uuid, player_name, writer).await?;
                    return Ok(true);
                }
                PlayerActionOutcome::BreakBlock => {
                    let (bx, by, bz) = play::unpack_block_position(location);
                    let (px, py, pz) = play_state.position;
                    let dx = bx as f64 + 0.5 - px;
                    let dy = by as f64 + 0.5 - py;
                    let dz = bz as f64 + 0.5 - pz;
                    let in_reach = dx * dx + dy * dy + dz * dz <= 64.0;
                    let block = if in_reach {
                        state.world.block_at(bx, by, bz)
                    } else {
                        Block::Air
                    };
                    let breakable =
                        in_reach && !matches!(block, Block::Air | Block::Water | Block::Bedrock);
                    if breakable {
                        state.world.set_block(bx, by, bz, Block::Air);
                        state
                            .send_java_to_all(play::encode_block_update(
                                bx,
                                by,
                                bz,
                                BLOCK_STATE_AIR,
                            ))
                            .await;
                        if let Some(item_id) = block_drop_item(block) {
                            state
                                .spawn_dropped_item(
                                    item_id,
                                    1,
                                    bx as f64 + 0.5,
                                    by as f64 + 0.25,
                                    bz as f64 + 0.5,
                                )
                                .await;
                        }
                        tracing::info!(
                            player = %player_name,
                            x = bx,
                            y = by,
                            z = bz,
                            ?block,
                            "block broken"
                        );
                    } else {
                        // Correct the client's prediction when the break is
                        // rejected (out of reach, bedrock, water, already air).
                        let current = state.world.block_at(bx, by, bz);
                        send_play_frame(
                            writer,
                            &play::encode_block_update(bx, by, bz, java_block_state_id(current)),
                            "block update revert",
                        )
                        .await?;
                    }
                }
                PlayerActionOutcome::BlockAction | PlayerActionOutcome::Ignore => {}
            }
            let block_action = matches!(
                action,
                PlayerActionOutcome::BreakBlock | PlayerActionOutcome::BlockAction
            );
            if block_action && sequence != 0 {
                send_play_frame(
                    writer,
                    &play::encode_block_changed_ack(sequence),
                    "block changed ack",
                )
                .await?;
            }
        }
        play::PLAY_SERVERBOUND_CONFIGURATION_ACKNOWLEDGED => {
            play::decode_configuration_acknowledged(frame)?;
        }
        play::PLAY_SERVERBOUND_CONTAINER_CLICK => {
            let click = play::decode_container_click(frame)?;
            handle_container_click(click, state, play_state, uuid, player_name, writer).await?;
        }
        play::PLAY_SERVERBOUND_CHAT_MESSAGE => {
            let message = play::decode_chat_message(frame)?;
            let text: String = message.chars().take(256).collect();
            tracing::info!(player = %player_name, %text, "Java chat");
            state.broadcast_chat(ChatBroadcast {
                sender: Some(player_name.to_owned()),
                text,
            });
        }
        play::PLAY_SERVERBOUND_CHAT_COMMAND | play::PLAY_SERVERBOUND_CHAT_COMMAND_SIGNED => {
            let (signed, command) = play::decode_chat_command(frame)?;
            tracing::info!(player = %player_name, signed, %command, "Java command");
            handle_chat_command(&command, state, play_state, uuid, player_name, writer).await?;
        }
        other => {
            tracing::debug!(player = %player_name, packet_id = other, "ignoring play packet");
        }
    }
    Ok(true)
}

async fn handle_chat_command(
    command: &str,
    state: &ServerState,
    play_state: &mut PlayState,
    uuid: &Uuid,
    player_name: &str,
    writer: &mut OwnedWriteHalf,
) -> Result<(), ConnectionError> {
    let mut parts = command.split_whitespace();
    let name = parts.next().unwrap_or("");
    if name.eq_ignore_ascii_case("gamemode") || name.eq_ignore_ascii_case("gm") {
        let Some(mode) = parts.next().and_then(parse_gamemode) else {
            let message = "Usage: /gamemode <survival|creative|adventure|spectator>";
            send_play_frame(
                writer,
                &play::encode_system_chat(message, false),
                "system chat",
            )
            .await?;
            return Ok(());
        };
        if play_state.game_mode == mode {
            let message = format!("You are already in {} Mode", gamemode_name(mode));
            send_play_frame(
                writer,
                &play::encode_system_chat(&message, false),
                "system chat",
            )
            .await?;
            return Ok(());
        }
        play_state.game_mode = mode;
        send_play_frame(
            writer,
            &play::encode_change_game_mode_event(mode),
            "change game mode",
        )
        .await?;
        send_play_frame(
            writer,
            &play::encode_player_abilities(abilities_flags(mode), 0.05, 0.1),
            "player abilities",
        )
        .await?;
        state.update_player_game_mode(uuid, mode).await;
        let message = format!("Set own game mode to {} Mode", gamemode_name(mode));
        send_play_frame(
            writer,
            &play::encode_system_chat(&message, false),
            "system chat",
        )
        .await?;
        tracing::info!(
            player = %player_name,
            gamemode = gamemode_name(mode),
            "Java player changed game mode"
        );
        return Ok(());
    }
    send_play_frame(
        writer,
        &play::encode_system_chat(&format!("Unknown command: /{command}"), false),
        "system chat",
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_action_routes_26_3_drop_and_block_statuses() {
        let survival = 0;
        let creative = 1;
        let adventure = 2;
        let spectator = 3;

        assert_eq!(
            classify_player_action(play::PLAYER_ACTION_DROP_ALL_ITEMS, survival),
            PlayerActionOutcome::DropAllItems
        );
        assert_eq!(
            classify_player_action(play::PLAYER_ACTION_DROP_ITEM, survival),
            PlayerActionOutcome::DropItem
        );
        assert_eq!(
            classify_player_action(play::PLAYER_ACTION_START_DESTROY_BLOCK, survival),
            PlayerActionOutcome::BlockAction
        );
        assert_eq!(
            classify_player_action(play::PLAYER_ACTION_CHANGE_DESTROY_DIRECTION, survival),
            PlayerActionOutcome::BlockAction
        );
        assert_eq!(
            classify_player_action(play::PLAYER_ACTION_ABORT_DESTROY_BLOCK, survival),
            PlayerActionOutcome::BlockAction
        );
        assert_eq!(
            classify_player_action(play::PLAYER_ACTION_STOP_DESTROY_BLOCK, survival),
            PlayerActionOutcome::BreakBlock
        );
        assert_eq!(
            classify_player_action(play::PLAYER_ACTION_START_DESTROY_BLOCK, creative),
            PlayerActionOutcome::BreakBlock
        );
        assert_eq!(
            classify_player_action(play::PLAYER_ACTION_STOP_DESTROY_BLOCK, creative),
            PlayerActionOutcome::BlockAction
        );
        for mode in [adventure, spectator] {
            for action in [
                play::PLAYER_ACTION_START_DESTROY_BLOCK,
                play::PLAYER_ACTION_CHANGE_DESTROY_DIRECTION,
                play::PLAYER_ACTION_ABORT_DESTROY_BLOCK,
                play::PLAYER_ACTION_STOP_DESTROY_BLOCK,
            ] {
                assert_eq!(
                    classify_player_action(action, mode),
                    PlayerActionOutcome::BlockAction
                );
            }
        }
        assert_eq!(
            classify_player_action(play::PLAYER_ACTION_RELEASE_USE_ITEM, survival),
            PlayerActionOutcome::Ignore
        );
    }
}

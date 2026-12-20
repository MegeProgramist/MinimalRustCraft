//! Shared runtime state for all edition frontends.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, AtomicI64, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use mc_core::{Config, ConfigError};
use mc_proto_java::play::{self, ItemStack};
use mc_proto_java::vanilla_data::{
    ENTITY_TYPE_ITEM, ENTITY_TYPE_PLAYER, WORLD_CLOCK_OVERWORLD, WORLD_CLOCK_THE_END,
};
use mc_world::SpawnPoint;
use tokio::sync::{broadcast, mpsc, RwLock};
use uuid::Uuid;

use crate::mobs::MobManager;
use crate::world::World;

/// Length of a full Minecraft day/night cycle in ticks.
pub const WORLD_DAY_TICKS: i64 = 24_000;
/// Zombies spawn only during the night part of the clock (13000..23000).
pub const WORLD_NIGHT_START: i64 = 13_000;
pub const WORLD_NIGHT_END: i64 = 23_000;
/// Overworld time sync interval while the 20 TPS tick loop is running.
const TIME_SYNC_INTERVAL_TICKS: i64 = 20;

pub fn is_night_time(day_time: i64) -> bool {
    (WORLD_NIGHT_START..WORLD_NIGHT_END).contains(&day_time.rem_euclid(WORLD_DAY_TICKS))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edition {
    Java,
    Bedrock,
}

/// A chat line broadcast to every connected player.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatBroadcast {
    pub sender: Option<String>,
    pub text: String,
}

/// Packets queued for delivery to one player session.
#[derive(Debug, Clone)]
pub enum Outbound {
    /// A complete Java packet frame body (without the length prefix).
    Java(Vec<u8>),
}

/// Public snapshot of an online player used for spawning/updating entities.
#[derive(Debug, Clone)]
pub struct PlayerView {
    pub uuid: Uuid,
    pub name: String,
    pub entity_id: i32,
    pub game_mode: u8,
    pub edition: Edition,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
    pub held_item: Option<ItemStack>,
}

/// Position/rotation update for a player session.
#[derive(Debug, Clone, Copy)]
pub struct PlayerMovement {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
}

pub struct PlayerEntry {
    pub view: PlayerView,
    pub outbound: mpsc::UnboundedSender<Outbound>,
    pub health: f32,
}

#[derive(Debug, Clone)]
pub struct DamageOutcome {
    pub entity_id: i32,
    pub health: f32,
    pub killed: bool,
    pub target_name: String,
    pub target_x: f64,
    pub target_z: f64,
    pub target_yaw: f32,
}

/// Source information for damage applied to a player.
#[derive(Debug, Clone)]
pub struct PlayerDamageSource {
    pub damage_type: i32,
    pub source_entity_id: Option<i32>,
    pub attacker_x: f64,
    pub attacker_z: f64,
    pub attacker_label: String,
}

/// Snapshot of an online player used by mob spawning, AI and visibility.
#[derive(Debug, Clone)]
pub struct CombatPlayer {
    pub uuid: Uuid,
    pub name: String,
    pub entity_id: i32,
    pub edition: Edition,
    pub game_mode: u8,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub health: f32,
}

/// A dropped item entity tracked by the server so it can be seen by players
/// joining later and picked up/removed consistently.
#[derive(Debug, Clone)]
pub struct DroppedItem {
    pub entity_id: i32,
    pub uuid: Uuid,
    pub item_id: i32,
    pub count: i32,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub spawned_at: Instant,
    pub pickup_delay: Duration,
}

pub struct ServerState {
    pub config: Arc<Config>,
    pub started_at: Instant,
    /// RakNet server GUID, also used as the Bedrock advertisement server id.
    pub server_guid: u64,
    pub world: Arc<World>,
    pub mobs: MobManager,
    pub spawn: SpawnPoint,
    pub spawn_chunk_x: i32,
    pub spawn_chunk_z: i32,
    java_online: AtomicU32,
    bedrock_online: AtomicU32,
    next_entity_id: AtomicI32,
    world_time: AtomicI64,
    chat_tx: broadcast::Sender<ChatBroadcast>,
    players: RwLock<HashMap<Uuid, PlayerEntry>>,
    dropped_items: RwLock<HashMap<i32, DroppedItem>>,
}

impl ServerState {
    pub fn new(config: Config) -> Result<Self, ConfigError> {
        config.validate()?;
        let guid = Uuid::new_v4().as_u128() as u64;
        let (chat_tx, _) = broadcast::channel(128);
        let world_seed = config.world.seed;
        let initial_time = i64::from(config.world.time);
        let world = Arc::new(World::new(world_seed));
        let spawn = world.spawn();
        let spawn_chunk_x = (spawn.x.floor() as i32).div_euclid(16);
        let spawn_chunk_z = (spawn.z.floor() as i32).div_euclid(16);
        Ok(Self {
            config: Arc::new(config),
            started_at: Instant::now(),
            // Zero is a legal GUID, but avoid it for clarity in logs/MOTD.
            server_guid: if guid == 0 { 1 } else { guid },
            world,
            mobs: MobManager::new(world_seed),
            spawn,
            spawn_chunk_x,
            spawn_chunk_z,
            java_online: AtomicU32::new(0),
            bedrock_online: AtomicU32::new(0),
            next_entity_id: AtomicI32::new(1),
            world_time: AtomicI64::new(initial_time),
            chat_tx,
            players: RwLock::new(HashMap::new()),
            dropped_items: RwLock::new(HashMap::new()),
        })
    }

    pub fn subscribe_chat(&self) -> broadcast::Receiver<ChatBroadcast> {
        self.chat_tx.subscribe()
    }

    /// Total world age in ticks (used for the `Set Time` game-time field).
    pub fn world_time(&self) -> i64 {
        self.world_time.load(Ordering::Relaxed)
    }

    /// Current time of day in `0..WORLD_DAY_TICKS`.
    pub fn day_time(&self) -> i64 {
        self.world_time().rem_euclid(WORLD_DAY_TICKS)
    }

    pub fn is_night(&self) -> bool {
        is_night_time(self.day_time())
    }

    pub fn set_world_time(&self, ticks: i64) {
        self.world_time.store(ticks, Ordering::Relaxed);
    }

    /// `Set Time` packet (0x73) for the current overworld time of day.
    pub fn time_packet(&self) -> Vec<u8> {
        let time_clocks = [
            (WORLD_CLOCK_OVERWORLD, self.day_time(), 0.0f32, 1.0f32),
            (WORLD_CLOCK_THE_END, 1000, 0.0, 1.0),
        ];
        play::encode_update_time(self.world_time(), &time_clocks)
    }

    /// Advance the world clock by one tick and resync Java clients once per
    /// second (vanilla also refreshes time roughly every 20 ticks).
    pub async fn tick_world_time(&self) {
        let age = self.world_time.fetch_add(1, Ordering::Relaxed) + 1;
        if age.rem_euclid(TIME_SYNC_INTERVAL_TICKS) == 0 {
            self.send_java_to_all(self.time_packet()).await;
        }
    }

    pub fn broadcast_chat(&self, message: ChatBroadcast) {
        let _ = self.chat_tx.send(message);
    }

    pub fn java_online(&self) -> u32 {
        self.java_online.load(Ordering::Relaxed)
    }

    pub fn bedrock_online(&self) -> u32 {
        self.bedrock_online.load(Ordering::Relaxed)
    }

    /// Spawn a dropped item entity, remember it, and broadcast the spawn
    /// packets to all connected Java sessions.
    pub async fn spawn_dropped_item(
        &self,
        item_id: i32,
        count: i32,
        x: f64,
        y: f64,
        z: f64,
    ) -> DroppedItem {
        self.spawn_dropped_item_delayed(item_id, count, x, y, z, Duration::from_millis(500))
            .await
    }

    pub async fn spawn_dropped_item_delayed(
        &self,
        item_id: i32,
        count: i32,
        x: f64,
        y: f64,
        z: f64,
        pickup_delay: Duration,
    ) -> DroppedItem {
        let entity_id = self.allocate_entity_id();
        let item = DroppedItem {
            entity_id,
            uuid: Uuid::new_v4(),
            item_id,
            count,
            x,
            y,
            z,
            spawned_at: Instant::now(),
            pickup_delay,
        };
        self.dropped_items
            .write()
            .await
            .insert(entity_id, item.clone());
        let add = play::encode_add_entity(&play::AddEntity {
            entity_id,
            uuid: item.uuid.into_bytes(),
            entity_type: ENTITY_TYPE_ITEM,
            x,
            y,
            z,
            yaw: 0.0,
            pitch: 0.0,
            head_yaw: 0.0,
        });
        let meta = play::encode_set_item_entity_data(entity_id, item_id, count);
        self.send_java_to_all(add).await;
        self.send_java_to_all(meta).await;
        item
    }

    pub async fn dropped_items(&self) -> Vec<DroppedItem> {
        self.dropped_items.read().await.values().cloned().collect()
    }

    pub async fn take_dropped_item(&self, entity_id: i32) -> Option<DroppedItem> {
        self.dropped_items.write().await.remove(&entity_id)
    }

    /// Reserve an entity ID for a joining player/entity.
    pub fn allocate_entity_id(&self) -> i32 {
        let id = self.next_entity_id.fetch_add(1, Ordering::Relaxed);
        if id <= 0 || id == i32::MAX {
            self.next_entity_id.store(2, Ordering::Relaxed);
            return 1;
        }
        id
    }

    /// Try to admit a Java player, enforcing `server.max_players`.
    /// The returned guard decrements the online counter on drop.
    pub fn try_add_java(self: &Arc<Self>) -> Option<OnlineGuard> {
        let max = self.config.server.max_players;
        let mut current = self.java_online.load(Ordering::Acquire);
        loop {
            if current >= max {
                return None;
            }
            match self.java_online.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    return Some(OnlineGuard {
                        state: Arc::clone(self),
                        edition: Edition::Java,
                    })
                }
                Err(actual) => current = actual,
            }
        }
    }

    /// Try to admit a Bedrock player, enforcing `bedrock.max_players`.
    pub fn try_add_bedrock(self: &Arc<Self>) -> Option<OnlineGuard> {
        let max = self.config.bedrock.max_players;
        let mut current = self.bedrock_online.load(Ordering::Acquire);
        loop {
            if current >= max {
                return None;
            }
            match self.bedrock_online.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    return Some(OnlineGuard {
                        state: Arc::clone(self),
                        edition: Edition::Bedrock,
                    })
                }
                Err(actual) => current = actual,
            }
        }
    }

    fn release(&self, edition: Edition) {
        match edition {
            Edition::Java => {
                self.java_online.fetch_sub(1, Ordering::AcqRel);
            }
            Edition::Bedrock => {
                self.bedrock_online.fetch_sub(1, Ordering::AcqRel);
            }
        }
    }

    /// Register a player session and return snapshots of all other players.
    pub async fn register_player(&self, entry: PlayerEntry) -> Vec<PlayerView> {
        let mut players = self.players.write().await;
        let existing = players.values().map(|p| p.view.clone()).collect();
        players.insert(entry.view.uuid, entry);
        existing
    }

    /// Remove a player session, returning its last snapshot.
    pub async fn unregister_player(&self, uuid: &Uuid) -> Option<PlayerView> {
        let removed = self.players.write().await.remove(uuid).map(|p| p.view);
        self.mobs.clear_player_visibility(uuid).await;
        removed
    }

    /// Snapshot of all online players with health for mob AI/targeting.
    pub async fn combat_players(&self) -> Vec<CombatPlayer> {
        self.players
            .read()
            .await
            .values()
            .map(|entry| CombatPlayer {
                uuid: entry.view.uuid,
                name: entry.view.name.clone(),
                entity_id: entry.view.entity_id,
                edition: entry.view.edition,
                game_mode: entry.view.game_mode,
                x: entry.view.x,
                y: entry.view.y,
                z: entry.view.z,
                yaw: entry.view.yaw,
                health: entry.health,
            })
            .collect()
    }

    /// Send a Java packet body to every connected Java player except `exclude`.
    pub async fn send_java_to_others(&self, exclude: Uuid, packet: Vec<u8>) {
        let players = self.players.read().await;
        for (uuid, entry) in players.iter() {
            if *uuid == exclude || entry.view.edition != Edition::Java {
                continue;
            }
            let _ = entry.outbound.send(Outbound::Java(packet.clone()));
        }
    }

    /// Send a Java packet body to every connected Java player, including the
    /// sender (used for block updates and dropped item entities).
    pub async fn send_java_to_all(&self, packet: Vec<u8>) {
        let players = self.players.read().await;
        for entry in players.values() {
            if entry.view.edition != Edition::Java {
                continue;
            }
            let _ = entry.outbound.send(Outbound::Java(packet.clone()));
        }
    }

    /// Update a player's stored position/rotation and notify other Java
    /// players if anything changed.
    pub async fn update_player_movement(&self, uuid: &Uuid, movement: &PlayerMovement) {
        let mut players = self.players.write().await;
        let Some(entry) = players.get_mut(uuid) else {
            return;
        };
        let view = &mut entry.view;
        let moved = view.x != movement.x || view.y != movement.y || view.z != movement.z;
        let rotated = view.yaw != movement.yaw
            || view.pitch != movement.pitch
            || view.on_ground != movement.on_ground;
        let yaw_changed = view.yaw != movement.yaw;
        let entity_id = view.entity_id;
        view.x = movement.x;
        view.y = movement.y;
        view.z = movement.z;
        view.yaw = movement.yaw;
        view.pitch = movement.pitch;
        view.on_ground = movement.on_ground;
        if !moved && !rotated {
            return;
        }
        let position_packet = play::encode_entity_position_sync(
            entity_id,
            movement.x,
            movement.y,
            movement.z,
            movement.yaw,
            movement.pitch,
            movement.on_ground,
        );
        let head_packet = if yaw_changed {
            Some(play::encode_rotate_head(entity_id, movement.yaw))
        } else {
            None
        };
        for (other_uuid, other) in players.iter() {
            if other_uuid == uuid || other.view.edition != Edition::Java {
                continue;
            }
            let _ = other.outbound.send(Outbound::Java(position_packet.clone()));
            if let Some(head) = &head_packet {
                let _ = other.outbound.send(Outbound::Java(head.clone()));
            }
        }
    }

    /// Update a player's game mode and notify all Java clients (tab list and
    /// the affected player's session receives the update too).
    pub async fn update_player_game_mode(&self, uuid: &Uuid, game_mode: u8) {
        let mut players = self.players.write().await;
        let Some(entry) = players.get_mut(uuid) else {
            return;
        };
        if entry.view.game_mode == game_mode {
            return;
        }
        entry.view.game_mode = game_mode;
        let packet = play::encode_player_info_game_mode(uuid.as_bytes(), i32::from(game_mode));
        for other in players.values() {
            if other.view.edition != Edition::Java {
                continue;
            }
            let _ = other.outbound.send(Outbound::Java(packet.clone()));
        }
    }

    /// Find an online player by their entity ID.
    pub async fn find_player_by_entity_id(&self, entity_id: i32) -> Option<PlayerView> {
        self.players
            .read()
            .await
            .values()
            .find(|entry| entry.view.entity_id == entity_id)
            .map(|entry| entry.view.clone())
    }

    pub async fn get_player_health(&self, uuid: &Uuid) -> Option<f32> {
        self.players
            .read()
            .await
            .get(uuid)
            .map(|entry| entry.health)
    }

    pub async fn reset_player_health(&self, uuid: &Uuid, health: f32) {
        if let Some(entry) = self.players.write().await.get_mut(uuid) {
            entry.health = health.clamp(0.0, 20.0);
        }
    }

    /// Apply player-vs-player damage to `uuid`. Creative/spectator and dead
    /// targets are ignored.
    pub async fn apply_damage(&self, uuid: &Uuid, amount: f32) -> Option<DamageOutcome> {
        if !amount.is_finite() || amount <= 0.0 {
            return None;
        }
        let mut players = self.players.write().await;
        let entry = players.get_mut(uuid)?;
        if matches!(entry.view.game_mode, 1 | 3) || entry.health <= 0.0 {
            return None;
        }
        entry.health = (entry.health - amount).max(0.0);
        Some(DamageOutcome {
            entity_id: entry.view.entity_id,
            health: entry.health,
            killed: entry.health <= 0.0,
            target_name: entry.view.name.clone(),
            target_x: entry.view.x,
            target_z: entry.view.z,
            target_yaw: entry.view.yaw,
        })
    }

    /// Apply damage to a player and broadcast the damage/hurt/death packets.
    pub async fn damage_player(
        &self,
        uuid: &Uuid,
        amount: f32,
        source: PlayerDamageSource,
    ) -> Option<DamageOutcome> {
        let outcome = self.apply_damage(uuid, amount).await?;
        let xd = source.attacker_x - outcome.target_x;
        let zd = source.attacker_z - outcome.target_z;
        let hurt_yaw = (zd.atan2(xd).to_degrees() as f32) - outcome.target_yaw;
        self.send_java_to_all(play::encode_damage_event(
            outcome.entity_id,
            source.damage_type,
            source.source_entity_id,
            source.source_entity_id,
            None,
        ))
        .await;
        self.send_java_to_all(play::encode_hurt_animation(outcome.entity_id, hurt_yaw))
            .await;
        self.send_java_to_player(uuid, play::encode_set_health(outcome.health, 20, 5.0))
            .await;
        if outcome.killed {
            let message = format!(
                "{} was slain by {}",
                outcome.target_name, source.attacker_label
            );
            self.send_java_to_player(uuid, play::encode_combat_death(outcome.entity_id, &message))
                .await;
            self.broadcast_chat(ChatBroadcast {
                sender: None,
                text: message,
            });
            tracing::info!(
                attacker = %source.attacker_label,
                target = %outcome.target_name,
                "player killed"
            );
        } else {
            tracing::info!(
                attacker = %source.attacker_label,
                target = %outcome.target_name,
                health = outcome.health,
                "player hit"
            );
        }
        Some(outcome)
    }

    pub async fn send_java_to_player(&self, uuid: &Uuid, packet: Vec<u8>) {
        let players = self.players.read().await;
        if let Some(entry) = players.get(uuid) {
            if entry.view.edition == Edition::Java {
                let _ = entry.outbound.send(Outbound::Java(packet));
            }
        }
    }

    /// Update the player's visible main-hand item and notify other Java
    /// sessions (Geyser forwards this to Bedrock players).
    pub async fn update_player_held_item(&self, uuid: &Uuid, item: Option<ItemStack>) {
        let mut players = self.players.write().await;
        let Some(entry) = players.get_mut(uuid) else {
            return;
        };
        if entry.view.held_item == item {
            return;
        }
        entry.view.held_item = item;
        let entity_id = entry.view.entity_id;
        let packet = play::encode_set_equipment_main_hand(entity_id, item);
        for (other_uuid, other) in players.iter() {
            if other_uuid == uuid || other.view.edition != Edition::Java {
                continue;
            }
            let _ = other.outbound.send(Outbound::Java(packet.clone()));
        }
    }

    /// Snapshot of all online players (for tests/diagnostics).
    pub async fn player_snapshots(&self) -> Vec<PlayerView> {
        self.players
            .read()
            .await
            .values()
            .map(|p| p.view.clone())
            .collect()
    }

    /// Entity type ID used when spawning a player entity on Java clients.
    pub fn player_entity_type() -> i32 {
        ENTITY_TYPE_PLAYER
    }
}

/// Keeps an online counter incremented for the lifetime of a connection.
pub struct OnlineGuard {
    state: Arc<ServerState>,
    edition: Edition,
}

impl OnlineGuard {
    pub fn edition(&self) -> Edition {
        self.edition
    }
}

impl Drop for OnlineGuard {
    fn drop(&mut self) {
        self.state.release(self.edition);
    }
}

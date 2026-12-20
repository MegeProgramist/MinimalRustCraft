//! Server-authoritative mobs: spawning, simple physics/AI, combat, drops and
//! per-player entity visibility for Java 26.3.

use std::collections::{HashMap, HashSet};
use std::f64::consts::TAU;
use std::sync::Arc;
use std::time::Duration;

use mc_proto_java::play::{self, AddEntity};
use mc_proto_java::vanilla_data::{
    DAMAGE_TYPE_MOB_ATTACK, DAMAGE_TYPE_PLAYER_ATTACK, ENTITY_TYPE_CHICKEN, ENTITY_TYPE_COW,
    ENTITY_TYPE_PIG, ENTITY_TYPE_SHEEP, ENTITY_TYPE_ZOMBIE, ITEM_BEEF, ITEM_CHICKEN, ITEM_FEATHER,
    ITEM_LEATHER, ITEM_PORKCHOP, ITEM_ROTTEN_FLESH, ITEM_WHITE_WOOL,
};
use mc_world::{Block, SEA_LEVEL, WORLD_HEIGHT, WORLD_MIN_Y};
use tokio::sync::{watch, RwLock};
use uuid::Uuid;

use crate::shutdown::wait_for_shutdown;
use crate::state::{CombatPlayer, Edition, PlayerDamageSource, ServerState};
use crate::world::World;
use crate::ServerError;

const TICK_INTERVAL: Duration = Duration::from_millis(50);
const TICK_DT: f64 = 0.05;
const GRAVITY: f64 = 32.0;
const TERMINAL_VELOCITY: f64 = -60.0;
const JUMP_VELOCITY: f64 = 9.2;
const ATTACK_KNOCKBACK_SPEED: f64 = 10.0;
const KNOCKBACK_DAMPING: f64 = 0.75;
const KNOCKBACK_MIN_SPEED: f64 = 0.05;

const MOB_VIEW_RANGE: f64 = 64.0;
const MOB_DESPAWN_RANGE: f64 = 96.0;
const MOB_SPAWN_DISTANCE_MIN: f64 = 20.0;
const MOB_SPAWN_DISTANCE_MAX: f64 = 30.0;
const ZOMBIE_DETECTION_RANGE: f64 = 32.0;
const ZOMBIE_ATTACK_RANGE: f64 = 2.0;
const ZOMBIE_ATTACK_DAMAGE: f32 = 3.0;
const ZOMBIE_ATTACK_COOLDOWN_TICKS: u32 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MobKind {
    Cow,
    Pig,
    Sheep,
    Chicken,
    Zombie,
}

impl MobKind {
    pub fn entity_type(self) -> i32 {
        match self {
            MobKind::Cow => ENTITY_TYPE_COW,
            MobKind::Pig => ENTITY_TYPE_PIG,
            MobKind::Sheep => ENTITY_TYPE_SHEEP,
            MobKind::Chicken => ENTITY_TYPE_CHICKEN,
            MobKind::Zombie => ENTITY_TYPE_ZOMBIE,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            MobKind::Cow => "Cow",
            MobKind::Pig => "Pig",
            MobKind::Sheep => "Sheep",
            MobKind::Chicken => "Chicken",
            MobKind::Zombie => "Zombie",
        }
    }

    pub fn max_health(self) -> f32 {
        match self {
            MobKind::Cow => 10.0,
            MobKind::Pig => 10.0,
            MobKind::Sheep => 8.0,
            MobKind::Chicken => 4.0,
            MobKind::Zombie => 20.0,
        }
    }

    fn half_width(self) -> f64 {
        match self {
            MobKind::Cow | MobKind::Pig | MobKind::Sheep => 0.45,
            MobKind::Chicken => 0.2,
            MobKind::Zombie => 0.3,
        }
    }

    fn height(self) -> f64 {
        match self {
            MobKind::Cow => 1.4,
            MobKind::Pig => 0.9,
            MobKind::Sheep => 1.3,
            MobKind::Chicken => 0.7,
            MobKind::Zombie => 1.95,
        }
    }

    fn speed(self) -> f64 {
        match self {
            MobKind::Cow | MobKind::Sheep => 1.0,
            MobKind::Pig => 1.1,
            MobKind::Chicken => 1.2,
            MobKind::Zombie => 2.2,
        }
    }

    fn is_zombie(self) -> bool {
        matches!(self, MobKind::Zombie)
    }

    fn random_animal(rng: &mut MobRng) -> Self {
        match rng.range_u32(0, 4) {
            0 => MobKind::Cow,
            1 => MobKind::Pig,
            2 => MobKind::Sheep,
            _ => MobKind::Chicken,
        }
    }

    fn roll_drops(self, rng: &mut MobRng) -> Vec<(i32, i32)> {
        match self {
            MobKind::Cow => vec![
                (ITEM_BEEF, 1 + rng.range_u32(0, 2) as i32),
                (ITEM_LEATHER, 1),
            ],
            MobKind::Pig => vec![(ITEM_PORKCHOP, 1 + rng.range_u32(0, 2) as i32)],
            MobKind::Sheep => vec![(ITEM_WHITE_WOOL, 1)],
            MobKind::Chicken => vec![(ITEM_FEATHER, 1), (ITEM_CHICKEN, 1)],
            MobKind::Zombie => vec![(ITEM_ROTTEN_FLESH, 1 + rng.range_u32(0, 2) as i32)],
        }
    }
}

#[derive(Debug, Clone)]
pub struct Mob {
    pub entity_id: i32,
    pub uuid: Uuid,
    pub kind: MobKind,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub health: f32,
    pub on_ground: bool,
    velocity_x: f64,
    velocity_y: f64,
    velocity_z: f64,
    home_x: f64,
    home_z: f64,
    wander_target: Option<(f64, f64)>,
    wander_timer: u32,
    attack_cooldown: u32,
    last_sent: (f64, f64, f64, f32, f32),
}

impl Mob {
    fn new(
        entity_id: i32,
        kind: MobKind,
        x: f64,
        y: f64,
        z: f64,
        yaw: f32,
        rng: &mut MobRng,
    ) -> Self {
        Self {
            entity_id,
            uuid: Uuid::new_v4(),
            kind,
            x,
            y,
            z,
            yaw,
            pitch: 0.0,
            health: kind.max_health(),
            on_ground: false,
            velocity_x: 0.0,
            velocity_y: 0.0,
            velocity_z: 0.0,
            home_x: x,
            home_z: z,
            wander_target: None,
            wander_timer: rng.range_u32(20, 80),
            attack_cooldown: 0,
            last_sent: (x, y, z, yaw, 0.0),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct MobDamageOutcome {
    pub entity_id: i32,
    pub health: f32,
    pub killed: bool,
    pub kind: MobKind,
}

struct MobRng {
    state: u64,
}

impl MobRng {
    fn new(seed: i64) -> Self {
        let mut state = (seed as u64) ^ 0x9E37_79B9_7F4A_7C15;
        if state == 0 {
            state = 0xD1B5_4A32_D192_ED03;
        }
        Self { state }
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn range_f64(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.next_f64()
    }

    fn range_u32(&mut self, low: u32, high_exclusive: u32) -> u32 {
        if high_exclusive <= low {
            return low;
        }
        low + (self.next_u64() % u64::from(high_exclusive - low)) as u32
    }

    fn chance(&mut self, probability: f64) -> bool {
        self.next_f64() < probability
    }
}

struct MobStore {
    mobs: HashMap<i32, Mob>,
    visible: HashMap<Uuid, HashSet<i32>>,
    rng: MobRng,
    spawn_cooldown_ticks: u32,
}

pub struct MobManager {
    store: RwLock<MobStore>,
}

impl MobManager {
    pub fn new(seed: i64) -> Self {
        Self {
            store: RwLock::new(MobStore {
                mobs: HashMap::new(),
                visible: HashMap::new(),
                rng: MobRng::new(seed),
                spawn_cooldown_ticks: 0,
            }),
        }
    }

    pub async fn position(&self, entity_id: i32) -> Option<(f64, f64, f64)> {
        self.store
            .read()
            .await
            .mobs
            .get(&entity_id)
            .map(|mob| (mob.x, mob.y, mob.z))
    }

    pub async fn clear_player_visibility(&self, uuid: &Uuid) {
        self.store.write().await.visible.remove(uuid);
    }

    pub async fn snapshot(&self) -> Vec<Mob> {
        self.store.read().await.mobs.values().cloned().collect()
    }
}

/// Run the 20 TPS mob tick loop until shutdown.
pub async fn serve(
    state: Arc<ServerState>,
    mut shutdown: watch::Receiver<bool>,
) -> Result<(), ServerError> {
    let mobs_enabled = state.config.mobs.enabled;
    if !mobs_enabled {
        tracing::info!("Mobs disabled by configuration");
    }
    let mut ticker = tokio::time::interval(TICK_INTERVAL);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    ticker.tick().await;
    loop {
        tokio::select! {
            _ = wait_for_shutdown(&mut shutdown) => return Ok(()),
            _ = ticker.tick() => {
                state.tick_world_time().await;
                if mobs_enabled {
                    state.tick_mobs().await;
                }
            }
        }
    }
}

struct PendingZombieAttack {
    mob_entity_id: i32,
    mob_kind: MobKind,
    target_uuid: Uuid,
    x: f64,
    z: f64,
    damage: f32,
}

impl ServerState {
    /// Apply player damage to a mob, broadcast feedback and drop items on death.
    pub async fn damage_mob(
        &self,
        entity_id: i32,
        amount: f32,
        attacker_entity_id: i32,
        attacker_x: f64,
        attacker_z: f64,
    ) -> Option<MobDamageOutcome> {
        if !amount.is_finite() || amount <= 0.0 {
            return None;
        }
        let (kind, x, y, z, yaw, health, killed, drops) = {
            let mut store = self.mobs.store.write().await;
            let MobStore { mobs, rng, .. } = &mut *store;
            let mob = mobs.get_mut(&entity_id)?;
            if mob.health <= 0.0 {
                return None;
            }
            mob.health = (mob.health - amount).max(0.0);
            let kind = mob.kind;
            let x = mob.x;
            let y = mob.y;
            let z = mob.z;
            let yaw = mob.yaw;
            let health = mob.health;
            let killed = health <= 0.0;
            let drops = if killed {
                let drops = kind.roll_drops(rng);
                mobs.remove(&entity_id);
                drops
            } else {
                let dx = mob.x - attacker_x;
                let dz = mob.z - attacker_z;
                let dist_sq = dx * dx + dz * dz;
                let (dir_x, dir_z) = if dist_sq > 1e-6 {
                    let len = dist_sq.sqrt();
                    (dx / len, dz / len)
                } else {
                    let yaw_rad = f64::from(mob.yaw).to_radians();
                    (-yaw_rad.sin(), yaw_rad.cos())
                };
                mob.velocity_x = dir_x * ATTACK_KNOCKBACK_SPEED;
                mob.velocity_z = dir_z * ATTACK_KNOCKBACK_SPEED;
                mob.wander_target = None;
                Vec::new()
            };
            (kind, x, y, z, yaw, health, killed, drops)
        };

        let xd = attacker_x - x;
        let zd = attacker_z - z;
        let hurt_yaw = (zd.atan2(xd).to_degrees() as f32) - yaw;
        self.send_java_to_all(play::encode_damage_event(
            entity_id,
            DAMAGE_TYPE_PLAYER_ATTACK,
            Some(attacker_entity_id),
            Some(attacker_entity_id),
            None,
        ))
        .await;
        self.send_java_to_all(play::encode_hurt_animation(entity_id, hurt_yaw))
            .await;

        if killed {
            // The next mob tick's visibility reconciliation sends
            // Remove Entities to every player who could see the mob, after
            // any Add Entity packet already queued for this tick.
            tracing::info!(?kind, entity_id, "mob killed");
            let drop_count = drops.len() as f64;
            for (index, (item_id, count)) in drops.into_iter().enumerate() {
                let offset = if drop_count > 1.0 {
                    (index as f64 - (drop_count - 1.0) / 2.0) * 0.25
                } else {
                    0.0
                };
                self.spawn_dropped_item(item_id, count, x + offset, y + 0.25, z)
                    .await;
            }
        } else {
            tracing::info!(?kind, entity_id, health, "mob hit");
        }

        Some(MobDamageOutcome {
            entity_id,
            health,
            killed,
            kind,
        })
    }

    /// One 50 ms mob tick: physics/AI, spawning/despawning, visibility sync
    /// and zombie attacks.
    pub async fn tick_mobs(&self) {
        let players = self.combat_players().await;
        let is_night = self.is_night();
        let mut pending_attacks = Vec::new();

        {
            let mut store = self.mobs.store.write().await;
            let MobStore {
                mobs,
                visible,
                rng,
                spawn_cooldown_ticks,
            } = &mut *store;
            if players.is_empty() {
                mobs.clear();
                visible.clear();
                *spawn_cooldown_ticks = 0;
            } else {
                let mob_ids: Vec<i32> = mobs.keys().copied().collect();
                for id in mob_ids {
                    let despawn = match mobs.get(&id) {
                        Some(mob) => {
                            !players.iter().any(|player| {
                                let dx = player.x - mob.x;
                                let dy = player.y - mob.y;
                                let dz = player.z - mob.z;
                                dx * dx + dy * dy + dz * dz <= MOB_DESPAWN_RANGE * MOB_DESPAWN_RANGE
                            }) || mob.y < f64::from(WORLD_MIN_Y - 16)
                        }
                        None => true,
                    };
                    if despawn {
                        mobs.remove(&id);
                        continue;
                    }
                    if let Some(mob) = mobs.get_mut(&id) {
                        tick_one_mob(&self.world, mob, &players, rng, &mut pending_attacks);
                    }
                }

                if *spawn_cooldown_ticks > 0 {
                    *spawn_cooldown_ticks -= 1;
                } else {
                    spawn_cycle(self, mobs, rng, &players, is_night);
                    let interval_ticks = self
                        .config
                        .mobs
                        .spawn_interval_secs
                        .saturating_mul(20)
                        .max(1)
                        .min(u64::from(u32::MAX)) as u32;
                    *spawn_cooldown_ticks = interval_ticks;
                }
            }
        }

        // Reconcile per-player visibility and send movement updates.
        let mut outgoing: Vec<(Uuid, Vec<u8>)> = Vec::new();
        {
            let mut store = self.mobs.store.write().await;
            let MobStore { mobs, visible, .. } = &mut *store;
            let java_players: Vec<&CombatPlayer> = players
                .iter()
                .filter(|player| player.edition == Edition::Java)
                .collect();
            let active: HashSet<Uuid> = java_players.iter().map(|player| player.uuid).collect();
            visible.retain(|uuid, _| active.contains(uuid));

            for player in &java_players {
                let desired: HashSet<i32> = mobs
                    .values()
                    .filter(|mob| {
                        let dx = mob.x - player.x;
                        let dy = mob.y - player.y;
                        let dz = mob.z - player.z;
                        dx * dx + dy * dy + dz * dz <= MOB_VIEW_RANGE * MOB_VIEW_RANGE
                    })
                    .map(|mob| mob.entity_id)
                    .collect();
                let old = visible.entry(player.uuid).or_default();
                let mut added: Vec<i32> = desired.difference(old).copied().collect();
                added.sort_unstable();
                let mut removed: Vec<i32> = old.difference(&desired).copied().collect();
                removed.sort_unstable();
                for id in added {
                    if let Some(mob) = mobs.get(&id) {
                        outgoing.push((
                            player.uuid,
                            play::encode_add_entity(&AddEntity {
                                entity_id: mob.entity_id,
                                uuid: *mob.uuid.as_bytes(),
                                entity_type: mob.kind.entity_type(),
                                x: mob.x,
                                y: mob.y,
                                z: mob.z,
                                yaw: mob.yaw,
                                pitch: mob.pitch,
                                head_yaw: mob.yaw,
                            }),
                        ));
                    }
                }
                if !removed.is_empty() {
                    outgoing.push((player.uuid, play::encode_remove_entities(&removed)));
                }
                *old = desired;
            }

            for mob in mobs.values_mut() {
                let (last_x, last_y, last_z, last_yaw, last_pitch) = mob.last_sent;
                let moved = (mob.x - last_x).abs() > 1e-4
                    || (mob.y - last_y).abs() > 1e-4
                    || (mob.z - last_z).abs() > 1e-4;
                let yaw_changed = (mob.yaw - last_yaw).abs() > 1e-3;
                let pitch_changed = (mob.pitch - last_pitch).abs() > 1e-3;
                if !moved && !yaw_changed && !pitch_changed {
                    continue;
                }
                let position_packet = play::encode_entity_position_sync(
                    mob.entity_id,
                    mob.x,
                    mob.y,
                    mob.z,
                    mob.yaw,
                    mob.pitch,
                    mob.on_ground,
                );
                let head_packet = if yaw_changed {
                    Some(play::encode_rotate_head(mob.entity_id, mob.yaw))
                } else {
                    None
                };
                for (uuid, ids) in visible.iter() {
                    if ids.contains(&mob.entity_id) {
                        outgoing.push((*uuid, position_packet.clone()));
                        if let Some(head) = &head_packet {
                            outgoing.push((*uuid, head.clone()));
                        }
                    }
                }
                mob.last_sent = (mob.x, mob.y, mob.z, mob.yaw, mob.pitch);
            }
        }

        for (uuid, packet) in outgoing {
            self.send_java_to_player(&uuid, packet).await;
        }

        for attack in pending_attacks {
            if self.mobs.position(attack.mob_entity_id).await.is_none() {
                continue;
            }
            self.send_java_to_all(play::encode_swing_animation(attack.mob_entity_id, 0, 1, 6))
                .await;
            let source = PlayerDamageSource {
                damage_type: DAMAGE_TYPE_MOB_ATTACK,
                source_entity_id: Some(attack.mob_entity_id),
                attacker_x: attack.x,
                attacker_z: attack.z,
                attacker_label: attack.mob_kind.display_name().to_owned(),
            };
            let _ = self
                .damage_player(&attack.target_uuid, attack.damage, source)
                .await;
        }
    }
}

fn spawn_cycle(
    state: &ServerState,
    mobs: &mut HashMap<i32, Mob>,
    rng: &mut MobRng,
    players: &[CombatPlayer],
    is_night: bool,
) {
    let config = &state.config.mobs;
    let animal_count = mobs.values().filter(|mob| !mob.kind.is_zombie()).count() as u32;
    if animal_count < config.max_animals {
        let attempts = (config.max_animals - animal_count).min(3);
        for _ in 0..attempts {
            let Some((x, y, z)) = spawn_point_near_player(&state.world, players, mobs, rng) else {
                continue;
            };
            let kind = MobKind::random_animal(rng);
            let entity_id = state.allocate_entity_id();
            let yaw = rng.range_f64(-180.0, 180.0) as f32;
            let mob = Mob::new(entity_id, kind, x, y, z, yaw, rng);
            mobs.insert(entity_id, mob);
            tracing::debug!(?kind, entity_id, x, y, z, "mob spawned");
        }
    }

    let zombie_count = mobs.values().filter(|mob| mob.kind.is_zombie()).count() as u32;
    if is_night && zombie_count < config.max_zombies {
        let attempts = (config.max_zombies - zombie_count).min(2);
        for _ in 0..attempts {
            let Some((x, y, z)) = spawn_point_near_player(&state.world, players, mobs, rng) else {
                continue;
            };
            let kind = MobKind::Zombie;
            let entity_id = state.allocate_entity_id();
            let yaw = rng.range_f64(-180.0, 180.0) as f32;
            let mob = Mob::new(entity_id, kind, x, y, z, yaw, rng);
            mobs.insert(entity_id, mob);
            tracing::debug!(?kind, entity_id, x, y, z, "mob spawned");
        }
    }
}

fn spawn_point_near_player(
    world: &World,
    players: &[CombatPlayer],
    mobs: &HashMap<i32, Mob>,
    rng: &mut MobRng,
) -> Option<(f64, f64, f64)> {
    if players.is_empty() {
        return None;
    }
    for _ in 0..12 {
        let player = &players[(rng.next_u64() % players.len() as u64) as usize];
        let angle = rng.range_f64(0.0, TAU);
        let distance = rng.range_f64(MOB_SPAWN_DISTANCE_MIN, MOB_SPAWN_DISTANCE_MAX);
        let x = (player.x + angle.cos() * distance).floor() as i32;
        let z = (player.z + angle.sin() * distance).floor() as i32;
        let start_y =
            ((player.y.floor() as i32) + 24).clamp(SEA_LEVEL, WORLD_MIN_Y + WORLD_HEIGHT - 4);
        let mut y = start_y;
        while y >= SEA_LEVEL {
            let ground = world.block_at(x, y, z);
            if !is_spawnable_ground(ground) {
                y -= 1;
                continue;
            }
            if world.block_at(x, y + 1, z).is_air() && world.block_at(x, y + 2, z).is_air() {
                let sx = f64::from(x) + 0.5;
                let sz = f64::from(z) + 0.5;
                let sy = f64::from(y + 1);
                let occupied = mobs.values().any(|mob| {
                    let dx = mob.x - sx;
                    let dz = mob.z - sz;
                    dx * dx + dz * dz < 1.0
                });
                if !occupied {
                    return Some((sx, sy, sz));
                }
            }
            break;
        }
    }
    None
}

fn is_spawnable_ground(block: Block) -> bool {
    matches!(
        block,
        Block::GrassBlock
            | Block::Dirt
            | Block::Sand
            | Block::SnowBlock
            | Block::Stone
            | Block::Gravel
            | Block::Sandstone
    )
}

fn tick_one_mob(
    world: &World,
    mob: &mut Mob,
    players: &[CombatPlayer],
    rng: &mut MobRng,
    pending_attacks: &mut Vec<PendingZombieAttack>,
) {
    mob.attack_cooldown = mob.attack_cooldown.saturating_sub(1);
    let mut move_dir: Option<(f64, f64)> = None;
    let mut handled_target = false;

    if mob.kind.is_zombie() {
        if let Some(target) = nearest_zombie_target(mob, players) {
            handled_target = true;
            let dx = target.x - mob.x;
            let dz = target.z - mob.z;
            let dist_sq = dx * dx + dz * dz;
            let dy = target.y - mob.y;
            if dist_sq > 1e-6 {
                mob.yaw = yaw_from_dir(dx, dz);
            }
            if dist_sq <= ZOMBIE_ATTACK_RANGE * ZOMBIE_ATTACK_RANGE && dy.abs() <= 2.0 {
                if mob.attack_cooldown == 0 {
                    mob.attack_cooldown = ZOMBIE_ATTACK_COOLDOWN_TICKS;
                    pending_attacks.push(PendingZombieAttack {
                        mob_entity_id: mob.entity_id,
                        mob_kind: mob.kind,
                        target_uuid: target.uuid,
                        x: mob.x,
                        z: mob.z,
                        damage: ZOMBIE_ATTACK_DAMAGE,
                    });
                }
            } else if dist_sq > 1e-6 {
                let len = dist_sq.sqrt();
                move_dir = Some((dx / len, dz / len));
            }
        }
    }
    if !handled_target {
        move_dir = wander_direction(mob, rng);
    }

    if let Some((dir_x, dir_z)) = move_dir {
        mob.yaw = yaw_from_dir(dir_x, dir_z);
        let speed = mob.kind.speed();
        let step_x = dir_x * speed * TICK_DT;
        let step_z = dir_z * speed * TICK_DT;
        let mut blocked = false;
        let mut water_blocked = false;
        if step_x != 0.0 {
            let nx = mob.x + step_x;
            if is_water_ahead(world, nx, mob.y, mob.z) {
                water_blocked = true;
            } else if can_occupy(world, nx, mob.y, mob.z, mob.kind) {
                mob.x = nx;
            } else {
                blocked = true;
            }
        }
        if step_z != 0.0 {
            let nz = mob.z + step_z;
            if is_water_ahead(world, mob.x, mob.y, nz) {
                water_blocked = true;
            } else if can_occupy(world, mob.x, mob.y, nz, mob.kind) {
                mob.z = nz;
            } else {
                blocked = true;
            }
        }
        if water_blocked && !blocked {
            mob.wander_target = None;
            mob.wander_timer = 0;
        }
        if blocked && mob.on_ground && mob.velocity_y <= 0.0 {
            mob.velocity_y = JUMP_VELOCITY;
        }
    }

    // Knockback impulse: slide away from the attacker, stopping at solid
    // blocks and shorelines, then decay exponentially.
    if mob.velocity_x != 0.0 {
        let nx = mob.x + mob.velocity_x * TICK_DT;
        if is_water_ahead(world, nx, mob.y, mob.z) || !can_occupy(world, nx, mob.y, mob.z, mob.kind)
        {
            mob.velocity_x = 0.0;
        } else {
            mob.x = nx;
        }
    }
    if mob.velocity_z != 0.0 {
        let nz = mob.z + mob.velocity_z * TICK_DT;
        if is_water_ahead(world, mob.x, mob.y, nz) || !can_occupy(world, mob.x, mob.y, nz, mob.kind)
        {
            mob.velocity_z = 0.0;
        } else {
            mob.z = nz;
        }
    }
    if mob.velocity_x != 0.0 {
        mob.velocity_x *= KNOCKBACK_DAMPING;
        if mob.velocity_x.abs() < KNOCKBACK_MIN_SPEED {
            mob.velocity_x = 0.0;
        }
    }
    if mob.velocity_z != 0.0 {
        mob.velocity_z *= KNOCKBACK_DAMPING;
        if mob.velocity_z.abs() < KNOCKBACK_MIN_SPEED {
            mob.velocity_z = 0.0;
        }
    }

    mob.velocity_y = (mob.velocity_y - GRAVITY * TICK_DT).max(TERMINAL_VELOCITY);
    let next_y = mob.y + mob.velocity_y * TICK_DT;
    let half_width = mob.kind.half_width();
    let height = mob.kind.height();
    if mob.velocity_y <= 0.0 {
        if collides(world, mob.x, next_y, mob.z, half_width, height) {
            let mut land_y = next_y.floor() + 1.0;
            while land_y < mob.y && collides(world, mob.x, land_y, mob.z, half_width, height) {
                land_y += 1.0;
            }
            if !collides(world, mob.x, land_y, mob.z, half_width, height) {
                mob.y = land_y;
            }
            mob.velocity_y = 0.0;
        } else {
            mob.y = next_y;
        }
    } else if collides(world, mob.x, next_y, mob.z, half_width, height) {
        mob.velocity_y = 0.0;
    } else {
        mob.y = next_y;
    }
    mob.on_ground = collides(world, mob.x, mob.y - 0.05, mob.z, half_width, height);
}

fn nearest_zombie_target<'a>(mob: &Mob, players: &'a [CombatPlayer]) -> Option<&'a CombatPlayer> {
    players
        .iter()
        .filter(|player| matches!(player.game_mode, 0 | 2) && player.health > 0.0)
        .filter_map(|player| {
            let dx = player.x - mob.x;
            let dy = player.y - mob.y;
            let dz = player.z - mob.z;
            let dist_sq = dx * dx + dy * dy + dz * dz;
            (dist_sq <= ZOMBIE_DETECTION_RANGE * ZOMBIE_DETECTION_RANGE)
                .then_some((dist_sq, player))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, player)| player)
}

fn wander_direction(mob: &mut Mob, rng: &mut MobRng) -> Option<(f64, f64)> {
    mob.wander_timer = mob.wander_timer.saturating_sub(1);
    if mob.wander_timer == 0 {
        mob.wander_target = None;
    }
    if let Some((target_x, target_z)) = mob.wander_target {
        let dx = target_x - mob.x;
        let dz = target_z - mob.z;
        if dx * dx + dz * dz < 0.36 {
            mob.wander_target = None;
            mob.wander_timer = 0;
        }
    }
    if mob.wander_target.is_none() && mob.wander_timer == 0 {
        if rng.chance(0.35) {
            mob.wander_timer = rng.range_u32(20, 60);
        } else {
            let angle = rng.range_f64(0.0, TAU);
            let radius = rng.range_f64(1.5, 7.0);
            mob.wander_target = Some((
                mob.home_x + angle.cos() * radius,
                mob.home_z + angle.sin() * radius,
            ));
            mob.wander_timer = rng.range_u32(60, 140);
        }
    }
    if let Some((target_x, target_z)) = mob.wander_target {
        let dx = target_x - mob.x;
        let dz = target_z - mob.z;
        let dist_sq = dx * dx + dz * dz;
        if dist_sq > 0.04 {
            let len = dist_sq.sqrt();
            return Some((dx / len, dz / len));
        }
    }
    None
}

fn yaw_from_dir(dx: f64, dz: f64) -> f32 {
    (-dx).atan2(dz).to_degrees() as f32
}

fn is_solid(block: Block) -> bool {
    !matches!(block, Block::Air | Block::Water)
}

fn collides(world: &World, x: f64, y: f64, z: f64, half_width: f64, height: f64) -> bool {
    let min_x = (x - half_width).floor() as i32;
    let max_x = (x + half_width - 1e-6).floor() as i32;
    let min_y = y.floor() as i32;
    let max_y = (y + height - 1e-6).floor() as i32;
    let min_z = (z - half_width).floor() as i32;
    let max_z = (z + half_width - 1e-6).floor() as i32;
    for bx in min_x..=max_x {
        for by in min_y..=max_y {
            for bz in min_z..=max_z {
                if is_solid(world.block_at(bx, by, bz)) {
                    return true;
                }
            }
        }
    }
    false
}

fn can_occupy(world: &World, x: f64, y: f64, z: f64, kind: MobKind) -> bool {
    !collides(world, x, y, z, kind.half_width(), kind.height())
}

fn is_water_ahead(world: &World, x: f64, y: f64, z: f64) -> bool {
    let bx = x.floor() as i32;
    let bz = z.floor() as i32;
    let feet_y = y.floor() as i32;
    for dy in -2..=0 {
        let block = world.block_at(bx, feet_y + dy, bz);
        if block.is_water() {
            return true;
        }
        if is_solid(block) {
            break;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use mc_core::Config;
    use tokio::sync::mpsc;

    use crate::state::{is_night_time, Outbound, PlayerEntry, PlayerView};

    async fn test_state(max_animals: u32, max_zombies: u32) -> Arc<ServerState> {
        test_state_at_time(max_animals, max_zombies, 18_000).await
    }

    async fn test_state_at_time(max_animals: u32, max_zombies: u32, time: u32) -> Arc<ServerState> {
        let mut config = Config::default();
        config.world.seed = 42;
        config.world.time = time;
        config.mobs.max_animals = max_animals;
        config.mobs.max_zombies = max_zombies;
        Arc::new(ServerState::new(config).expect("valid test config"))
    }

    async fn add_player(
        state: &Arc<ServerState>,
        name: &str,
        game_mode: u8,
    ) -> (Uuid, i32, mpsc::UnboundedReceiver<Outbound>) {
        let uuid = Uuid::new_v4();
        let entity_id = state.allocate_entity_id();
        let spawn = state.spawn;
        let (tx, rx) = mpsc::unbounded_channel();
        state
            .register_player(PlayerEntry {
                view: PlayerView {
                    uuid,
                    name: name.to_owned(),
                    entity_id,
                    game_mode,
                    edition: Edition::Java,
                    x: spawn.x,
                    y: spawn.y,
                    z: spawn.z,
                    yaw: spawn.yaw,
                    pitch: spawn.pitch,
                    on_ground: false,
                    held_item: None,
                },
                outbound: tx,
                health: 20.0,
            })
            .await;
        (uuid, entity_id, rx)
    }

    fn drain_packet_ids(rx: &mut mpsc::UnboundedReceiver<Outbound>) -> Vec<u8> {
        let mut ids = Vec::new();
        while let Ok(Outbound::Java(packet)) = rx.try_recv() {
            if let Some(&id) = packet.first() {
                ids.push(id);
            }
        }
        ids
    }

    #[test]
    fn mob_kinds_use_generated_protocol_ids_and_drops() {
        assert_eq!(MobKind::Cow.entity_type(), ENTITY_TYPE_COW);
        assert_eq!(MobKind::Pig.entity_type(), ENTITY_TYPE_PIG);
        assert_eq!(MobKind::Sheep.entity_type(), ENTITY_TYPE_SHEEP);
        assert_eq!(MobKind::Chicken.entity_type(), ENTITY_TYPE_CHICKEN);
        assert_eq!(MobKind::Zombie.entity_type(), ENTITY_TYPE_ZOMBIE);

        let mut rng = MobRng::new(7);
        let cow_drops = MobKind::Cow.roll_drops(&mut rng);
        assert!(cow_drops.iter().any(|&(id, _)| id == ITEM_BEEF));
        assert!(cow_drops.iter().any(|&(id, _)| id == ITEM_LEATHER));
        let pig_drops = MobKind::Pig.roll_drops(&mut rng);
        assert!(pig_drops.iter().any(|&(id, _)| id == ITEM_PORKCHOP));
        let sheep_drops = MobKind::Sheep.roll_drops(&mut rng);
        assert!(sheep_drops.iter().any(|&(id, _)| id == ITEM_WHITE_WOOL));
        let chicken_drops = MobKind::Chicken.roll_drops(&mut rng);
        assert!(chicken_drops.iter().any(|&(id, _)| id == ITEM_FEATHER));
        assert!(chicken_drops.iter().any(|&(id, _)| id == ITEM_CHICKEN));
        let zombie_drops = MobKind::Zombie.roll_drops(&mut rng);
        assert!(zombie_drops.iter().any(|&(id, _)| id == ITEM_ROTTEN_FLESH));
    }

    #[test]
    fn spawn_point_is_found_on_solid_ground_near_spawn() {
        let world = World::new(42);
        let spawn = world.spawn();
        let player = CombatPlayer {
            uuid: Uuid::new_v4(),
            name: "Tester".to_owned(),
            entity_id: 1,
            edition: Edition::Java,
            game_mode: 0,
            x: spawn.x,
            y: spawn.y,
            z: spawn.z,
            yaw: 0.0,
            health: 20.0,
        };
        let mobs = HashMap::new();
        let mut rng = MobRng::new(42);
        let position = spawn_point_near_player(&world, &[player], &mobs, &mut rng);
        assert!(position.is_some(), "expected a spawn position near spawn");
        let (x, y, z) = position.unwrap();
        let bx = x.floor() as i32;
        let by = y.floor() as i32;
        let bz = z.floor() as i32;
        assert!(is_spawnable_ground(world.block_at(bx, by - 1, bz)));
        assert!(world.block_at(bx, by, bz).is_air());
        assert!(world.block_at(bx, by + 1, bz).is_air());
    }

    #[test]
    fn zombie_targets_only_survival_and_adventure_players() {
        let mut rng = MobRng::new(1);
        let zombie = Mob::new(5, MobKind::Zombie, 0.0, 64.0, 0.0, 0.0, &mut rng);
        let make_player = |name: &str, game_mode: u8, x: f64| CombatPlayer {
            uuid: Uuid::new_v4(),
            name: name.to_owned(),
            entity_id: 10 + i32::from(game_mode),
            edition: Edition::Java,
            game_mode,
            x,
            y: 64.0,
            z: 0.0,
            yaw: 0.0,
            health: 20.0,
        };
        let players = vec![
            make_player("creative", 1, 1.0),
            make_player("spectator", 3, 1.0),
            make_player("adventure", 2, 6.0),
            make_player("survival", 0, 8.0),
        ];
        let target = nearest_zombie_target(&zombie, &players).unwrap();
        assert_eq!(target.name, "adventure");
    }

    #[test]
    fn mob_falls_and_stands_on_ground() {
        let world = World::new(42);
        let spawn = world.spawn();
        let mut rng = MobRng::new(9);
        let mut mob = Mob::new(
            1,
            MobKind::Cow,
            spawn.x,
            spawn.y + 3.0,
            spawn.z,
            0.0,
            &mut rng,
        );
        mob.wander_timer = u32::MAX;
        let players = Vec::new();
        let mut attacks = Vec::new();
        for _ in 0..80 {
            tick_one_mob(&world, &mut mob, &players, &mut rng, &mut attacks);
        }
        assert!((mob.y - spawn.y).abs() < 0.01, "mob y = {}", mob.y);
        assert!(mob.on_ground);
    }

    #[tokio::test]
    async fn zombie_attacks_survival_player_on_cooldown() {
        let state = test_state(0, 0).await;
        let (uuid, _player_eid, _rx) = add_player(&state, "Victim", 0).await;
        let spawn = state.spawn;
        let mut rng = MobRng::new(11);
        let zombie_id = state.allocate_entity_id();
        let zombie = Mob::new(
            zombie_id,
            MobKind::Zombie,
            spawn.x + 1.0,
            spawn.y,
            spawn.z,
            0.0,
            &mut rng,
        );
        state
            .mobs
            .store
            .write()
            .await
            .mobs
            .insert(zombie_id, zombie);

        state.tick_mobs().await;
        assert_eq!(state.get_player_health(&uuid).await, Some(17.0));
        // Visibility reconciliation must have registered the nearby zombie.
        assert!(state
            .mobs
            .store
            .read()
            .await
            .visible
            .get(&uuid)
            .is_some_and(|ids| ids.contains(&zombie_id)));

        // The 20-tick (1 second) attack cooldown blocks immediate re-hits.
        for _ in 0..19 {
            state.tick_mobs().await;
        }
        assert_eq!(state.get_player_health(&uuid).await, Some(17.0));
        state.tick_mobs().await;
        assert_eq!(state.get_player_health(&uuid).await, Some(14.0));
    }

    #[tokio::test]
    async fn creative_player_is_immune_to_zombies() {
        let state = test_state(0, 0).await;
        let (uuid, _player_eid, _rx) = add_player(&state, "Builder", 1).await;
        let spawn = state.spawn;
        let mut rng = MobRng::new(12);
        let zombie_id = state.allocate_entity_id();
        let zombie = Mob::new(
            zombie_id,
            MobKind::Zombie,
            spawn.x + 1.0,
            spawn.y,
            spawn.z,
            0.0,
            &mut rng,
        );
        state
            .mobs
            .store
            .write()
            .await
            .mobs
            .insert(zombie_id, zombie);
        for _ in 0..5 {
            state.tick_mobs().await;
        }
        assert_eq!(state.get_player_health(&uuid).await, Some(20.0));
    }

    #[tokio::test]
    async fn mob_damage_death_drops_items_and_removes_visibility() {
        let state = test_state(0, 0).await;
        let (_uuid, player_eid, mut rx) = add_player(&state, "Hunter", 0).await;
        let spawn = state.spawn;
        let mut rng = MobRng::new(13);
        let cow_id = state.allocate_entity_id();
        let cow = Mob::new(
            cow_id,
            MobKind::Cow,
            spawn.x + 1.0,
            spawn.y,
            spawn.z,
            0.0,
            &mut rng,
        );
        state.mobs.store.write().await.mobs.insert(cow_id, cow);

        state.tick_mobs().await;
        let _ = drain_packet_ids(&mut rx);
        assert!(state
            .mobs
            .store
            .read()
            .await
            .visible
            .values()
            .any(|ids| ids.contains(&cow_id)));

        let first = state
            .damage_mob(cow_id, 5.0, player_eid, spawn.x, spawn.z)
            .await
            .expect("cow hit");
        assert!(!first.killed);
        assert_eq!(first.health, 5.0);
        assert!(state.dropped_items().await.is_empty());
        assert!(state.mobs.position(cow_id).await.is_some());

        let second = state
            .damage_mob(cow_id, 5.0, player_eid, spawn.x, spawn.z)
            .await
            .expect("cow killed");
        assert!(second.killed);
        assert_eq!(second.health, 0.0);
        assert!(state.mobs.position(cow_id).await.is_none());
        let drops = state.dropped_items().await;
        assert!(drops.iter().any(|item| item.item_id == ITEM_BEEF));
        assert!(drops.iter().any(|item| item.item_id == ITEM_LEATHER));

        // The next tick reconciles visibility and removes the dead cow.
        state.tick_mobs().await;
        assert!(state
            .mobs
            .store
            .read()
            .await
            .visible
            .values()
            .all(|ids| !ids.contains(&cow_id)));
        assert!(drain_packet_ids(&mut rx).contains(&0x4E));
        assert!(state
            .damage_mob(cow_id, 1.0, player_eid, spawn.x, spawn.z)
            .await
            .is_none());
    }

    #[tokio::test]
    async fn zombies_spawn_only_at_night() {
        assert!(!is_night_time(0));
        assert!(!is_night_time(12_999));
        assert!(is_night_time(13_000));
        assert!(is_night_time(18_000));
        assert!(is_night_time(22_999));
        assert!(!is_night_time(23_000));
        assert!(!is_night_time(24_000 + 1_000));

        let state = test_state_at_time(0, 1, 1_000).await;
        let (_uuid, _player_eid, _rx) = add_player(&state, "Farmer", 0).await;
        state.tick_mobs().await;
        assert!(
            state.mobs.snapshot().await.is_empty(),
            "no zombies should spawn during the day"
        );

        state.set_world_time(18_000);
        state.mobs.store.write().await.spawn_cooldown_ticks = 0;
        state.tick_mobs().await;
        let mobs = state.mobs.snapshot().await;
        assert_eq!(mobs.len(), 1);
        assert!(mobs[0].kind.is_zombie());
    }

    #[tokio::test]
    async fn world_time_advances_and_syncs_clients() {
        let state = test_state_at_time(0, 0, 1_000).await;
        let (_uuid, _player_eid, mut rx) = add_player(&state, "Watcher", 0).await;
        assert_eq!(state.day_time(), 1_000);
        for _ in 0..19 {
            state.tick_world_time().await;
        }
        assert!(drain_packet_ids(&mut rx).is_empty());
        state.tick_world_time().await;
        assert_eq!(state.day_time(), 1_020);
        assert!(drain_packet_ids(&mut rx).contains(&0x73));
    }

    #[tokio::test]
    async fn mob_knockback_pushes_away_from_attacker() {
        let state = test_state(0, 0).await;
        let (_uuid, player_eid, _rx) = add_player(&state, "Hunter", 0).await;
        let spawn = state.spawn;
        let mut rng = MobRng::new(21);
        let cow_id = state.allocate_entity_id();
        let x = spawn.x;
        let y = spawn.y + 5.0;
        let z = spawn.z;
        let mut cow = Mob::new(cow_id, MobKind::Cow, x, y, z, 0.0, &mut rng);
        cow.wander_timer = u32::MAX;
        state.mobs.store.write().await.mobs.insert(cow_id, cow);

        let hit = state
            .damage_mob(cow_id, 2.0, player_eid, x - 1.0, z)
            .await
            .expect("cow hit");
        assert!(!hit.killed);
        {
            let store = state.mobs.store.read().await;
            let cow = store.mobs.get(&cow_id).expect("cow still alive");
            assert!(cow.velocity_x > 0.0);
            assert!(cow.velocity_z.abs() < 1e-6);
        }

        for _ in 0..4 {
            state.tick_mobs().await;
        }
        let (after_x, _after_y, _after_z) = state.mobs.position(cow_id).await.expect("cow alive");
        assert!(
            after_x > x + 0.5,
            "cow should be knocked back from {x} to {after_x}"
        );
    }

    #[tokio::test]
    async fn spawn_respects_caps_and_despawns_without_players() {
        let state = test_state(2, 1).await;
        let (uuid, _player_eid, _rx) = add_player(&state, "Farmer", 0).await;
        state.tick_mobs().await;
        let mobs = state.mobs.snapshot().await;
        let animals = mobs.iter().filter(|mob| !mob.kind.is_zombie()).count();
        let zombies = mobs.iter().filter(|mob| mob.kind.is_zombie()).count();
        assert_eq!(animals, 2);
        assert_eq!(zombies, 1);

        // Further cycles must not exceed the configured caps.
        for _ in 0..30 {
            state.tick_mobs().await;
        }
        assert_eq!(state.mobs.snapshot().await.len(), 3);

        state.unregister_player(&uuid).await;
        state.tick_mobs().await;
        assert!(state.mobs.snapshot().await.is_empty());
    }
}

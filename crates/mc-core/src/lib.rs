//! Shared configuration and protocol constants for the server core.

use std::collections::hash_map::RandomState;
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;

mod uuid_util;
pub use uuid_util::offline_uuid;

/// Java Edition protocol version implemented by the wire adapters.
pub const JAVA_PROTOCOL: i32 = 777;
/// Human-readable Java Edition version advertised in status responses.
pub const JAVA_VERSION: &str = "26.3";

/// Bedrock Edition protocol version implemented by the wire adapters.
pub const BEDROCK_PROTOCOL: i32 = 2259;
/// Human-readable Bedrock Edition version advertised in pongs.
pub const BEDROCK_VERSION: &str = "1.26.70";

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("failed to read configuration {path}: {source}")]
    Read {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to write default configuration {path}: {source}")]
    Write {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid configuration TOML: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("failed to serialize configuration: {0}")]
    Serialize(#[from] toml::ser::Error),
    #[error("invalid configuration: {0}")]
    Invalid(String),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub server: JavaConfig,
    pub bedrock: BedrockConfig,
    pub world: WorldConfig,
    pub mobs: MobsConfig,
    pub logging: LoggingConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct JavaConfig {
    /// Address to bind the Java TCP listener to.
    pub bind: IpAddr,
    pub port: u16,
    pub motd: String,
    pub max_players: u32,
    /// Must remain `false`: this core intentionally supports offline mode only.
    pub online_mode: bool,
}

impl Default for JavaConfig {
    fn default() -> Self {
        Self {
            bind: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            port: 25565,
            motd: "Rust core 26.3".to_owned(),
            max_players: 20,
            online_mode: false,
        }
    }
}

impl JavaConfig {
    pub fn socket_addr(&self) -> SocketAddr {
        SocketAddr::new(self.bind, self.port)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct BedrockConfig {
    pub enabled: bool,
    /// Address to bind the Bedrock UDP/RakNet listener to.
    pub bind: IpAddr,
    pub port: u16,
    pub motd: String,
    pub max_players: u32,
}

impl Default for BedrockConfig {
    fn default() -> Self {
        Self {
            // Disabled by default: Geyser Standalone owns UDP 19132 in the
            // default setup and bridges Bedrock players to the Java listener.
            enabled: false,
            bind: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            port: 19132,
            motd: "Rust core 1.26.70".to_owned(),
            max_players: 20,
        }
    }
}

impl BedrockConfig {
    pub fn socket_addr(&self) -> SocketAddr {
        SocketAddr::new(self.bind, self.port)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct WorldConfig {
    pub name: String,
    pub gamemode: String,
    pub view_distance: u8,
    /// World generation seed. `0` (or omitted) makes `Config::load_or_create`
    /// generate a random seed at startup and persist it into the config file.
    pub seed: i64,
    /// Initial time of day in ticks (0 = sunrise, 13000..23000 = night).
    pub time: u32,
}

impl Default for WorldConfig {
    fn default() -> Self {
        Self {
            name: "world".to_owned(),
            gamemode: "survival".to_owned(),
            view_distance: 8,
            seed: 0,
            time: 1000,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct MobsConfig {
    pub enabled: bool,
    pub max_animals: u32,
    pub max_zombies: u32,
    pub spawn_interval_secs: u64,
}

impl Default for MobsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_animals: 24,
            max_zombies: 12,
            spawn_interval_secs: 5,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct LoggingConfig {
    pub level: String,
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            level: "info".to_owned(),
        }
    }
}

/// Generate a fresh, non-zero positive world seed using OS-backed hasher
/// entropy (`RandomState` is seeded by the operating system).
pub fn random_seed() -> i64 {
    let mut mixed = 0u64;
    for round in 0u64..4 {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u64(round);
        mixed = mixed.rotate_left(17) ^ hasher.finish();
    }
    let seed = mixed & (i64::MAX as u64);
    if seed == 0 {
        1
    } else {
        seed as i64
    }
}

impl Config {
    /// Load a TOML configuration, creating a documented default file if absent.
    ///
    /// A zero or omitted `world.seed` means "generate a random seed on startup":
    /// a fresh random seed is written into the configuration file so restarts
    /// keep the same world. Explicit non-zero seeds are left untouched.
    pub fn load_or_create(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let path = path.as_ref();
        if !path.exists() {
            let mut config = Self::default();
            config.world.seed = random_seed();
            config.validate()?;
            config.save(path)?;
            return Ok(config);
        }

        let raw = fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.display().to_string(),
            source,
        })?;
        let mut config: Self = toml::from_str(&raw)?;
        config.validate()?;
        if config.world.seed == 0 {
            config.world.seed = random_seed();
            config.save(path)?;
        }
        Ok(config)
    }

    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), ConfigError> {
        let path = path.as_ref();
        let rendered = toml::to_string_pretty(self)?;
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|source| ConfigError::Write {
                    path: path.display().to_string(),
                    source,
                })?;
            }
        }
        fs::write(path, rendered).map_err(|source| ConfigError::Write {
            path: path.display().to_string(),
            source,
        })
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.server.online_mode {
            return Err(ConfigError::Invalid(
                "server.online_mode=true is not supported; this core is offline-mode only"
                    .to_owned(),
            ));
        }
        if self.server.max_players == 0 {
            return Err(ConfigError::Invalid(
                "server.max_players must be at least 1".to_owned(),
            ));
        }
        if self.server.motd.chars().count() > 512 {
            return Err(ConfigError::Invalid(
                "server.motd must be at most 512 characters".to_owned(),
            ));
        }
        if self.bedrock.max_players == 0 {
            return Err(ConfigError::Invalid(
                "bedrock.max_players must be at least 1".to_owned(),
            ));
        }
        if self.bedrock.motd.chars().count() > 512 {
            return Err(ConfigError::Invalid(
                "bedrock.motd must be at most 512 characters".to_owned(),
            ));
        }
        if self.world.name.is_empty()
            || !self
                .world
                .name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        {
            return Err(ConfigError::Invalid(
                "world.name must use ASCII letters, digits, '_', '-' or '.'".to_owned(),
            ));
        }
        if !matches!(
            self.world.gamemode.as_str(),
            "survival" | "creative" | "adventure" | "spectator"
        ) {
            return Err(ConfigError::Invalid(
                "world.gamemode must be survival, creative, adventure or spectator".to_owned(),
            ));
        }
        if !(2..=32).contains(&self.world.view_distance) {
            return Err(ConfigError::Invalid(
                "world.view_distance must be between 2 and 32".to_owned(),
            ));
        }
        if self.world.time >= 24_000 {
            return Err(ConfigError::Invalid(
                "world.time must be between 0 and 23999".to_owned(),
            ));
        }
        if self.mobs.max_animals > 512 {
            return Err(ConfigError::Invalid(
                "mobs.max_animals must be at most 512".to_owned(),
            ));
        }
        if self.mobs.max_zombies > 512 {
            return Err(ConfigError::Invalid(
                "mobs.max_zombies must be at most 512".to_owned(),
            ));
        }
        if !(1..=3600).contains(&self.mobs.spawn_interval_secs) {
            return Err(ConfigError::Invalid(
                "mobs.spawn_interval_secs must be between 1 and 3600".to_owned(),
            ));
        }
        if self.logging.level.trim().is_empty() {
            return Err(ConfigError::Invalid(
                "logging.level must not be empty".to_owned(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_is_valid() {
        let cfg = Config::default();
        // Geyser Standalone owns UDP 19132 by default; the built-in native
        // Bedrock listener must stay off unless explicitly enabled.
        assert!(!cfg.bedrock.enabled);
        cfg.validate().unwrap();
    }

    #[test]
    fn partial_toml_uses_defaults_and_roundtrips() {
        let cfg: Config = toml::from_str("[server]\nport = 25566\nmotd = \"Hello\"\n").unwrap();
        assert_eq!(cfg.server.port, 25566);
        assert_eq!(cfg.server.motd, "Hello");
        assert_eq!(cfg.bedrock.port, 19132);
        assert_eq!(cfg.world.name, "world");
        assert_eq!(cfg.world.time, 1000);
        assert!(cfg.mobs.enabled);
        assert_eq!(cfg.mobs.max_animals, 24);
        assert_eq!(cfg.mobs.max_zombies, 12);
        assert_eq!(cfg.mobs.spawn_interval_secs, 5);
        cfg.validate().unwrap();
        let text = toml::to_string_pretty(&cfg).unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(cfg, back);
    }

    #[test]
    fn online_mode_is_rejected() {
        let mut cfg = Config::default();
        cfg.server.online_mode = true;
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn mob_config_defaults_and_validation() {
        let cfg: Config =
            toml::from_str("[world]\ntime = 18000\n[mobs]\nmax_zombies = 3\n").unwrap();
        assert_eq!(cfg.world.time, 18000);
        assert!(cfg.mobs.enabled);
        assert_eq!(cfg.mobs.max_animals, 24);
        assert_eq!(cfg.mobs.max_zombies, 3);
        assert_eq!(cfg.mobs.spawn_interval_secs, 5);
        cfg.validate().unwrap();

        let mut invalid_time = Config::default();
        invalid_time.world.time = 24_000;
        assert!(invalid_time.validate().is_err());

        let mut invalid = Config::default();
        invalid.mobs.spawn_interval_secs = 0;
        assert!(invalid.validate().is_err());
        invalid.mobs.spawn_interval_secs = 5;
        invalid.mobs.max_animals = 513;
        assert!(invalid.validate().is_err());
    }

    #[test]
    fn unknown_keys_are_rejected() {
        let res: Result<Config, _> = toml::from_str("[server]\nprot = 123\n");
        assert!(res.is_err());
    }

    fn temp_config_path(label: &str) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "mc-core-{label}-{}-{unique}.toml",
            std::process::id()
        ))
    }

    #[test]
    fn missing_config_gets_a_persisted_random_seed() {
        let path = temp_config_path("missing");
        let _ = fs::remove_file(&path);
        let cfg = Config::load_or_create(&path).unwrap();
        assert_ne!(cfg.world.seed, 0);
        assert!(cfg.world.seed > 0);
        let reloaded = Config::load_or_create(&path).unwrap();
        assert_eq!(reloaded.world.seed, cfg.world.seed);
        assert!(reloaded.world.seed > 0);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn zero_seed_is_replaced_and_nonzero_seed_is_kept() {
        let path = temp_config_path("seed");
        fs::write(&path, "[world]\nseed = 0\n").unwrap();
        let cfg = Config::load_or_create(&path).unwrap();
        assert_ne!(cfg.world.seed, 0);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(&format!("seed = {}", cfg.world.seed)));

        fs::write(&path, "[world]\nseed = 42\n").unwrap();
        let kept = Config::load_or_create(&path).unwrap();
        assert_eq!(kept.world.seed, 42);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn random_seeds_are_nonzero_and_varied() {
        let a = random_seed();
        let b = random_seed();
        assert!(a > 0 && b > 0);
        assert_ne!(a, b);
    }
}

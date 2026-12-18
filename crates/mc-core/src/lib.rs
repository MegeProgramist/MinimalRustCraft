//! Shared configuration and protocol constants for the server core.

use std::fs;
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
    /// World generation seed.
    pub seed: i64,
}

impl Default for WorldConfig {
    fn default() -> Self {
        Self {
            name: "world".to_owned(),
            gamemode: "survival".to_owned(),
            view_distance: 8,
            seed: 0,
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

impl Config {
    /// Load a TOML configuration, creating a documented default file if absent.
    pub fn load_or_create(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let path = path.as_ref();
        if !path.exists() {
            let config = Self::default();
            config.save(path)?;
            return Ok(config);
        }

        let raw = fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.display().to_string(),
            source,
        })?;
        let config: Self = toml::from_str(&raw)?;
        config.validate()?;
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
    fn unknown_keys_are_rejected() {
        let res: Result<Config, _> = toml::from_str("[server]\nprot = 123\n");
        assert!(res.is_err());
    }
}

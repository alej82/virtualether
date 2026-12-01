use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use ether_proto::MAX_NAME;
use serde::Deserialize;

fn default_bind() -> String {
    "0.0.0.0:4599".to_string()
}

fn default_keepalive_ms() -> u64 {
    1_000
}

fn default_timeout_ms() -> u64 {
    5_000
}

fn default_tx_threshold_dbfs() -> f32 {
    -50.0
}

fn default_tx_release_ms() -> u64 {
    300
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
pub struct ServerConfig {
    #[serde(default = "default_bind")]
    pub bind: String,
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub channels: BTreeMap<String, ChannelConfig>,
    #[serde(default = "default_keepalive_ms")]
    pub keepalive_ms: u64,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
    #[serde(default = "default_tx_threshold_dbfs")]
    pub tx_threshold_dbfs: f32,
    #[serde(default = "default_tx_release_ms")]
    pub tx_release_ms: u64,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind: default_bind(),
            token: String::new(),
            channels: BTreeMap::new(),
            keepalive_ms: default_keepalive_ms(),
            timeout_ms: default_timeout_ms(),
            tx_threshold_dbfs: default_tx_threshold_dbfs(),
            tx_release_ms: default_tx_release_ms(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ChannelConfig {
    #[serde(default)]
    pub noise_dbfs: Option<f32>,
    #[serde(default = "default_true")]
    pub decorrelation: bool,
    #[serde(default)]
    pub record: Option<PathBuf>,
    #[serde(default)]
    pub tx_threshold_dbfs: Option<f32>,
    #[serde(default)]
    pub tx_release_ms: Option<u64>,
    #[serde(default)]
    pub stations: BTreeMap<String, StationConfig>,
}

impl Default for ChannelConfig {
    fn default() -> Self {
        Self {
            noise_dbfs: None,
            decorrelation: true,
            record: None,
            tx_threshold_dbfs: None,
            tx_release_ms: None,
            stations: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct StationConfig {
    #[serde(default)]
    pub gain_db: f32,
}

impl ServerConfig {
    pub fn load(path: &Path) -> Result<Self> {
        let raw = std::fs::read_to_string(path)
            .with_context(|| format!("no se pudo leer {}", path.display()))?;
        let config: Self =
            toml::from_str(&raw).with_context(|| format!("TOML inválido en {}", path.display()))?;
        config.validate()
    }

    pub fn validate(mut self) -> Result<Self> {
        if self.token.is_empty() {
            bail!("el token es obligatorio");
        }
        if self.token.len() > ether_proto::MAX_TOKEN {
            bail!("el token supera {} bytes", ether_proto::MAX_TOKEN);
        }
        if self.timeout_ms < self.keepalive_ms {
            bail!(
                "timeout_ms ({}) no puede ser menor que keepalive_ms ({})",
                self.timeout_ms,
                self.keepalive_ms
            );
        }
        self.bind
            .parse::<SocketAddr>()
            .with_context(|| format!("bind no es una dirección válida: {}", self.bind))?;
        if !self.tx_threshold_dbfs.is_finite() || self.tx_threshold_dbfs > 0.0 {
            bail!("tx_threshold_dbfs debe ser un valor finito <= 0");
        }
        if self.channels.is_empty() {
            self.channels
                .insert("default".to_string(), ChannelConfig::default());
        }
        for (name, channel) in &self.channels {
            if name.is_empty() || name.len() > MAX_NAME {
                bail!("nombre de canal inválido: {name:?}");
            }
            if let Some(noise) = channel.noise_dbfs {
                if !noise.is_finite() || noise > 0.0 {
                    bail!("noise_dbfs de {name} debe ser finito y <= 0");
                }
            }
            if let Some(release) = channel.tx_release_ms {
                if release == 0 {
                    bail!("tx_release_ms de {name} debe ser mayor que cero");
                }
            }
            for (station, station_config) in &channel.stations {
                if station.is_empty() || station.len() > MAX_NAME {
                    bail!("nombre de estación inválido en {name}: {station:?}");
                }
                if !station_config.gain_db.is_finite() {
                    bail!("gain_db de {station} en {name} debe ser finito");
                }
            }
        }
        Ok(self)
    }

    pub fn channel(&self, name: &str) -> Option<&ChannelConfig> {
        self.channels.get(name)
    }
}

impl ChannelConfig {
    pub fn gain_for(&self, station: &str) -> f32 {
        self.stations.get(station).map(|s| s.gain_db).unwrap_or(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> ServerConfig {
        ServerConfig {
            token: "t".into(),
            bind: "127.0.0.1:0".into(),
            ..Default::default()
        }
    }

    #[test]
    fn validates_minimal_config_and_creates_default_channel() {
        let config = base().validate().unwrap();
        assert!(config.channels.contains_key("default"));
    }

    #[test]
    fn rejects_missing_token() {
        let mut config = base();
        config.token.clear();
        assert!(config.validate().is_err());
    }

    #[test]
    fn rejects_bad_bind() {
        let mut config = base();
        config.bind = "no-es-una-direccion".into();
        assert!(config.validate().is_err());
    }

    #[test]
    fn rejects_positive_noise() {
        let mut config = base();
        config.channels.insert(
            "20m".into(),
            ChannelConfig {
                noise_dbfs: Some(3.0),
                ..Default::default()
            },
        );
        assert!(config.validate().is_err());
    }

    #[test]
    fn rejects_non_finite_gain() {
        let mut config = base();
        let mut channel = ChannelConfig::default();
        channel
            .stations
            .insert("a".into(), StationConfig { gain_db: f32::NAN });
        config.channels.insert("20m".into(), channel);
        assert!(config.validate().is_err());
    }

    #[test]
    fn parses_toml() {
        let raw = r#"
token = "secreto"
bind = "127.0.0.1:4599"

[channels."20m"]
noise_dbfs = -85.0
decorrelation = true

[channels."20m".stations.estacion1]
gain_db = -6.0
"#;
        let config: ServerConfig = toml::from_str(raw).unwrap();
        let config = config.validate().unwrap();
        assert_eq!(config.channels["20m"].gain_for("estacion1"), -6.0);
        assert_eq!(config.channels["20m"].gain_for("desconocida"), 0.0);
    }
}

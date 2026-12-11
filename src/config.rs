use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

use crate::launch;

fn default_java() -> String {
    "java".to_string()
}

fn default_memory() -> u32 {
    2048
}

fn default_theme() -> String {
    "Dark".to_string()
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_java")]
    pub java_path: String,
    #[serde(default = "default_memory")]
    pub memory_mb: u32,
    #[serde(default)]
    pub close_after_launch: bool,
    #[serde(default = "default_theme")]
    pub theme: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            java_path: default_java(),
            memory_mb: default_memory(),
            close_after_launch: false,
            theme: default_theme(),
        }
    }
}

fn path() -> Result<PathBuf> {
    Ok(launch::data_dir()?.join("config.json"))
}

impl Config {
    pub fn load() -> Self {
        let mut config: Config = path()
            .ok()
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        config.memory_mb = config.memory_mb.clamp(512, 8192);
        if config.java_path.trim().is_empty() {
            config.java_path = default_java();
        }
        config
    }

    pub fn save(&self) -> Result<()> {
        let path = path()?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).context("failed to create config dir")?;
        }
        let text = serde_json::to_string_pretty(self).context("failed to encode config")?;
        fs::write(&path, text).context("failed to write config")
    }
}

//! Optional TOML configuration for the daemon and CLI.
//!
//! Precedence: command-line flag > `DEMONSEND_*` environment variable (clap
//! `env`) > this file > built-in default. The file lives at
//! the platform config directory (`~/.config/demonsend/config.toml` on Linux,
//! `~/Library/Application Support/demonsend/config.toml` on macOS) unless
//! `--config` is given.

use std::{
    io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

/// Values accepted in `config.toml`. Every field is optional.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileConfig {
    /// Device name shown to peers.
    pub alias: Option<String>,
    /// TCP port; `0` asks the OS for an ephemeral port.
    pub port: Option<u16>,
    /// Directory for received files.
    pub dir: Option<PathBuf>,
    /// Receive PIN.
    pub pin: Option<String>,
    /// Accept incoming transfers without waiting for `accept`.
    pub auto_accept: Option<bool>,
    /// Enable multicast and HTTP peer discovery (default `true`).
    pub discovery: Option<bool>,
    /// Override the control socket path.
    pub socket: Option<PathBuf>,
}

/// Configuration loading failures.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The file exists but cannot be read.
    #[error("cannot read {path}: {source}")]
    Io {
        /// Path that failed.
        path: PathBuf,
        /// Underlying error.
        source: io::Error,
    },
    /// The file is not valid TOML for this schema.
    #[error("invalid config {path}: {source}")]
    Parse {
        /// Path that failed.
        path: PathBuf,
        /// Underlying error.
        source: toml::de::Error,
    },
    /// `--config` named a file that does not exist.
    #[error("config file not found: {0}")]
    NotFound(PathBuf),
}

/// Default configuration path.
pub fn default_path() -> PathBuf {
    directories::BaseDirs::new()
        .map(|dirs| dirs.config_dir().join("demonsend").join("config.toml"))
        .unwrap_or_else(|| PathBuf::from("demonsend.toml"))
}

/// Load a configuration file.
///
/// An explicit path must exist; the default path may be absent.
pub fn load(explicit: Option<&Path>) -> Result<(PathBuf, FileConfig), Error> {
    let path = explicit.map_or_else(default_path, Path::to_path_buf);
    if !path.exists() {
        if explicit.is_some() {
            return Err(Error::NotFound(path));
        }
        return Ok((path, FileConfig::default()));
    }
    let text = std::fs::read_to_string(&path).map_err(|source| Error::Io {
        path: path.clone(),
        source,
    })?;
    let config = toml::from_str(&text).map_err(|source| Error::Parse {
        path: path.clone(),
        source,
    })?;
    Ok((path, config))
}

/// Write a commented template when the file does not exist.
pub fn init(path: &Path, force: bool) -> io::Result<bool> {
    if path.exists() && !force {
        return Ok(false);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, template())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(true)
}

/// Create a commented configuration template.
pub fn template() -> &'static str {
    TEMPLATE
}

const TEMPLATE: &str = r##"# demonsend configuration
# Command-line flags override these values.

# alias = "workstation"
# port = 53317
# dir = "~/Downloads"
# pin = "123456"
# auto_accept = false
# discovery = true
# socket = "/run/user/1000/demonsend/demonsend.sock"
"##;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_fields() {
        let config: FileConfig = toml::from_str(
            r##"
alias = "laptop"
port = 53317
dir = "~/Downloads"
pin = "123456"
auto_accept = true
discovery = false
socket = "/tmp/d.sock"
"##,
        )
        .unwrap();
        assert_eq!(config.alias.as_deref(), Some("laptop"));
        assert_eq!(config.port, Some(53317));
        assert_eq!(config.auto_accept, Some(true));
        assert_eq!(config.discovery, Some(false));
    }

    #[test]
    fn rejects_unknown_keys() {
        assert!(toml::from_str::<FileConfig>("nope = 1").is_err());
    }

    #[test]
    fn empty_file_is_the_default() {
        let config: FileConfig = toml::from_str("").unwrap();
        assert_eq!(config, FileConfig::default());
    }

    #[test]
    fn explicit_missing_is_an_error() {
        assert!(matches!(
            load(Some(Path::new("/nonexistent/demonsend.toml"))),
            Err(Error::NotFound(_))
        ));
    }

    #[test]
    fn init_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        assert!(init(&path, false).unwrap());
        assert!(!init(&path, false).unwrap());
        let parsed: FileConfig = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(parsed, FileConfig::default());
    }
}

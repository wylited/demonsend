//! Service-manager integration: systemd user units on Linux and launchd
//! agents on macOS.
//!
//! `demonsend` never daemonizes itself; these units make the supervisor keep a
//! foreground `run` alive, restart it on failure, and start it at login.

use std::{
    io,
    path::{Path, PathBuf},
    process::Command,
};

/// Label used by the launchd agent.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub const LAUNCHD_LABEL: &str = "com.wylited.demonsend";

/// Inputs used to render a unit.
#[derive(Debug, Clone)]
pub struct Options {
    /// Absolute path to the `demonsend` binary.
    pub binary: PathBuf,
    /// Explicit `--config` path, when one was used.
    pub config: Option<PathBuf>,
    /// Directory the daemon writes received files into.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub download_dir: PathBuf,
    /// Directory holding the socket, pid and port files.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub state_dir: PathBuf,
    /// Directory holding the device identity.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub data_dir: PathBuf,
}

/// Rendered service definition plus where it belongs.
#[derive(Debug, Clone)]
pub struct Rendered {
    /// File contents.
    pub contents: String,
    /// Destination path.
    pub path: PathBuf,
    /// Human-readable service manager name.
    pub manager: &'static str,
}

/// Render the platform service definition without touching the disk.
pub fn render(options: &Options) -> io::Result<Rendered> {
    validate_path(&options.binary)?;
    validate_path(&options.download_dir)?;
    validate_path(&options.data_dir)?;
    validate_path(&options.state_dir)?;
    if let Some(config) = &options.config {
        validate_path(config)?;
    }
    if !options.binary.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the service binary path must be absolute",
        ));
    }
    let home = directories::BaseDirs::new()
        .ok_or_else(|| io::Error::other("cannot determine the home directory"))?;
    #[cfg(target_os = "linux")]
    {
        let path = home
            .config_dir()
            .join("systemd")
            .join("user")
            .join("demonsend.service");
        Ok(Rendered {
            contents: systemd_unit(options),
            path,
            manager: "systemd",
        })
    }
    #[cfg(target_os = "macos")]
    {
        let path = home
            .home_dir()
            .join("Library")
            .join("LaunchAgents")
            .join(format!("{LAUNCHD_LABEL}.plist"));
        Ok(Rendered {
            contents: launchd_plist(options),
            path,
            manager: "launchd",
        })
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (options, home);
        Err(io::Error::other(
            "service installation is supported on Linux and macOS only",
        ))
    }
}

/// Write the unit and enable it with the platform's user service manager.
pub fn install(options: &Options, dry_run: bool) -> io::Result<Rendered> {
    let rendered = render(options)?;
    if dry_run {
        return Ok(rendered);
    }
    if let Some(parent) = rendered.path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::create_dir_all(&options.download_dir)?;
    std::fs::create_dir_all(&options.data_dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&options.data_dir, std::fs::Permissions::from_mode(0o700))?;
    }
    std::fs::write(&rendered.path, &rendered.contents)?;
    #[cfg(target_os = "linux")]
    {
        run("systemctl", &["--user", "daemon-reload"])?;
        run("systemctl", &["--user", "enable", "demonsend.service"])?;
        run("systemctl", &["--user", "restart", "demonsend.service"])?;
    }
    #[cfg(target_os = "macos")]
    {
        let uid = uid_string();
        let _ = Command::new("launchctl")
            .args(["bootout", &format!("gui/{uid}/{LAUNCHD_LABEL}")])
            .status();
        run(
            "launchctl",
            &[
                "bootstrap",
                &format!("gui/{uid}"),
                rendered.path.to_str().unwrap_or_default(),
            ],
        )?;
        let _ = Command::new("launchctl")
            .args(["kickstart", "-k", &format!("gui/{uid}/{LAUNCHD_LABEL}")])
            .status();
    }
    Ok(rendered)
}

/// Stop and remove the installed unit.
pub fn uninstall() -> io::Result<Option<PathBuf>> {
    let home = directories::BaseDirs::new()
        .ok_or_else(|| io::Error::other("cannot determine the home directory"))?;
    #[cfg(target_os = "linux")]
    {
        let path = home
            .config_dir()
            .join("systemd")
            .join("user")
            .join("demonsend.service");
        let _ = run(
            "systemctl",
            &["--user", "disable", "--now", "demonsend.service"],
        );
        if path.exists() {
            std::fs::remove_file(&path)?;
        }
        let _ = run("systemctl", &["--user", "daemon-reload"]);
        Ok(path.exists().then_some(path))
    }
    #[cfg(target_os = "macos")]
    {
        let path = home
            .home_dir()
            .join("Library")
            .join("LaunchAgents")
            .join(format!("{LAUNCHD_LABEL}.plist"));
        let uid = uid_string();
        let _ = Command::new("launchctl")
            .args(["bootout", &format!("gui/{uid}/{LAUNCHD_LABEL}")])
            .status();
        if path.exists() {
            std::fs::remove_file(&path)?;
        }
        Ok(path.exists().then_some(path))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = home;
        Err(io::Error::other(
            "service installation is supported on Linux and macOS only",
        ))
    }
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn systemd_unit(options: &Options) -> String {
    let mut exec = format!("{} run", quote(&options.binary));
    if let Some(config) = &options.config {
        exec.push_str(&format!(" --config {}", quote(config)));
    }
    format!(
        "[Unit]\n\
         Description=demonsend LocalSend daemon\n\
         After=network-online.target\n\
         Wants=network-online.target\n\
         \n\
         [Service]\n\
         Type=simple\n\
         ExecStart={exec}\n\
         Restart=on-failure\n\
         RestartSec=2\n\
         UMask=0077\n\
         NoNewPrivileges=true\n\
         PrivateTmp=true\n\
         ProtectSystem=strict\n\
         ProtectHome=read-only\n\
         RuntimeDirectory=demonsend\n\
         RuntimeDirectoryMode=0700\n\
         ReadWritePaths={downloads} {data}\n\
         Environment=RUST_LOG=info\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n",
        downloads = quote(&options.download_dir),
        data = quote(&options.data_dir),
    )
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn launchd_plist(options: &Options) -> String {
    let home = directories::BaseDirs::new()
        .map(|dirs| dirs.home_dir().to_path_buf())
        .unwrap_or_default();
    let log_dir = home.join("Library").join("Logs");
    let mut arguments = format!(
        "    <string>{}</string>\n    <string>run</string>\n",
        xml(&options.binary)
    );
    if let Some(config) = &options.config {
        arguments.push_str("    <string>--config</string>\n");
        arguments.push_str(&format!("    <string>{}</string>\n", xml(config)));
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{label}</string>
  <key>ProgramArguments</key>
  <array>
{arguments}  </array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key>
  <dict><key>SuccessfulExit</key><false/></dict>
  <key>ThrottleInterval</key><integer>5</integer>
  <key>ProcessType</key><string>Background</string>
  <key>EnvironmentVariables</key>
  <dict><key>RUST_LOG</key><string>info</string></dict>
  <key>StandardOutPath</key><string>{out}</string>
  <key>StandardErrorPath</key><string>{err}</string>
</dict>
</plist>
"#,
        label = LAUNCHD_LABEL,
        out = xml(&log_dir.join("demonsend.log")),
        err = xml(&log_dir.join("demonsend.err.log")),
    )
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn quote(path: &Path) -> String {
    // `%` is a systemd specifier even inside quotes; a backslash must be
    // escaped for systemd's parser. Control characters are rejected earlier.
    let value = path
        .to_string_lossy()
        .replace('%', "%%")
        .replace('\\', "\\\\");
    if value.contains([' ', '"', '\'']) {
        format!("\"{}\"", value.replace('"', "\\\""))
    } else {
        value
    }
}

fn validate_path(path: &Path) -> io::Result<()> {
    if path.as_os_str().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "service paths must not be empty",
        ));
    }
    if path.to_string_lossy().chars().any(char::is_control) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("control character in service path: {}", path.display()),
        ));
    }
    Ok(())
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn xml(value: &Path) -> String {
    value
        .to_string_lossy()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn run(program: &str, args: &[&str]) -> io::Result<()> {
    let output = Command::new(program).args(args).output()?;
    if output.status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "{program} {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        )))
    }
}

#[cfg(target_os = "macos")]
fn uid_string() -> String {
    Command::new("id")
        .arg("-u")
        .output()
        .ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|value| value.trim().to_owned())
        .unwrap_or_else(|| "501".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> Options {
        Options {
            binary: PathBuf::from("/usr/local/bin/demonsend"),
            config: None,
            download_dir: PathBuf::from("/home/user/Downloads"),
            state_dir: PathBuf::from("/run/user/1000/demonsend"),
            data_dir: PathBuf::from("/home/user/.local/share/demonsend"),
        }
    }

    #[test]
    fn systemd_unit_has_exec_and_writable_paths() {
        let unit = systemd_unit(&options());
        assert!(unit.contains("ExecStart=/usr/local/bin/demonsend run"));
        assert!(unit.contains("ReadWritePaths=/home/user/Downloads"));
        assert!(unit.contains("/home/user/.local/share/demonsend"));
        assert!(unit.contains("UMask=0077"));
        assert!(unit.contains("RuntimeDirectory=demonsend"));
        assert!(unit.contains("WantedBy=default.target"));
    }

    #[test]
    fn explicit_config_is_passed_through() {
        let mut options = options();
        options.config = Some(PathBuf::from("/etc/demonsend.toml"));
        assert!(systemd_unit(&options).contains("run --config /etc/demonsend.toml"));
        assert!(launchd_plist(&options).contains("<string>--config</string>"));
    }

    #[test]
    fn paths_with_spaces_are_quoted() {
        let mut options = options();
        options.download_dir = PathBuf::from("/home/user/My Downloads");
        assert!(systemd_unit(&options).contains("\"/home/user/My Downloads\""));
    }

    #[test]
    fn control_characters_are_rejected() {
        let mut options = options();
        options.download_dir = PathBuf::from("/home/user/Downloads\nExecStartPre=/tmp/evil");
        assert!(render(&options).is_err());
    }

    #[test]
    fn percent_is_escaped_for_systemd() {
        let mut options = options();
        options.download_dir = PathBuf::from("/home/user/100%");
        assert!(systemd_unit(&options).contains("100%%"));
    }

    #[test]
    fn launchd_plist_escapes_xml() {
        let plist = launchd_plist(&options());
        assert!(plist.contains("<key>SuccessfulExit</key><false/>"));
        assert!(plist.contains("com.wylited.demonsend"));
    }
}

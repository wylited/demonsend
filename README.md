# demonsend

`demonsend` is a headless LocalSend node controlled over a local JSON socket.
It runs in the foreground under a service manager, keeps a stable device
identity, and exposes receiving, sending, sharing, and discovery as simple
subcommands.

It is built on [`localsend-core`](https://github.com/wylited/localsend) and
speaks LocalSend **v2.2**, so it interoperates with the official LocalSend
apps on Android, iOS, Windows, macOS, and Linux.

- Receive files into a chosen directory, with optional PIN and auto-accept.
- Send files to a fingerprint, a verified alias, or `host:port`.
- Share files through a browser download page.
- Queue incoming requests for `pending` / `accept` / `reject`.
- Discover peers over multicast and HTTP.

The daemon never forks into the background. Use systemd, launchd, or another
supervisor to keep it running.

## Requirements

- Rust 1.88 or newer (the crate uses edition 2024).
- Linux or macOS for the Unix-socket control plane. On other platforms the
  daemon falls back to a loopback TCP port guarded by a random token.
- A network that permits LocalSend traffic: TCP on the transfer port and UDP
  multicast for discovery.

## Install

From Git:

```sh
cargo install --git https://github.com/wylited/demonsend --locked
```

From a checkout:

```sh
git clone https://github.com/wylited/demonsend
cd demonsend
cargo install --path . --locked
```

Both install to `~/.cargo/bin/demonsend` by default. To build without
installing:

```sh
cargo build --release
./target/release/demonsend --version
```

The `localsend-core` dependency is fetched from Git during the build.

## Quick start

Start the node in the foreground:

```sh
demonsend run --alias "Studio Mac"
```

In another terminal, inspect it:

```sh
demonsend status
demonsend devices
```

`status` prints pretty-printed JSON. Logs go to stderr; raise the level with
`RUST_LOG=debug`.

## Running the daemon

```sh
demonsend run [--alias NAME] [--port PORT] [--dir DIR] [--pin PIN]
              [--auto-accept] [--no-discovery] [--foreground]
```

| Flag | Default | Meaning |
| --- | --- | --- |
| `--alias NAME` | Host name (`HOSTNAME`, `HOST`, or `USER`) | Device name shown to peers. |
| `--port PORT` | `53317` | Transfer listener port. `0` asks the OS for an ephemeral port. |
| `--dir DIR` | `~/Downloads` | Directory for received files. A leading `~` is expanded. |
| `--pin PIN` | none | Require this PIN from senders. At least four characters. |
| `--auto-accept` | off | Accept every incoming request without waiting for `accept`. |
| `--no-discovery` | off | Disable multicast and HTTP peer discovery. |
| `--foreground` | accepted | No-op; `run` is always in the foreground. |

The daemon stays attached to the terminal until `demonsend stop`, Ctrl+C, or
SIGTERM. On shutdown it rejects queued requests, cancels outgoing transfers,
closes the listener, and removes the socket and PID file.

The receive directory must be writable by the daemon. Incoming file names are
sanitized by `localsend-core`; received files never escape that directory.

## Receiving files

An incoming request is queued and announced as an `incoming` event. Inspect and
decide it with:

```sh
demonsend pending
demonsend accept <session>
demonsend accept <session> --file <file-id> --file <file-id>
demonsend reject <session>
```

`accept` without `--file` accepts every offered file. `--all` is an explicit
form of the same thing. File ids come from the `files` array in `pending`.

Queued requests wait about 55 seconds before they expire and are rejected. At
most 32 requests are queued; when the queue is full, the oldest request is
rejected to make room.

Use `demonsend subscribe` to watch events as they happen:

```sh
demonsend subscribe
```

Each line on stdout is one JSON event. See [docs/ipc.md](docs/ipc.md) for the
event schema.

### Receive PIN

Set a PIN at startup with `--pin`, or change it while the daemon is running:

```sh
demonsend pin 1234
demonsend pin --clear
```

PINs are at least four characters and are compared in constant time. A sender
must supply the PIN in its LocalSend client.

## Sending files

```sh
demonsend send <target> <path> [<path> ...] [--pin PIN]
```

`target` may be:

- a peer fingerprint, matched case-insensitively;
- a unique alias belonging to a verified peer;
- an address or host name, with an optional `:port`.

Examples:

```sh
demonsend devices
demonsend send 3F2A9C4D... ./report.pdf
demonsend send "Pixel 9" ./photos
demonsend send 192.168.1.42:53317 ./archive.zip --pin 1234
```

Aliases are only usable when exactly one verified peer matches. If the alias is
ambiguous or the peer is unverified, the command prints the candidate
fingerprints; use one of those instead. Sending by address uses
trust-on-first-use. Sending to a discovered peer pins its certificate to the
advertised fingerprint.

`send` returns a session id once the transfer is prepared. Progress and
completion are reported through `subscribe` as `progress`, `send_finished`, and
`send_failed` events. Cancel an outgoing transfer with:

```sh
demonsend cancel <session>
```

Directories are walked recursively. Symlinks are skipped.

## Sharing files

```sh
demonsend share ./release-notes.pdf ./screenshots
```

This publishes the paths through the node's download surface and enables the
browser download page. A later `share` replaces the current set. While sharing
is active, open the node's address in a browser from another device:

```
https://<this-host>:<port>/
```

The port is the transfer port (`53317` by default; check `demonsend status`).
Accept the self-signed certificate warning if the browser shows one. The page
asks for the receive PIN when one is set. The same surface is available at
`POST /api/localsend/v2/prepare-download` and
`GET /api/localsend/v2/download`.

There is no separate "unshare" subcommand; stopping the daemon ends the share.
`demonsend status` reports the number of shared files in `shared`.

## Configuration

Configuration is optional. Precedence is **flag > `DEMONSEND_*` environment
variable > `config.toml` > built-in default**.

```sh
demonsend config path    # where the file lives
demonsend config init    # write a commented template
demonsend config show    # print the values stored in the file
```

`config init` writes the template with mode `0600` and refuses to replace an
existing file unless `--force` is given. `config show` reads the file directly,
so it reports an error when the file does not exist yet.

| Setting | How to set it | Default |
| --- | --- | --- |
| Config file | `--config PATH` or `DEMONSEND_CONFIG` | platform config dir, see below |
| Control socket | `--socket PATH` or `DEMONSEND_SOCKET` | See below |
| Device name | `--alias NAME` | Host name |
| Transfer port | `--port PORT` | `53317` |
| Receive directory | `--dir DIR` | `~/Downloads` |
| Receive PIN | `--pin PIN`, then `demonsend pin` | none |
| Auto-accept | `--auto-accept` | off |
| Discovery | `--no-discovery` disables it | on |
| Log filter | `RUST_LOG` | `info` |

`config.toml` accepts `alias`, `port`, `dir`, `pin`, `auto_accept`, `discovery`
and `socket`. Unknown keys are rejected. On Linux the default path is
`~/.config/demonsend/config.toml`; on macOS it is
`~/Library/Application Support/demonsend/config.toml`.

`--socket` and `--config` are global options and work with every subcommand:

```sh
demonsend --socket /run/user/1000/demonsend/demonsend.sock status
```

### Runtime paths

| Item | Path |
| --- | --- |
| Config file | `demonsend config path`: `~/.config/demonsend/config.toml` on Linux, `~/Library/Application Support/demonsend/config.toml` on macOS |
| Socket | `$XDG_RUNTIME_DIR/demonsend/demonsend.sock`, else `~/.local/state/demonsend/demonsend.sock` |
| PID file | Next to the socket (`demonsend.pid`) |
| Identity and trust state | Platform data directory plus `demonsend`: `~/.local/share/demonsend` on Linux, `~/Library/Application Support/demonsend` on macOS |
| Downloads | `~/Downloads` unless `--dir` is given |

The socket directory is created with mode `0700`; the socket and PID file are
created with mode `0600`. An explicit socket path keeps its PID file beside it
and does not change the mode of the containing directory unless it is the
default `demonsend` directory.

## Security

- The device identity is an ECDSA P-256 self-signed certificate generated on
  first run. Its fingerprint is the uppercase hexadecimal SHA-256 of the
  certificate DER and stays stable across restarts.
- On Unix, control is limited by filesystem permissions: socket `0600` inside a
  `0700` directory. Any process running as the same user can control the
  daemon.
- The non-Unix fallback listens only on loopback and requires a random token on
  every connection.
- Sends to discovered peers pin the peer certificate to its advertised
  fingerprint. A pinned peer that advertises plain HTTP is refused; target it
  by `host:port` if you accept trust-on-first-use.
- A receive PIN is optional but recommended on shared networks. Use
  `--auto-accept` only on networks where every sender is trusted.
- The download surface is reachable by any host that can reach the transfer
  port. Enable a PIN and share only the files you intend to expose.

## Service installation

`demonsend` ships the unit for you:

```sh
demonsend config init                # create config.toml first
demonsend service install            # write and start the user service
demonsend service install --dry-run  # print the unit first
demonsend service status             # installed? where?
demonsend service uninstall          # stop and remove it
```

On Linux this writes `~/.config/systemd/user/demonsend.service`, runs
`systemctl --user enable`, then restarts it so upgrades pick up the new binary.
On macOS it writes `~/Library/LaunchAgents/com.wylited.demonsend.plist` and
bootstraps it.

`service install` creates the receive and identity directories, then records the
configuration path only when `--config` was given or the default file exists.
An explicitly named configuration file must exist, so run
`demonsend config init` before installing the service. Use the global
`--config PATH` option to record a different file, and `--binary PATH` to run
a binary other than the current executable.

### systemd (manual unit)

The unit in `contrib/systemd/demonsend.service` runs
`%h/.cargo/bin/demonsend run`, points `DEMONSEND_SOCKET` at
`%t/demonsend/demonsend.sock`, and hardens the service with
`NoNewPrivileges`, `PrivateTmp`, `ProtectSystem=strict`, a strict `UMask`, and
write access only to `~/Downloads`, the identity directory, the state
directory, and the runtime directory. The config file is optional and read
from the default location (`~/.config/demonsend/config.toml`).

```sh
demonsend config init
mkdir -p ~/.config/systemd/user
install -m 0644 contrib/systemd/demonsend.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now demonsend.service
systemctl --user status demonsend.service
journalctl --user -u demonsend.service -f
```

`demonsend config init` creates the file with mode `0600`. If you keep it
elsewhere, add `Environment=DEMONSEND_CONFIG=/path/to/config.toml` to the unit.

If the binary is not at `~/.cargo/bin/demonsend`, edit `ExecStart`. To let the
service start at boot without an active login session:

```sh
loginctl enable-linger "$USER"
```

Stop or disable it with:

```sh
systemctl --user disable --now demonsend.service
```

### launchd (macOS)

The agent in `contrib/launchd/com.wylited.demonsend.plist` runs
`/Users/you/.cargo/bin/demonsend run`, starts at login, keeps the daemon
alive, and writes logs to `~/Library/Logs`. launchd does not expand `~` in plist
values, so replace `/Users/you` with your home directory before installing.

```sh
demonsend config init
mkdir -p ~/Library/LaunchAgents
cp contrib/launchd/com.wylited.demonsend.plist ~/Library/LaunchAgents/
launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/com.wylited.demonsend.plist
launchctl kickstart -k gui/$(id -u)/com.wylited.demonsend
launchctl print gui/$(id -u)/com.wylited.demonsend
tail -f ~/Library/Logs/demonsend.err.log
```

Unload it with:

```sh
launchctl bootout gui/$(id -u)/com.wylited.demonsend
```

The checked-in plist uses `/Users/you/...` placeholders; edit the binary and
log paths, or let `demonsend service install` generate the real one.

Use a socket directory that is private to your user. The daemon refuses a
socket whose parent is writable by other users; the generated service uses
`%t/demonsend` (mode `0700`).

The generated plist restarts the daemon only after a failure, so a clean
`demonsend stop` stays stopped; the checked-in plist restarts after any exit.
Use `launchctl bootout` or `demonsend service uninstall` to stop the agent
itself.

## CLI reference

```text
demonsend [--socket PATH] [--config PATH] <command>
```

| Command | Purpose |
| --- | --- |
| `run` | Run the daemon in the foreground. |
| `status` | Print daemon status as JSON. |
| `stop` | Stop the running daemon. |
| `devices` | List discovered peers. |
| `pending` | List incoming requests awaiting a decision. |
| `accept <session> [--file ID]... [--all]` | Accept all or selected files. |
| `reject <session>` | Reject an incoming request. |
| `send <target> <path>... [--pin PIN]` | Send files to a peer or address. |
| `share <path>...` | Share files through the download surface. |
| `pin <value>` / `pin --clear` | Set or clear the receive PIN. |
| `cancel <session>` | Cancel an outgoing transfer. |
| `subscribe` | Stream daemon events as JSON lines. |
| `config path\|show\|init` | Inspect or create the configuration file. |
| `service install\|status\|uninstall` | Manage the systemd/launchd unit. |

Exit codes:

| Code | Meaning |
| --- | --- |
| `0` | Success. |
| `1` | Protocol error, transport error, or the daemon rejected the command. |
| `2` | Usage error or invalid local value (for example a PIN shorter than four characters). |
| `3` | The daemon is not running. |

## IPC

The control protocol is newline-delimited JSON on the Unix socket. Every
request and response is one object on one line, with a protocol version in
`v`. The full command and event schema is in [docs/ipc.md](docs/ipc.md).

For a quick check without the CLI:

```sh
printf '%s\n' '{"v":1,"cmd":"status"}' \
  | nc -U "${XDG_RUNTIME_DIR:-$HOME/.local/state}/demonsend/demonsend.sock"
```

## Troubleshooting

**`daemon is not running` (exit 3).** Start `demonsend run` or the service.
If the daemon runs under a supervisor, it may use a different socket path;
compare `status --socket ...` with the service's `DEMONSEND_SOCKET`.

**`config file not found` or the service restart loop.** An explicit
`--config` or `DEMONSEND_CONFIG` path must exist. Run `demonsend config init`
first (or point the unit at an existing file), then restart the service. The
default config path is optional, and the installed units only reference a
configuration file when one exists.

**`another daemon is already listening on ...`.** A live daemon owns the
socket. Use it, stop it, or choose another `--socket`.

**Stale socket after a crash.** Starting the daemon removes a socket that
refuses connections. If the path cannot be replaced, confirm no daemon is
running, then remove the socket file manually and start again. Do not remove a
socket while a daemon is using it.

**No devices appear.** Make sure both devices are on the same network, the
firewall permits TCP traffic on the transfer port and UDP multicast, and
`--no-discovery` is not set. Some networks block multicast; in that case send
to `host:port` directly.

**`peer '...' is unverified` or an ambiguous alias.** Use the fingerprint
shown by `demonsend devices`. Aliases are only accepted when exactly one
verified peer matches.

**Pinned send fails to a peer that speaks HTTP.** Peers advertising plain HTTP
cannot be used with pinned trust. Send to the peer's `host:port` instead, which
uses trust-on-first-use.

**Incoming requests disappear.** Queued requests expire after about 55
seconds. Accept or reject them promptly, or use `--auto-accept` on a trusted
network.

**PIN rejected.** PINs must be at least four characters. Check the sender's
PIN against `demonsend pin <value>` and remember that `--pin` on `run` applies
only to that daemon instance.

**The browser download page warns about the certificate.** The node uses a
self-signed certificate; accept the warning for the local network. If the page
still refuses, connect over the address shown in `demonsend status` and the
same port.

**macOS sees the device but cannot receive.** Allow local network access for
the binary or its supervisor under System Settings → Privacy & Security →
Local Network.

**Need more detail.** Run the daemon with `RUST_LOG=debug` (or
`RUST_LOG=demonsend=debug`) and read stderr, `journalctl --user -u
demonsend.service`, or `~/Library/Logs/demonsend.err.log`.

## Development

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
```

CI runs the same checks on Ubuntu and macOS with the stable Rust toolchain.

## License

Apache-2.0. See [LICENSE](LICENSE).

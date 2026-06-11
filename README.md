# spotifyd-win

A headless Spotify Connect daemon for Windows, inspired by [spotifyd](https://github.com/Spotifyd/spotifyd).
Reuses the same [librespot](https://github.com/librespot-org/librespot) crates for the Spotify
Connect protocol, swaps the Linux-only glue (ALSA / PulseAudio / D-Bus / daemonize / systemd)
for Windows equivalents:

| spotifyd (Linux)              | spotifyd-win                                                      |
| ----------------------------- | ----------------------------------------------------------------- |
| ALSA / PulseAudio backend     | `rodio` backend (WASAPI under the hood)                           |
| `daemonize` → forked daemon   | Windows Service (registered with the Service Control Manager)     |
| systemd unit                  | `spotifyd-win install-service`                                    |
| D-Bus MPRIS                   | *(not implemented yet; placeholder for SMTC)*                     |
| syslog                        | rolling file log under `%LOCALAPPDATA%\spotifyd-win\spotifyd-win.log` |
| Shell hook (`sh -c "$cmd"`)   | `cmd.exe /C "$cmd"`                                               |

## Build

Requires Rust 1.88+ (2024 edition).

```powershell
cargo build --release
```

The release binary is `target\release\spotifyd-win.exe`.

## First-time login

Spotify no longer accepts username/password from third-party clients. Authenticate
through the OAuth flow once; the resulting refresh token is cached on disk and
reused on subsequent runs.

```powershell
.\spotifyd-win.exe authenticate
```

This opens your browser. After you approve, a token is written under
`%APPDATA%\spotifyd-win\cache\oauth`.

## Running in the foreground

```powershell
.\spotifyd-win.exe
```

Shuts down on Ctrl-C. Useful for trying things out before you install the service.

## Running as a Windows Service

Install (Administrator PowerShell):

```powershell
.\spotifyd-win.exe install-service --auto-start
sc start spotifyd-win
```

Stop / remove:

```powershell
sc stop spotifyd-win
.\spotifyd-win.exe uninstall-service
```

Service logs go to `%LOCALAPPDATA%\spotifyd-win\spotifyd-win.log`.

## Configuration

Optional TOML file at `%APPDATA%\spotifyd-win\spotifyd-win.conf`, or pass
`--config-path PATH`. See `contrib\spotifyd-win.conf` for the full annotated
template. Every config key can also be set as a CLI flag — run
`spotifyd-win --help`.

## Caveats

- **No MPRIS-equivalent yet.** Windows Media controls / SMTC integration is on
  the TODO list — for now there is no system-wide play/pause/next binding. Use
  the Spotify Connect picker in any official Spotify client to drive playback.
- **Volume control is software-only.** The `none` and `softvol` modes from
  spotifyd are preserved; ALSA-specific modes are dropped.
- The binary only builds on Windows (the service module uses the Windows
  Service Control Manager).

## License

GPL-3.0-only, matching upstream spotifyd.

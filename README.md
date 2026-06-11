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

### If `authenticate` errors with `Auth code param not found in URI .../v1/models`

That's not us — librespot-oauth's listener takes the **first** incoming TCP
connection on the callback port and treats it as Spotify's redirect. If you
have an OpenAI-compatible local LLM server running (LM Studio, Ollama, vLLM,
…) or a VS Code / browser extension that probes `127.0.0.1:8000/v1/models`
to discover models, it'll steal the redirect the instant our listener appears
and the OAuth flow aborts.

The default callback port is `8898` for exactly this reason. If something on
your machine *also* probes 8898, pick another:

```powershell
.\spotifyd-win.exe authenticate --oauth-port 17777
```

Spotify's PKCE flow accepts any `127.0.0.1:<port>` redirect for the librespot
client ID, so any free port works.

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

## Companion app

[**spotiTermy**](https://github.com/ms4ndst/spotiTermy) — a great terminal UI
that pairs nicely with this daemon: drive `spotifyd-win` from your terminal
without leaving the shell.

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

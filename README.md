# spotifyd-win

A headless Spotify Connect daemon for Windows, inspired by [spotifyd](https://github.com/Spotifyd/spotifyd).
Reuses the same [librespot](https://github.com/librespot-org/librespot) crates for the Spotify
Connect protocol, swaps the Linux-only glue (ALSA / PulseAudio / D-Bus / daemonize / systemd)
for Windows equivalents:

| spotifyd (Linux)              | spotifyd-win                                                      |
| ----------------------------- | ----------------------------------------------------------------- |
| ALSA / PulseAudio backend     | `rodio` backend (WASAPI under the hood)                           |
| `daemonize` → forked daemon   | windowless process in the user session (autostart at logon)       |
| systemd unit                  | Scheduled Task at logon **or** Windows Service (advanced)         |
| D-Bus MPRIS                   | *(not implemented yet; placeholder for SMTC)*                     |
| syslog                        | rolling file log under `%LOCALAPPDATA%\spotifyd-win\spotifyd-win.log` |
| Shell hook (`sh -c "$cmd"`)   | `cmd.exe /C "$cmd"`                                               |

> **Recommended setup:** run spotifyd-win **windowless in your user session,
> launched by a Scheduled Task at logon** — not as a Windows Service. Audio
> output on Windows is bound to the interactive user session; services live
> in Session 0 with no audio device access, so a service-mode install will
> register on Spotify Connect but produce silence. See [Quick start](#quick-start)
> below.
>
> The binary is built with the Windows GUI subsystem (`windows_subsystem =
> "windows"`), so no console window appears when it's launched headlessly.
> CLI subcommands (`authenticate`, `--help`) still print to your terminal —
> see [Console behavior](#console-behavior) for the mechanism.

## Build

Requires Rust 1.88+ (2024 edition).

```powershell
cargo build --release
```

The release binary is `target\release\spotifyd-win.exe`.

## Quick start

The shortest path from `cargo build --release` to "music plays when I pick
the device in Spotify":

```powershell
cargo build --release

# first time only — run from an elevated PowerShell so the browser-based
# OAuth flow can write its token into C:\ProgramData. Subsequent runs can
# be non-elevated; the script will detect the existing cache and skip auth.
.\install.ps1
```

`install.ps1` does the full setup in one shot:

1. copies the freshly-built binary into `%LOCALAPPDATA%\Programs\spotifyd-win\`
   (a stable per-user path, out of `target\release\` — friendlier to EDR
   reputation engines and easier to point an exclusion at)
2. runs the OAuth flow if no cached credentials are found
3. registers a hidden, restart-on-fail Scheduled Task that launches the
   windowless exe at every logon in your interactive session
4. starts the task and reports `LastTaskResult` (`267009` / `0x41301` =
   running successfully)

The script is idempotent — re-run it after each `cargo build --release` to
roll out a new binary; it stops the running daemon, swaps the exe, and
restarts the task. Useful flags:

```powershell
.\install.ps1 -Uninstall    # stop, unregister, delete install dir (cache kept)
.\install.ps1 -SkipAuth     # don't run OAuth even if no cache exists
.\install.ps1 -ForceAuth    # re-run OAuth even if cache exists
.\install.ps1 -CachePath  '<path>'   # override default C:\ProgramData\spotifyd-win\cache
.\install.ps1 -InstallDir '<path>'   # override default %LOCALAPPDATA%\Programs\spotifyd-win
```

Manage the task directly with the usual cmdlets:

```powershell
Get-ScheduledTask spotifyd-win | Get-ScheduledTaskInfo   # status / last result
Stop-ScheduledTask  -TaskName spotifyd-win               # graceful stop signal
Start-ScheduledTask -TaskName spotifyd-win               # start now
```

### What `install.ps1` does, by hand

If you don't trust scripts or want to deploy from a non-cloneable context,
the equivalent manual steps are:

```powershell
# 1. stable install path
$dst = "$env:LOCALAPPDATA\Programs\spotifyd-win"
New-Item -ItemType Directory -Force -Path $dst | Out-Null
Copy-Item ".\target\release\spotifyd-win.exe" -Destination $dst -Force

# 2. authenticate (elevated PowerShell)
& "$dst\spotifyd-win.exe" authenticate --cache-path "C:\ProgramData\spotifyd-win\cache"

# 3. Scheduled Task at logon (non-elevated PowerShell)
$exe       = "$env:LOCALAPPDATA\Programs\spotifyd-win\spotifyd-win.exe"
$action    = New-ScheduledTaskAction -Execute $exe `
                -Argument '--cache-path "C:\ProgramData\spotifyd-win\cache"'
$trigger   = New-ScheduledTaskTrigger -AtLogOn -User $env:USERNAME
$settings  = New-ScheduledTaskSettingsSet `
                -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries `
                -StartWhenAvailable `
                -RestartCount 3 -RestartInterval (New-TimeSpan -Minutes 1) `
                -ExecutionTimeLimit ([TimeSpan]::Zero) -Hidden
$principal = New-ScheduledTaskPrincipal -UserId $env:USERNAME `
                -LogonType Interactive -RunLevel Limited
Register-ScheduledTask -TaskName "spotifyd-win" `
    -Action $action -Trigger $trigger -Settings $settings -Principal $principal `
    -Description "Headless Spotify Connect endpoint" -Force

Start-ScheduledTask -TaskName "spotifyd-win"
```

`C:\ProgramData\spotifyd-win\cache` is readable by both your user and
`LocalSystem`, which keeps the cache compatible with a future service-mode
install if you ever want to switch.

## First-time login

Spotify no longer accepts username/password from third-party clients. Authenticate
through the OAuth flow once; the resulting refresh token is cached on disk and
reused on subsequent runs.

```powershell
.\spotifyd-win.exe authenticate --cache-path "C:\ProgramData\spotifyd-win\cache"
```

This opens your browser. After you approve, a token is written under
`C:\ProgramData\spotifyd-win\cache\oauth`. Omitting `--cache-path` falls back
to `%LOCALAPPDATA%\spotifyd-win\cache`, which is fine for foreground-only
use but **not** readable by a Windows Service running as `LocalSystem`.

> **Run the `authenticate` step from an elevated PowerShell** when using
> the `C:\ProgramData\spotifyd-win\cache` path. `C:\ProgramData` is
> world-readable but not world-writable; without elevation you'll see
> `Cannot save credentials to cache: Access is denied. (os error 5)` and
> the daemon will prompt for auth again on its next launch. The Scheduled
> Task itself runs unelevated — only the one-shot `authenticate` write
> needs admin.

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
.\spotifyd-win.exe --cache-path "C:\ProgramData\spotifyd-win\cache"
```

The binary is windowless, so PowerShell will return to the prompt immediately
while the daemon runs detached in the same session. Log output goes to the
attached console for any text the process produces before fern's logger takes
over, and to the rolling log file (`%LOCALAPPDATA%\spotifyd-win\spotifyd-win.log`)
thereafter. Stop the foreground process with:

```powershell
Get-Process spotifyd-win | Stop-Process
```

For day-to-day use, prefer the [Scheduled Task at logon](#quick-start) — it
gives you the same audio + network properties without needing a terminal
open, and survives reboots. Use the foreground form for ad-hoc runs and
debugging.

## Console behavior

The binary is compiled with `#![windows_subsystem = "windows"]`, which tells
Windows not to allocate a console window when the process starts. On its own
that would also mute CLI output for commands you actually run from a terminal,
so the binary calls `AttachConsole(ATTACH_PARENT_PROCESS)` at startup. The
effect:

| Launch context                            | Console window? | CLI output visible? |
| ----------------------------------------- | --------------- | ------------------- |
| Scheduled Task / Startup shortcut         | no              | n/a (no parent)     |
| `& spotifyd-win.exe authenticate ...` in PowerShell | no   | yes (PowerShell pipe) |
| Double-click in Explorer                  | no              | no (no parent console; daemon runs anyway) |

This is the same pattern Python uses with `python.exe` vs `pythonw.exe`,
collapsed into a single binary.

## Antivirus / EDR considerations

spotifyd-win is unsigned, auto-starts at logon, opens persistent network
sockets, and writes log files — a profile that overlaps with what behavioral
EDRs (SentinelOne, CrowdStrike, Defender for Endpoint, etc.) routinely flag.
Things you can do to reduce false-positive risk:

- **Install into `%LOCALAPPDATA%\Programs\spotifyd-win\`** (the [Quick start](#quick-start)
  does this) rather than running from `target\release\`. EDR reputation
  engines weight `\Programs\` paths lower-risk than dev/build directories.
- **Launch the exe directly from the Scheduled Task.** Do not wrap the launch
  in `wscript.exe` + `.vbs`, `powershell.exe -WindowStyle Hidden`, or other
  script-host trampolines — those are textbook LOLBAS persistence patterns
  and trigger far more rules than launching a PE file directly.
- **Don't self-sign.** A self-signed cert chains to nothing the EDR trusts;
  several vendors actually weight self-signed PE files *higher* risk than
  unsigned. The only signing that helps is a cert from a CA the EDR's
  reputation feed knows. If your org has an internal code-signing cert for
  in-house tools, ask IT whether it's added to the managed-endpoint trust
  store — that one *might* help.
- **Talk to your security team before deploying on a managed device.** A
  two-minute heads-up plus a SHA-256 / path exclusion is cheaper than a
  quarantine + ticket. None of the above is a substitute.

## Running as a Windows Service (advanced)

> Two caveats before you go down this path:
>
> 1. **No audio output.** Windows services run in Session 0, which has no
>    user-mode audio device. spotifyd-win will register on Spotify Connect
>    and accept playback commands, but you will hear silence.
> 2. **Cache-path matters.** The service runs as `LocalSystem` by default
>    and will not be able to read an OAuth cache you wrote into your own
>    `%LOCALAPPDATA%`. Use a shared path such as
>    `C:\ProgramData\spotifyd-win\cache` (created via `--cache-path` in
>    the `authenticate` step) — or change the service logon to your user
>    account with `sc config spotifyd-win obj= ".\<you>" password= ...`,
>    which on corporate domain machines is often blocked by Group Policy.
>
> If neither restriction matters for your setup, the service mode is real
> and works:

Install (Administrator PowerShell):

```powershell
$exe = "$env:LOCALAPPDATA\Programs\spotifyd-win\spotifyd-win.exe"
& $exe install-service --auto-start

# point the service at the shared cache so it reads the same OAuth token
sc.exe config spotifyd-win binPath= "`"$exe`" run-service --cache-path `"C:\ProgramData\spotifyd-win\cache`""

sc.exe start spotifyd-win
```

Stop / remove:

```powershell
sc.exe stop spotifyd-win
& $exe uninstall-service
```

Service logs go to `C:\Windows\System32\config\systemprofile\AppData\Local\spotifyd-win\spotifyd-win.log`
(the `LocalSystem` profile), or `%LOCALAPPDATA%\spotifyd-win\spotifyd-win.log`
if the service was configured to log on as your user.

> **Cannot coexist with the Scheduled Task.** Only one instance can claim the
> Connect identity at a time — the second will exit with an "address already
> in use" / authentication error. Pick one deployment shape.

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

- **Service mode produces silence.** Windows services run in Session 0,
  which has no audio device access. spotifyd-win still appears on Spotify
  Connect when run as a service, but playback is inaudible. Prefer the
  Scheduled-Task-at-logon pattern unless you genuinely need audio routed
  somewhere else.
- **Service `LocalSystem` cache is isolated.** A `LocalSystem` service
  cannot read OAuth tokens you wrote into your own `%LOCALAPPDATA%` —
  use `--cache-path "C:\ProgramData\spotifyd-win\cache"` (or another
  path with ACLs granting both your user and `SYSTEM`) for any setup
  that mixes interactive auth with service runtime. The `authenticate`
  step needs to run **elevated** to write into `C:\ProgramData`.
- **Windowless binary.** The exe is built with the Windows GUI subsystem
  to avoid console-window flashes from headless launches; CLI subcommands
  still print to your terminal via `AttachConsole(ATTACH_PARENT_PROCESS)`.
  See [Console behavior](#console-behavior). If you pipe CLI output and
  expect to capture it via `cmd /c`, prefer invoking the exe directly
  from PowerShell instead — `cmd.exe` doesn't reliably wait on
  GUI-subsystem children.
- **No MPRIS-equivalent yet.** Windows Media controls / SMTC integration is on
  the TODO list — for now there is no system-wide play/pause/next binding. Use
  the Spotify Connect picker in any official Spotify client to drive playback.
- **Volume control is software-only.** The `none` and `softvol` modes from
  spotifyd are preserved; ALSA-specific modes are dropped.
- The binary only builds on Windows (the service module uses the Windows
  Service Control Manager).

## License

GPL-3.0-only, matching upstream spotifyd.

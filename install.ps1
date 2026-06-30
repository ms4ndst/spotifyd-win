<#
.SYNOPSIS
    Install spotifyd-win as a Scheduled Task at logon. Run after `cargo build --release`.

.DESCRIPTION
    - Copies target\release\spotifyd-win.exe into a stable per-user path.
    - Runs the first-time OAuth flow (browser opens) if no cached credentials
      are found and the script is elevated.
    - Registers a Scheduled Task that launches the windowless exe at every
      logon, in your interactive session (so audio works).
    - Starts the task.

    Idempotent — safe to re-run after rebuilding. The task is replaced; the
    cache is reused unless -ForceAuth is given.

.PARAMETER Uninstall
    Stops + unregisters the Scheduled Task, kills the running daemon, and
    deletes the installed binary directory. The OAuth cache is preserved so
    a later re-install doesn't need to re-authenticate.

.PARAMETER SkipAuth
    Skip the first-time OAuth step even if no cached credentials are present.
    Use when re-installing on a machine that already has a token in a path
    this script can't see.

.PARAMETER ForceAuth
    Re-run OAuth even if cached credentials exist.

.PARAMETER CachePath
    Where the OAuth token is stored. Default: C:\ProgramData\spotifyd-win\cache.
    Writing into C:\ProgramData requires an elevated PowerShell for the
    one-time authenticate step. The Scheduled Task itself runs unelevated.

.PARAMETER InstallDir
    Where the binary is copied to. Default: %LOCALAPPDATA%\Programs\spotifyd-win.

.PARAMETER TaskName
    Scheduled Task name. Default: spotifyd-win.

.EXAMPLE
    cargo build --release
    .\install.ps1
    # browser opens for OAuth (if no cache yet), task registered + started.

.EXAMPLE
    .\install.ps1 -Uninstall
#>
[CmdletBinding()]
param(
    [switch]$Uninstall,
    [switch]$SkipAuth,
    [switch]$ForceAuth,
    [string]$CachePath  = 'C:\ProgramData\spotifyd-win\cache',
    [string]$InstallDir = "$env:LOCALAPPDATA\Programs\spotifyd-win",
    [string]$TaskName   = 'spotifyd-win'
)

$ErrorActionPreference = 'Stop'

function Test-IsElevated {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    (New-Object Security.Principal.WindowsPrincipal($id)).IsInRole(
        [Security.Principal.WindowsBuiltinRole]::Administrator)
}

function Stop-Daemon {
    $procs = Get-Process spotifyd-win -ErrorAction SilentlyContinue
    if ($procs) {
        Write-Host ("  stopping {0} running process(es)..." -f ($procs | Measure-Object).Count)
        $procs | Stop-Process -Force
        Start-Sleep -Seconds 1
    }
}

$installedExe = Join-Path $InstallDir 'spotifyd-win.exe'

# ----- Uninstall path -------------------------------------------------------
if ($Uninstall) {
    Write-Host 'Uninstalling spotifyd-win...' -ForegroundColor Cyan

    if (Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue) {
        Stop-ScheduledTask  -TaskName $TaskName -ErrorAction SilentlyContinue
        Unregister-ScheduledTask -TaskName $TaskName -Confirm:$false
        Write-Host "  removed Scheduled Task '$TaskName'"
    } else {
        Write-Host "  no Scheduled Task '$TaskName' found"
    }

    Stop-Daemon

    if (Test-Path $InstallDir) {
        Remove-Item $InstallDir -Recurse -Force
        Write-Host "  removed $InstallDir"
    }

    Write-Host "Done. Cache preserved at $CachePath." -ForegroundColor Green
    return
}

# ----- Install path ---------------------------------------------------------
$builtExe = Join-Path $PSScriptRoot 'target\release\spotifyd-win.exe'
if (-not (Test-Path $builtExe)) {
    throw "Build artifact not found: $builtExe`nRun 'cargo build --release' first."
}

Write-Host 'Installing spotifyd-win...' -ForegroundColor Cyan

# 1. Stop any running daemon (else the exe is locked and Copy-Item fails).
Stop-Daemon

# 2. Copy the freshly-built binary into the stable path.
New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
Copy-Item $builtExe -Destination $installedExe -Force
Write-Host "  installed $installedExe"

# 3. Decide whether to run authenticate.
$cacheHasFiles = (Test-Path $CachePath) -and (
    (Get-ChildItem -Path $CachePath -Recurse -File -ErrorAction SilentlyContinue |
        Select-Object -First 1) -ne $null
)
$runAuth = if     ($SkipAuth)  { $false }
           elseif ($ForceAuth) { $true  }
           else                { -not $cacheHasFiles }

if ($runAuth) {
    if (-not (Test-IsElevated)) {
        Write-Host ''
        Write-Host "Authenticate writes into $CachePath, which needs admin." -ForegroundColor Yellow
        Write-Host 'Re-run this script from an elevated PowerShell, or run auth manually:' -ForegroundColor Yellow
        Write-Host "  & '$installedExe' authenticate --cache-path '$CachePath'" -ForegroundColor Yellow
        Write-Host 'Continuing without auth — daemon will not connect until a token is cached.' -ForegroundColor Yellow
    } else {
        Write-Host '  running first-time authentication (browser will open)...'
        New-Item -ItemType Directory -Force -Path $CachePath | Out-Null
        & $installedExe authenticate --cache-path $CachePath
        if ($LASTEXITCODE -ne 0) { throw "authenticate exited with code $LASTEXITCODE" }
        Write-Host "  cached credentials in $CachePath"
    }
} else {
    Write-Host "  using existing credentials in $CachePath (-ForceAuth to re-authenticate)"
}

# 4. Register / re-register the Scheduled Task.
$action    = New-ScheduledTaskAction -Execute $installedExe `
                -Argument "--cache-path `"$CachePath`""
$trigger   = New-ScheduledTaskTrigger -AtLogOn -User $env:USERNAME
$settings  = New-ScheduledTaskSettingsSet `
                -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries `
                -StartWhenAvailable `
                -RestartCount 3 -RestartInterval (New-TimeSpan -Minutes 1) `
                -ExecutionTimeLimit ([TimeSpan]::Zero) -Hidden
$principal = New-ScheduledTaskPrincipal -UserId $env:USERNAME `
                -LogonType Interactive -RunLevel Limited

Register-ScheduledTask -TaskName $TaskName `
    -Action $action -Trigger $trigger -Settings $settings -Principal $principal `
    -Description 'Headless Spotify Connect endpoint' -Force | Out-Null
Write-Host "  registered Scheduled Task '$TaskName' (at-logon, hidden, restart-on-fail)"

# 5. Start it now and report status.
Start-ScheduledTask -TaskName $TaskName
Start-Sleep -Seconds 3
$info = Get-ScheduledTask $TaskName | Get-ScheduledTaskInfo

Write-Host ''
switch ($info.LastTaskResult) {
    267009  { Write-Host "Task running (LastTaskResult=267009 / 0x41301). Look for the device in Spotify Connect." -ForegroundColor Green }
    0       { Write-Host "Task exited cleanly (0). Check log: $env:LOCALAPPDATA\spotifyd-win\spotifyd-win.log" -ForegroundColor Yellow }
    default { Write-Host "Task started but LastTaskResult=$($info.LastTaskResult) — investigate." -ForegroundColor Red }
}

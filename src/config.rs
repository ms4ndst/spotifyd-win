use clap::{
    Args, Parser, Subcommand, ValueEnum,
    builder::{IntoResettable, PossibleValuesParser, TypedValueParser, ValueParser},
};
use color_eyre::{
    Report,
    eyre::{Context, bail},
};
use directories::ProjectDirs;
use gethostname::gethostname;
use librespot_core::{cache::Cache, config::DeviceType as LSDeviceType, config::SessionConfig};
use librespot_playback::{
    audio_backend,
    config::{AudioFormat as LSAudioFormat, Bitrate as LSBitrate, PlayerConfig},
    dither::{DithererBuilder, TriangularDitherer, mk_ditherer},
};
use log::{debug, error, info, warn};
use serde::{Deserialize, Deserializer, de::{self, Error, Unexpected}};
use sha1::{Digest, Sha1};
use std::{borrow::Cow, convert::TryInto, fs, path::PathBuf, str::FromStr};
use url::Url;

pub(crate) const APP_NAME: &str = "spotifyd-win";
const CONFIG_FILE_NAME: &str = "spotifyd-win.conf";

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum VolumeController {
    #[serde(rename = "softvol")]
    SoftVolume,
    None,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum DeviceType {
    Unknown,
    Computer,
    Tablet,
    Smartphone,
    Speaker,
    #[serde(rename = "t_v")] Tv,
    #[serde(rename = "a_v_r")] Avr,
    #[serde(rename = "s_t_b")] Stb,
    AudioDongle,
    GameConsole,
    CastAudio,
    CastVideo,
    Automobile,
    Smartwatch,
    Chromebook,
    UnknownSpotify,
    CarThing,
    Observer,
}

impl From<DeviceType> for LSDeviceType {
    fn from(item: DeviceType) -> Self {
        match item {
            DeviceType::Unknown => LSDeviceType::Unknown,
            DeviceType::Computer => LSDeviceType::Computer,
            DeviceType::Tablet => LSDeviceType::Tablet,
            DeviceType::Smartphone => LSDeviceType::Smartphone,
            DeviceType::Speaker => LSDeviceType::Speaker,
            DeviceType::Tv => LSDeviceType::Tv,
            DeviceType::Avr => LSDeviceType::Avr,
            DeviceType::Stb => LSDeviceType::Stb,
            DeviceType::AudioDongle => LSDeviceType::AudioDongle,
            DeviceType::GameConsole => LSDeviceType::GameConsole,
            DeviceType::CastAudio => LSDeviceType::CastAudio,
            DeviceType::CastVideo => LSDeviceType::CastVideo,
            DeviceType::Automobile => LSDeviceType::Automobile,
            DeviceType::Smartwatch => LSDeviceType::Smartwatch,
            DeviceType::Chromebook => LSDeviceType::Chromebook,
            DeviceType::UnknownSpotify => LSDeviceType::UnknownSpotify,
            DeviceType::CarThing => LSDeviceType::CarThing,
            DeviceType::Observer => LSDeviceType::Observer,
        }
    }
}

fn bitrate_parser() -> impl IntoResettable<ValueParser> {
    let possible: PossibleValuesParser = ["96", "160", "320"].into();
    possible.map(|v| match v.as_str() {
        "96" => Bitrate::Bitrate96,
        "160" => Bitrate::Bitrate160,
        "320" => Bitrate::Bitrate320,
        _ => unreachable!(),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Bitrate { Bitrate96, Bitrate160, Bitrate320 }

impl<'de> Deserialize<'de> for Bitrate {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match u16::deserialize(d) {
            Ok(96) => Ok(Self::Bitrate96),
            Ok(160) => Ok(Self::Bitrate160),
            Ok(320) => Ok(Self::Bitrate320),
            Ok(x) => Err(D::Error::invalid_value(Unexpected::Unsigned(x.into()), &"a bitrate: 96, 160, 320")),
            Err(e) => Err(e),
        }
    }
}

impl From<Bitrate> for LSBitrate {
    fn from(b: Bitrate) -> Self {
        match b {
            Bitrate::Bitrate96 => LSBitrate::Bitrate96,
            Bitrate::Bitrate160 => LSBitrate::Bitrate160,
            Bitrate::Bitrate320 => LSBitrate::Bitrate320,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, ValueEnum)]
pub enum AudioFormat { F32, S32, S24, S24_3, S16 }

impl From<AudioFormat> for LSAudioFormat {
    fn from(a: AudioFormat) -> Self {
        match a {
            AudioFormat::F32 => LSAudioFormat::F32,
            AudioFormat::S32 => LSAudioFormat::S32,
            AudioFormat::S24 => LSAudioFormat::S24,
            AudioFormat::S24_3 => LSAudioFormat::S24_3,
            AudioFormat::S16 => LSAudioFormat::S16,
        }
    }
}

fn possible_backends() -> Vec<&'static str> {
    audio_backend::BACKENDS.iter().map(|b| b.0).collect()
}

fn deserialize_backend<'de, D>(d: D) -> Result<Option<String>, D::Error>
where D: Deserializer<'de>,
{
    let backend = String::deserialize(d)?;
    let possible = possible_backends();
    if possible.contains(&backend.as_str()) {
        Ok(Some(backend))
    } else {
        Err(de::Error::invalid_value(
            Unexpected::Str(&backend),
            &format!("a valid backend (available: {})", possible.join(", ")).as_str(),
        ))
    }
}

fn number_or_string<'de, D>(d: D) -> Result<Option<u8>, D::Error>
where D: Deserializer<'de>,
{
    let val = toml::Value::deserialize(d)?;
    let unexpected = match val {
        toml::Value::Integer(num) => {
            let n: u8 = num.try_into().map_err(de::Error::custom)?;
            return Ok(Some(n));
        }
        toml::Value::String(s) => {
            return u8::from_str(&s).map(Some)
                .inspect(|_| warn!("`initial_volume` should be a number, not a string"))
                .map_err(de::Error::custom);
        }
        toml::Value::Float(f) => Unexpected::Float(f),
        toml::Value::Boolean(b) => Unexpected::Bool(b),
        toml::Value::Datetime(_) => Unexpected::Other("datetime"),
        toml::Value::Array(_) => Unexpected::Seq,
        toml::Value::Table(_) => Unexpected::Map,
    };
    Err(de::Error::invalid_type(unexpected, &"number"))
}

#[derive(Debug, Default, Parser)]
#[command(version, about = "Spotify Connect daemon for Windows", long_about = None, args_conflicts_with_subcommands = true)]
pub struct CliConfig {
    /// Path to the config file to use
    #[arg(long, value_name = "PATH", global = true)]
    pub config_path: Option<PathBuf>,

    /// Print more verbose output (-v debug, -vv trace)
    #[arg(short, long, action = clap::ArgAction::Count, global = true)]
    pub verbose: u8,

    #[command(subcommand)]
    pub mode: Option<ExecutionMode>,

    #[command(flatten)]
    pub shared_config: SharedConfigValues,
}

#[derive(Debug, Subcommand)]
pub enum ExecutionMode {
    /// Run an interactive OAuth flow and cache the credentials
    #[command(visible_alias = "auth")]
    Authenticate {
        /// Local TCP port for the OAuth redirect.
        /// Defaults to 8898 to avoid clashing with OpenAI-compatible local LLM
        /// servers (LM Studio, Ollama, etc.) that probe `127.0.0.1:8000/v1/*`
        /// the moment a listener appears there — they steal the redirect and
        /// the auth flow aborts with "Auth code param not found".
        #[arg(long, default_value_t = 8898)]
        oauth_port: u16,
    },
    /// Register this binary as a Windows Service
    InstallService {
        /// Start the service automatically on boot (otherwise: manual start)
        #[arg(long)]
        auto_start: bool,
    },
    /// Remove the Windows Service registration
    UninstallService,
    /// Internal entry point used by the Service Control Manager (do not call directly)
    #[command(hide = true)]
    RunService,
}

#[derive(Clone, Default, Debug, Deserialize, PartialEq, Args)]
pub struct SharedConfigValues {
    /// A command run by cmd.exe whenever a player event fires
    #[arg(visible_alias = "onevent", long, value_name = "CMD")]
    #[serde(alias = "onevent")]
    on_song_change_hook: Option<String>,

    /// Cache directory for credentials and audio
    #[arg(long, short, value_name = "PATH", global = true)]
    cache_path: Option<PathBuf>,

    /// Maximum cache size in bytes
    #[arg(long, value_name = "BYTES")]
    max_cache_size: Option<u64>,

    /// Disable audio caching (credentials are still cached)
    #[arg(long, default_missing_value("true"), require_equals = true, num_args(0..=1), value_name = "BOOL")]
    no_audio_cache: Option<bool>,

    /// Audio backend (see `--help` for available)
    #[arg(long, short, value_parser = possible_backends())]
    #[serde(deserialize_with = "deserialize_backend", default)]
    backend: Option<String>,

    /// Volume controller to use
    #[arg(value_enum, long, visible_alias = "volume-control")]
    #[serde(alias = "volume-control")]
    volume_controller: Option<VolumeController>,

    /// Audio output device name (backend-specific). Omit for default
    #[arg(long)]
    device: Option<String>,

    /// Device name advertised over Spotify Connect
    #[arg(long, short)]
    device_name: Option<String>,

    /// Streaming bitrate
    #[arg(long, short = 'B', value_parser = bitrate_parser())]
    bitrate: Option<Bitrate>,

    /// Audio sample format
    #[arg(value_enum, long)]
    audio_format: Option<AudioFormat>,

    /// Initial volume, 0..=100
    #[arg(long)]
    #[serde(deserialize_with = "number_or_string", default)]
    initial_volume: Option<u8>,

    /// Enable per-song loudness normalisation
    #[arg(long, default_missing_value("true"), require_equals = true, num_args(0..=1), value_name = "BOOL")]
    volume_normalisation: Option<bool>,

    /// Custom pregain (dB) applied before the device
    #[arg(long)]
    normalisation_pregain: Option<f64>,

    /// Disable Spotify Connect zeroconf discovery
    #[arg(long, default_missing_value("true"), require_equals = true, num_args(0..=1), value_name = "BOOL")]
    disable_discovery: Option<bool>,

    /// TCP port for the zeroconf service (0 = ephemeral)
    #[arg(long)]
    zeroconf_port: Option<u16>,

    /// HTTP proxy URL for outbound Spotify traffic
    #[arg(long, value_name = "URL")]
    proxy: Option<String>,

    /// Device type shown to Spotify clients
    #[arg(value_enum, long)]
    device_type: Option<DeviceType>,

    /// Auto-play similar tracks when the queue ends
    #[arg(long, default_missing_value("true"), require_equals = true, num_args(0..=1), value_name = "BOOL")]
    #[serde(default)]
    autoplay: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
pub struct FileConfig {
    global: Option<SharedConfigValues>,
    #[serde(alias = "spotifyd")]
    spotifyd_win: Option<SharedConfigValues>,
}

impl FileConfig {
    pub fn get_merged_sections(self) -> Option<SharedConfigValues> {
        match (self.global, self.spotifyd_win) {
            (Some(global), Some(mut local)) => { local.merge_with(global); Some(local) }
            (g, l) => g.or(l),
        }
    }
}

#[derive(Copy, Clone)]
enum KnownConfigProblem { UsernamePassword, LinuxOnly }

fn get_known_config_problem(path: &serde_ignored::Path<'_>) -> Option<KnownConfigProblem> {
    const PROBLEMS: &[(KnownConfigProblem, &[&str])] = &[
        (KnownConfigProblem::LinuxOnly, &["control", "mixer", "use_mpris", "dbus_type"]),
        (KnownConfigProblem::UsernamePassword, &["username", "password", "username_cmd", "password_cmd", "use_keyring"]),
    ];
    if let serde_ignored::Path::Map { key, .. } = path {
        for (problem, keys) in PROBLEMS {
            if keys.contains(&key.as_str()) { return Some(*problem); }
        }
    }
    None
}

impl CliConfig {
    pub fn load_config_file_values(&mut self) -> Result<(), Report> {
        let path = match self.config_path.clone().or_else(get_config_file) {
            Some(p) => p,
            None => { info!("No config file specified. Running with defaults"); return Ok(()); }
        };
        info!("Loading config from {:?}", &path);

        let content = match fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) => { info!("Failed to read config: {e}"); return Ok(()); }
        };

        let toml_de = toml::Deserializer::parse(&content)?;
        let parsed: FileConfig = serde_ignored::deserialize(toml_de, |path| {
            match get_known_config_problem(&path) {
                Some(KnownConfigProblem::LinuxOnly) => {
                    warn!("Config key '{path}' ignored: applies only to Linux-only features (ALSA / D-Bus / MPRIS)");
                }
                Some(KnownConfigProblem::UsernamePassword) => {
                    warn!("Config key '{path}' ignored: username/password login is no longer supported by Spotify. Use `spotifyd-win authenticate`.");
                }
                None => warn!("Unknown config key '{path}' ignored"),
            }
        })?;
        if let Some(merged) = parsed.get_merged_sections() {
            self.shared_config.merge_with(merged);
        }
        Ok(())
    }
}

impl SharedConfigValues {
    pub fn get_cache(&self, for_oauth: bool) -> color_eyre::Result<Cache> {
        let cache_path = self.cache_path.as_deref().map(Cow::Borrowed).or_else(|| {
            ProjectDirs::from("", "", APP_NAME).map(|d| Cow::Owned(d.cache_dir().to_path_buf()))
        });
        let Some(cache_path) = cache_path else {
            bail!("Failed to determine cache directory; pass --cache-path manually");
        };
        if for_oauth {
            let mut p = cache_path.into_owned();
            p.push("oauth");
            Cache::new(Some(p), None, None, None)
        } else {
            let audio_cache = !self.no_audio_cache.unwrap_or(false);
            let mut creds_path = cache_path.to_path_buf();
            creds_path.push("zeroconf");
            Cache::new(
                Some(creds_path.as_path()),
                Some(cache_path.as_ref()),
                audio_cache.then_some(cache_path.as_ref()),
                self.max_cache_size,
            )
        }.wrap_err("Failed to initialise cache")
    }

    pub fn proxy_url(&self) -> Option<Url> {
        match &self.proxy {
            Some(s) => match Url::parse(s) {
                Ok(u) if u.scheme() == "http" => Some(u),
                Ok(_) => { error!("Only HTTP proxies are supported"); None }
                Err(e) => { error!("Invalid proxy URL: {e}"); None }
            },
            None => { debug!("No proxy specified"); None }
        }
    }

    pub fn merge_with(&mut self, mut other: SharedConfigValues) {
        macro_rules! merge {
            ($a:expr; and $b:expr => {$($x:ident),+}) => {
                $($a.$x = $a.$x.take().or_else(|| $b.$x.take());)+
            }
        }
        merge!(self; and other => {
            backend, volume_normalisation, normalisation_pregain, bitrate, initial_volume,
            device_name, device, volume_controller, cache_path, no_audio_cache,
            on_song_change_hook, disable_discovery, zeroconf_port, proxy, device_type,
            max_cache_size, audio_format, autoplay
        });
    }
}

pub(crate) fn get_config_file() -> Option<PathBuf> {
    let dirs = ProjectDirs::from("", "", APP_NAME)?;
    let mut path = dirs.config_dir().to_path_buf();
    path.push(CONFIG_FILE_NAME);
    path.exists().then_some(path)
}

fn device_id(name: &str) -> String {
    hex::encode(Sha1::digest(name.as_bytes()))
}

pub(crate) struct SpotifydConfig {
    pub(crate) cache: Option<Cache>,
    pub(crate) oauth_cache: Option<Cache>,
    pub(crate) backend: Option<String>,
    pub(crate) audio_device: Option<String>,
    pub(crate) audio_format: LSAudioFormat,
    pub(crate) volume_controller: VolumeController,
    pub(crate) initial_volume: u16,
    pub(crate) device_name: String,
    pub(crate) player_config: PlayerConfig,
    pub(crate) session_config: SessionConfig,
    pub(crate) onevent: Option<String>,
    pub(crate) discovery: bool,
    pub(crate) zeroconf_port: Option<u16>,
    pub(crate) device_type: LSDeviceType,
}

pub(crate) fn get_internal_config(config: CliConfig) -> SpotifydConfig {
    let (cache, oauth_cache) = match (
        config.shared_config.get_cache(false),
        config.shared_config.get_cache(true),
    ) {
        (Ok(c), Ok(o)) => (Some(c), Some(o)),
        (a, b) => {
            let err = a.or(b).map(|_| ()).unwrap_err();
            warn!("{err}");
            (None, None)
        }
    };
    let proxy_url = config.shared_config.proxy_url();

    let bitrate: LSBitrate = config.shared_config.bitrate.unwrap_or(Bitrate::Bitrate160).into();
    let audio_format: LSAudioFormat = config.shared_config.audio_format.unwrap_or(AudioFormat::S16).into();
    let volume_controller = config.shared_config.volume_controller.unwrap_or(VolumeController::SoftVolume);

    let default_initial_volume = 90;
    let initial_volume: u16 = config.shared_config.initial_volume
        .filter(|v| if (0..=100).contains(v) { true } else { warn!("initial_volume must be 0..=100"); false })
        .map(|v| (v as i32 * (u16::MAX as i32) / 100) as u16)
        .unwrap_or((default_initial_volume * (u16::MAX as i32) / 100) as u16);

    let device_name = config.shared_config.device_name
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("{}@{}", "spotifyd-win", gethostname().to_string_lossy()));

    let device_id = device_id(&device_name);
    let normalisation_pregain = config.shared_config.normalisation_pregain.unwrap_or(0.0);
    let device_type = config.shared_config.device_type.unwrap_or(DeviceType::Speaker).into();

    let ditherer: Option<DithererBuilder> = match audio_format {
        LSAudioFormat::S16 | LSAudioFormat::S24 | LSAudioFormat::S24_3 => Some(mk_ditherer::<TriangularDitherer>),
        _ => None,
    };

    let pc = PlayerConfig {
        bitrate,
        normalisation: config.shared_config.volume_normalisation.unwrap_or(false),
        normalisation_pregain_db: normalisation_pregain,
        gapless: true,
        ditherer,
        ..Default::default()
    };

    SpotifydConfig {
        cache,
        oauth_cache,
        backend: config.shared_config.backend,
        audio_device: config.shared_config.device,
        audio_format,
        volume_controller,
        initial_volume,
        device_name,
        player_config: pc,
        session_config: SessionConfig {
            autoplay: config.shared_config.autoplay,
            device_id,
            proxy: proxy_url,
            ap_port: Some(443),
            ..Default::default()
        },
        onevent: config.shared_config.on_song_change_hook,
        discovery: !config.shared_config.disable_discovery.unwrap_or(false),
        zeroconf_port: config.shared_config.zeroconf_port,
        device_type,
    }
}

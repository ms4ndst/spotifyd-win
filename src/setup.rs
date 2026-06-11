use crate::{
    config,
    main_loop::{self, CredentialsProvider},
    utils::Backoff,
};
use color_eyre::{Section, eyre::eyre};
use futures::StreamExt as _;
use librespot_playback::{
    audio_backend,
    mixer::{self, Mixer, MixerConfig},
};
use log::{debug, error, info};
use std::{sync::Arc, thread};

pub(crate) fn initial_state(
    config: config::SpotifydConfig,
) -> color_eyre::Result<main_loop::MainLoop> {
    let mixer: Arc<dyn Mixer> = match config.volume_controller {
        config::VolumeController::None => {
            info!("Using no volume controller.");
            Arc::new(crate::no_mixer::NoMixer)
        }
        config::VolumeController::SoftVolume => {
            info!("Using software volume controller.");
            let mixer = mixer::softmixer::SoftMixer::open(MixerConfig::default())
                .expect("SoftMixer::open never fails");
            Arc::new(mixer)
        }
    };

    let player_config = config.player_config;
    let session_config = config.session_config;
    let backend = config.backend.clone();
    let zeroconf_port = config.zeroconf_port.unwrap_or(0);

    let creds = if let Some(c) = config.oauth_cache.as_ref().and_then(|c| c.credentials()) {
        info!("OAuth login as user {}.", c.username.as_deref().unwrap_or("unknown"));
        Some(c)
    } else if let Some(c) = config.cache.as_ref().and_then(|c| c.credentials()) {
        info!("Restoring previous login as user {}.", c.username.as_deref().unwrap_or("unknown"));
        Some(c)
    } else {
        None
    };

    let discovery = if config.discovery {
        info!("Starting zeroconf server.");
        debug!("Using device id '{}'", session_config.device_id);
        let mut retry_backoff = Backoff::default();
        loop {
            match librespot_discovery::Discovery::builder(
                session_config.device_id.clone(),
                session_config.client_id.clone(),
            )
            .name(config.device_name.clone())
            .device_type(config.device_type)
            .port(zeroconf_port)
            .launch()
            {
                Ok(stream) => break Some(stream),
                Err(err) => {
                    error!("failed to enable discovery: {err}");
                    let Ok(backoff) = retry_backoff.next_backoff() else {
                        error!("max retries exceeded");
                        break None;
                    };
                    info!("retrying discovery in {}s", backoff.as_secs());
                    thread::sleep(backoff);
                    info!("retry {}/{}", retry_backoff.retries(), retry_backoff.max_retries());
                }
            }
        }
    } else { None };

    let credentials_provider = match (discovery, creds) {
        (Some(stream), creds) => CredentialsProvider::Discovery { stream: stream.peekable(), last_credentials: creds },
        (None, Some(creds)) => CredentialsProvider::CredentialsOnly(creds),
        (None, None) => {
            return Err(eyre!("Discovery unavailable and no credentials found.")
                .with_suggestion(|| "Enable discovery or run `spotifyd-win authenticate` first."));
        }
    };

    let backend = audio_backend::find(backend).expect("available backends should match ours");

    Ok(main_loop::MainLoop {
        credentials_provider,
        mixer,
        session_config,
        cache: config.cache,
        audio_device: config.audio_device,
        audio_format: config.audio_format,
        player_config,
        backend,
        initial_volume: config.initial_volume,
        disable_volume: false,
        device_type: config.device_type,
        device_name: config.device_name,
        player_event_program: config.onevent,
    })
}

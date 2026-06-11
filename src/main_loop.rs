use crate::process::spawn_program_on_event;
use crate::utils::Backoff;
use color_eyre::eyre::{self, Context};
use futures::{
    self, Future, FutureExt, StreamExt,
    future::{self, Fuse, FusedFuture},
    stream::Peekable,
};
use librespot_connect::{ConnectConfig, Spirc};
use librespot_core::{
    Error, SessionConfig, authentication::Credentials, cache::Cache, config::DeviceType,
    session::Session,
};
use librespot_discovery::Discovery;
use librespot_playback::{
    audio_backend::Sink,
    config::{AudioFormat, PlayerConfig},
    mixer::Mixer,
    player::Player,
};
use log::{error, info};
use std::pin::Pin;
use std::sync::Arc;

pub(crate) enum CredentialsProvider {
    Discovery {
        stream: Peekable<Discovery>,
        last_credentials: Option<Credentials>,
    },
    CredentialsOnly(Credentials),
}

impl CredentialsProvider {
    async fn get_credentials(&mut self) -> Credentials {
        match self {
            CredentialsProvider::Discovery { stream, last_credentials } => {
                let new_creds = match last_credentials.take() {
                    Some(c) => stream.next().now_or_never().flatten().unwrap_or(c),
                    None => stream.next().await.unwrap(),
                };
                *last_credentials = Some(new_creds.clone());
                new_creds
            }
            CredentialsProvider::CredentialsOnly(c) => c.clone(),
        }
    }

    async fn incoming_connection(&mut self) {
        match self {
            CredentialsProvider::Discovery { stream, .. } => {
                let peeked = Pin::new(stream).peek().await;
                if peeked.is_none() { future::pending().await }
            }
            _ => future::pending().await,
        }
    }
}

pub(crate) struct MainLoop {
    pub(crate) session_config: SessionConfig,
    pub(crate) player_config: PlayerConfig,
    pub(crate) cache: Option<Cache>,
    pub(crate) mixer: Arc<dyn Mixer>,
    pub(crate) backend: fn(Option<String>, AudioFormat) -> Box<dyn Sink>,
    pub(crate) audio_device: Option<String>,
    pub(crate) audio_format: AudioFormat,
    pub(crate) disable_volume: bool,
    pub(crate) initial_volume: u16,
    pub(crate) device_type: DeviceType,
    pub(crate) device_name: String,
    pub(crate) player_event_program: Option<String>,
    pub(crate) credentials_provider: CredentialsProvider,
}

struct ConnectionInfo<SpircTask: Future<Output = ()>> {
    spirc: Spirc,
    player: Arc<Player>,
    spirc_task: SpircTask,
}

impl MainLoop {
    async fn get_connection(&mut self) -> Result<ConnectionInfo<impl Future<Output = ()> + use<>>, Error> {
        let creds = self.credentials_provider.get_credentials().await;
        let mut connection_backoff = Backoff::default();
        loop {
            let session = Session::new(self.session_config.clone(), self.cache.clone());
            let player = {
                let audio_device = self.audio_device.clone();
                let audio_format = self.audio_format;
                let backend = self.backend;
                Player::new(
                    self.player_config.clone(),
                    session.clone(),
                    self.mixer.get_soft_volume(),
                    move || backend(audio_device, audio_format),
                )
            };
            match Spirc::new(
                ConnectConfig {
                    name: self.device_name.clone(),
                    device_type: self.device_type,
                    initial_volume: self.initial_volume,
                    disable_volume: self.disable_volume,
                    ..ConnectConfig::default()
                },
                session.clone(),
                creds.clone(),
                player.clone(),
                self.mixer.clone(),
            ).await {
                Ok((spirc, spirc_task)) => {
                    break Ok(ConnectionInfo { spirc, player, spirc_task });
                }
                Err(err) => {
                    let Ok(backoff) = connection_backoff.next_backoff() else { break Err(err); };
                    error!("connection to spotify failed: {err}");
                    info!("retrying in {}s (retry {}/{})", backoff.as_secs(),
                        connection_backoff.retries(), connection_backoff.max_retries());
                    tokio::time::sleep(backoff).await;
                }
            }
        }
    }

    /// Run the main loop until `shutdown` resolves.
    ///
    /// On Windows we use this to bridge two shutdown sources:
    /// foreground Ctrl-C and the Windows SCM stop signal.
    pub(crate) async fn run<F>(mut self, shutdown: F) -> eyre::Result<()>
    where F: Future<Output = ()>,
    {
        tokio::pin!(shutdown);

        let mainloop_result: eyre::Result<()> = 'mainloop: loop {
            let connection = tokio::select!(
                _ = &mut shutdown => { break 'mainloop Ok(()); }
                connection = self.get_connection() => match connection {
                    Ok(c) => c,
                    Err(err) => break 'mainloop Err(err).wrap_err("failed to connect to spotify"),
                }
            );

            let spirc_task = connection.spirc_task;
            tokio::pin!(spirc_task);
            let shared_spirc = Arc::new(connection.spirc);

            let mut running_event_program = Box::pin(Fuse::terminated());
            let mut event_channel = connection.player.get_player_event_channel();

            loop {
                tokio::select!(
                    _ = self.credentials_provider.incoming_connection() => {
                        let _ = shared_spirc.shutdown();
                        let _ = (&mut spirc_task).await;
                        break;
                    }
                    _ = &mut shutdown => {
                        let _ = shared_spirc.shutdown();
                        let _ = (&mut spirc_task).await;
                        break 'mainloop Ok(());
                    }
                    _ = &mut spirc_task => { break; }
                    event = event_channel.recv(), if running_event_program.is_terminated() => {
                        let event = event.unwrap();
                        if let Some(ref cmd) = self.player_event_program {
                            match spawn_program_on_event(cmd, event) {
                                Ok(child) => running_event_program = Box::pin(child.wait().fuse()),
                                Err(e) => error!("{e}"),
                            }
                        }
                    }
                    result = &mut running_event_program, if !running_event_program.is_terminated() => {
                        match result { Ok(_) => (), Err(e) => error!("{e}") }
                    }
                )
            }
        };

        if let CredentialsProvider::Discovery { stream, .. } = self.credentials_provider {
            let _ = stream.into_inner().shutdown().await;
        }
        mainloop_result
    }
}

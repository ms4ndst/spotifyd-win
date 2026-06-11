use crate::error::Error;
use librespot_metadata::audio::AudioItem;
use librespot_playback::player::PlayerEvent;
use log::info;

use std::{collections::HashMap, process::Stdio};
use tokio::{
    io::{self, AsyncWriteExt},
    process::{self, Command},
};

/// Spawn `cmd` via `cmd.exe /C` on Windows, exporting event-specific env vars.
fn spawn_program(cmd: &str, env: HashMap<&str, String>) -> Result<Child, Error> {
    info!("Running {cmd:?} via cmd.exe with env {env:?}");
    let inner = Command::new("cmd.exe")
        .arg("/C")
        .arg(cmd)
        .envs(env.iter())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| Error::subprocess_with_err(cmd, e))?;
    Ok(Child { cmd: cmd.to_string(), child: inner })
}

fn audio_item_to_env(audio_item: Box<AudioItem>, env: &mut HashMap<&str, String>) {
    env.insert("TRACK_ID", audio_item.track_id.to_id());
    env.insert("TRACK_NAME", audio_item.name);
    env.insert("TRACK_DURATION", audio_item.duration_ms.to_string());
    if let Some(cover) = audio_item.covers.into_iter().max_by_key(|c| c.width) {
        env.insert("TRACK_COVER", cover.url);
    }
}

pub(crate) fn spawn_program_on_event(cmd: &str, event: PlayerEvent) -> Result<Child, Error> {
    let mut env = HashMap::new();
    match event {
        PlayerEvent::TrackChanged { audio_item } => {
            env.insert("PLAYER_EVENT", "change".to_string());
            audio_item_to_env(audio_item, &mut env);
        }
        PlayerEvent::Playing { track_id, play_request_id, position_ms } => {
            env.insert("PLAYER_EVENT", "start".to_string());
            env.insert("TRACK_ID", track_id.to_id());
            env.insert("PLAY_REQUEST_ID", play_request_id.to_string());
            env.insert("POSITION_MS", position_ms.to_string());
        }
        PlayerEvent::Stopped { track_id, play_request_id } => {
            env.insert("PLAYER_EVENT", "stop".to_string());
            env.insert("TRACK_ID", track_id.to_id());
            env.insert("PLAY_REQUEST_ID", play_request_id.to_string());
        }
        PlayerEvent::Loading { track_id, play_request_id, position_ms } => {
            env.insert("PLAYER_EVENT", "load".to_string());
            env.insert("TRACK_ID", track_id.to_id());
            env.insert("PLAY_REQUEST_ID", play_request_id.to_string());
            env.insert("POSITION_MS", position_ms.to_string());
        }
        PlayerEvent::Paused { track_id, play_request_id, position_ms } => {
            env.insert("PLAYER_EVENT", "pause".to_string());
            env.insert("TRACK_ID", track_id.to_id());
            env.insert("PLAY_REQUEST_ID", play_request_id.to_string());
            env.insert("POSITION_MS", position_ms.to_string());
        }
        PlayerEvent::TimeToPreloadNextTrack { track_id, play_request_id } => {
            env.insert("PLAYER_EVENT", "preload".to_string());
            env.insert("TRACK_ID", track_id.to_id());
            env.insert("PLAY_REQUEST_ID", play_request_id.to_string());
        }
        PlayerEvent::EndOfTrack { track_id, play_request_id } => {
            env.insert("PLAYER_EVENT", "endoftrack".to_string());
            env.insert("TRACK_ID", track_id.to_id());
            env.insert("PLAY_REQUEST_ID", play_request_id.to_string());
        }
        PlayerEvent::VolumeChanged { volume } => {
            env.insert("PLAYER_EVENT", "volumeset".to_string());
            env.insert("VOLUME", volume.to_string());
        }
        PlayerEvent::Unavailable { play_request_id, track_id } => {
            env.insert("PLAYER_EVENT", "unavailable".to_string());
            env.insert("TRACK_ID", track_id.to_id());
            env.insert("PLAY_REQUEST_ID", play_request_id.to_string());
        }
        PlayerEvent::Preloading { track_id } => {
            env.insert("PLAYER_EVENT", "preloading".to_string());
            env.insert("TRACK_ID", track_id.to_id());
        }
        PlayerEvent::PositionCorrection { play_request_id, track_id, position_ms } => {
            env.insert("PLAYER_EVENT", "positioncorrection".to_string());
            env.insert("TRACK_ID", track_id.to_id());
            env.insert("POSITION_MS", position_ms.to_string());
            env.insert("PLAY_REQUEST_ID", play_request_id.to_string());
        }
        PlayerEvent::Seeked { play_request_id, track_id, position_ms } => {
            env.insert("PLAYER_EVENT", "seeked".to_string());
            env.insert("TRACK_ID", track_id.to_id());
            env.insert("POSITION_MS", position_ms.to_string());
            env.insert("PLAY_REQUEST_ID", play_request_id.to_string());
        }
        PlayerEvent::PlayRequestIdChanged { play_request_id } => {
            env.insert("PLAYER_EVENT", "playrequestid_changed".to_string());
            env.insert("PLAY_REQUEST_ID", play_request_id.to_string());
        }
        PlayerEvent::SessionConnected { connection_id, user_name } => {
            env.insert("PLAYER_EVENT", "sessionconnected".to_string());
            env.insert("USERNAME", user_name);
            env.insert("CONNECTION_ID", connection_id);
        }
        PlayerEvent::SessionDisconnected { connection_id, user_name } => {
            env.insert("PLAYER_EVENT", "sessiondisconnected".to_string());
            env.insert("USERNAME", user_name);
            env.insert("CONNECTION_ID", connection_id);
        }
        PlayerEvent::SessionClientChanged { client_id, client_name, client_brand_name, client_model_name } => {
            env.insert("PLAYER_EVENT", "clientchanged".to_string());
            env.insert("CLIENT_ID", client_id);
            env.insert("CLIENT_NAME", client_name);
            env.insert("CLIENT_BRAND", client_brand_name);
            env.insert("CLIENT_MODEL", client_model_name);
        }
        PlayerEvent::ShuffleChanged { shuffle } => {
            env.insert("PLAYER_EVENT", "shuffle_changed".to_string());
            env.insert("SHUFFLE", shuffle.to_string());
        }
        PlayerEvent::RepeatChanged { context, track } => {
            env.insert("PLAYER_EVENT", "repeat_changed".to_string());
            let val = match context {
                true => match track { true => "track", false => "all" },
                false => "none",
            }.to_string();
            env.insert("REPEAT", val);
        }
        PlayerEvent::AutoPlayChanged { auto_play } => {
            env.insert("PLAYER_EVENT", "autoplay_changed".to_string());
            env.insert("AUTOPLAY", auto_play.to_string());
        }
        PlayerEvent::FilterExplicitContentChanged { filter } => {
            env.insert("PLAYER_EVENT", "filterexplicit_changed".to_string());
            env.insert("FILTEREXPLICIT", filter.to_string());
        }
        PlayerEvent::PositionChanged { play_request_id, position_ms, track_id } => {
            env.insert("PLAYER_EVENT", "position_changed".to_string());
            env.insert("TRACK_ID", track_id.to_id());
            env.insert("POSITION_MS", position_ms.to_string());
            env.insert("PLAY_REQUEST_ID", play_request_id.to_string());
        }
        // Catch any variants added by future librespot releases. We don't know
        // what env vars are useful, so just surface the event name and let the
        // hook decide.
        other => {
            env.insert("PLAYER_EVENT", format!("{other:?}").chars().take_while(|c| c.is_alphanumeric()).collect());
        }
    }
    spawn_program(cmd, env)
}

pub(crate) struct Child {
    cmd: String,
    child: process::Child,
}

impl Child {
    pub(crate) async fn wait(self) -> Result<(), Error> {
        let Child { cmd, child } = self;
        let output = child.wait_with_output().await
            .map_err(|e| Error::subprocess_with_err(&cmd, e))?;
        if output.status.success() {
            let mut stdout = io::stdout();
            stdout.write_all(&output.stdout).await.map_err(|e| Error::subprocess_with_err(&cmd, e))?;
            stdout.flush().await.map_err(|e| Error::subprocess_with_err(&cmd, e))?;
            Ok(())
        } else {
            let err = match String::from_utf8(output.stderr) {
                Ok(s) => Error::subprocess_with_str(&cmd, &s),
                Err(_) => Error::subprocess(&cmd),
            };
            Err(err)
        }
    }
}

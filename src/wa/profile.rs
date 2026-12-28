use std::sync::Arc;

use async_channel::Sender as ChannelSender;
use whatsapp_rust::prelude::Client;
use whatsapp_rust::{
    AppStateResyncMode, ProfileError, PushNameOutcome, TextStatusExpiry, WAPatchName,
};

use super::info::about;
use super::{
    Inbound, Shared, UNNAMED, ensure_private_cache_dir, fetch_avatar, media_dir, report,
    store_locally,
};
use crate::db;

pub enum ProfileRequest {
    Load,
    Name(String),
    About {
        about: String,
        previous: Option<String>,
    },
    Picture {
        jpeg: Vec<u8>,
        previous: Option<String>,
    },
    RemovePicture {
        previous: Option<String>,
    },
}

pub enum ProfileAnswer {
    Loaded(Option<String>),
    About(Option<String>),
    Picture(Option<String>),
}

pub(super) fn run(
    request: ProfileRequest,
    client: &Arc<Client>,
    state: &Shared,
    inbound: &ChannelSender<Inbound>,
) {
    tokio::spawn(serve(
        request,
        client.clone(),
        state.clone(),
        inbound.clone(),
    ));
}

async fn serve(
    request: ProfileRequest,
    client: Arc<Client>,
    state: Shared,
    inbound: ChannelSender<Inbound>,
) {
    match request {
        ProfileRequest::Load => load(&client, &inbound).await,
        ProfileRequest::Name(name) => set_name(&client, &state, &inbound, &name).await,
        ProfileRequest::About { about, previous } => {
            if let Err(error) = set_about(&client, &about).await {
                report(
                    &inbound,
                    format!("Could not change your about text: {error}"),
                )
                .await;
                answer(&inbound, ProfileAnswer::About(previous)).await;
            }
        }
        ProfileRequest::Picture { jpeg, previous } => {
            let shown = write_picture(&jpeg);
            if let Some(path) = &shown {
                answer(&inbound, ProfileAnswer::Picture(Some(path.clone()))).await;
            }
            match client.profile().set_profile_picture(jpeg).await {
                Ok(_) => {}
                Err(error) => {
                    report(&inbound, format!("Could not change your picture: {error}")).await;
                    answer(&inbound, ProfileAnswer::Picture(previous)).await;
                    if let Some(path) = shown {
                        std::fs::remove_file(path).ok();
                    }
                }
            }
        }
        ProfileRequest::RemovePicture { previous } => {
            if let Err(error) = client.profile().remove_profile_picture().await {
                report(&inbound, format!("Could not remove your picture: {error}")).await;
                answer(&inbound, ProfileAnswer::Picture(previous)).await;
            }
        }
    }
}

async fn answer(inbound: &ChannelSender<Inbound>, answer: ProfileAnswer) {
    inbound.send(Inbound::Profile(answer)).await.ok();
}

async fn load(client: &Arc<Client>, inbound: &ChannelSender<Inbound>) {
    let Some(me) = client.pn().map(|me| me.to_non_ad()) else {
        answer(inbound, ProfileAnswer::Loaded(None)).await;
        return;
    };
    let address = me.to_string();
    let text = about(client, &address)
        .await
        .map_err(|error| log::error!("could not load your about text: {error}"))
        .ok();
    answer(inbound, ProfileAnswer::Loaded(text)).await;
    let folder = media_dir().with_file_name("avatars");
    if let Err(error) = ensure_private_cache_dir(&folder) {
        log::error!("could not secure the avatar cache: {error}");
        return;
    }
    if let Ok(path) = fetch_avatar(client, &me, folder, &address).await {
        answer(inbound, ProfileAnswer::Picture(path)).await;
    }
}

async fn set_name(
    client: &Arc<Client>,
    state: &Shared,
    inbound: &ChannelSender<Inbound>,
    name: &str,
) {
    match client.profile().set_push_name(name).await {
        Ok(outcome) => {
            remember_name(state, name);
            if !matches!(outcome, PushNameOutcome::Synced) {
                let problem = "Your new name is not on your phone yet. Save it again in a moment.";
                report(inbound, problem.to_string()).await;
            }
        }
        Err(error) => report(inbound, format!("Could not change your name: {error}")).await,
    }
    let current = client.push_name();
    let current = if current == UNNAMED {
        String::new()
    } else {
        current
    };
    inbound.send(Inbound::Me(current)).await.ok();
}

async fn set_about(client: &Arc<Client>, about: &str) -> Result<(), ProfileError> {
    let profile = client.profile();
    if about.is_empty() {
        profile.clear_text_status().await?;
    } else {
        profile
            .set_text_status(about, None, TextStatusExpiry::Never)
            .await?;
    }
    // Phones no longer show this older field, but it is the one Kwebbol can read back.
    if let Err(error) = profile.set_status_text(about).await {
        log::error!("could not keep the older about text in step: {error}");
    }
    Ok(())
}

fn write_picture(jpeg: &[u8]) -> Option<String> {
    let name = format!("me{}.jpg", chrono::Local::now().timestamp_micros());
    let file = media_dir().with_file_name("avatars").join(name);
    let key = crate::security::data_key().ok()?;
    crate::security::write_media_file(&file, jpeg, &key)
        .map_err(|error| log::error!("could not keep your picture: {error}"))
        .ok()?;
    Some(file.to_string_lossy().to_string())
}

pub(super) fn remember_name(state: &Shared, name: &str) {
    if let Err(error) = store_locally(state, |db| db::set_meta(db, "my_name", name)) {
        log::error!("could not save your name: {error}");
    }
}

pub(super) fn name_missing(state: &Shared) -> bool {
    state.with(|state| {
        db::meta(&state.db, "my_name").is_none() && db::meta(&state.db, "name_asked").is_none()
    })
}

// Earlier versions replaced the stored name on every start, so WhatsApp is asked for it once.
pub(super) async fn recover_name(client: Arc<Client>, state: Shared) {
    let asked = client
        .resync_app_state([WAPatchName::CriticalBlock], AppStateResyncMode::Snapshot)
        .await;
    match asked {
        Ok(synced) if synced.all_synced() => {
            if let Err(error) = store_locally(&state, |db| db::set_meta(db, "name_asked", "1")) {
                log::error!("could not remember that your name was asked for: {error}");
            }
        }
        Ok(_) => log::error!("could not get your name yet, asking again after a reconnect"),
        Err(error) => log::error!("could not get your name: {error}"),
    }
}

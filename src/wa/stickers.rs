use std::path::PathBuf;
use std::sync::Arc;

use async_channel::Sender as ChannelSender;
use gpui_kit::SharedString;
use whatsapp_rust::UploadOptions;
use whatsapp_rust::download::{DownloadLimits, DownloadParams, MediaType};
use whatsapp_rust::prelude::*;
use whatsapp_rust::schemas;
use whatsapp_rust::types::events::{FavoriteStickerUpdate, RemoveRecentStickerUpdate};

use super::{
    Inbound, QuoteTarget, Shared, download, ensure_private_cache_dir, media_dir, outgoing, quote_context,
    record_sent, report, store_locally, stored_quote, with_chat_timer,
};
use crate::db::MediaKeys;
use crate::model::{Attachment, Media, MessageId, Transfer};
use crate::stickers::{self, Sticker, StickerFile};

pub enum StickerRequest {
    Send {
        chat: String,
        path: String,
        local: MessageId,
        quote: Option<QuoteTarget>,
    },
    SendMessage {
        chat: String,
        from: String,
        wire_id: String,
        local: MessageId,
    },
    Keep {
        chat: String,
        wire_id: String,
        favorite: bool,
    },
    Favorite {
        sha: Vec<u8>,
        favorite: bool,
    },
    Fetch,
}

pub(super) async fn run(
    request: StickerRequest,
    client: &Arc<Client>,
    state: &Shared,
    inbound: &ChannelSender<Inbound>,
) {
    match request {
        StickerRequest::Send { chat, path, local, quote } => {
            send(client, state, inbound, chat, Some(path), local, quote).await;
        }
        StickerRequest::SendMessage {
            chat,
            from,
            wire_id,
            local,
        } => {
            let path = downloaded(client, state, inbound, from, wire_id).await;
            send(client, state, inbound, chat, path, local, None).await;
        }
        StickerRequest::Keep {
            chat,
            wire_id,
            favorite,
        } => {
            let sha = state.with(|state| {
                stickers::keep_message_sticker(&state.db, &chat, &wire_id)
                    .ok()
                    .flatten()
            });
            let Some(sha) = sha else {
                report(
                    inbound,
                    "Could not save the sticker. Your phone did not share its file.".to_string(),
                )
                .await;
                return;
            };
            change_favorite(client, state, inbound, &sha, favorite).await;
            if let Some(path) = downloaded(client, state, inbound, chat, wire_id).await {
                keep_path(state, &sha, &path);
                inbound.send(Inbound::Stickers).await.ok();
            }
        }
        StickerRequest::Favorite { sha, favorite } => {
            change_favorite(client, state, inbound, &sha, favorite).await;
        }
        StickerRequest::Fetch => {
            let (client, state, inbound) = (client.clone(), state.clone(), inbound.clone());
            tokio::spawn(async move {
                fetch_missing(&client, &state, &inbound).await;
            });
        }
    }
}

async fn downloaded(
    client: &Arc<Client>,
    state: &Shared,
    inbound: &ChannelSender<Inbound>,
    chat: String,
    wire_id: String,
) -> Option<String> {
    let path = download(client, state, &chat, &wire_id, None).await;
    inbound
        .send(Inbound::Downloaded {
            chat,
            wire_id,
            path: path.clone(),
        })
        .await
        .ok();
    path
}

fn keep_path(state: &Shared, sha: &[u8], path: &str) {
    if let Err(error) = store_locally(state, |db| stickers::set_sticker_path(db, sha, path)) {
        log::error!("could not keep a sticker file: {error}");
    }
}

async fn send(
    client: &Arc<Client>,
    state: &Shared,
    inbound: &ChannelSender<Inbound>,
    chat: String,
    path: Option<String>,
    local: MessageId,
    quote: Option<QuoteTarget>,
) {
    let sent_at = chrono::Local::now().timestamp();
    let sent = match &path {
        Some(path) => deliver(client, state, inbound, &chat, path, quote.as_ref(), sent_at).await,
        None => Err("its file could not be downloaded".to_string()),
    };
    if let Err(problem) = &sent {
        report(inbound, format!("Could not send the sticker: {problem}")).await;
    }
    let wire_id = sent.ok();
    inbound
        .send(Inbound::SendResult {
            chat: chat.clone(),
            local,
            wire_id: wire_id.clone(),
            sent_at,
        })
        .await
        .ok();
    if let Some(wire_id) = wire_id {
        inbound
            .send(Inbound::Downloaded {
                chat,
                wire_id,
                path,
            })
            .await
            .ok();
    }
    inbound.send(Inbound::Stickers).await.ok();
}

async fn deliver(
    client: &Arc<Client>,
    state: &Shared,
    inbound: &ChannelSender<Inbound>,
    chat: &str,
    path: &str,
    quote: Option<&QuoteTarget>,
    sent_at: i64,
) -> Result<String, String> {
    let jid = chat.parse::<Jid>().map_err(|error| error.to_string())?;
    let key = crate::security::data_key().map_err(|error| error.to_string())?;
    let file = PathBuf::from(path);
    let data = tokio::task::spawn_blocking(move || crate::security::read_media_file(&file, &key))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())?;
    if !stickers::is_webp(&data) {
        return Err("this kind of sticker can only be sent from your phone".to_string());
    }
    let (width, height) = image::load_from_memory(&data)
        .map(|picture| (picture.width(), picture.height()))
        .unwrap_or((512, 512));
    let animated = data.windows(4).any(|chunk| chunk == b"ANIM");
    let upload = client
        .upload(data, MediaType::Sticker, UploadOptions::default())
        .await
        .map_err(|error| error.to_string())?;
    let mut sticker = wa::message::StickerMessage::default();
    sticker.url = Some(upload.url.clone());
    sticker.direct_path = Some(upload.direct_path.clone());
    sticker.media_key = Some(upload.media_key.to_vec());
    sticker.file_sha256 = Some(upload.file_sha256.to_vec());
    sticker.file_enc_sha256 = Some(upload.file_enc_sha256.to_vec());
    sticker.file_length = Some(upload.file_length);
    sticker.media_key_timestamp = Some(upload.media_key_timestamp);
    sticker.mimetype = Some("image/webp".to_string());
    sticker.width = Some(width);
    sticker.height = Some(height);
    sticker.is_animated = Some(animated);
    let me = state.with(|state| state.me.clone());
    if let Some(quote) = quote {
        sticker.context_info = MessageField::some(quote_context(quote, &me));
    }
    let shown = quote.map(|quote| stored_quote(state, quote, &me));
    let mut message = wa::Message::default();
    message.sticker_message = MessageField::some(sticker);
    with_chat_timer(state, chat, &mut message);
    let sent = client
        .send_message(jid, message)
        .await
        .map_err(|error| error.to_string())?;
    let id = sent.message_id.to_string();
    let file = StickerFile {
        sha: upload.file_sha256.to_vec(),
        direct_path: upload.direct_path.clone(),
        media_key: upload.media_key.to_vec(),
        enc_sha: Some(upload.file_enc_sha256.to_vec()),
        length: upload.file_length,
        mime: "image/webp".to_string(),
        width,
        height,
    };
    let keys = MediaKeys {
        direct_path: file.direct_path.clone(),
        media_key: file.media_key.clone(),
        sha: file.sha.clone(),
        enc: file.enc_sha.clone(),
        len: file.length,
        kind: "sticker".to_string(),
        mime: file.mime.clone(),
    };
    let attachment = Attachment {
        width,
        height,
        thumb: None,
        path: Some(path.to_string().into()),
        transfer: Transfer::Idle,
    };
    let mut stored = outgoing(
        &id,
        sent_at,
        SharedString::default(),
        Media::Sticker,
        Some(attachment),
    );
    stored.quote = shown;
    if let Err(error) = record_sent(state, chat, stored, Some(keys), None, sent_at) {
        report(
            inbound,
            format!("Sticker sent but could not be saved locally: {error}"),
        )
        .await;
    }
    let kept = store_locally(state, |db| {
        stickers::save_sticker(db, &file, Some(path))?;
        stickers::mark_used(db, &file.sha, stickers::millis(sent_at))
    });
    if let Err(error) = kept {
        log::error!("could not keep a recent sticker: {error}");
    }
    Ok(id)
}

async fn change_favorite(
    client: &Arc<Client>,
    state: &Shared,
    inbound: &ChannelSender<Inbound>,
    sha: &[u8],
    favorite: bool,
) {
    let now = chrono::Local::now().timestamp_millis();
    let saved = state.with(|state| -> Option<Sticker> {
        stickers::set_favorite(&state.db, sha, favorite, now).ok()?;
        stickers::sticker(&state.db, sha).ok().flatten()
    });
    inbound.send(Inbound::Stickers).await.ok();
    let Some(Sticker { file, .. }) = saved else {
        report(inbound, "Could not save the favourite sticker.".to_string()).await;
        return;
    };
    let mut action = wa::sync_action_value::StickerAction::default();
    action.is_favorite = Some(favorite);
    action.direct_path = Some(file.direct_path);
    action.media_key = Some(file.media_key);
    action.file_enc_sha256 = file.enc_sha;
    action.file_length = Some(file.length);
    action.mimetype = Some(file.mime);
    action.width = Some(file.width);
    action.height = Some(file.height);
    let mut value = wa::SyncActionValue::default();
    value.sticker_action = MessageField::some(action);
    value.timestamp = Some(now);
    let index = stickers::filehash(sha);
    let synced = client
        .send_app_state_action(&schemas::FAVORITE_STICKER, &[index.as_str()], &value)
        .await;
    if let Err(error) = synced {
        report(
            inbound,
            format!("Could not change the favourite on your phone: {error}"),
        )
        .await;
    }
}

async fn fetch_missing(client: &Arc<Client>, state: &Shared, inbound: &ChannelSender<Inbound>) {
    let wanted: Vec<StickerFile> = state.with(|state| {
        let mut found = stickers::favorites(&state.db).unwrap_or_default();
        found.extend(stickers::recents(&state.db).unwrap_or_default());
        found
            .into_iter()
            .filter(|sticker| {
                !sticker.file.direct_path.is_empty()
                    && sticker
                        .path
                        .as_ref()
                        .is_none_or(|path| !std::path::Path::new(path).exists())
            })
            .map(|sticker| sticker.file)
            .collect::<Vec<_>>()
    });
    for file in wanted {
        if let Some(path) = fetch(client, &file).await {
            keep_path(state, &file.sha, &path);
            inbound.send(Inbound::Stickers).await.ok();
        }
    }
}

async fn fetch(client: &Arc<Client>, file: &StickerFile) -> Option<String> {
    let params = match &file.enc_sha {
        Some(enc) => DownloadParams::encrypted(
            file.direct_path.clone(),
            &file.media_key,
            &file.sha,
            enc,
            file.length,
            MediaType::Sticker,
        ),
        None => DownloadParams::reupload(
            file.direct_path.clone(),
            &file.media_key,
            &file.sha,
            file.length,
            MediaType::Sticker,
        ),
    }
    .ok()?;
    let bytes = client
        .download(&params, DownloadLimits::default())
        .await
        .map_err(|error| log::error!("could not download a sticker: {error}"))
        .ok()?;
    let dir = media_dir();
    ensure_private_cache_dir(&dir).ok()?;
    let target = dir.join(crate::files::cached_name(
        &stickers::file_stem(&file.sha),
        None,
        &file.mime,
    ));
    let key = crate::security::data_key().ok()?;
    let output = target.clone();
    tokio::task::spawn_blocking(move || crate::security::write_media_file(&output, &bytes, &key))
        .await
        .ok()?
        .ok()?;
    Some(target.to_string_lossy().to_string())
}

pub(super) async fn favorite_from_phone(
    update: &FavoriteStickerUpdate,
    state: &Shared,
    inbound: &ChannelSender<Inbound>,
) {
    let Some(sha) = stickers::sha_of(&update.filehash) else {
        return;
    };
    let action = &update.action;
    let file = StickerFile {
        sha,
        direct_path: action.direct_path.clone().unwrap_or_default(),
        media_key: action.media_key.clone().unwrap_or_default(),
        enc_sha: action.file_enc_sha256.clone(),
        length: action.file_length.unwrap_or(0),
        mime: action
            .mimetype
            .clone()
            .unwrap_or_else(|| "image/webp".to_string()),
        width: action.width.unwrap_or(0),
        height: action.height.unwrap_or(0),
    };
    let favorite = action.is_favorite.unwrap_or(false);
    let at = update.timestamp.as_millis();
    let kept = store_locally(state, |db| {
        stickers::save_sticker(db, &file, None)?;
        stickers::set_favorite(db, &file.sha, favorite, at)
    });
    if let Err(error) = kept {
        log::error!("could not keep a favourite sticker: {error}");
    }
    inbound.send(Inbound::Stickers).await.ok();
}

pub(super) async fn removed_from_phone(
    update: &RemoveRecentStickerUpdate,
    state: &Shared,
    inbound: &ChannelSender<Inbound>,
) {
    let Some(sha) = stickers::sha_of(&update.filehash) else {
        return;
    };
    let last_sent = update.action.last_sticker_sent_ts.map(stickers::millis);
    if let Err(error) = store_locally(state, |db| stickers::forget_recent(db, &sha, last_sent)) {
        log::error!("could not remove a recent sticker: {error}");
    }
    inbound.send(Inbound::Stickers).await.ok();
}

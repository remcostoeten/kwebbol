use super::*;

pub(super) async fn fetch_avatars(client: &Arc<Client>, state: &Shared, inbound: &ChannelSender<Inbound>) {
    let now = chrono::Local::now().timestamp();
    let mut due = state.with(|state| db::avatars_due(&state.db, now));
    let dir = media_dir().with_file_name("avatars");
    if let Err(error) = ensure_private_cache_dir(&dir) {
        log::error!("could not secure the avatar cache: {error}");
        return;
    }
    while !due.is_empty() {
        let mut failed = Vec::new();
        for chat in due {
            let Ok(jid) = chat.parse::<Jid>() else {
                continue;
            };
            match fetch_avatar(client, &jid, dir.clone(), &chat).await {
                Ok(Some(path)) => {
                    store_avatar(state, &chat, Some(&path));
                    inbound
                        .send(Inbound::Avatar {
                            chat,
                            path: Some(path),
                        })
                        .await
                        .ok();
                }
                Ok(None) => {
                    let now = chrono::Local::now().timestamp();
                    state.with(|state| db::set_avatar(&state.db, &chat, None, now)).ok();
                }
                Err(()) => failed.push(chat),
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        due = failed;
        if !due.is_empty() {
            tokio::time::sleep(AVATAR_RETRY).await;
        }
    }
}

pub(super) async fn picture_changed(
    client: Arc<Client>,
    state: Shared,
    inbound: ChannelSender<Inbound>,
    chat: String,
    removed: bool,
) {
    let known = state.with(|state| {
        state
            .db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM chats WHERE jid = ?1)",
                [&chat],
                |row| row.get::<_, bool>(0),
            )
            .ok()
    });
    if known != Some(true) {
        return;
    }
    let path = if removed {
        None
    } else {
        let Ok(jid) = chat.parse::<Jid>() else {
            return;
        };
        let dir = media_dir().with_file_name("avatars");
        if let Err(error) = ensure_private_cache_dir(&dir) {
            log::error!("could not secure the avatar cache: {error}");
            return;
        }
        match fetch_avatar(&client, &jid, dir, &chat).await {
            Ok(path) => path,
            Err(()) => {
                // Marked as never checked, so the next connection fetches it again.
                state.with(|state| db::set_avatar(&state.db, &chat, None, 0)).ok();
                return;
            }
        }
    };
    store_avatar(&state, &chat, path.as_deref());
    inbound.send(Inbound::Avatar { chat, path }).await.ok();
}

pub(super) fn store_avatar(state: &Shared, chat: &str, path: Option<&str>) {
    let unused = state.with(|state| {
        db::replace_avatar(&state.db, chat, path, chrono::Local::now().timestamp())
            .ok()
            .flatten()
    });
    if let Some(file) = unused {
        std::fs::remove_file(file).ok();
    }
}

pub(super) async fn fetch_avatar(
    client: &Client,
    jid: &Jid,
    dir: PathBuf,
    chat: &str,
) -> Result<Option<String>, ()> {
    let target = if jid.is_group() {
        ProfilePictureTarget::Group(jid)
    } else {
        ProfilePictureTarget::Contact(jid)
    };
    let lookup = client
        .pictures()
        .lookup(ProfilePictureRequest::new(target, ProfilePictureType::Preview))
        .await
        .map_err(|_| ())?;
    let Some(picture) = lookup.into_found() else {
        return Ok(None);
    };
    let url = picture.url.clone();
    // A new name for every picture, so that the window does not keep showing the one it has loaded.
    let name: String = format!("{chat}{}", picture.id)
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    let file = dir.join(format!("{name}.jpg"));
    tokio::task::spawn_blocking(move || {
        let request = ureq::get(&url).config().timeout_global(Some(AVATAR_TIMEOUT)).build();
        let bytes = request.call().ok()?.body_mut().read_to_vec().ok()?;
        let key = crate::security::data_key().ok()?;
        crate::security::write_media_file(&file, &bytes, &key).ok()?;
        Some(file.to_string_lossy().to_string())
    })
    .await
    .ok()
    .flatten()
    .map(Some)
    .ok_or(())
}

/**
 * @name mime_for
 * @description Guesses a MIME type from a file extension, for uploads.
 *
 * @example
 * assert_eq!(mime_for(Path::new("a.jpg")), "image/jpeg");
 */
pub fn mime_for(path: &Path) -> &'static str {
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match extension.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "mp4" => "video/mp4",
        "ogg" | "opus" => "audio/ogg; codecs=opus",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "amr" => "audio/amr",
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        "zip" => "application/zip",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        _ => "application/octet-stream",
    }
}

pub(crate) fn photo_preview(data: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    let image = image::load_from_memory(data).ok()?;
    let (width, height) = (image.width(), image.height());
    let thumb = image.thumbnail(96, 96);
    let mut out = std::io::Cursor::new(Vec::new());
    thumb
        .to_rgb8()
        .write_to(&mut out, image::ImageFormat::Jpeg)
        .ok()?;
    Some((out.into_inner(), width, height))
}

/**
 * @name media_dir
 * @description Where downloaded media is cached.
 *
 * @example
 * let file = media_dir().join("photo.jpg");
 */
pub fn media_dir() -> PathBuf {
    crate::folders::cache_folder().join("media")
}

pub(super) fn ensure_private_cache_dir(path: &Path) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
        set_private_directory_permissions(parent)?;
    }
    std::fs::create_dir_all(path)?;
    set_private_directory_permissions(path)
}

pub(super) fn set_private_directory_permissions(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

pub(super) async fn reupload(
    client: &Arc<Client>,
    state: &Shared,
    chat: &str,
    wire_id: &str,
    media_key: &[u8],
) -> Option<String> {
    let chat_jid = chat.parse::<Jid>().ok()?;
    let (sender, from_me) = state.with(|state| db::message_origin(&state.db, chat, wire_id))?;
    let sender = sender.parse::<Jid>().ok();
    let key: [u8; 32] = media_key.try_into().ok()?;
    let target = target_ref(&chat_jid, wire_id, sender.as_ref().filter(|_| !from_me), from_me)?;
    let result = client
        .media_reupload()
        .request(&MediaReuploadRequest {
            target,
            media_key: &key,
        })
        .await
        .map_err(|error| log::error!("re-upload request failed: {error}"))
        .ok()?;
    match result {
        MediaRetryResult::Success { direct_path, .. } => {
            state.with(|state| db::update_direct_path(&state.db, chat, wire_id, &direct_path)).ok();
            Some(direct_path)
        }
        _ => None,
    }
}

pub(super) async fn download(
    client: &Arc<Client>,
    state: &Shared,
    chat: &str,
    wire_id: &str,
    name: Option<&str>,
) -> Option<String> {
    let keys = state.with(|state| db::media_keys(&state.db, chat, wire_id))?;
    let media_type = match keys.kind.as_str() {
        "image" => MediaType::Image,
        "video" => MediaType::Video,
        "audio" => MediaType::Audio,
        "sticker" => MediaType::Sticker,
        _ => MediaType::Document,
    };
    let first = match &keys.enc {
        Some(enc) => DownloadParams::encrypted(
            keys.direct_path.clone(),
            &keys.media_key,
            &keys.sha,
            enc,
            keys.len,
            media_type,
        ),
        None => DownloadParams::reupload(keys.direct_path.clone(), &keys.media_key, &keys.sha, keys.len, media_type),
    }
    .ok()?;
    let bytes = match client.download(&first, DownloadLimits::default()).await {
        Ok(bytes) => bytes,
        Err(error) => {
            log::error!("download failed, asking the phone to upload it again: {error}");
            let path = reupload(client, state, chat, wire_id, &keys.media_key).await?;
            let params =
                DownloadParams::reupload(path, &keys.media_key, &keys.sha, keys.len, media_type).ok()?;
            client
                .download(&params, DownloadLimits::default())
                .await
                .map_err(|error| log::error!("download after re-upload failed: {error}"))
                .ok()?
        }
    };
    let dir = media_dir();
    ensure_private_cache_dir(&dir).ok()?;
    let stem = crate::stickers::file_stem(&keys.sha);
    let file = dir.join(crate::files::cached_name(&stem, name, &keys.mime));
    let key = crate::security::data_key().ok()?;
    let output_file = file.clone();
    tokio::task::spawn_blocking(move || crate::security::write_media_file(&output_file, &bytes, &key))
        .await
        .ok()?
        .ok()?;
    let path = file.to_string_lossy().to_string();
    state.with(|state| db::set_local_path(&state.db, chat, wire_id, &path)).ok();
    Some(path)
}

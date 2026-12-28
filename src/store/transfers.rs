use super::*;

pub(super) fn keep_transfer(message: &mut Message, shown: &Message) {
    if let (Some(attachment), Some(old)) = (message.attachment.as_mut(), shown.attachment.as_ref())
        && attachment.path.is_none()
    {
        attachment.transfer = old.transfer;
    }
}

pub(super) fn settle_expired(db: &Connection, keep: bool) -> Result<Vec<(String, String)>, String> {
    let now = chrono::Local::now().timestamp();
    if keep {
        db::keep_expired(db, now).map_err(|error| error.to_string())?;
    }
    let gone = db::remove_expired(db, now).map_err(|error| error.to_string())?;
    let media = wa::media_dir();
    Ok(gone
        .into_iter()
        .map(|expired| {
            if let Some(file) = expired.file.as_deref().map(Path::new).filter(|file| file.starts_with(&media)) {
                std::fs::remove_file(file).ok();
            }
            (expired.chat, expired.wire_id)
        })
        .collect())
}

pub(super) fn protect_cache() -> std::io::Result<()> {
    let key = crate::security::data_key()?;
    let media = wa::media_dir();
    crate::security::migrate_media_cache(&media.with_file_name("avatars"), &key)?;
    crate::security::migrate_media_cache(&media, &key)?;
    let former = std::env::temp_dir().join("kwebbol");
    if former.symlink_metadata().is_ok_and(|details| details.is_dir()) {
        std::fs::remove_dir_all(former.join("open")).ok();
    }
    let opened = crate::folders::opened_folder();
    if opened.exists() {
        std::fs::remove_dir_all(opened)?;
    }
    Ok(())
}

pub(super) fn opened_prefix() -> String {
    format!("open-{}-", std::process::id())
}

/**
 * @name remove_opened_files
 * @description Removes the decrypted copies this process made for other apps.
 *
 * @example
 * remove_opened_files();
 */
pub fn remove_opened_files() {
    let Ok(entries) = std::fs::read_dir(crate::folders::opened_folder()) else {
        return;
    };
    let prefix = opened_prefix();
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(&prefix)
            && let Err(error) = std::fs::remove_file(entry.path())
        {
            log::error!("could not remove an opened file: {error}");
        }
    }
}

/**
 * @name open_path
 * @description Opens a downloaded file or a URL with the desktop's default application.
 *
 * @example
 * open_path("/home/me/.cache/kwebbol/media/scan.pdf")?;
 */
pub fn open_path(target: &str) -> Result<(), String> {
    if target.starts_with("https://") || target.starts_with("http://") {
        return crate::programs::open_externally(target);
    }
    let path = Path::new(target);
    if cfg!(not(target_os = "linux")) && crate::files::runs_code(path) {
        return Err("This file is a program, so Kwebbol does not start it. Save it first if you trust the sender.".to_string());
    }
    let unreadable = |error: std::io::Error| format!("Could not open this file: {error}");
    let key = crate::security::data_key().map_err(unreadable)?;
    let bytes = crate::security::read_media_file(path, &key).map_err(unreadable)?;
    let directory = crate::folders::opened_folder();
    crate::security::secure_media_directory(&directory).map_err(unreadable)?;
    let mut random = [0; 8];
    getrandom::fill(&mut random).map_err(|error| format!("Could not open this file: {error}"))?;
    let extension = path.extension().unwrap_or_default();
    let file = directory.join(format!(
        "{}{}.{}",
        opened_prefix(),
        random.iter().map(|byte| format!("{byte:02x}")).collect::<String>(),
        extension.to_string_lossy()
    ));
    let mut options = std::fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut output = options.open(&file).map_err(unreadable)?;
    output.write_all(&bytes).map_err(unreadable)?;
    crate::programs::open_externally(&file)
}

impl Store {
    pub(super) fn auto_download(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.settings.auto_download_photos {
            return;
        }
        let wanted: Vec<(WireId, MessageId)> = self
            .chat(id)
            .map(|chat| {
                chat.messages
                    .iter()
                    .rev()
                    .take(AUTO_DOWNLOAD_WINDOW)
                    .filter(|m| matches!(m.media, Media::Photo | Media::Sticker))
                    .filter(|m| {
                        m.attachment
                            .as_ref()
                            .is_some_and(|a| a.path.is_none() && a.transfer == Transfer::Idle)
                    })
                    .filter_map(|m| Some((m.wire_id.clone()?, m.id)))
                    .collect()
            })
            .unwrap_or_default();
        for (_, message) in wanted {
            self.download(message, AfterDownload::Show, cx);
        }
    }

    pub fn take_play_request(&mut self) -> Option<(MessageId, SharedString)> {
        self.play_request.take()
    }

    pub fn download(&mut self, message: MessageId, after: AfterDownload, cx: &mut Context<Self>) {
        let Some(chat_id) = self.current.clone() else {
            return;
        };
        let Some(chat) = self.chat_mut(&chat_id) else {
            return;
        };
        let Some(found) = chat.messages.iter_mut().find(|m| m.id == message) else {
            return;
        };
        let Some(wire_id) = found.wire_id.clone() else {
            return;
        };
        let name = match &found.media {
            Media::File(file) => Some(file.name.to_string()),
            _ => None,
        };
        let Some(attachment) = found.attachment.as_mut() else {
            return;
        };
        if let Some(path) = attachment.path.clone() {
            self.finish(message, after, path, cx);
            return;
        }
        if attachment.transfer == Transfer::Loading {
            self.after_download.insert(wire_id, after);
            return;
        }
        attachment.transfer = Transfer::Loading;
        self.after_download.insert(wire_id.clone(), after);
        self.bridge.send(Command::Download {
            chat: chat_id.to_string(),
            wire_id: wire_id.to_string(),
            name,
        });
    }

    /**
     * @name open_outside
     * @description Opens a downloaded file or a URL in another app, without holding up the window. A link to join a group stays in Kwebbol.
     *
     * @example
     * store.open_outside("https://example.com".into(), cx);
     */
    pub fn open_outside(&self, target: SharedString, cx: &mut Context<Self>) {
        if let Some(code) = invite_code(&target) {
            cx.emit(StoreEvent::Invite(code.to_string()));
            return;
        }
        cx.spawn(async move |this, cx| {
            let opened = cx.background_executor().spawn(async move { open_path(&target) }).await;
            if let Err(error) = opened {
                this.update(cx, |store, cx| store.report_error(error, cx)).ok();
            }
        })
        .detach();
    }

    pub(super) fn finish(&mut self, message: MessageId, after: AfterDownload, path: SharedString, cx: &mut Context<Self>) {
        match after {
            AfterDownload::Show => {}
            AfterDownload::Open => self.open_outside(path, cx),
            AfterDownload::Play => self.play_request = Some((message, path)),
        }
    }

    pub fn open(&mut self, id: ChatId, draft: SharedString, cx: &mut Context<Self>) {
        if self.current.as_ref() != Some(&id) {
            if let Some(previous) = self.current.clone() {
                self.keep_draft(&previous, draft);
            }
            self.current = Some(id.clone());
            self.thread_revision = self.thread_revision.wrapping_add(1);
        }
        if self.chat(&id).is_some_and(|chat| chat.loaded) {
            self.auto_download(&id, cx);
        } else {
            self.prefetch(&id, cx);
        }
        self.mark_read(&id);
        self.bridge.send(Command::Watch { chat: id.to_string() });
        if self.chat(&id).is_some_and(|chat| chat.group) && !self.members.contains_key(&id) {
            self.bridge.send(Command::FetchMembers { chat: id.to_string() });
        }
        self.changed(cx);
    }
}

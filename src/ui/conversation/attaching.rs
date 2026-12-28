use super::*;

pub(super) fn copy_to_downloads(path: &str) -> std::io::Result<PathBuf> {
    let source = Path::new(path);
    let dir = crate::folders::downloads_folder();
    std::fs::create_dir_all(&dir)?;
    let key = crate::security::data_key()?;
    let bytes = crate::security::read_media_file(source, &key)?;
    let (mut file, destination) = crate::files::create_unused(&dir, source.file_name().unwrap_or_default())?;
    file.write_all(&bytes).and_then(|()| file.sync_all()).inspect_err(|_| {
        std::fs::remove_file(&destination).ok();
    })?;
    Ok(destination)
}

pub(super) fn save_recording(samples: &[i16]) -> Result<PathBuf, String> {
    let problem = |error: std::io::Error| error.to_string();
    let file = crate::voice::encode(samples)?;
    let key = crate::security::data_key().map_err(problem)?;
    let path = crate::wa::media_dir().join(format!("voice-{}.ogg", chrono::Local::now().timestamp_millis()));
    crate::security::write_media_file(&path, &file, &key).map_err(problem)?;
    Ok(path)
}

impl Conversation {
    pub(super) fn toggle_attach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_menu(Menu::Attach, cx);
        if self.menu == Some(Menu::Attach) {
            self.attach_menu.update(cx, |menu, cx| menu.focus_first(window, cx));
        }
    }

    pub fn close_attach(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.menu != Some(Menu::Attach) {
            return false;
        }
        if self.attach_menu.read(cx).has_focus(window, cx) {
            self.focus_composer(window, cx);
        }
        self.close_menu(cx)
    }

    pub fn pick_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_attach(window, cx);
        let Some(chat) = self.chat_id.clone() else {
            return;
        };
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Choose".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            this.update_in(cx, |this, window, cx| this.add_files(chat, paths, window, cx)).ok();
        })
        .detach();
    }

    pub(super) fn add_files(&mut self, chat: ChatId, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let found = cx.background_executor().spawn(async move {
            match crate::security::data_key() {
                Ok(key) => paths.iter().map(|path| PendingFile::inspect(path, &key)).collect(),
                Err(error) => vec![Err(format!("Could not read the files: {error}"))],
            }
        });
        self.hold_files(chat, found, window, cx);
    }

    pub(super) fn drop_files(&mut self, dropped: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(chat) = self.chat_id.clone() {
            self.add_files(chat, dropped.paths().to_vec(), window, cx);
        }
    }

    pub(super) fn paste_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(chat), Some(clipboard)) = (self.chat_id.clone(), cx.read_from_clipboard()) else {
            return;
        };
        let mut paths = Vec::new();
        let mut image = None;
        let mut has_text = false;
        for entry in clipboard.into_entries() {
            match entry {
                ClipboardEntry::ExternalPaths(files) => paths.extend(files.paths().iter().cloned()),
                ClipboardEntry::Image(found) if can_paste(found.format) => image = Some(found),
                ClipboardEntry::Image(_) => {}
                ClipboardEntry::String(_) => has_text = true,
            }
        }
        if !paths.is_empty() {
            cx.stop_propagation();
            self.add_files(chat, paths, window, cx);
            return;
        }
        let Some(image) = image.filter(|_| !has_text) else {
            return;
        };
        cx.stop_propagation();
        let found = cx.background_executor().spawn(async move {
            let file = crate::security::data_key()
                .map_err(|error| format!("Could not paste the image: {error}"))
                .and_then(|key| PendingFile::from_clipboard(&image, &crate::wa::media_dir(), &key));
            vec![file]
        });
        self.hold_files(chat, found, window, cx);
    }

    pub(super) fn hold_files(
        &mut self,
        chat: ChatId,
        found: Task<Vec<Result<PendingFile, String>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let found = found.await;
            this.update_in(cx, |this, window, cx| {
                for file in found {
                    match file {
                        Ok(file) => this.pending.entry(chat.clone()).or_default().push(file),
                        Err(problem) => this.store.update(cx, |store, cx| store.report_error(problem, cx)),
                    }
                }
                this.follow_link(cx);
                if this.chat_id.as_ref() == Some(&chat) {
                    this.focus_composer(window, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn pending_files(&self) -> &[PendingFile] {
        self.chat_id
            .as_ref()
            .and_then(|chat| self.pending.get(chat))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub(super) fn remove_file(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(files) = self.chat_id.as_ref().and_then(|chat| self.pending.get_mut(chat))
            && ix < files.len()
        {
            files.remove(ix).discard();
        }
        self.follow_link(cx);
        self.focus_composer(window, cx);
        cx.notify();
    }

    pub(super) fn send_files(&mut self, files: Vec<PendingFile>, caption: SharedString, reply: Option<MessageId>, cx: &mut Context<Self>) {
        let Some(chat) = self.chat_id.clone() else {
            return;
        };
        let mut first = Some(FileDetails {
            voice: None,
            caption,
            reply,
        });
        self.store.update(cx, |store, cx| {
            for file in files {
                store.send_file(&chat, &file.path, first.take().unwrap_or_default(), cx);
            }
        });
    }

    pub(super) fn render_pending(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let files = self.pending_files();
        if files.is_empty() {
            return None;
        }
        Some(
            div()
                .id("pending-files")
                .role(Role::List)
                .aria_label("Files to send")
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .mb(px(6.))
                .max_h(px(168.))
                .overflow_y_scroll()
                .children(files.iter().enumerate().map(|(ix, file)| {
                    let preview = match &file.thumb {
                        Some(thumb) => img(thumb.clone()).size_full().object_fit(ObjectFit::Cover).into_any_element(),
                        None => icon("doc", 18., SECONDARY).into_any_element(),
                    };
                    div()
                        .id(("pending-file", ix))
                        .role(Role::ListItem)
                        .aria_label(format!("{}, {}", file.name, file.size))
                        .w(px(230.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .p(px(6.))
                        .rounded(px(8.))
                        .bg(themed_rgb(BAND))
                        .child(
                            div()
                                .size(px(40.))
                                .flex_none()
                                .rounded(px(6.))
                                .overflow_hidden()
                                .bg(themed_rgb(FILE_ICON))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(preview),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .child(div().truncate().text_size(text_px(12.5)).child(file.name.clone()))
                                .child(
                                    div()
                                        .text_size(text_px(11.5))
                                        .text_color(themed_rgb(tertiary()))
                                        .child(file.size.clone()),
                                ),
                        )
                        .child(
                            icon_button(("pending-remove", ix), "close", 14., false)
                                .aria_label(format!("Remove {}", file.name))
                                .on_click(cx.listener(move |this, _, window, cx| this.remove_file(ix, window, cx))),
                        )
                }))
                .into_any_element(),
        )
    }

    pub(super) fn save_to_downloads(&mut self, path: SharedString, cx: &mut Context<Self>) {
        let shown = self.lightbox;
        cx.spawn(async move |this, cx| {
            let saved = cx.background_executor().spawn(async move { copy_to_downloads(&path) }).await;
            this.update(cx, |this, cx| {
                if let Ok(destination) = saved {
                    this.saved = shown.map(|id| (id, format!("Saved to {}", destination.display()).into()));
                    cx.notify();
                } else {
                    this.store.update(cx, |store, cx| {
                        store.report_error("Could not save this media to Downloads", cx)
                    });
                }
            })
            .ok();
        })
        .detach();
    }
}

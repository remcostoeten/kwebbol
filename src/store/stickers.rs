use std::collections::HashSet;
use std::path::Path;

use gpui_kit::{Context, SharedString};

use super::{Store, quoted};
use crate::db;
use crate::model::{
    Attachment, ChatId, Delivery, Media, Message, MessageId, Sender, Transfer, now,
};
use crate::stickers::{self, Sticker};
use crate::wa::{Command, QuoteTarget, StickerRequest};

#[derive(Default)]
pub struct StickerShelf {
    pub favorites: Vec<Sticker>,
    pub recent: Vec<Sticker>,
    pub revision: u64,
    favorite_stems: HashSet<String>,
    turn: u64,
}

impl Store {
    /**
     * @name stickers
     * @description The favourite and recent stickers as last read from this computer.
     *
     * @example
     * let kept = store.stickers().favorites.len();
     */
    pub fn stickers(&self) -> &StickerShelf {
        &self.stickers
    }

    /**
     * @name open_stickers
     * @description Reads the sticker lists and fetches the pictures that are not here yet.
     *
     * @example
     * store.open_stickers(cx);
     */
    pub fn open_stickers(&mut self, cx: &mut Context<Self>) {
        self.reload_stickers(cx);
        self.ask_stickers(StickerRequest::Fetch);
    }

    pub(super) fn reload_stickers(&mut self, cx: &mut Context<Self>) {
        self.stickers.turn = self.stickers.turn.wrapping_add(1);
        let turn = self.stickers.turn;
        let path = self.db_path.clone();
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    let (mut favorites, mut recent) = db::read(&path, |db| {
                        Ok((stickers::favorites(db)?, stickers::recents(db)?))
                    })?;
                    for sticker in favorites.iter_mut().chain(recent.iter_mut()) {
                        if sticker
                            .path
                            .as_ref()
                            .is_some_and(|file| !Path::new(file).exists())
                        {
                            sticker.path = None;
                        }
                    }
                    Ok::<_, String>((favorites, recent))
                })
                .await;
            this.update(cx, |this, cx| {
                if this.stickers.turn != turn {
                    return;
                }
                match loaded {
                    Ok((favorites, recent)) => {
                        this.stickers.favorite_stems = favorites
                            .iter()
                            .map(|sticker| stickers::file_stem(&sticker.file.sha))
                            .collect();
                        this.stickers.favorites = favorites;
                        this.stickers.recent = recent;
                        this.stickers.revision = turn;
                        this.changed(cx);
                    }
                    Err(error) => log::error!("could not load the stickers: {error}"),
                }
            })
            .ok();
        })
        .detach();
    }

    /**
     * @name is_favorite_sticker
     * @description Whether the sticker in a cached file is one of your favourites.
     *
     * @example
     * let kept = store.is_favorite_sticker(&path);
     */
    pub fn is_favorite_sticker(&self, path: &str) -> bool {
        Path::new(path)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|stem| self.stickers.favorite_stems.contains(stem))
    }

    /**
     * @name send_sticker
     * @description Sends a sticker from its cached file to the open chat.
     *
     * @example
     * store.send_sticker(path, None, cx);
     */
    pub fn send_sticker(
        &mut self,
        path: SharedString,
        reply: Option<MessageId>,
        cx: &mut Context<Self>,
    ) {
        let Some((chat, local, quote)) = self.queue_sticker(Some(path.clone()), reply, cx) else {
            return;
        };
        self.ask_stickers(StickerRequest::Send {
            chat: chat.to_string(),
            path: path.to_string(),
            local,
            quote,
        });
    }

    /**
     * @name resend_sticker
     * @description Sends the sticker of a message in the open chat again, downloading it first when needed.
     *
     * @example
     * store.resend_sticker(message.id, cx);
     */
    pub fn resend_sticker(&mut self, message: MessageId, cx: &mut Context<Self>) {
        let Some((wire_id, path)) = self.sticker_of(message) else {
            return;
        };
        if let Some(path) = path {
            self.send_sticker(path, None, cx);
            return;
        }
        let Some((chat, local, _)) = self.queue_sticker(None, None, cx) else {
            return;
        };
        self.ask_stickers(StickerRequest::SendMessage {
            chat: chat.to_string(),
            from: chat.to_string(),
            wire_id,
            local,
        });
    }

    /**
     * @name toggle_message_sticker
     * @description Adds the sticker of a message in the open chat to your favourites, or takes it out.
     *
     * @example
     * store.toggle_message_sticker(message.id, cx);
     */
    pub fn toggle_message_sticker(&mut self, message: MessageId, cx: &mut Context<Self>) {
        let Some(chat) = self.current.clone() else {
            return;
        };
        let Some((wire_id, path)) = self.sticker_of(message) else {
            return;
        };
        let favorite = !path
            .as_ref()
            .is_some_and(|path| self.is_favorite_sticker(path));
        let stem = path.as_ref().and_then(|path| {
            Path::new(path.as_ref())
                .file_stem()?
                .to_str()
                .map(str::to_string)
        });
        if let Some(stem) = stem {
            if favorite {
                self.stickers.favorite_stems.insert(stem);
            } else {
                self.stickers.favorite_stems.remove(&stem);
            }
            self.changed(cx);
        }
        self.ask_stickers(StickerRequest::Keep {
            chat: chat.to_string(),
            wire_id,
            favorite,
        });
    }

    /**
     * @name set_favorite_sticker
     * @description Adds a sticker from the picker to your favourites, or takes it out.
     *
     * @example
     * store.set_favorite_sticker(sticker.file.sha.clone(), false);
     */
    pub fn set_favorite_sticker(&mut self, sha: Vec<u8>, favorite: bool) {
        self.ask_stickers(StickerRequest::Favorite { sha, favorite });
    }

    fn sticker_of(&self, message: MessageId) -> Option<(String, Option<SharedString>)> {
        let found = self.current()?.messages.iter().find(|m| m.id == message)?;
        if !matches!(found.media, Media::Sticker) {
            return None;
        }
        let path = found.attachment.as_ref().and_then(|a| a.path.clone());
        Some((found.wire_id.as_ref()?.to_string(), path))
    }

    fn queue_sticker(
        &mut self,
        path: Option<SharedString>,
        reply: Option<MessageId>,
        cx: &mut Context<Self>,
    ) -> Option<(ChatId, MessageId, Option<QuoteTarget>)> {
        let chat_id = self.current.clone()?;
        self.next_id += 1;
        let local = self.next_id;
        let chat = self.chat_mut(&chat_id)?;
        let (target, quote) = quoted(chat, reply);
        chat.messages.push(Message {
            id: local,
            wire_id: None,
            sender: Sender::Me,
            sender_jid: None,
            sent_at: now(),
            text: SharedString::default(),
            media: Media::Sticker,
            link: None,
            quote,
            delivery: Delivery::Pending,
            attachment: Some(Attachment {
                width: 0,
                height: 0,
                thumb: None,
                path,
                transfer: Transfer::Idle,
            }),
            edited: false,
            revoked: false,
            reactions: Vec::new(),
            mentions: Vec::new(),
            starred: false,
        });
        self.thread_revision = self.thread_revision.wrapping_add(1);
        self.changed(cx);
        Some((chat_id, local, target))
    }

    fn ask_stickers(&self, request: StickerRequest) {
        self.bridge.send(Command::Sticker(request));
    }
}

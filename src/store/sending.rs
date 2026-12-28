use super::*;

impl Store {
    pub fn edit(&mut self, message: MessageId, text: SharedString, cx: &mut Context<Self>) {
        let Some(chat_id) = self.current.clone() else {
            return;
        };
        let text: SharedString = text.trim().to_string().into();
        if text.is_empty() {
            return;
        }
        let Some(chat) = self.chat_mut(&chat_id) else {
            return;
        };
        let Some(found) = chat.messages.iter_mut().find(|m| m.id == message && m.sender.is_me()) else {
            return;
        };
        let Some(wire_id) = found.wire_id.clone() else {
            return;
        };
        found.text = text.clone();
        found.edited = true;
        found.link.take_if(|link| !text.contains(&*link.domain));
        self.bridge.send(Command::Edit {
            chat: chat_id.to_string(),
            wire_id: wire_id.to_string(),
            text: text.to_string(),
        });
        self.changed(cx);
    }

    pub fn delete(&mut self, message: MessageId, cx: &mut Context<Self>) {
        let Some(chat_id) = self.current.clone() else {
            return;
        };
        let Some(chat) = self.chat_mut(&chat_id) else {
            return;
        };
        let Some(found) = chat.messages.iter_mut().find(|m| m.id == message && m.sender.is_me()) else {
            return;
        };
        let Some(wire_id) = found.wire_id.clone() else {
            return;
        };
        found.revoked = true;
        found.text = SharedString::default();
        found.media = Media::None;
        found.attachment = None;
        found.link = None;
        self.bridge.send(Command::Revoke {
            chat: chat_id.to_string(),
            wire_id: wire_id.to_string(),
        });
        self.forget_pin(&chat_id, &wire_id);
        self.changed(cx);
    }

    /**
     * @name reply_to_chat
     * @description Sends a text to a chat that does not have to be open, and marks it as read. A draft in that chat stays.
     *
     * @example
     * store.reply_to_chat(&chat, "On my way".into(), cx);
     */
    pub fn reply_to_chat(&mut self, id: &str, text: SharedString, cx: &mut Context<Self>) {
        if text.trim().is_empty() {
            return;
        }
        self.prefetch(id, cx);
        if self.send_text(id.to_string().into(), text, None, Vec::new(), None, cx) {
            self.read_chat(id, cx);
        } else {
            self.report_error("Could not send your reply. The chat is not there anymore.".to_string(), cx);
        }
    }

    pub fn send(
        &mut self,
        text: SharedString,
        reply: Option<MessageId>,
        mentions: Vec<Member>,
        link: Option<LinkPreview>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(chat_id) = self.current.clone() else {
            return false;
        };
        self.send_text(chat_id, text, reply, mentions, link, cx)
    }

    pub(super) fn send_text(
        &mut self,
        chat_id: ChatId,
        text: SharedString,
        reply: Option<MessageId>,
        mentions: Vec<Member>,
        link: Option<LinkPreview>,
        cx: &mut Context<Self>,
    ) -> bool {
        let text: SharedString = text.trim().to_string().into();
        if text.is_empty() {
            return false;
        }
        self.next_id += 1;
        let local = self.next_id;
        let Some(chat) = self.chat_mut(&chat_id) else {
            return false;
        };
        let (quote_target, local_quote) = quoted(chat, reply);
        let mentioned = wire_text(&text, &mentions).1;
        let mentions: Vec<Member> = mentions
            .into_iter()
            .filter(|member| mentioned.contains(&member.jid.to_string()))
            .collect();
        chat.messages.push(Message {
            id: local,
            wire_id: None,
            sender: Sender::Me,
            sender_jid: None,
            sent_at: now(),
            text: text.clone(),
            media: Media::None,
            link: link.clone(),
            quote: local_quote,
            delivery: Delivery::Pending,
            attachment: None,
            edited: false,
            revoked: false,
            reactions: Vec::new(),
            mentions: mentions
                .iter()
                .map(|member| Mention {
                    name: member.name.clone(),
                    me: false,
                })
                .collect(),
            starred: false,
        });
        self.thread_revision = self.thread_revision.wrapping_add(1);
        self.bridge.send(Command::Send {
            chat: chat_id.to_string(),
            text: text.to_string(),
            local,
            quote: quote_target,
            mentions,
            link,
        });
        self.changed(cx);
        true
    }

    pub fn send_file(&mut self, chat_id: &ChatId, path: &Path, details: FileDetails, cx: &mut Context<Self>) -> bool {
        let FileDetails { voice, caption, reply } = details;
        let caption: SharedString = caption.trim().to_string().into();
        // WhatsApp audio has no caption, so the text follows as its own message.
        let (caption, follow_up) = if voice.is_none() && crate::audio::is_audio(path) {
            (SharedString::default(), caption)
        } else {
            (caption, SharedString::default())
        };
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let media = match voice.clone() {
            Some(note) => Media::Voice(note),
            None if crate::files::is_photo(path) => Media::Photo,
            None if crate::video::is_video(path) => Media::Video {
                seconds: 0,
                gif: crate::video::is_gif(path),
            },
            None => Media::File(FileInfo {
                name: name.into(),
                meta: SharedString::default(),
            }),
        };
        self.next_id += 1;
        let local = self.next_id;
        let path_text = path.to_string_lossy().to_string();
        let Some(chat) = self.chat_mut(chat_id) else {
            return false;
        };
        let (quote_target, local_quote) = quoted(chat, reply);
        chat.messages.push(Message {
            id: local,
            wire_id: None,
            sender: Sender::Me,
            sender_jid: None,
            sent_at: now(),
            text: caption.clone(),
            media,
            link: None,
            quote: local_quote,
            delivery: Delivery::Pending,
            attachment: Some(Attachment {
                width: 0,
                height: 0,
                thumb: None,
                path: Some(path_text.clone().into()),
                transfer: Transfer::Idle,
            }),
            edited: false,
            revoked: false,
            reactions: Vec::new(),
            mentions: Vec::new(),
            starred: false,
        });
        self.thread_revision = self.thread_revision.wrapping_add(1);
        self.bridge.send(Command::SendFile {
            chat: chat_id.to_string(),
            path: path_text,
            voice,
            caption: caption.to_string(),
            quote: quote_target,
            local,
        });
        self.send_text(chat_id.clone(), follow_up, None, Vec::new(), None, cx);
        self.changed(cx);
        true
    }

    /**
     * @name send_card
     * @description Sends a poll, contact or location and shows it in the chat at once.
     *
     * @example
     * store.send_card(&chat, Media::Location { lat: 52.37, lng: 4.89 }, cx);
     */
    pub fn send_card(&mut self, chat_id: &ChatId, media: Media, cx: &mut Context<Self>) {
        self.next_id += 1;
        let local = self.next_id;
        let Some(chat) = self.chat_mut(chat_id) else {
            return;
        };
        chat.messages.push(Message {
            id: local,
            wire_id: None,
            sender: Sender::Me,
            sender_jid: None,
            sent_at: now(),
            text: SharedString::default(),
            media: media.clone(),
            link: None,
            quote: None,
            delivery: Delivery::Pending,
            attachment: None,
            edited: false,
            revoked: false,
            reactions: Vec::new(),
            mentions: Vec::new(),
            starred: false,
        });
        self.thread_revision = self.thread_revision.wrapping_add(1);
        self.bridge.send(Command::SendCard {
            chat: chat_id.to_string(),
            media,
            local,
        });
        self.changed(cx);
    }

    /**
     * @name forward
     * @description Sends a copy of a message in the open chat to other chats, marked as forwarded, and returns how many copies went out.
     *
     * @example
     * let sent = store.forward(message.id, &[chat_id], cx);
     */
    pub fn forward(&mut self, message: MessageId, targets: &[ChatId], cx: &mut Context<Self>) -> usize {
        let Some(from) = self.current.clone() else {
            return 0;
        };
        let Some(source) = self
            .chat(&from)
            .and_then(|chat| chat.messages.iter().find(|m| m.id == message))
            .filter(|m| m.can_forward())
            .cloned()
        else {
            return 0;
        };
        let Some(wire_id) = source.wire_id.clone() else {
            return 0;
        };
        let has_file = !matches!(source.media, Media::None);
        let mut sent = 0;
        for target in targets {
            self.next_id += 1;
            let local = self.next_id;
            let attachment = has_file.then(|| match source.attachment.clone() {
                Some(attachment) => Attachment {
                    transfer: Transfer::Idle,
                    ..attachment
                },
                None => Attachment {
                    width: 0,
                    height: 0,
                    thumb: None,
                    path: None,
                    transfer: Transfer::Idle,
                },
            });
            let file = has_file.then(|| wa::ForwardFile {
                path: attachment.as_ref().and_then(|a| a.path.as_ref()).map(ToString::to_string),
                name: match &source.media {
                    Media::File(file) => Some(file.name.to_string()),
                    _ => None,
                },
                voice: match &source.media {
                    Media::Voice(note) => Some(note.clone()),
                    _ => None,
                },
            });
            let Some(chat) = self.chat_mut(target) else {
                continue;
            };
            chat.messages.push(Message {
                id: local,
                wire_id: None,
                sender: Sender::Me,
                sender_jid: None,
                sent_at: now(),
                text: source.text.clone(),
                media: source.media.clone(),
                link: None,
                quote: None,
                delivery: Delivery::Pending,
                attachment,
                edited: false,
                revoked: false,
                reactions: Vec::new(),
                mentions: Vec::new(),
                starred: false,
            });
            self.bridge.send(Command::Forward {
                chat: target.to_string(),
                from: from.to_string(),
                wire_id: wire_id.to_string(),
                text: source.text.to_string(),
                file,
                local,
            });
            sent += 1;
        }
        if targets.contains(&from) {
            self.thread_revision = self.thread_revision.wrapping_add(1);
        }
        self.changed(cx);
        sent
    }

    pub fn retry(&mut self, message: MessageId, cx: &mut Context<Self>) {
        let Some(chat_id) = self.current.clone() else {
            return;
        };
        let Some(chat) = self.chat_mut(&chat_id) else {
            return;
        };
        let Some(found) = chat
            .messages
            .iter_mut()
            .find(|m| m.id == message && m.delivery == Delivery::Failed && m.wire_id.is_none())
        else {
            return;
        };
        let command = match (&found.media, found.attachment.as_ref().and_then(|a| a.path.clone())) {
            (Media::Sticker, Some(path)) => Command::Sticker(wa::StickerRequest::Send {
                chat: chat_id.to_string(),
                path: path.to_string(),
                local: message,
                quote: None,
            }),
            (Media::None, _) => Command::Send {
                chat: chat_id.to_string(),
                text: found.text.to_string(),
                local: message,
                quote: None,
                mentions: Vec::new(),
                link: found.link.clone(),
            },
            (media, Some(path)) => Command::SendFile {
                chat: chat_id.to_string(),
                path: path.to_string(),
                voice: match media {
                    Media::Voice(note) => Some(note.clone()),
                    _ => None,
                },
                caption: found.text.to_string(),
                quote: None,
                local: message,
            },
            (media @ (Media::Poll(_) | Media::Contact { .. } | Media::Location { .. }), None) => Command::SendCard {
                chat: chat_id.to_string(),
                media: media.clone(),
                local: message,
            },
            _ => return,
        };
        found.delivery = Delivery::Pending;
        self.bridge.send(command);
        self.changed(cx);
    }

    pub fn react(&mut self, message: MessageId, emoji: &str, cx: &mut Context<Self>) {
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
        let removing = found.reactions.iter().any(|r| r.mine && r.emoji.as_ref() == emoji);
        for reaction in found.reactions.iter_mut().filter(|r| r.mine) {
            reaction.count = reaction.count.saturating_sub(1);
            reaction.mine = false;
        }
        found.reactions.retain(|r| r.count > 0);
        if !removing {
            match found.reactions.iter_mut().find(|r| r.emoji.as_ref() == emoji) {
                Some(reaction) => {
                    reaction.count += 1;
                    reaction.mine = true;
                }
                None => found.reactions.push(Reaction {
                    emoji: emoji.to_string().into(),
                    count: 1,
                    mine: true,
                }),
            }
        }
        self.bridge.send(Command::React {
            chat: chat_id.to_string(),
            wire_id: wire_id.to_string(),
            emoji: if removing { String::new() } else { emoji.to_string() },
        });
        self.changed(cx);
    }

    pub fn vote(&mut self, message: MessageId, option: usize, cx: &mut Context<Self>) {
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
        let Media::Poll(poll) = &mut found.media else {
            return;
        };
        let was_mine = poll.options.get(option).is_some_and(|o| o.mine);
        if !poll.multiple {
            for other in poll.options.iter_mut().filter(|o| o.mine) {
                other.mine = false;
                other.votes = other.votes.saturating_sub(1);
            }
        }
        if let Some(choice) = poll.options.get_mut(option) {
            if was_mine && poll.multiple {
                choice.mine = false;
                choice.votes = choice.votes.saturating_sub(1);
            } else if !was_mine {
                choice.mine = true;
                choice.votes += 1;
            }
        }
        let selected: Vec<String> = poll
            .options
            .iter()
            .filter(|o| o.mine)
            .map(|o| o.name.to_string())
            .collect();
        self.bridge.send(Command::Vote {
            chat: chat_id.to_string(),
            poll_id: wire_id.to_string(),
            options: selected,
        });
        self.changed(cx);
    }
}

use super::*;

pub(super) async fn deliver_file(
    client: &Arc<Client>,
    state: &Shared,
    inbound: &ChannelSender<Inbound>,
    chat: String,
    file: OutgoingFile,
    local: MessageId,
) -> Option<String> {
    let OutgoingFile { path, name, voice, as_document, caption, context, quote } = file;
    let sent_at = chrono::Local::now().timestamp();
    let sent = send_file(client, state, &chat, &path, name.as_deref(), voice, as_document, &caption, context).await;
    let wire_id = sent.as_ref().map(|file| file.id.clone());
    if let Some(SentFile { id, media, keys, video }) = sent {
        let attachment = Attachment {
            width: video.as_ref().map_or(0, |video| video.width),
            height: video.as_ref().map_or(0, |video| video.height),
            thumb: None,
            path: Some(path.clone().into()),
            transfer: Transfer::Idle,
        };
        let mut message = outgoing(&id, sent_at, caption.into(), media.clone(), Some(attachment));
        message.quote = quote;
        let thumb = video.as_ref().map(|video| video.frame.clone());
        if let Err(error) = record_sent(state, &chat, message, Some(keys), thumb, sent_at) {
            inbound.send(Inbound::Error(format!("File sent but could not be saved locally: {error}"))).await.ok();
        }
        inbound
            .send(Inbound::FileSent {
                chat: chat.clone(),
                local,
                media,
                video,
            })
            .await
            .ok();
    }
    inbound
        .send(Inbound::SendResult { chat, local, wire_id: wire_id.clone(), sent_at })
        .await
        .ok();
    wire_id
}

pub(super) fn forwarded_context() -> wa::ContextInfo {
    let mut context = wa::ContextInfo::default();
    context.is_forwarded = Some(true);
    context.forwarding_score = Some(1);
    context
}

pub(super) fn reply_message(text: &str, quote: Option<&QuoteTarget>, me: &str, mentioned: Vec<String>) -> wa::Message {
    if quote.is_none() && mentioned.is_empty() {
        return wa::Message::text(text.to_string());
    }
    let mut context = quote.map(|quote| quote_context(quote, me)).unwrap_or_default();
    context.mentioned_jid = mentioned;
    let mut extended = wa::message::ExtendedTextMessage::default();
    extended.text = Some(text.to_string());
    extended.context_info = MessageField::some(context);
    let mut message = wa::Message::default();
    message.extended_text_message = MessageField::some(extended);
    message
}

pub(super) fn quote_context(quote: &QuoteTarget, me: &str) -> wa::ContextInfo {
    let mut context = wa::ContextInfo::default();
    context.stanza_id = Some(quote.wire_id.clone());
    context.participant = Some(quote.participant.clone().unwrap_or_else(|| me.to_string()));
    context.quoted_message = MessageField::some(wa::Message::text(quote.text.clone()));
    context
}

pub(super) fn stored_quote(state: &Shared, quote: &QuoteTarget, me: &str) -> Quote {
    let mine = quote.participant.as_deref().is_none_or(|participant| participant == me);
    Quote {
        target: Some(quote.wire_id.clone().into()),
        sender: if mine {
            Sender::Me
        } else {
            state.with(|state| quote_sender(state, quote.participant.as_deref()))
        },
        text: quote.text.clone().into(),
    }
}

pub(super) fn outgoing(
    id: &str,
    sent_at: i64,
    text: SharedString,
    media: Media,
    attachment: Option<Attachment>,
) -> Message {
    Message {
        id: 0,
        wire_id: Some(id.to_string().into()),
        sender: Sender::Me,
        sender_jid: None,
        sent_at: local_time(sent_at),
        text,
        media,
        link: None,
        quote: None,
        delivery: Delivery::Sent,
        attachment,
        edited: false,
        revoked: false,
        reactions: Vec::new(),
        mentions: Vec::new(),
        starred: false,
    }
}

pub(super) fn record_sent(
    state: &Shared,
    chat: &str,
    message: Message,
    keys: Option<MediaKeys>,
    thumb: Option<Vec<u8>>,
    sent_at: i64,
) -> Result<(), String> {
    state.with(|state| -> Result<(), String> {
        let stored = StoredMessage {
            chat: chat.to_string(),
            sender_name: String::new(),
            message,
            keys,
            thumb,
            expires: db::expires_at(sent_at, db::chat_timer(&state.db, chat)),
        };
        db::save_messages(&mut state.db, &[stored]).map_err(|error| error.to_string())?;
        touch_chat(&state.db, chat, sent_at).map_err(|error| error.to_string())
    })
}

pub(super) fn with_chat_timer(state: &Shared, chat: &str, message: &mut wa::Message) {
    let timer = state.with(|state| db::chat_timer(&state.db, chat));
    if timer > 0 {
        message.set_ephemeral_expiration(timer);
    }
}

pub(super) fn target_ref<'a>(
    chat: &'a Jid,
    id: &str,
    sender: Option<&'a Jid>,
    from_me: bool,
) -> Option<MessageRef<'a>> {
    MessageRef::new(chat, MessageId_::new(id).ok()?, sender, from_me).ok()
}

pub(super) async fn react(client: &Arc<Client>, state: &Shared, chat: &str, wire_id: &str, emoji: &str) -> Result<(), String> {
    let chat_jid = chat.parse::<Jid>().map_err(|error| error.to_string())?;
    let (sender, from_me) = state
        .with(|state| db::message_origin(&state.db, chat, wire_id))
        .ok_or("the message is not stored on this computer")?;
    let sender = sender.parse::<Jid>().ok();
    let target = target_ref(&chat_jid, wire_id, sender.as_ref().filter(|_| !from_me), from_me)
        .ok_or("this message cannot be reacted to")?;
    client.send_reaction(&target, emoji).await.map_err(|error| error.to_string())?;
    store_locally(state, |db| db::save_reaction(db, chat, wire_id, "me", emoji))
}

pub(super) async fn vote(client: &Arc<Client>, state: &Shared, chat: &str, poll_id: &str, options: &[String]) -> Result<(), String> {
    let chat_jid = chat.parse::<Jid>().map_err(|error| error.to_string())?;
    let (poll, me) = state
        .with(|state| db::poll(&state.db, chat, poll_id).map(|poll| (poll, state.me.clone())))
        .ok_or("the poll is not stored on this computer")?;
    let secret = poll
        .secret
        .as_deref()
        .and_then(|s| MessageSecret::try_from(s).ok())
        .ok_or("your phone did not share the key of this poll, vote on your phone instead")?;
    let creator_text = if poll.creator == "me" { me.clone() } else { poll.creator.clone() };
    let creator = creator_text.parse::<Jid>().map_err(|error| error.to_string())?;
    let from_me = creator_text == me;
    let message = target_ref(&chat_jid, poll_id, (!from_me).then_some(&creator), from_me)
        .ok_or("this poll cannot be voted on")?;
    let target = PollRef::new(message, &creator, &secret).map_err(|error| error.to_string())?;
    client.polls().vote(&target, options).await.map_err(|error| error.to_string())?;
    let hashes: Vec<Vec<u8>> = options
        .iter()
        .map(|name| whatsapp_rust::wacore::poll::compute_option_hash(name).to_vec())
        .collect();
    store_locally(state, |db| db::save_vote(db, chat, poll_id, "me", &hashes))
}

pub(super) async fn send_file(
    client: &Arc<Client>,
    state: &Shared,
    chat: &str,
    path: &str,
    shown_name: Option<&str>,
    voice: Option<VoiceNote>,
    as_document: bool,
    caption: &str,
    context: Option<wa::ContextInfo>,
) -> Option<SentFile> {
    let jid = chat.parse::<Jid>().ok()?;
    let file = Path::new(path).to_path_buf();
    let key = crate::security::data_key().ok()?;
    let input_file = file.clone();
    let data = tokio::task::spawn_blocking(move || crate::security::read_media_file(&input_file, &key))
        .await
        .ok()?
        .ok()?;
    let is_gif = crate::video::is_gif(&file);
    let (data, video) = if voice.is_none() && crate::video::is_video(&file) {
        let input = file.clone();
        tokio::task::spawn_blocking(move || match crate::video::prepare(&input, &data, &media_dir()) {
            Ok(mut video) => (video.converted.take().unwrap_or(data), Some(video)),
            Err(error) => {
                log::warn!("sending a video as a file: {error}");
                (data, None)
            }
        })
        .await
        .ok()?
    } else {
        (data, None)
    };
    let (data, length) = if voice.is_none() && !as_document && caption.is_empty() && crate::audio::is_audio(&file) {
        tokio::task::spawn_blocking(move || {
            let length = crate::audio::probe(&data).map_err(|error| log::warn!("sending audio as a file: {error}")).ok();
            (data, length)
        })
        .await
        .ok()?
    } else {
        (data, None)
    };
    let mime = if video.is_some() { "video/mp4" } else { mime_for(&file) };
    let is_photo = voice.is_none() && crate::files::is_photo(&file);
    let (media_type, kind) = if voice.is_some() || length.is_some() {
        (MediaType::Audio, "audio")
    } else if is_photo {
        (MediaType::Image, "image")
    } else if video.is_some() {
        (MediaType::Video, "video")
    } else {
        (MediaType::Document, "document")
    };
    let preview = if is_photo {
        let copy = data.clone();
        tokio::task::spawn_blocking(move || photo_preview(&copy)).await.ok().flatten()
    } else {
        None
    };
    let upload = client
        .upload(data, media_type, UploadOptions::default())
        .await
        .map_err(|error| log::error!("upload failed: {error}"))
        .ok()?;
    let caption = (!caption.is_empty()).then(|| caption.to_string());
    let context = context.map(MessageField::some).unwrap_or_default();
    let mut message = wa::Message::default();
    let name = shown_name
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .or_else(|| file.file_name().map(|n| n.to_string_lossy().to_string()))
        .unwrap_or_else(|| "File".to_string());
    let media = match (kind, &video) {
        ("audio", _) => {
            let mut audio = wa::message::AudioMessage::default();
            audio.url = Some(upload.url.clone());
            audio.direct_path = Some(upload.direct_path.clone());
            audio.media_key = Some(upload.media_key.to_vec());
            audio.file_sha256 = Some(upload.file_sha256.to_vec());
            audio.file_enc_sha256 = Some(upload.file_enc_sha256.to_vec());
            audio.file_length = Some(upload.file_length);
            audio.media_key_timestamp = Some(upload.media_key_timestamp);
            audio.mimetype = Some(mime.to_string());
            audio.context_info = context;
            audio.ptt = Some(voice.is_some());
            audio.seconds = voice.as_ref().map_or(length, |note| Some(note.seconds));
            audio.waveform = voice.as_ref().filter(|note| !note.waveform.is_empty()).map(|note| note.waveform.to_vec());
            audio.streaming_sidecar = upload.streaming_sidecar.clone();
            message.audio_message = MessageField::some(audio);
            match voice {
                Some(note) => Media::Voice(note),
                None => Media::File(crate::audio::shown(&name, length.unwrap_or(0))),
            }
        }
        ("video", Some(shown)) => {
            let mut video = wa::message::VideoMessage::default();
            video.url = Some(upload.url.clone());
            video.direct_path = Some(upload.direct_path.clone());
            video.media_key = Some(upload.media_key.to_vec());
            video.file_sha256 = Some(upload.file_sha256.to_vec());
            video.file_enc_sha256 = Some(upload.file_enc_sha256.to_vec());
            video.file_length = Some(upload.file_length);
            video.media_key_timestamp = Some(upload.media_key_timestamp);
            video.streaming_sidecar = upload.streaming_sidecar.clone();
            video.mimetype = Some(mime.to_string());
            video.caption = caption;
            video.context_info = context;
            video.jpeg_thumbnail = photo_preview(&shown.frame).map(|(thumb, _, _)| thumb);
            video.width = Some(shown.width);
            video.height = Some(shown.height);
            video.seconds = Some(shown.seconds);
            video.gif_playback = Some(is_gif);
            message.video_message = MessageField::some(video);
            Media::Video {
                seconds: shown.seconds,
                gif: is_gif,
            }
        }
        ("image", _) => {
            let mut image = wa::message::ImageMessage::default();
            image.url = Some(upload.url.clone());
            image.direct_path = Some(upload.direct_path.clone());
            image.media_key = Some(upload.media_key.to_vec());
            image.file_sha256 = Some(upload.file_sha256.to_vec());
            image.file_enc_sha256 = Some(upload.file_enc_sha256.to_vec());
            image.file_length = Some(upload.file_length);
            image.media_key_timestamp = Some(upload.media_key_timestamp);
            image.mimetype = Some(mime.to_string());
            image.caption = caption;
            image.context_info = context;
            if let Some((thumb, width, height)) = &preview {
                image.jpeg_thumbnail = Some(thumb.clone());
                image.width = Some(*width);
                image.height = Some(*height);
            }
            message.image_message = MessageField::some(image);
            Media::Photo
        }
        _ => {
            let mut document = wa::message::DocumentMessage::default();
            document.url = Some(upload.url.clone());
            document.direct_path = Some(upload.direct_path.clone());
            document.media_key = Some(upload.media_key.to_vec());
            document.file_sha256 = Some(upload.file_sha256.to_vec());
            document.file_enc_sha256 = Some(upload.file_enc_sha256.to_vec());
            document.file_length = Some(upload.file_length);
            document.media_key_timestamp = Some(upload.media_key_timestamp);
            document.mimetype = Some(mime.to_string());
            document.file_name = Some(name.clone());
            document.title = Some(name.clone());
            document.caption = caption;
            document.context_info = context;
            message.document_message = MessageField::some(document);
            Media::File(FileInfo {
                name: name.clone().into(),
                meta: size_label(Some(upload.file_length)).into(),
            })
        }
    };
    with_chat_timer(state, chat, &mut message);
    let sent = client
        .send_message(jid, message)
        .await
        .map_err(|error| log::error!("send failed: {error}"))
        .ok()?;
    let keys = MediaKeys {
        direct_path: upload.direct_path,
        media_key: upload.media_key.to_vec(),
        sha: upload.file_sha256.to_vec(),
        enc: Some(upload.file_enc_sha256.to_vec()),
        len: upload.file_length,
        kind: kind.to_string(),
        mime: mime.to_string(),
    };
    Some(SentFile {
        id: sent.message_id.to_string(),
        media,
        keys,
        video: video.map(|video| VideoPreview {
            width: video.width,
            height: video.height,
            frame: video.frame,
        }),
    })
}

pub(super) async fn send_card(
    client: &Arc<Client>,
    state: &Shared,
    inbound: &ChannelSender<Inbound>,
    chat: &str,
    media: Media,
    sent_at: i64,
) -> Option<String> {
    let jid = chat.parse::<Jid>().ok()?;
    let mut secret = [0; 32];
    getrandom::fill(&mut secret)
        .map_err(|error| log::error!("could not create a message key: {error}"))
        .ok()?;
    let mut message = card_message(&media, &secret)?;
    with_chat_timer(state, chat, &mut message);
    let sent = client
        .send_message(jid, message)
        .await
        .map_err(|error| log::error!("send failed: {error}"))
        .ok()?;
    let id = sent.message_id.to_string();
    let saved = save_own_poll(state, chat, &id, &media, &secret)
        .and_then(|()| record_sent(state, chat, outgoing(&id, sent_at, SharedString::default(), media, None), None, None, sent_at));
    if let Err(error) = saved {
        report(inbound, format!("Message sent but could not be saved locally: {error}")).await;
    }
    Some(id)
}

pub(super) fn save_own_poll(state: &Shared, chat: &str, id: &str, media: &Media, secret: &[u8; 32]) -> Result<(), String> {
    let Media::Poll(poll) = media else {
        return Ok(());
    };
    let creator = state.with(|state| state.me.clone());
    let stored = db::StoredPoll {
        question: poll.question.to_string(),
        options: poll.options.iter().map(|option| option.name.to_string()).collect(),
        selectable: selectable(poll),
        secret: Some(secret.to_vec()),
        creator,
    };
    store_locally(state, |db| db::save_poll(db, chat, id, &stored))
}

pub(super) fn add_link_preview(message: &mut wa::Message, text: &str, link: &LinkPreview) {
    let Some(address) = crate::link_preview::first_link(text) else {
        return;
    };
    message.conversation = None;
    let extended = message.extended_text_message.get_or_insert_default();
    extended.text = Some(text.to_string());
    extended.matched_text = Some(address.to_string());
    extended.title = Some(link.title.to_string());
    extended.description = (!link.description.is_empty()).then(|| link.description.to_string());
    extended.jpeg_thumbnail = link.thumb.as_ref().map(|thumb| thumb.bytes.clone());
}

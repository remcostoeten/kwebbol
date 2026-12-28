use whatsapp_rust::prelude::*;

use crate::cards::shared_contact;
use crate::db::MediaKeys;
use crate::marked::read_pin;
use crate::model::{FileInfo, LinkPreview, LiveLocation, Media, PollInfo, PollOption, VoiceNote};
use crate::placeholder::needs_placeholder;

pub struct PollDraft {
    pub question: String,
    pub options: Vec<String>,
    pub selectable: u32,
    pub secret: Option<Vec<u8>>,
}

pub struct Content {
    pub poll: Option<PollDraft>,
    pub text: String,
    pub mentions: Vec<String>,
    pub media: Media,
    pub link: Option<LinkPreview>,
    pub quote: Option<(Option<String>, Option<String>, String)>,
    pub keys: Option<MediaKeys>,
    pub thumb: Option<Vec<u8>>,
    pub width: u32,
    pub height: u32,
    pub timer: u32,
}

pub enum Parsed {
    Content(Content),
    Reaction { target: String, emoji: String },
    PollVote { poll_id: String, payload: Vec<u8>, iv: Vec<u8> },
    Edit { target: String, text: String },
    Revoke { target: String },
    Timer { seconds: u32 },
    Skip,
    Pin { target: String, seconds: u32 },
}

/**
 * @name size_label
 * @description A file size as shown under its name, or nothing when it is not known.
 *
 * @example
 * assert_eq!(size_label(Some(2048)), "2 KB");
 */
pub fn size_label(bytes: Option<u64>) -> String {
    match bytes {
        Some(b) if b >= 1_048_576 => format!("{:.1} MB", b as f64 / 1_048_576.),
        Some(b) => format!("{} KB", (b / 1024).max(1)),
        None => String::new(),
    }
}

fn summary_text(message: &wa::Message) -> String {
    match parse(message) {
        Parsed::Content(content) if content.text.is_empty() => {
            content.media.summary().map(|s| s.to_string()).unwrap_or_default()
        }
        Parsed::Content(content) => content.text,
        _ => String::new(),
    }
}

fn keys(
    kind: &str,
    direct_path: &Option<String>,
    media_key: &Option<Vec<u8>>,
    sha: &Option<Vec<u8>>,
    enc: &Option<Vec<u8>>,
    len: Option<u64>,
    mime: &Option<String>,
) -> Option<MediaKeys> {
    Some(MediaKeys {
        direct_path: direct_path.clone()?,
        media_key: media_key.clone()?,
        sha: sha.clone()?,
        enc: enc.clone(),
        len: len.unwrap_or(0),
        kind: kind.to_string(),
        mime: mime.clone().unwrap_or_default(),
    })
}

fn view_once_label(media: &Media) -> &'static str {
    match media {
        Media::Photo => "View once photo",
        Media::Video { .. } => "View once video",
        Media::Voice(_) => "View once voice message",
        _ => "View once message",
    }
}

/**
 * @name parse
 * @description What an incoming message is: something to show in the chat, or a change to an earlier message.
 *
 * @example
 * if let Parsed::Content(content) = parse(&message) { println!("{}", content.text); }
 */
pub fn parse(message: &wa::Message) -> Parsed {
    let base = message.get_base_message();
    if let Some(protocol) = base.protocol_message.as_option() {
        if protocol.r#type.map(|kind| kind as i32) == Some(3) {
            return Parsed::Timer {
                seconds: protocol.ephemeral_expiration.unwrap_or(0),
            };
        }
        let target = protocol.key.as_option().and_then(|key| key.id.clone());
        let Some(target) = target else {
            return Parsed::Skip;
        };
        return match protocol.r#type.map(|kind| kind as i32) {
            Some(0) => Parsed::Revoke { target },
            Some(14) => match protocol.edited_message.as_option() {
                Some(edited) => Parsed::Edit {
                    target,
                    text: summary_text(edited),
                },
                None => Parsed::Skip,
            },
            _ => Parsed::Skip,
        };
    }
    if let Some(reaction) = base.reaction_message.as_option() {
        let target = reaction.key.as_option().and_then(|key| key.id.clone());
        return match target {
            Some(target) => Parsed::Reaction {
                target,
                emoji: reaction.text.clone().unwrap_or_default(),
            },
            None => Parsed::Skip,
        };
    }
    if let Some(update) = base.poll_update_message.as_option() {
        let poll_id = update.poll_creation_message_key.as_option().and_then(|key| key.id.clone());
        let vote = update.vote.as_option();
        return match (poll_id, vote.and_then(|v| v.enc_payload.clone()), vote.and_then(|v| v.enc_iv.clone())) {
            (Some(poll_id), Some(payload), Some(iv)) => Parsed::PollVote { poll_id, payload, iv },
            _ => Parsed::Skip,
        };
    }
    if let Some((target, seconds)) = read_pin(message, None) {
        return Parsed::Pin { target, seconds };
    }
    let secret = message
        .message_context_info
        .as_option()
        .and_then(|context| context.message_secret.clone());
    let mut poll = None;
    let mut text = base.text_content().unwrap_or_default().to_string();
    let mut content_keys = None;
    let mut thumb = None;
    let mut width = 0;
    let mut height = 0;
    let caption = |value: &Option<String>| value.clone().unwrap_or_default();
    let mut media = if let Some(image) = base.image_message.as_option() {
        if text.is_empty() {
            text = caption(&image.caption);
        }
        content_keys = keys("image", &image.direct_path, &image.media_key, &image.file_sha256, &image.file_enc_sha256, image.file_length, &image.mimetype);
        thumb = image.jpeg_thumbnail.clone();
        width = image.width.unwrap_or(0);
        height = image.height.unwrap_or(0);
        Media::Photo
    } else if let Some(video) = base.video_message.as_option() {
        if text.is_empty() {
            text = caption(&video.caption);
        }
        content_keys = keys("video", &video.direct_path, &video.media_key, &video.file_sha256, &video.file_enc_sha256, video.file_length, &video.mimetype);
        thumb = video.jpeg_thumbnail.clone();
        width = video.width.unwrap_or(0);
        height = video.height.unwrap_or(0);
        Media::Video {
            seconds: video.seconds.unwrap_or(0),
            gif: video.gif_playback.unwrap_or(false),
        }
    } else if let Some(audio) = base.audio_message.as_option() {
        content_keys = keys("audio", &audio.direct_path, &audio.media_key, &audio.file_sha256, &audio.file_enc_sha256, audio.file_length, &audio.mimetype);
        let seconds = audio.seconds.unwrap_or(0);
        if audio.ptt.unwrap_or(false) {
            Media::Voice(VoiceNote {
                seconds,
                waveform: audio.waveform.clone().unwrap_or_default().into(),
            })
        } else {
            let name = match crate::files::extension_for(audio.mimetype.as_deref().unwrap_or_default()) {
                Some(extension) => format!("Audio.{extension}"),
                None => "Audio".to_string(),
            };
            Media::File(crate::audio::shown(&name, seconds))
        }
    } else if let Some(document) = base.document_message.as_option() {
        if text.is_empty() {
            text = caption(&document.caption);
        }
        content_keys = keys("document", &document.direct_path, &document.media_key, &document.file_sha256, &document.file_enc_sha256, document.file_length, &document.mimetype);
        let name = document
            .file_name
            .clone()
            .or_else(|| document.title.clone())
            .unwrap_or_else(|| "Document".to_string());
        Media::File(FileInfo {
            name: name.into(),
            meta: size_label(document.file_length).into(),
        })
    } else if let Some(location) = base.location_message.as_option() {
        let lat = location.degrees_latitude.unwrap_or(0.);
        let lng = location.degrees_longitude.unwrap_or(0.);
        if location.is_live == Some(true) {
            Media::LiveLocation(LiveLocation { lat, lng, until: None, stopped: false })
        } else {
            Media::Location { lat, lng }
        }
    } else if let Some(location) = base.live_location_message.as_option() {
        Media::LiveLocation(LiveLocation {
            lat: location.degrees_latitude.unwrap_or(0.),
            lng: location.degrees_longitude.unwrap_or(0.),
            until: None,
            stopped: false,
        })
    } else if let Some(sticker) = base.sticker_message.as_option() {
        content_keys = keys("sticker", &sticker.direct_path, &sticker.media_key, &sticker.file_sha256, &sticker.file_enc_sha256, sticker.file_length, &sticker.mimetype);
        width = sticker.width.unwrap_or(0);
        height = sticker.height.unwrap_or(0);
        Media::Sticker
    } else if let Some(contact) = base.contact_message.as_option() {
        Media::contacts(vec![shared_contact(contact)])
    } else if let Some(list) = base.contacts_array_message.as_option().filter(|list| !list.contacts.is_empty()) {
        Media::contacts(list.contacts.iter().map(shared_contact).collect())
    } else if let Some(created) = base
        .poll_creation_message
        .as_option()
        .or_else(|| base.poll_creation_message_v2.as_option())
        .or_else(|| base.poll_creation_message_v3.as_option())
    {
        let question = created.name.clone().unwrap_or_default();
        let options: Vec<String> = created
            .options
            .iter()
            .filter_map(|option| option.option_name.clone())
            .collect();
        poll = Some(PollDraft {
            question: question.clone(),
            options: options.clone(),
            selectable: created.selectable_options_count.unwrap_or(1),
            secret: secret.clone(),
        });
        Media::Poll(PollInfo {
            question: question.into(),
            options: options
                .into_iter()
                .map(|name| PollOption {
                    name: name.into(),
                    votes: 0,
                    mine: false,
                })
                .collect(),
            multiple: created.selectable_options_count.unwrap_or(1) != 1,
        })
    } else {
        Media::None
    };
    if text.is_empty() && matches!(media, Media::None) && !message.is_view_once() {
        if !needs_placeholder(message) {
            return Parsed::Skip;
        }
        media = Media::Unsupported;
    }
    let mut link = None;
    let mut quote = None;
    if let Some(extended) = base.extended_text_message.as_option() {
        if let Some(title) = extended.title.clone().filter(|t| !t.is_empty()) {
            let url = extended.matched_text.clone().unwrap_or_default();
            let domain = url
                .split("//")
                .nth(1)
                .unwrap_or(&url)
                .split('/')
                .next()
                .unwrap_or_default()
                .trim_start_matches("www.")
                .to_string();
            link = Some(LinkPreview {
                title: title.into(),
                description: extended.description.clone().unwrap_or_default().into(),
                domain: domain.into(),
                thumb: None,
            });
        }
        if let Some(context) = extended.context_info.as_option()
            && let Some(quoted) = context.quoted_message.as_option()
        {
            quote = Some((
                context.stanza_id.clone(),
                context.participant.clone(),
                summary_text(quoted),
            ));
        }
    }
    if message.is_view_once() {
        text.clear();
        link = None;
        content_keys = None;
        thumb = None;
        (width, height) = (0, 0);
        media = Media::ViewOnce(view_once_label(&media).into());
    }
    Parsed::Content(Content {
        poll,
        text,
        mentions: match media {
            Media::ViewOnce(_) => Vec::new(),
            _ => message.context_info().map(|context| context.mentioned_jid.clone()).unwrap_or_default(),
        },
        media,
        link,
        quote,
        keys: content_keys,
        thumb,
        width,
        height,
        timer: base.get_ephemeral_expiration().unwrap_or(0),
    })
}

use super::*;

pub(super) fn media_columns(media: &Media) -> (&'static str, String) {
    match media {
        Media::None => ("", String::new()),
        Media::Photo => ("photo", String::new()),
        Media::Video { seconds, gif } => (if *gif { "gif" } else { "video" }, seconds.to_string()),
        Media::Sticker => ("sticker", String::new()),
        Media::Voice(note) => ("voice", voice_meta(note)),
        Media::File(file) => ("file", format!("{}\u{1f}{}", file.name, file.meta)),
        Media::Location { lat, lng } => ("location", format!("{lat},{lng}")),
        Media::LiveLocation(live) => {
            let until = live.until.map(|until| unix_seconds(until).to_string()).unwrap_or_default();
            let stopped = if live.stopped { "stopped" } else { "" };
            ("location", format!("{},{},live,{until},{stopped}", live.lat, live.lng))
        }
        Media::Contact { name, number } => ("contact", format!("{name}\u{1f}{number}")),
        Media::Contacts(people) => {
            let entries: Vec<String> =
                people.iter().map(|person| format!("{}\u{1f}{}", person.name, person.number)).collect();
            ("contact", entries.join("\u{1e}"))
        }
        Media::Poll(poll) => ("poll", poll.question.to_string()),
        Media::ViewOnce(label) => ("view_once", label.to_string()),
        Media::Unsupported => ("unsupported", String::new()),
        Media::Notice(line) => ("notice", line.to_string()),
    }
}

pub(super) fn voice_meta(note: &VoiceNote) -> String {
    let mut meta = note.seconds.to_string();
    if !note.waveform.is_empty() {
        meta.push('\u{1f}');
        meta.extend(note.waveform.iter().map(|bar| format!("{bar:02x}")));
    }
    meta
}

pub(super) fn voice_from(meta: &str) -> VoiceNote {
    let (seconds, bars) = meta.split_once('\u{1f}').unwrap_or((meta, ""));
    VoiceNote {
        seconds: seconds.parse().unwrap_or(0),
        waveform: (0..bars.len() / 2)
            .filter_map(|ix| u8::from_str_radix(bars.get(ix * 2..ix * 2 + 2)?, 16).ok())
            .collect(),
    }
}

pub(super) fn media_from(kind: &str, meta: &str) -> Media {
    match kind {
        "photo" => Media::Photo,
        "video" | "gif" => Media::Video {
            seconds: meta.parse().unwrap_or(0),
            gif: kind == "gif",
        },
        "sticker" => Media::Sticker,
        "voice" => Media::Voice(voice_from(meta)),
        "file" => {
            let (name, detail) = meta.split_once('\u{1f}').unwrap_or((meta, ""));
            Media::File(FileInfo {
                name: name.to_string().into(),
                meta: detail.to_string().into(),
            })
        }
        "location" => {
            let mut parts = meta.split(',');
            let mut degrees = || parts.next().and_then(|part| part.parse::<f64>().ok()).unwrap_or(0.);
            let (lat, lng) = (degrees(), degrees());
            if parts.next() != Some("live") {
                return Media::Location { lat, lng };
            }
            Media::LiveLocation(LiveLocation {
                lat,
                lng,
                until: parts.next().and_then(|part| part.parse::<i64>().ok()).map(local_time),
                stopped: parts.next() == Some("stopped"),
            })
        }
        "contact" => Media::contacts(
            meta.split('\u{1e}')
                .map(|entry| {
                    let (name, number) = entry.split_once('\u{1f}').unwrap_or((entry, ""));
                    SharedContact {
                        name: name.to_string().into(),
                        number: number.to_string().into(),
                    }
                })
                .collect(),
        ),
        "poll" => Media::Poll(PollInfo {
            question: meta.to_string().into(),
            options: Vec::new(),
            multiple: false,
        }),
        "view_once" => Media::ViewOnce(meta.to_string().into()),
        "unsupported" => Media::Unsupported,
        "notice" => Media::Notice(meta.to_string().into()),
        _ => Media::None,
    }
}

pub(super) fn message_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Message> {
    message_from_row_at(row, 0)
}

pub(super) fn message_from_row_at(row: &rusqlite::Row<'_>, offset: usize) -> rusqlite::Result<Message> {
    let wire_id: String = row.get(offset)?;
    let sender_jid: String = row.get(offset + 1)?;
    let sender_name: String = row.get(offset + 2)?;
    let from_me: bool = row.get(offset + 3)?;
    let ts: i64 = row.get(offset + 4)?;
    let text: String = row.get(offset + 5)?;
    let media: String = row.get(offset + 6)?;
    let media_meta: String = row.get(offset + 7)?;
    let quote_id: Option<String> = row.get(offset + 8)?;
    let quote_sender: Option<String> = row.get(offset + 9)?;
    let quote_text: Option<String> = row.get(offset + 10)?;
    let link_title: Option<String> = row.get(offset + 11)?;
    let link_desc: Option<String> = row.get(offset + 12)?;
    let link_domain: Option<String> = row.get(offset + 13)?;
    let delivery: i64 = row.get(offset + 14)?;
    let width: u32 = row.get(offset + 15)?;
    let height: u32 = row.get(offset + 16)?;
    let thumb: Option<Vec<u8>> = row.get(offset + 17)?;
    let local_path: Option<String> = row.get(offset + 18)?;
    let edited: bool = row.get(offset + 19)?;
    let revoked: bool = row.get(offset + 20)?;
    let downloadable: bool = row.get(offset + 21)?;
    let mentions: String = row.get(offset + 22)?;
    let starred: bool = row.get(offset + 23)?;

    let sender = if from_me {
        Sender::Me
    } else if sender_name.is_empty() {
        Sender::Contact(phone_label(&sender_jid).into())
    } else {
        Sender::Contact(sender_name.into())
    };
    let quote = quote_text.map(|text| Quote {
        target: quote_id.map(SharedString::from),
        sender: match quote_sender.as_deref() {
            None | Some("") => Sender::Me,
            Some(name) => Sender::Contact(name.to_string().into()),
        },
        text: text.into(),
    });
    let link = link_title.map(|title| LinkPreview {
        title: title.into(),
        description: link_desc.unwrap_or_default().into(),
        domain: link_domain.unwrap_or_default().into(),
        thumb: None,
    });
    let attachment = (downloadable || local_path.is_some()).then(|| Attachment {
        width,
        height,
        thumb: thumb.as_deref().and_then(thumbnail),
        path: local_path
            .filter(|path| Path::new(path).exists())
            .map(SharedString::from),
        transfer: Transfer::Idle,
    });
    Ok(Message {
        id: 0,
        wire_id: Some(wire_id.into()),
        sender,
        sender_jid: (!sender_jid.is_empty()).then(|| sender_jid.into()),
        sent_at: local_time(ts),
        text: text.into(),
        media: media_from(&media, &media_meta),
        link,
        quote,
        delivery: Delivery::from_code(delivery),
        attachment,
        edited,
        revoked,
        reactions: Vec::new(),
        mentions: decode_mentions(&mentions),
        starred,
    })
}

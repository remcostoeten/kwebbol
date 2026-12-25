use whatsapp_rust::prelude::*;

use crate::model::{Media, PollInfo, PollOption, SharedContact};

pub const FEWEST_OPTIONS: usize = 2;
pub const MOST_OPTIONS: usize = 12;
const LONGEST_QUESTION: usize = 255;
const LONGEST_OPTION: usize = 100;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum PollProblem {
    NoQuestion,
    LongQuestion,
    FewOptions,
    ManyOptions,
    LongOption,
    Duplicate(String),
}

impl PollProblem {
    /**
     * @name message
     * @description Says what has to change before the poll can be sent.
     *
     * @example
     * let help = PollProblem::NoQuestion.message();
     */
    pub fn message(&self) -> String {
        match self {
            Self::NoQuestion => "Write a question first.".to_string(),
            Self::LongQuestion => format!("Use at most {LONGEST_QUESTION} characters for the question."),
            Self::FewOptions => "Write at least two options.".to_string(),
            Self::ManyOptions => format!("Use at most {MOST_OPTIONS} options."),
            Self::LongOption => format!("Use at most {LONGEST_OPTION} characters for an option."),
            Self::Duplicate(option) => format!("\"{option}\" is in the list twice. Change one of them."),
        }
    }
}

/**
 * @name new_poll
 * @description Turns what was typed into a poll. Empty options are left out, and the problem is returned when it cannot be sent.
 *
 * @example
 * let poll = new_poll("Dinner?", &["Pizza".into(), "Soup".into()], false)?;
 */
pub fn new_poll(question: &str, options: &[String], multiple: bool) -> Result<PollInfo, PollProblem> {
    let question = clean(question);
    let options: Vec<String> = options.iter().map(|option| clean(option)).filter(|option| !option.is_empty()).collect();
    if let Some(option) = options.iter().enumerate().find_map(|(ix, option)| options[..ix].contains(option).then_some(option)) {
        return Err(PollProblem::Duplicate(option.clone()));
    }
    if question.is_empty() {
        return Err(PollProblem::NoQuestion);
    }
    if question.chars().count() > LONGEST_QUESTION {
        return Err(PollProblem::LongQuestion);
    }
    if options.iter().any(|option| option.chars().count() > LONGEST_OPTION) {
        return Err(PollProblem::LongOption);
    }
    if options.len() < FEWEST_OPTIONS {
        return Err(PollProblem::FewOptions);
    }
    if options.len() > MOST_OPTIONS {
        return Err(PollProblem::ManyOptions);
    }
    Ok(PollInfo {
        question: question.into(),
        options: options
            .into_iter()
            .map(|name| PollOption {
                name: name.into(),
                votes: 0,
                mine: false,
            })
            .collect(),
        multiple,
    })
}

fn clean(text: &str) -> String {
    text.split(char::is_control).collect::<Vec<_>>().join(" ").trim().to_string()
}

/**
 * @name selectable
 * @description How many options a voter may choose, as WhatsApp writes it. Zero means any number.
 *
 * @example
 * let count = selectable(&poll);
 */
pub fn selectable(poll: &PollInfo) -> u32 {
    if poll.multiple { 0 } else { 1 }
}

/**
 * @name vcard
 * @description Writes a contact card that opens as a WhatsApp contact on the other side.
 *
 * @example
 * let card = vcard("Lotte Bakker", "+31612345678");
 */
pub fn vcard(name: &str, number: &str) -> String {
    let name = escape(name);
    let digits: String = number.chars().filter(char::is_ascii_digit).collect();
    format!(
        "BEGIN:VCARD\nVERSION:3.0\nN:;{name};;;\nFN:{name}\nTEL;type=CELL;type=VOICE;waid={digits}:+{digits}\nEND:VCARD"
    )
}

/**
 * @name vcard_number
 * @description The number on a contact card. The one WhatsApp knows wins, written with its country code.
 *
 * @example
 * assert_eq!(vcard_number("TEL;waid=31612345678:06 12345678"), "+31612345678");
 */
pub fn vcard_number(vcard: &str) -> String {
    let mut first = None;
    for line in vcard.lines() {
        let Some((property, value)) = line.split_once(':') else {
            continue;
        };
        let mut parts = property.split(';');
        let name = parts.next().and_then(|name| name.rsplit('.').next());
        if !name.is_some_and(|name| name.eq_ignore_ascii_case("TEL")) {
            continue;
        }
        let known = parts
            .filter_map(|part| part.split_once('='))
            .find(|(key, _)| key.eq_ignore_ascii_case("waid"))
            .map(|(_, id)| id.trim());
        if let Some(id) = known.filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit())) {
            return format!("+{id}");
        }
        first.get_or_insert_with(|| clean(value.rsplit(':').next().unwrap_or_default()));
    }
    first.unwrap_or_default()
}

/**
 * @name shared_contact
 * @description The name and number on a received contact card.
 *
 * @example
 * let people: Vec<_> = list.contacts.iter().map(shared_contact).collect();
 */
pub fn shared_contact(card: &wa::message::ContactMessage) -> SharedContact {
    let number = vcard_number(card.vcard.as_deref().unwrap_or_default());
    let name = clean(card.display_name.as_deref().unwrap_or_default());
    let name = match (name.is_empty(), number.is_empty()) {
        (false, _) => name,
        (true, false) => number.clone(),
        (true, true) => "Contact".to_string(),
    };
    SharedContact {
        name: name.into(),
        number: number.into(),
    }
}

/**
 * @name contact_jid
 * @description The WhatsApp id of a shared number. A number without a country code has none.
 *
 * @example
 * assert_eq!(contact_jid("+31 6 12345678").as_deref(), Some("31612345678@s.whatsapp.net"));
 */
pub fn contact_jid(number: &str) -> Option<String> {
    let number = number.trim();
    let international = number.strip_prefix('+').or_else(|| number.strip_prefix("00"))?;
    let digits: String = international.replace("(0)", "").chars().filter(char::is_ascii_digit).collect();
    (8..=15).contains(&digits.len()).then(|| format!("{digits}@s.whatsapp.net"))
}

/**
 * @name savable_number
 * @description Whether a chat id is the phone number of a person, which can be saved as a contact.
 *
 * @example
 * assert!(savable_number("31612345678@s.whatsapp.net"));
 */
pub fn savable_number(jid: &str) -> bool {
    jid.strip_suffix("@s.whatsapp.net").is_some_and(|number| {
        (7..=15).contains(&number.len()) && number.bytes().all(|digit| digit.is_ascii_digit())
    })
}

fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.trim().chars() {
        match c {
            '\\' | ',' | ';' => escaped.extend(['\\', c]),
            '\n' => escaped.push_str("\\n"),
            c if c.is_control() => {}
            c => escaped.push(c),
        }
    }
    escaped
}

/**
 * @name card_message
 * @description Builds the WhatsApp message for a poll, contact or location. The secret lets the members of the chat vote.
 *
 * @example
 * let message = card_message(&Media::Location { lat: 52.37, lng: 4.89 }, &secret);
 */
pub fn card_message(media: &Media, secret: &[u8; 32]) -> Option<wa::Message> {
    let mut message = wa::Message::default();
    match media {
        Media::Poll(poll) => {
            let mut created = wa::message::PollCreationMessage::default();
            created.name = Some(poll.question.to_string());
            created.options = poll
                .options
                .iter()
                .map(|option| {
                    let mut choice = wa::message::poll_creation_message::Option::default();
                    choice.option_name = Some(option.name.to_string());
                    choice
                })
                .collect();
            created.selectable_options_count = Some(selectable(poll));
            created.poll_content_type = Some(wa::message::PollContentType::TEXT);
            if poll.multiple {
                message.poll_creation_message = MessageField::some(created);
            } else {
                message.poll_creation_message_v3 = MessageField::some(created);
            }
            let mut context = wa::MessageContextInfo::default();
            context.message_secret = Some(secret.to_vec());
            message.message_context_info = MessageField::some(context);
        }
        Media::Contact { name, number } => {
            let mut contact = wa::message::ContactMessage::default();
            contact.display_name = Some(name.to_string());
            contact.vcard = Some(vcard(name, number));
            message.contact_message = MessageField::some(contact);
        }
        Media::Location { lat, lng } => {
            let mut location = wa::message::LocationMessage::default();
            location.degrees_latitude = Some(*lat);
            location.degrees_longitude = Some(*lng);
            message.location_message = MessageField::some(location);
        }
        _ => return None,
    }
    Some(message)
}

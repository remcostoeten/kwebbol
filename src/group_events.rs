#[derive(Clone, Debug)]
pub struct Person {
    pub jid: String,
    pub name: String,
    pub me: bool,
}

#[derive(Clone, Debug)]
pub enum GroupChange {
    Added(Vec<Person>),
    Removed(Vec<Person>),
    Promoted(Vec<Person>),
    Demoted(Vec<Person>),
    Renamed(String),
    Described(Option<String>),
}

/**
 * @name group_line
 * @description The line a chat shows for a change to its group, naming who made it when WhatsApp says who. Gives nothing when there is nobody or no name to show.
 *
 * @example
 * let line = group_line(Some(&anna), &GroupChange::Added(vec![bob]));
 */
pub fn group_line(actor: Option<&Person>, change: &GroupChange) -> Option<String> {
    let line = match change {
        GroupChange::Renamed(name) if name.is_empty() => return None,
        GroupChange::Renamed(name) => match actor {
            Some(actor) => format!("{} changed the group name to “{name}”", subject(actor)),
            None => format!("The group name changed to “{name}”"),
        },
        GroupChange::Described(description) => {
            let text = description
                .as_deref()
                .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
                .filter(|text| !text.is_empty());
            match (actor, text) {
                (Some(actor), Some(text)) => {
                    format!("{} changed the group description: {text}", subject(actor))
                }
                (None, Some(text)) => format!("The group description changed: {text}"),
                (Some(actor), None) => format!("{} removed the group description", subject(actor)),
                (None, None) => "The group description was removed".to_string(),
            }
        }
        GroupChange::Added(people)
        | GroupChange::Removed(people)
        | GroupChange::Promoted(people)
        | GroupChange::Demoted(people)
            if people.is_empty() =>
        {
            return None;
        }
        GroupChange::Added(people) => match someone_else(actor, people) {
            Some(actor) => format!("{} added {}", subject(actor), names(people, false)),
            None => format!("{} joined", names(people, true)),
        },
        GroupChange::Removed(people) => match someone_else(actor, people) {
            Some(actor) => format!("{} removed {}", subject(actor), names(people, false)),
            None => format!("{} left", names(people, true)),
        },
        GroupChange::Promoted(people) => {
            let admin = if people.len() > 1 {
                "admins"
            } else {
                "an admin"
            };
            match someone_else(actor, people) {
                Some(actor) => {
                    let promoted = names(people, false);
                    format!("{} made {promoted} {admin}", subject(actor))
                }
                None => format!("{} {} now {admin}", names(people, true), are(people)),
            }
        }
        GroupChange::Demoted(people) => {
            let admin = if people.len() > 1 {
                "admins"
            } else {
                "an admin"
            };
            match someone_else(actor, people) {
                Some(actor) => {
                    let demoted = names(people, false);
                    format!("{} removed {demoted} as admin", subject(actor))
                }
                None => format!("{} {} no longer {admin}", names(people, true), are(people)),
            }
        }
    };
    Some(line)
}

fn someone_else<'a>(actor: Option<&'a Person>, people: &[Person]) -> Option<&'a Person> {
    actor.filter(|actor| !people.iter().any(|person| person.jid == actor.jid))
}

fn subject(person: &Person) -> &str {
    if person.me { "You" } else { &person.name }
}

fn are(people: &[Person]) -> &'static str {
    if people.len() > 1 || people.iter().any(|person| person.me) {
        "are"
    } else {
        "is"
    }
}

fn names(people: &[Person], opens_the_line: bool) -> String {
    let mut ordered: Vec<&Person> = people.iter().collect();
    ordered.sort_by_key(|person| !person.me);
    let mut shown: Vec<&str> = ordered
        .iter()
        .enumerate()
        .map(
            |(ix, person)| match (person.me, opens_the_line && ix == 0) {
                (true, true) => "You",
                (true, false) => "you",
                (false, _) => &person.name,
            },
        )
        .collect();
    match shown.pop() {
        Some(last) if shown.is_empty() => last.to_string(),
        Some(last) => format!("{} and {last}", shown.join(", ")),
        None => String::new(),
    }
}

use kwebbol::commands::{Command, Situation, find_commands, starts_word};

fn in_chat() -> Situation {
    Situation {
        in_chat: true,
        ..Situation::default()
    }
}

#[test]
fn nothing_typed_lists_every_command_that_can_run() {
    assert_eq!(find_commands("", &in_chat()), Command::ALL);
    let without = find_commands(" ", &Situation::default());
    assert!(without.contains(&Command::Settings));
    assert!(!without.contains(&Command::Mute));
}

#[test]
fn labels_follow_the_open_chat() {
    let muted = Situation {
        muted: true,
        ..in_chat()
    };
    assert_eq!(find_commands("unmute", &muted), [Command::Mute]);
    assert!(find_commands("unmute", &in_chat()).is_empty());
}

#[test]
fn every_typed_word_has_to_start_a_word() {
    assert_eq!(find_commands("send po", &in_chat()), [Command::SendPoll]);
    assert_eq!(find_commands("PHOTO", &in_chat()), [Command::SendFile]);
    assert!(find_commands("ettings", &in_chat()).is_empty());
}

#[test]
fn labels_that_start_with_the_text_come_first() {
    let found = find_commands("zoom", &in_chat());
    assert_eq!(
        found,
        [Command::ZoomIn, Command::ZoomOut, Command::ZoomReset]
    );
    assert_eq!(find_commands("search", &in_chat())[0], Command::Find);
}

#[test]
fn words_start_after_anything_that_is_not_a_letter() {
    assert!(starts_word("Café (Lotte)", "lot"));
    assert!(starts_word("Café (Lotte)", "cafe"));
    assert!(!starts_word("Charlotte", "lotte"));
}

#[test]
fn command_shortcuts_exist() {
    for name in Command::ALL.into_iter().filter_map(Command::shortcut) {
        assert!(
            kwebbol::settings::SHORTCUTS
                .iter()
                .any(|shortcut| shortcut.name == name),
            "{name}"
        );
    }
}

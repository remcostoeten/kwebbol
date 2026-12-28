use kwebbol::logging::redact;

#[test]
fn phone_numbers_are_kept_out_of_the_log() {
    assert_eq!(
        redact("no reply from 31612345678@s.whatsapp.net"),
        "no reply from …@s.whatsapp.net"
    );
    assert_eq!(redact("error 500 after 30s"), "error 500 after 30s");
    assert_eq!(redact("120363000000000000"), "…");
}

#[test]
fn a_long_line_is_cut() {
    assert_eq!(redact(&"é".repeat(600)), format!("{}…", "é".repeat(500)));
}

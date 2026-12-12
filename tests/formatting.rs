use kwebbol::formatting::{Mark, format, plain};

fn marked(raw: &str) -> Vec<(String, Mark)> {
    let formatted = format(raw);
    formatted
        .marks
        .iter()
        .map(|(range, mark)| (formatted.text[range.clone()].to_string(), *mark))
        .collect()
}

#[test]
fn each_kind_of_formatting_is_read() {
    assert_eq!(marked("*bold*"), [("bold".to_string(), Mark::Bold)]);
    assert_eq!(marked("_italic_"), [("italic".to_string(), Mark::Italic)]);
    assert_eq!(marked("~gone~"), [("gone".to_string(), Mark::Strike)]);
    assert_eq!(marked("`let x`"), [("let x".to_string(), Mark::Code)]);
    assert_eq!(
        marked("```fn main() {\n    *x* = 1;\n}```"),
        [("fn main() {\n    *x* = 1;\n}".to_string(), Mark::Code)]
    );
}

#[test]
fn formatting_characters_are_left_out_of_the_text() {
    assert_eq!(
        plain("Hi *there*, _how_ are ~you~?"),
        "Hi there, how are you?"
    );
    assert_eq!(plain("Run `cargo test` now"), "Run cargo test now");
    assert_eq!(plain("```a\nb```"), "a\nb");
}

#[test]
fn formatting_can_be_nested() {
    let formatted = format("*_both_* done");
    assert_eq!(formatted.text, "both done");
    assert!(formatted.marks.contains(&(0..4, Mark::Bold)));
    assert!(formatted.marks.contains(&(0..4, Mark::Italic)));
}

#[test]
fn characters_that_are_not_formatting_stay() {
    for raw in [
        "2 * 3 * 4",
        "snake_case_name",
        "a*b*c",
        "*not closed",
        "* bullet",
        "**",
        "*open *",
        "~ ~",
        "```",
        "``` unclosed",
        "*across\nlines*",
        "https://example.com/a_b_c",
        "https://example.com/*x*",
    ] {
        assert_eq!(plain(raw), raw, "{raw}");
        assert!(format(raw).marks.is_empty(), "{raw}");
    }
}

#[test]
fn links_inside_formatting_are_kept_whole() {
    assert_eq!(
        plain("*https://example.com/a_b*"),
        "https://example.com/a_b"
    );
    assert_eq!(
        plain("_see https://example.com/_x_ now_"),
        "see https://example.com/_x_ now"
    );
}

#[test]
fn emoji_and_accents_keep_their_bounds() {
    let formatted = format("😀 *café* 👍");
    assert_eq!(formatted.text, "😀 café 👍");
    assert_eq!(marked("😀 *café* 👍"), [("café".to_string(), Mark::Bold)]);
}

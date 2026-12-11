//! The hold-back that keeps a crewmate's secret out of a streamed reply however the engine splits it, and the stream
//! of a whole turn through a real hostd (`crew::tests::stream`).

use super::*;

const SECRET: &str = "sk-live-4f9a81c2d7";

fn holdback() -> Holdback {
    Holdback::new(vec![("API_KEY".to_string(), SECRET.to_string())])
}

/// Every piece the scrubber released for `parts`, then what the end of the message released.
fn released(parts: &[&str]) -> Vec<String> {
    let mut h = holdback();
    let mut out: Vec<String> = parts.iter().map(|p| h.push(p)).collect();
    out.push(h.finish());
    out
}

fn assert_clean(pieces: &[String], whole: &str) {
    for p in pieces {
        assert!(
            !p.contains(SECRET),
            "a piece carries the secret: {pieces:?}"
        );
        // Not even half of it.
        assert!(!p.contains("sk-live-4f9a"), "half the secret: {pieces:?}");
    }
    let joined = pieces.concat();
    assert_eq!(
        joined,
        whole.replace(SECRET, "[secret:API_KEY]"),
        "what the pieces say together: {pieces:?}"
    );
}

#[test]
fn a_secret_split_at_every_position_across_two_deltas_never_leaves_whole_or_in_half() {
    let text = format!("the key is {SECRET} and that is all");
    for cut in 1..text.len() {
        if !text.is_char_boundary(cut) {
            continue;
        }
        let pieces = released(&[&text[..cut], &text[cut..]]);
        assert_clean(&pieces, &text);
    }
}

#[test]
fn a_secret_split_across_three_deltas_is_held_until_the_third_decides() {
    let text = format!("use {SECRET}!");
    for a in 1..text.len() {
        for b in a + 1..text.len() {
            let pieces = released(&[&text[..a], &text[a..b], &text[b..]]);
            assert_clean(&pieces, &text);
        }
    }
}

#[test]
fn a_secret_at_the_very_end_of_the_message_is_replaced_when_the_message_ends() {
    // The last delta ends in the secret: nothing after it says it is whole, the end of the message does.
    let pieces = released(&["the key is ", SECRET]);
    assert_clean(&pieces, &format!("the key is {SECRET}"));
    // A message that ends in the start of a secret says what it said: the hold-back is released, not swallowed.
    let pieces = released(&["the key starts sk-live-4f9"]);
    assert_eq!(pieces.concat(), "the key starts sk-live-4f9");
}

#[test]
fn text_that_only_looks_like_the_start_of_a_secret_is_released_by_the_next_delta() {
    let mut h = holdback();
    let first = h.push("sk-live-4f9a and more");
    // Not a prefix at the end of the text: nothing is held.
    assert_eq!(first, "sk-live-4f9a and more");
    let held = h.push("then sk-li");
    assert_eq!(held, "then ", "the tail that may be a secret waits");
    let next = h.push("ke that");
    assert_eq!(next, "sk-like that", "and goes once it is known not to be");
}

#[test]
fn the_hold_back_never_grows_past_the_longest_secret() {
    let mut h = holdback();
    let mut sent = 0;
    for _ in 0..1000 {
        sent += h.push("s").len();
    }
    assert!(1000 - sent < SECRET.len(), "held {} chars", 1000 - sent);
}

#[test]
fn a_multibyte_character_is_never_cut() {
    let mut h = holdback();
    let mut out = String::new();
    for ch in "olá, não é segredo — é só texto ✓".chars() {
        out.push_str(&h.push(&ch.to_string()));
    }
    out.push_str(&h.finish());
    assert_eq!(out, "olá, não é segredo — é só texto ✓");
}

#[test]
fn two_secrets_where_one_holds_the_other_are_replaced_whole() {
    let mut h = Holdback::new(vec![
        ("LONG".to_string(), "abcdef-0123456789".to_string()),
        ("SHORT".to_string(), "0123456789".to_string()),
    ]);
    let mut out = h.push("x abcdef-0123");
    out.push_str(&h.push("456789 y"));
    out.push_str(&h.finish());
    assert_eq!(out, "x [secret:LONG] y");
}

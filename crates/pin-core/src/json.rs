use serde::de::IgnoredAny;

/// Larger texts are not offered as JSON: they are checked on the UI thread on every selection.
pub(crate) const MAX_BYTES: usize = 1024 * 1024;
/// Indentation grows with depth, so unbounded nesting would blow a small text up to gigabytes.
const MAX_DEPTH: usize = 128;
const INDENT: &str = "  ";

/// How a JSON text is laid out. Only whitespace changes: key order, duplicate keys, number
/// spelling and string escapes stay as copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonStyle {
    Beautified,
    Minified,
}

/// Whether `data` starts like a JSON object or array; cheap enough for any text.
pub(crate) fn looks_like(data: &[u8]) -> bool {
    data.iter()
        .find(|b| !is_space(**b))
        .is_some_and(|b| matches!(b, b'{' | b'['))
}

/// The text of a valid JSON object or array. Bare numbers, strings and words are not worth
/// formatting and would turn most short copies into "JSON".
pub(crate) fn parse(data: &[u8]) -> Option<&str> {
    if data.len() > MAX_BYTES || !looks_like(data) {
        return None;
    }
    let text = std::str::from_utf8(data).ok()?;
    serde_json::from_str::<IgnoredAny>(text).ok()?;
    (depth(text) <= MAX_DEPTH).then_some(text)
}

/// Lays out `json`, which must come from `parse`, stopping soon after `max` bytes of output.
pub(crate) fn format(json: &str, style: JsonStyle, max: usize) -> String {
    let pretty = style == JsonStyle::Beautified;
    let mut out = String::with_capacity(json.len().min(max));
    let mut depth = 0;
    let mut tokens = tokens(json).peekable();
    while let Some(token) = tokens.next() {
        if out.len() > max {
            break;
        }
        match token {
            "{" | "[" => {
                out.push_str(token);
                if let Some(close) = tokens.next_if(|next| matches!(*next, "}" | "]")) {
                    out.push_str(close);
                } else {
                    depth += 1;
                    if pretty {
                        new_line(&mut out, depth);
                    }
                }
            }
            "}" | "]" => {
                depth -= 1;
                if pretty {
                    new_line(&mut out, depth);
                }
                out.push_str(token);
            }
            "," => {
                out.push_str(token);
                if pretty {
                    new_line(&mut out, depth);
                }
            }
            ":" => out.push_str(if pretty { ": " } else { ":" }),
            _ => out.push_str(token),
        }
    }
    out
}

fn new_line(out: &mut String, depth: usize) {
    out.push('\n');
    out.extend(std::iter::repeat_n(INDENT, depth));
}

fn depth(json: &str) -> usize {
    let (mut depth, mut deepest) = (0_usize, 0);
    for token in tokens(json) {
        match token {
            "{" | "[" => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            "}" | "]" => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    deepest
}

/// Punctuation, whole strings and whole scalars of valid JSON, without the whitespace between.
fn tokens(json: &str) -> impl Iterator<Item = &str> {
    let mut rest = json;
    std::iter::from_fn(move || {
        rest = rest.trim_start_matches([' ', '\t', '\n', '\r']);
        let end = match rest.as_bytes().first()? {
            b'"' => string_end(rest),
            b'{' | b'}' | b'[' | b']' | b',' | b':' => 1,
            _ => rest
                .find([' ', '\t', '\n', '\r', ',', ':', '}', ']'])
                .unwrap_or(rest.len()),
        };
        let (token, tail) = rest.split_at(end);
        rest = tail;
        Some(token)
    })
}

/// Length of the string literal `text` starts with, quotes included.
fn string_end(text: &str) -> usize {
    let mut escaped = false;
    text.bytes()
        .enumerate()
        .skip(1)
        .find_map(|(at, byte)| {
            let closes = byte == b'"' && !escaped;
            escaped = byte == b'\\' && !escaped;
            closes.then_some(at + 1)
        })
        .unwrap_or(text.len())
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn all(json: &str, style: JsonStyle) -> String {
        format(parse(json.as_bytes()).unwrap(), style, usize::MAX)
    }

    #[test]
    fn beautify_indents_and_minify_strips() {
        let json = r#" {"b":[1, 2,{}],"a" : {"x":null,"y":[ ]}} "#;
        assert_eq!(
            all(json, JsonStyle::Beautified),
            "{\n  \"b\": [\n    1,\n    2,\n    {}\n  ],\n  \"a\": {\n    \"x\": null,\n    \"y\": []\n  }\n}"
        );
        assert_eq!(
            all(json, JsonStyle::Minified),
            r#"{"b":[1,2,{}],"a":{"x":null,"y":[]}}"#
        );
    }

    #[test]
    fn values_stay_as_written() {
        let json = r#"{"id":12345678901234567890123,"f":1.10e+5,"k":1,"k":2,"s":"a \" , {\\","ы":"\/\t  :"}"#;
        assert_eq!(all(json, JsonStyle::Minified), json);
        assert_eq!(
            all(&all(json, JsonStyle::Beautified), JsonStyle::Minified),
            json
        );
    }

    #[test]
    fn only_valid_objects_and_arrays_are_json() {
        for text in [
            "",
            "12",
            "\"a\"",
            "null",
            "{a:1}",
            "[1,]",
            "[1] x",
            "{",
            "[link](url)",
        ] {
            assert!(parse(text.as_bytes()).is_none(), "{text}");
        }
        assert!(parse(b"[\"\xff\"]").is_none());
        assert!(parse(b"\n[]").is_some());
    }

    #[test]
    fn deep_or_large_text_is_refused() {
        let nested = |n: usize| "[".repeat(n) + &"]".repeat(n);
        assert!(parse(nested(MAX_DEPTH).as_bytes()).is_some());
        assert!(parse(nested(MAX_DEPTH + 1).as_bytes()).is_none());
        assert!(parse(nested(MAX_BYTES / 2).as_bytes()).is_none());
        let large = format!("[\"{}\"]", "x".repeat(MAX_BYTES));
        assert!(parse(large.as_bytes()).is_none());
    }

    #[test]
    fn output_stops_after_the_limit() {
        let json = format!("[{}1]", "1,".repeat(10_000));
        let cut = format(parse(json.as_bytes()).unwrap(), JsonStyle::Beautified, 100);
        assert!(cut.len() > 100 && cut.len() < 120);
    }

    proptest! {
        #[test]
        fn formatting_keeps_every_string(keys in prop::collection::vec(".*", 0..8)) {
            let json = serde_json::to_string(&keys).unwrap();
            let pretty = all(&json, JsonStyle::Beautified);
            prop_assert_eq!(&serde_json::from_str::<Vec<String>>(&pretty).unwrap(), &keys);
            prop_assert_eq!(all(&pretty, JsonStyle::Minified), json);
        }
    }
}

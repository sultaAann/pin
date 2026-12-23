use zeroize::Zeroizing;

enum Part<'a> {
    Literal(&'a str),
    Name(&'a str),
}

/// The placeholders of `template`, e.g. `user` and `order` in `{user}:{order}`, each once.
pub(super) fn names(template: &str) -> Vec<&str> {
    let mut names = Vec::new();
    for part in parts(template) {
        if let Part::Name(name) = part
            && !names.contains(&name)
        {
            names.push(name);
        }
    }
    names
}

/// `template` with every placeholder replaced; values are not scanned again.
pub(super) fn fill<'a, E>(
    template: &'a str,
    mut value: impl FnMut(&'a str) -> Result<&'a str, E>,
) -> Result<Zeroizing<String>, E> {
    let mut out = Zeroizing::new(String::new());
    for part in parts(template) {
        out.push_str(match part {
            Part::Literal(text) => text,
            Part::Name(name) => value(name)?,
        });
    }
    Ok(out)
}

/// Only `{name}` is a placeholder, so JSON such as `{"a":1}` stays as it is.
fn parts(template: &str) -> impl Iterator<Item = Part<'_>> {
    let mut rest = template;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        if let Some(name) = leading_name(rest) {
            rest = &rest[name.len() + 2..];
            return Some(Part::Name(name));
        }
        let end = rest
            .char_indices()
            .skip(1)
            .find(|(at, c)| *c == '{' && leading_name(&rest[*at..]).is_some())
            .map_or(rest.len(), |(at, _)| at);
        let (literal, tail) = rest.split_at(end);
        rest = tail;
        Some(Part::Literal(literal))
    })
}

fn leading_name(text: &str) -> Option<&str> {
    let (name, _) = text.strip_prefix('{')?.split_once('}')?;
    let valid = name.starts_with(|c: char| c.is_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_alphanumeric() || c == '_');
    valid.then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled(template: &str) -> String {
        fill(template, |name| {
            Ok::<_, ()>(if name == "a" { "{b}" } else { "2" })
        })
        .unwrap()
        .to_string()
    }

    #[test]
    fn placeholders_are_found_once_and_filled_everywhere() {
        assert_eq!(names("{user}:{order}:{user}"), ["user", "order"]);
        assert_eq!(filled("x{a}-{b}{b}y"), "x{b}-22y");
    }

    #[test]
    fn json_and_loose_braces_are_literal() {
        for text in [r#"{"a":1}"#, "{", "{}", "{1}", "{a b}", "}{", ""] {
            assert!(names(text).is_empty(), "{text}");
            assert_eq!(filled(text), text);
        }
        assert_eq!(filled(r#"{"id":"{b}"}"#), r#"{"id":"2"}"#);
    }
}

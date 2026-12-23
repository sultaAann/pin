use super::App;

/// What the popup works with, chosen by the first character of the search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    History,
    Secrets,
    Tools,
}

impl Mode {
    fn of(query: &str) -> Self {
        [Self::Secrets, Self::Tools]
            .into_iter()
            .find(|mode| {
                mode.prefix()
                    .is_some_and(|prefix| query.starts_with(prefix))
            })
            .unwrap_or(Self::History)
    }

    pub const fn prefix(self) -> Option<char> {
        match self {
            Self::History => None,
            Self::Secrets => Some('/'),
            Self::Tools => Some('>'),
        }
    }

    /// The whole query that searches for `text` in this mode.
    pub fn query(self, text: &str) -> String {
        self.prefix().into_iter().chain(text.chars()).collect()
    }
}

impl App {
    pub(crate) fn mode(&self) -> Mode {
        Mode::of(&self.query)
    }

    pub(crate) fn secrets_mode(&self) -> bool {
        self.mode() == Mode::Secrets
    }

    /// The search text without the prefix that chose the mode.
    pub(crate) fn search_text(&self) -> &str {
        match self.mode().prefix() {
            Some(prefix) => self.query.strip_prefix(prefix).unwrap_or_default(),
            None => &self.query,
        }
    }
}

/// One alternative of a tool setting: `id` is stored in presets, `label` is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    pub id: &'static str,
    pub label: &'static str,
}

/// An enum of alternatives that can be listed, stored by id and shown by label.
macro_rules! choices {
    ($(#[$meta:meta])* pub enum $name:ident { $($variant:ident = $id:literal, $label:literal;)+ }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name {
            $($variant,)+
        }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant,)+];

            pub const fn id(self) -> &'static str {
                match self {
                    $(Self::$variant => $id,)+
                }
            }

            pub const fn label(self) -> &'static str {
                match self {
                    $(Self::$variant => $label,)+
                }
            }
        }

        impl From<$name> for $crate::tools::Choice {
            fn from(value: $name) -> Self {
                Self {
                    id: value.id(),
                    label: value.label(),
                }
            }
        }
    };
}

pub(crate) use choices;

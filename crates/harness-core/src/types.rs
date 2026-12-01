use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

pub const TEAM_PROJECT: &str = "_team";
pub const MAX_BODY_BYTES: usize = 65_536;
pub const MAX_DESCRIPTION_CHARS: usize = 2_000;

/// A closed set of lowercase string values shared by the DB, the API and the CLI.
macro_rules! str_enum {
    ($name:ident { $($variant:ident => $s:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
        #[serde(rename_all = "lowercase")]
        pub enum $name { $($variant),+ }

        impl $name {
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $s),+ }
            }
        }

        impl FromStr for $name {
            type Err = String;
            fn from_str(s: &str) -> Result<Self, String> {
                match s {
                    $($s => Ok(Self::$variant),)+
                    other => Err(format!("unknown {}: {other}", stringify!($name))),
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

str_enum!(MemoryType { User => "user", Feedback => "feedback", Project => "project", Reference => "reference" });
str_enum!(Visibility { Project => "project", Private => "private" });
str_enum!(Source { Agent => "agent", Human => "human", Import => "import", Engine => "engine" });

/// Mirrors the DB check `^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$`.
pub fn validate_name(name: &str) -> Result<(), String> {
    let mut chars = name.chars();
    let first_ok = chars.next().is_some_and(|c| c.is_ascii_alphanumeric());
    let rest_ok = chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if first_ok && rest_ok && name.len() <= 128 {
        Ok(())
    } else {
        Err(format!(
            "invalid name {name:?}: use kebab-case (letters, digits, . _ -), at most 128 characters"
        ))
    }
}

pub fn validate_description(description: &str) -> Result<(), String> {
    let n = description.chars().count();
    if (1..=MAX_DESCRIPTION_CHARS).contains(&n) {
        Ok(())
    } else {
        Err(format!(
            "description must be 1-{MAX_DESCRIPTION_CHARS} characters (aim for under 200); got {n}"
        ))
    }
}

pub fn validate_body(body: &str) -> Result<(), String> {
    if body.len() <= MAX_BODY_BYTES {
        Ok(())
    } else {
        Err(format!(
            "body is {} bytes; the limit is {MAX_BODY_BYTES}",
            body.len()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enums_round_trip_through_strings() {
        for t in [
            MemoryType::User,
            MemoryType::Feedback,
            MemoryType::Project,
            MemoryType::Reference,
        ] {
            assert_eq!(t.as_str().parse::<MemoryType>().unwrap(), t);
        }
        assert_eq!(
            "private".parse::<Visibility>().unwrap(),
            Visibility::Private
        );
        assert_eq!(Source::Engine.to_string(), "engine");
        assert!("bogus".parse::<Source>().is_err());
        assert_eq!(
            serde_json::to_string(&MemoryType::Feedback).unwrap(),
            "\"feedback\""
        );
    }

    #[test]
    fn names_follow_the_pool_charset() {
        for ok in [
            "alpha-mma-attribution-join-keys",
            "0808-card-book-tape-is-gone",
            "autotrade-v3-perSecond-depth-lift-spent",
            "shrink-floor-open-below-0.40-2026-07-31",
            "a_b",
        ] {
            assert!(validate_name(ok).is_ok(), "{ok}");
        }
        assert!(validate_name(&"x".repeat(128)).is_ok());
        for bad in [
            "",
            "-leading-dash",
            "has space",
            "slash/name",
            "ünïcode",
            &"x".repeat(129),
        ] {
            assert!(validate_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn description_and_body_limits() {
        assert!(validate_description("").is_err());
        assert!(validate_description(&"d".repeat(2_000)).is_ok());
        assert!(validate_description(&"d".repeat(2_001)).is_err());
        assert!(validate_body(&"b".repeat(65_536)).is_ok());
        assert!(validate_body(&"b".repeat(65_537)).is_err());
        assert!(
            validate_body(&"é".repeat(32_769)).is_err(),
            "limit counts bytes, not chars"
        );
        assert!(validate_description(&"é".repeat(2_000)).is_ok());
    }
}

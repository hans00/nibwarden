//! Grant tokens: `nwg.<profile>.<id>.<secret>`. Whoever holds one may read the items in the
//! folders the daemon has on record for `id`, and nothing else. The profile (empty for the
//! default one) is in it so that the token alone leads to the right daemon and account.

use std::{fmt, str::FromStr};

use nibwarden_platform::paths::valid_profile;
use zeroize::Zeroizing;

const PREFIX: &str = "nwg";

#[derive(Clone)]
pub struct GrantToken {
    pub profile: Option<String>,
    pub id: String,
    pub secret: Zeroizing<String>,
}

/// Does not quote the token.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("not a nibwarden grant (expected nwg.\u{2026})")]
pub struct GrantTokenError;

impl GrantToken {
    pub fn encode(&self) -> Zeroizing<String> {
        let profile = self.profile.as_deref().unwrap_or_default();
        Zeroizing::new(format!(
            "{PREFIX}.{profile}.{}.{}",
            self.id,
            self.secret.as_str()
        ))
    }
}

impl fmt::Debug for GrantToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GrantToken")
            .field("profile", &self.profile)
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl FromStr for GrantToken {
    type Err = GrantTokenError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let parts: Vec<&str> = s.trim().split('.').collect();
        let [PREFIX, profile, id, secret] = parts[..] else {
            return Err(GrantTokenError);
        };
        if id.is_empty() || secret.is_empty() || !(profile.is_empty() || valid_profile(profile)) {
            return Err(GrantTokenError);
        }
        Ok(Self {
            profile: (!profile.is_empty()).then(|| profile.to_owned()),
            id: id.to_owned(),
            secret: Zeroizing::new(secret.to_owned()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_refusals() {
        for text in ["nwg..12ab.s3cret", "nwg.work.12ab.s3cret"] {
            let token: GrantToken = text.parse().unwrap();
            assert_eq!(token.encode().as_str(), text);
            assert!(!format!("{token:?}").contains("s3cret"));
        }
        for bad in [
            "",
            "nwg",
            "nwg.a.b",
            "nwg.../x.b",
            "nwg..id.",
            "x..a.b",
            "nwg..a.b.c",
        ] {
            assert!(bad.parse::<GrantToken>().is_err(), "{bad}");
        }
    }
}

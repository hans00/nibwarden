//! Where nibwarden keeps its files.
//!
//! A profile is a second, separate nibwarden for the same user: its own daemon, account,
//! settings and sockets, in `profiles/<name>` below each of the directories here. Without
//! one, the directories themselves are used.

use std::{io, path::PathBuf, sync::OnceLock};

/// Names the profile for programs that take no option for it, and for the programs they
/// start.
pub const PROFILE_VAR: &str = "NIBWARDEN_PROFILE";

static PROFILE: OnceLock<Result<Option<String>, String>> = OnceLock::new();

/// Letters, digits, `-` and `_`: safe in file and unit names, and short enough for a
/// socket path.
pub fn valid_profile(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn checked(name: Option<String>) -> Result<Option<String>, String> {
    match name {
        Some(name) if !valid_profile(&name) => Err(format!(
            "bad profile name {name:?}: use up to 32 letters, digits, - and _"
        )),
        name => Ok(name),
    }
}

/// Uses `name` instead of `$NIBWARDEN_PROFILE`; call before anything asks for a path.
pub fn select_profile(name: &str) -> io::Result<()> {
    let name = checked(Some(name.to_owned()))
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    PROFILE
        .set(Ok(name))
        .map_err(|_| io::Error::other("the profile is already in use"))
}

/// The profile in use. A bad name is an error, never the default profile: that is another
/// account.
pub fn profile() -> io::Result<Option<&'static str>> {
    PROFILE
        .get_or_init(|| {
            checked(std::env::var_os(PROFILE_VAR).map(|v| v.to_string_lossy().into_owned()))
        })
        .as_ref()
        .map(Option::as_deref)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e.clone()))
}

fn in_profile(dir: PathBuf) -> io::Result<PathBuf> {
    Ok(match profile()? {
        Some(name) => dir.join("profiles").join(name),
        None => dir,
    })
}

/// Directory (private to the user) for the daemon's sockets; `None` if the platform's
/// per-session runtime directory is unknown.
pub fn runtime_dir() -> Option<PathBuf> {
    in_profile(imp::runtime_dir()?).ok()
}

/// Session, encrypted vault cache and other persistent state.
pub fn data_dir() -> io::Result<PathBuf> {
    in_profile(imp::data_dir()?)
}

/// User settings (`config.toml`).
pub fn config_dir() -> io::Result<PathBuf> {
    in_profile(imp::config_dir()?)
}

/// The directory of every program's settings, which holds ours (`~/.config`).
pub fn config_home() -> io::Result<PathBuf> {
    let mut dir = imp::config_dir()?;
    dir.pop();
    Ok(dir)
}

#[cfg(target_os = "linux")]
mod imp {
    use std::{io, path::PathBuf};

    fn env_dir(name: &str) -> Option<PathBuf> {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    }

    /// `$<var>/nibwarden`, or `~/<fallback>/nibwarden` (XDG base directories).
    fn xdg_dir(var: &str, fallback: &str) -> io::Result<PathBuf> {
        if let Some(dir) = env_dir(var) {
            return Ok(dir.join("nibwarden"));
        }
        let home = env_dir("HOME").ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("neither {var} nor HOME is set"),
            )
        })?;
        Ok(home.join(fallback).join("nibwarden"))
    }

    /// `$XDG_RUNTIME_DIR/nibwarden`.
    pub fn runtime_dir() -> Option<PathBuf> {
        env_dir("XDG_RUNTIME_DIR").map(|dir| dir.join("nibwarden"))
    }

    /// `$XDG_DATA_HOME/nibwarden`, by default `~/.local/share/nibwarden`.
    pub fn data_dir() -> io::Result<PathBuf> {
        xdg_dir("XDG_DATA_HOME", ".local/share")
    }

    /// `$XDG_CONFIG_HOME/nibwarden`, by default `~/.config/nibwarden`.
    pub fn config_dir() -> io::Result<PathBuf> {
        xdg_dir("XDG_CONFIG_HOME", ".config")
    }
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use std::{io, path::PathBuf};

    pub fn runtime_dir() -> Option<PathBuf> {
        None
    }

    pub fn data_dir() -> io::Result<PathBuf> {
        Err(crate::unsupported())
    }

    pub fn config_dir() -> io::Result<PathBuf> {
        Err(crate::unsupported())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_names() {
        for good in ["work", "agent-1", "A_b"] {
            assert!(valid_profile(good), "{good}");
        }
        for bad in ["", ".", "..", "a/b", "a.b", "a b", "工作", &"x".repeat(33)] {
            assert!(!valid_profile(bad), "{bad}");
        }
        assert_eq!(checked(None), Ok(None));
        // A variable that came out empty is a mistake, not a request for the default.
        assert!(checked(Some(String::new())).is_err());
        assert!(checked(Some("../x".into())).is_err());
    }
}

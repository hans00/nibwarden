//! Grants: standing permission for whoever holds a token to read the items in some folders,
//! for agents and services that run with nobody there to approve. Made with the master
//! password, kept as hashes in the data directory, so they survive restarts.

use std::{
    io::Write as _,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

use nibwarden_core::FolderInfo;
use nibwarden_ipc::{ErrorBody, ErrorCode, GrantInfo, GrantToken};
use nibwarden_platform::{fs::create_private_file, paths};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use uuid::Uuid;
use zeroize::Zeroizing;

const FILE: &str = "grants.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Grant {
    pub id: String,
    pub name: String,
    /// SHA-256 of the token's secret. The secret is random, so it needs no slow hash.
    hash: String,
    folders: Vec<Folder>,
    created: u64,
    expires: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Folder {
    id: String,
    name: String,
}

impl Grant {
    pub fn info(&self) -> GrantInfo {
        GrantInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            folders: self.folders.iter().map(|f| f.name.clone()).collect(),
            created: self.created,
            expires: self.expires,
        }
    }

    /// The folders it covers, by id: renaming one changes nothing. Folders nested in them
    /// are folders of their own and not covered.
    pub fn folder_ids(&self) -> Vec<String> {
        self.folders.iter().map(|f| f.id.clone()).collect()
    }

    fn expired(&self) -> bool {
        self.expires.is_some_and(|at| at <= now())
    }
}

pub struct Grants {
    path: PathBuf,
    grants: Mutex<Vec<Grant>>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(u64::MAX, |d| d.as_secs())
}

fn hash(secret: &str) -> String {
    Sha256::digest(secret.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn bad(message: impl Into<String>) -> ErrorBody {
    ErrorBody::new(ErrorCode::BadRequest, message)
}

impl Grants {
    /// Reads the grants of a data directory. If that fails there are none: every token is
    /// refused.
    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join(FILE);
        let grants = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                tracing::warn!(path = %path.display(), error = %e, "ignoring damaged grants");
                Vec::new()
            }),
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!(path = %path.display(), error = %e, "cannot read the grants");
                }
                Vec::new()
            }
        };
        Self {
            path,
            grants: Mutex::new(grants),
        }
    }

    fn save(&self, grants: &[Grant]) -> Result<(), ErrorBody> {
        let write = || -> std::io::Result<()> {
            let tmp = self.path.with_extension("tmp");
            let mut file = create_private_file(&tmp)?;
            file.write_all(&serde_json::to_vec(grants)?)?;
            file.sync_all()?;
            std::fs::rename(tmp, &self.path)
        };
        write().map_err(|e| {
            ErrorBody::new(ErrorCode::Internal, format!("cannot save the grants: {e}"))
        })
    }

    /// Makes a grant for `wanted` (names or ids) out of the vault's `folders`.
    pub fn create(
        &self,
        name: &str,
        wanted: &[String],
        folders: &[FolderInfo],
        expires_in: Option<u64>,
    ) -> Result<(GrantInfo, Zeroizing<String>), ErrorBody> {
        let name = name.trim();
        if name.is_empty() || wanted.is_empty() {
            return Err(bad("a grant needs a name and at least one folder"));
        }
        let mut covered: Vec<Folder> = Vec::new();
        for wanted in wanted {
            let exact: Vec<&FolderInfo> = folders
                .iter()
                .filter(|f| f.id == *wanted || f.name == *wanted)
                .collect();
            // No guessing here: a second folder of that name may hold anything.
            let folder = match exact[..] {
                [one] => one,
                [] => {
                    return Err(ErrorBody::new(
                        ErrorCode::NotFound,
                        format!("no folder named {wanted:?}"),
                    ));
                }
                _ => {
                    return Err(ErrorBody::new(
                        ErrorCode::Ambiguous,
                        format!("{} folders are named {wanted:?}; use the id", exact.len()),
                    ));
                }
            };
            if !covered.iter().any(|f| f.id == folder.id) {
                covered.push(Folder {
                    id: folder.id.clone(),
                    name: folder.name.clone(),
                });
            }
        }
        let mut grants = self.grants.lock().expect("poisoned");
        let mut kept: Vec<Grant> = grants.iter().filter(|g| !g.expired()).cloned().collect();
        if kept.iter().any(|g| g.name == name) {
            return Err(bad(format!(
                "there is a grant named {name:?} already; revoke it first"
            )));
        }
        let token = GrantToken {
            profile: paths::profile()
                .map_err(|e| bad(e.to_string()))?
                .map(str::to_owned),
            id: Uuid::new_v4().simple().to_string(),
            // Two random UUIDs: 244 random bits.
            secret: Zeroizing::new(format!(
                "{}{}",
                Uuid::new_v4().simple(),
                Uuid::new_v4().simple()
            )),
        };
        let grant = Grant {
            id: token.id.clone(),
            name: name.to_owned(),
            hash: hash(&token.secret),
            folders: covered,
            created: now(),
            expires: expires_in.map(|s| now().saturating_add(s)),
        };
        let info = grant.info();
        kept.push(grant);
        self.save(&kept)?;
        *grants = kept;
        tracing::info!(id = info.id, name, "grant created");
        Ok((info, token.encode()))
    }

    pub fn list(&self) -> Vec<GrantInfo> {
        let grants = self.grants.lock().expect("poisoned");
        grants
            .iter()
            .filter(|g| !g.expired())
            .map(Grant::info)
            .collect()
    }

    /// Ends a grant, given by id or name; connections using it stop working too.
    pub fn revoke(&self, wanted: &str) -> Result<(), ErrorBody> {
        let mut grants = self.grants.lock().expect("poisoned");
        let kept: Vec<Grant> = grants
            .iter()
            .filter(|g| g.id != wanted && g.name != wanted)
            .cloned()
            .collect();
        if kept.len() == grants.len() {
            return Err(ErrorBody::new(
                ErrorCode::NotFound,
                format!("no grant named {wanted:?}"),
            ));
        }
        self.save(&kept)?;
        *grants = kept;
        tracing::info!(grant = wanted, "grant revoked");
        Ok(())
    }

    /// The grant a token is for.
    pub fn verify(&self, token: &str) -> Option<Grant> {
        let token: GrantToken = token.parse().ok()?;
        self.get(&token.id)
            .filter(|g| g.hash == hash(&token.secret))
    }

    /// A grant still in force; asked again for every request.
    pub fn get(&self, id: &str) -> Option<Grant> {
        let grants = self.grants.lock().expect("poisoned");
        grants.iter().find(|g| g.id == id && !g.expired()).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(id: &str, name: &str) -> FolderInfo {
        FolderInfo {
            id: id.into(),
            name: name.into(),
        }
    }

    #[test]
    fn create_verify_reload_revoke() {
        let dir = std::env::temp_dir().join(format!("nw-grants-{}", Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let folders = [
            folder("1", "Agents"),
            folder("2", "Agents/Deploy"),
            folder("3", "Twice"),
            folder("4", "Twice"),
        ];
        let grants = Grants::load(&dir);
        let make = |name: &str, wanted: &str, expires| {
            grants.create(name, &[wanted.to_owned()], &folders, expires)
        };
        let (info, token) = make("bot", "Agents", None).unwrap();
        assert_eq!(info.folders, ["Agents"]);
        // Only that folder, not the one nested in it.
        assert_eq!(grants.verify(&token).unwrap().folder_ids(), ["1"]);

        assert_eq!(
            make("x", "Nope", None).unwrap_err().code,
            ErrorCode::NotFound
        );
        assert_eq!(
            make("x", "Twice", None).unwrap_err().code,
            ErrorCode::Ambiguous
        );
        assert!(make("x", "4", None).is_ok());
        assert!(make("bot", "Agents", None).is_err(), "duplicate name");

        // Another grant's secret, a changed one, and nonsense.
        let mut forged: GrantToken = token.parse().unwrap();
        forged.secret = Zeroizing::new("0".repeat(64));
        assert!(grants.verify(&forged.encode()).is_none());
        assert!(grants.verify("nonsense").is_none());

        // The file has no usable secret, and works for the next daemon.
        let text = std::fs::read_to_string(dir.join(FILE)).unwrap();
        let secret = token.parse::<GrantToken>().unwrap().secret;
        assert!(!text.contains(secret.as_str()));
        assert!(Grants::load(&dir).verify(&token).is_some());

        let (_, short) = make("short", "Agents", Some(0)).unwrap();
        assert!(grants.verify(&short).is_none(), "expired");

        grants.revoke("bot").unwrap();
        assert!(grants.verify(&token).is_none());
        assert!(Grants::load(&dir).verify(&token).is_none());
        assert!(grants.revoke("bot").is_err());

        std::fs::write(dir.join(FILE), "{").unwrap();
        assert!(Grants::load(&dir).list().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}

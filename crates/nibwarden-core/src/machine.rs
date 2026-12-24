//! Reading Bitwarden Secrets Manager with a machine account's access token: for servers
//! and agents that must run without a master password. Independent of [`crate::Account`]:
//! a machine account sees only the secrets of its projects, never the vault.
//!
//! A secret is a name, a value and a note. What the vault has item types for goes into the
//! value: an SSH private key (PEM) also has a public key and a fingerprint, and an
//! `otpauth://` URI (or a bare TOTP key) gives codes.
//!
//! Built on the SDK's GPL crates only; its own Secrets Manager client (bitwarden-sm) is
//! under a license that does not allow distributing programs that use it.

use std::{path::Path, sync::Arc};

use bitwarden_api_api::models::{GetSecretsRequestModel, SecretWithProjectsInnerProject};
use bitwarden_auth::token_management::SecretsManagerTokenHandler;
use bitwarden_core::{
    ApiError, ClientBuilder, ClientSettings, DeviceType, OrganizationId,
    auth::{
        AccessToken,
        login::{AccessTokenLoginRequest, LoginError},
    },
    key_management::SymmetricKeySlotId,
};
use bitwarden_crypto::{Decryptable as _, EncString};
use bitwarden_vault::generate_totp;
use nibwarden_platform::fs::{create_private_dir, create_private_file, restrict_file};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::{Error, Server, Totp, error::SdkContext as _, vault::pick};

/// Logged in with an access token.
pub struct MachineAccount {
    client: bitwarden_core::Client,
    organization: OrganizationId,
}

/// A secret the machine account can read, without its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineSecretInfo {
    pub id: String,
    pub name: String,
    /// (id, name) of the projects it is in.
    pub projects: Vec<(String, String)>,
}

/// A secret with its value.
pub struct MachineSecret {
    pub id: String,
    pub name: String,
    value: Zeroizing<String>,
    note: Zeroizing<String>,
}

/// A secret whose value is an SSH private key.
pub struct MachineSshKey {
    pub name: String,
    /// `authorized_keys` format.
    pub public_key: String,
    pub fingerprint: String,
    /// OpenSSH format.
    pub private_key: Zeroizing<String>,
}

impl MachineAccount {
    /// Logs in with `token`. The session (an hour, encrypted with the token) is kept in
    /// `session_dir` if given, because the server limits how often a token may log in.
    pub async fn login(
        server: &Server,
        token: &str,
        session_dir: Option<&Path>,
    ) -> Result<Self, Error> {
        let token = token.trim();
        // Never quote the token: it would end up in a log.
        let id = token
            .parse::<AccessToken>()
            .map_err(|e| Error::Invalid(format!("not a Secrets Manager access token: {e}")))?
            .access_token_id;
        let handler = Arc::new(SecretsManagerTokenHandler::default());
        let client = ClientBuilder::new()
            .with_settings(ClientSettings {
                identity_url: server.identity_url.clone(),
                api_url: server.api_url.clone(),
                user_agent: format!("nibwarden/{}", env!("CARGO_PKG_VERSION")),
                device_type: DeviceType::SDK,
                device_identifier: None,
                bitwarden_client_version: Some(crate::platform::FEATURE_LEVEL.to_owned()),
                bitwarden_package_type: None,
            })
            .with_token_handler(handler.clone())
            .build();

        let state_file = session_dir.and_then(|dir| {
            let file = dir.join(id.to_string());
            let prepared = create_private_dir(dir).and_then(|()| {
                // The SDK writes the file with default permissions: create it first.
                if file.exists() {
                    restrict_file(&file)
                } else {
                    create_private_file(&file).map(drop)
                }
            });
            match prepared {
                Ok(()) => Some(file),
                Err(e) => {
                    tracing::debug!(error = %e, "not keeping the session");
                    None
                }
            }
        });
        let response = client
            .auth()
            .login_access_token(&AccessTokenLoginRequest {
                access_token: token.to_owned(),
                state_file,
            })
            .await
            .map_err(|e| match e {
                LoginError::IdentityFail(why) => {
                    Error::Rejected(format!("the access token was not accepted ({why})"))
                }
                // bitwarden.com's refusal is a bare `{"error":"invalid_client"}`, which the
                // SDK does not recognise as one.
                LoginError::Api(ApiError::Response(r))
                    if r.status.as_u16() == 400 && r.message.contains("invalid_client") =>
                {
                    Error::Rejected(
                        "the access token was not accepted (revoked, expired or mistyped)".into(),
                    )
                }
                other => Error::Sdk {
                    context: "log in with the access token",
                    source: Box::new(other),
                },
            })?;
        let organization = handler
            .get_access_token_organization()
            .filter(|_| response.authenticated)
            .ok_or_else(|| Error::State("the server did not accept the login".into()))?;
        Ok(Self {
            client,
            organization,
        })
    }

    pub fn organization_id(&self) -> String {
        self.organization.to_string()
    }

    fn decrypt(&self, text: Option<String>) -> Result<Zeroizing<String>, Error> {
        let Some(text) = text.filter(|t| !t.is_empty()) else {
            return Ok(Zeroizing::default());
        };
        let encrypted: EncString = text.parse().sdk("read an encrypted field")?;
        let mut context = self.client.internal.get_key_store().context();
        let clear: String = encrypted
            .decrypt(
                &mut context,
                SymmetricKeySlotId::Organization(self.organization),
            )
            .sdk("decrypt a secret")?;
        Ok(Zeroizing::new(clear))
    }

    /// Every secret of the machine account's projects, by name.
    pub async fn list(&self) -> Result<Vec<MachineSecretInfo>, Error> {
        let api = self.client.internal.get_api_configurations();
        let response = api
            .api_client
            .secrets_api()
            .list_by_organization(self.organization.into())
            .await
            .map_err(|e| refused(e, "list secrets"))?;
        let project = |p: SecretWithProjectsInnerProject| -> Result<(String, String), Error> {
            Ok((
                p.id.unwrap_or_default().to_string(),
                self.decrypt(p.name)?.to_string(),
            ))
        };
        let mut secrets = response
            .secrets
            .unwrap_or_default()
            .into_iter()
            .map(|s| {
                Ok(MachineSecretInfo {
                    id: s.id.unwrap_or_default().to_string(),
                    name: self.decrypt(s.key)?.to_string(),
                    projects: s
                        .projects
                        .unwrap_or_default()
                        .into_iter()
                        .map(project)
                        .collect::<Result<_, Error>>()?,
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        secrets.sort_by_key(|s| s.name.to_lowercase());
        Ok(secrets)
    }

    /// The secrets with these ids, in no particular order. The server logs each as read.
    pub async fn read(&self, ids: &[String]) -> Result<Vec<MachineSecret>, Error> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let ids = ids
            .iter()
            .map(|id| id.parse::<Uuid>())
            .collect::<Result<Vec<_>, _>>()
            .sdk("parse a secret's id")?;
        let api = self.client.internal.get_api_configurations();
        let response = api
            .api_client
            .secrets_api()
            .get_secrets_by_ids(Some(GetSecretsRequestModel::new(ids)))
            .await
            .map_err(|e| refused(e, "read secrets"))?;
        response
            .data
            .unwrap_or_default()
            .into_iter()
            .map(|s| {
                Ok(MachineSecret {
                    id: s.id.unwrap_or_default().to_string(),
                    name: self.decrypt(s.key)?.to_string(),
                    value: self.decrypt(s.value)?,
                    note: self.decrypt(s.note)?,
                })
            })
            .collect()
    }
}

/// The server's refusal of an authenticated request: 401 once the token is revoked.
fn refused(error: ApiError, context: &'static str) -> Error {
    match &error {
        ApiError::Response(r) if r.status.as_u16() == 401 => {
            Error::Rejected("the access token is no longer accepted".into())
        }
        _ => Error::Sdk {
            context,
            source: Box::new(error),
        },
    }
}

impl MachineSecretInfo {
    /// The one of `secrets` that `item` means (as in the vault: id, exact name, then
    /// case-insensitive name), in `project` (name or id) if given.
    pub fn find<'a>(
        secrets: &'a [Self],
        project: Option<&str>,
        item: &str,
    ) -> Result<&'a Self, Error> {
        let candidates: Vec<&Self> = secrets
            .iter()
            .filter(|s| project.is_none_or(|p| s.in_project(p)))
            .collect();
        if let Some(project) = project
            && candidates.is_empty()
        {
            return Err(Error::NotFound(format!(
                "no project named {project:?} with secrets this access token can read"
            )));
        }
        let names: Vec<(String, &str)> = candidates
            .iter()
            .map(|s| (s.id.clone(), s.name.as_str()))
            .collect();
        Ok(candidates[pick("secret", &names, item)?])
    }

    pub fn in_project(&self, project: &str) -> bool {
        let lower = project.to_lowercase();
        self.projects
            .iter()
            .any(|(id, name)| id == project || name.to_lowercase() == lower)
    }
}

impl MachineSecret {
    /// One field. `password` is the value too, so that a reference written for a vault
    /// item works for a secret of the same name.
    pub fn field(&self, field: &str) -> Result<Zeroizing<String>, Error> {
        let missing = || Error::NotFound(format!("{:?} has no field {field:?}", self.name));
        Ok(match field.to_lowercase().as_str() {
            "value" | "password" => self.value.clone(),
            "note" | "notes" => self.note.clone(),
            "name" | "key" => Zeroizing::new(self.name.clone()),
            "totp" => self.totp()?.code,
            "private_key" => self.ssh_key().ok_or_else(missing)?.private_key,
            "public_key" => Zeroizing::new(self.ssh_key().ok_or_else(missing)?.public_key),
            "fingerprint" => Zeroizing::new(self.ssh_key().ok_or_else(missing)?.fingerprint),
            _ => return Err(missing()),
        })
    }

    pub fn totp(&self) -> Result<Totp, Error> {
        let response = generate_totp(self.value.trim().to_owned(), None)
            .map_err(|_| Error::NotFound(format!("the value of {:?} is no TOTP key", self.name)))?;
        Ok(Totp {
            code: Zeroizing::new(response.code),
            period: response.period,
        })
    }

    /// The SSH key in the value; `None` if it holds anything else.
    pub fn ssh_key(&self) -> Option<MachineSshKey> {
        let pem = self.value.trim();
        if !(pem.starts_with("-----BEGIN ") && pem.contains("PRIVATE KEY-----")) {
            return None;
        }
        // PEM parsers want the final newline that pasting into a form tends to lose.
        match bitwarden_ssh::import::import_key(format!("{pem}\n"), None) {
            Ok(key) => Some(MachineSshKey {
                name: self.name.clone(),
                public_key: key.public_key,
                fingerprint: key.fingerprint,
                private_key: Zeroizing::new(key.private_key),
            }),
            Err(e) => {
                tracing::warn!(secret = self.id, error = %e, "unusable SSH private key");
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(id: &str, name: &str, project: &str) -> MachineSecretInfo {
        MachineSecretInfo {
            id: id.into(),
            name: name.into(),
            projects: vec![(format!("id-{project}"), project.into())],
        }
    }

    fn secret(value: &str) -> MachineSecret {
        MachineSecret {
            id: "1".into(),
            name: "S".into(),
            value: Zeroizing::new(value.into()),
            note: Zeroizing::new("a note".into()),
        }
    }

    #[test]
    fn finds_by_id_name_and_project() {
        let all = [
            info("1", "Token", "Prod"),
            info("2", "Token", "Dev"),
            info("3", "Other", "Dev"),
        ];
        let find = |p, i| MachineSecretInfo::find(&all, p, i).map(|s| s.id.as_str());
        assert!(matches!(find(None, "Token"), Err(Error::Ambiguous(_))));
        assert_eq!(find(Some("dev"), "token").unwrap(), "2");
        assert_eq!(find(Some("id-Prod"), "Token").unwrap(), "1");
        assert_eq!(find(None, "3").unwrap(), "3");
        // Not there, though it exists in another project.
        assert!(matches!(find(Some("Prod"), "3"), Err(Error::NotFound(_))));
        assert!(matches!(find(Some("Nope"), "3"), Err(Error::NotFound(_))));
    }

    #[test]
    fn typed_values() {
        let plain = secret("hunter2!");
        assert_eq!(*plain.field("value").unwrap(), "hunter2!");
        assert_eq!(*plain.field("Password").unwrap(), "hunter2!");
        assert_eq!(*plain.field("notes").unwrap(), "a note");
        assert!(plain.field("username").is_err());
        assert!(plain.field("public_key").is_err());
        assert!(plain.ssh_key().is_none());

        let otp = secret("otpauth://totp/x?secret=JBSWY3DPEHPK3PXP");
        assert_eq!(otp.field("totp").unwrap().len(), 6);

        let pem = include_str!("../../nibwarden-ssh-agent/tests/keys/ed25519");
        let public = include_str!("../../nibwarden-ssh-agent/tests/keys/ed25519.pub");
        // As pasted: without the final newline.
        let key = secret(pem.trim_end()).ssh_key().unwrap();
        let words = |s: &str| s.split(' ').take(2).map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(words(key.public_key.trim()), words(public.trim()));
        assert!(key.fingerprint.starts_with("SHA256:"));
    }

    #[tokio::test]
    async fn a_malformed_token_is_refused_without_quoting_it() {
        let result =
            MachineAccount::login(&Server::parse("us"), "0.super-secret.token", None).await;
        let message = result.err().unwrap().to_string();
        assert!(message.contains("not a Secrets Manager access token"));
        assert!(!message.contains("super-secret"));
    }
}

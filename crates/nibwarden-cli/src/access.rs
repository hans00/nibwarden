//! What a program running unattended was given to read secrets with, instead of the user's
//! own access: a grant (some folders of the vault, through the daemon) or a Secrets
//! Manager access token (no daemon at all). Never taken from argv, which others can see.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use clap::Args;
use nibwarden_core::Server;
use nibwarden_ipc::GrantToken;
use zeroize::Zeroizing;

pub const GRANT_VAR: &str = "NIBWARDEN_GRANT";
const GRANT_FILE_VAR: &str = "NIBWARDEN_GRANT_FILE";
pub const TOKEN_VAR: &str = "NIBWARDEN_ACCESS_TOKEN";
const TOKEN_FILE_VAR: &str = "NIBWARDEN_ACCESS_TOKEN_FILE";
/// Variables `nibwarden run` does not pass on as they are.
pub const VARS: [&str; 4] = [GRANT_VAR, GRANT_FILE_VAR, TOKEN_VAR, TOKEN_FILE_VAR];

#[derive(Args)]
pub struct AccessArgs {
    /// Read the grant from this file instead of $NIBWARDEN_GRANT.
    #[arg(long, global = true, env = GRANT_FILE_VAR, value_name = "FILE")]
    grant_file: Option<PathBuf>,
    /// Read a Secrets Manager access token from this file instead of
    /// $NIBWARDEN_ACCESS_TOKEN.
    #[arg(long, global = true, env = TOKEN_FILE_VAR, value_name = "FILE")]
    access_token_file: Option<PathBuf>,
    /// The access token's server: `bitwarden.com`, `bitwarden.eu` or a self-hosted URL.
    #[arg(
        long,
        global = true,
        env = "NIBWARDEN_ACCESS_TOKEN_SERVER",
        value_name = "SERVER",
        default_value = "bitwarden.com"
    )]
    access_token_server: String,
}

pub enum Access {
    /// The user's own, as approved by them.
    User,
    Grant(GrantToken),
    Machine(MachineLogin),
}

pub struct MachineLogin {
    pub token: Zeroizing<String>,
    pub server: Server,
    pub server_name: String,
}

impl AccessArgs {
    /// Anything wrong is an error: falling back to the user's own access would give the
    /// program more than it was meant to have.
    pub fn read(&self) -> Result<Access> {
        let grant = secret(self.grant_file.as_deref(), GRANT_VAR)?;
        let token = secret(self.access_token_file.as_deref(), TOKEN_VAR)?;
        match (grant, token) {
            (Some(_), Some(_)) => bail!("both a grant and an access token are set; use one"),
            (Some(grant), None) => Ok(Access::Grant(grant.parse()?)),
            (None, Some(token)) => {
                let server = Server::parse(&self.access_token_server);
                if !cfg!(debug_assertions) && !server.is_https() {
                    bail!("the access token's server URL must start with https://");
                }
                Ok(Access::Machine(MachineLogin {
                    token,
                    server,
                    server_name: self.access_token_server.clone(),
                }))
            }
            (None, None) => Ok(Access::User),
        }
    }
}

fn secret(file: Option<&Path>, var: &str) -> Result<Option<Zeroizing<String>>> {
    let (text, from) = match (file, std::env::var_os(var)) {
        (Some(path), _) => {
            let text = std::fs::read_to_string(path)
                .with_context(|| format!("cannot read {}", path.display()))?;
            (text, path.display().to_string())
        }
        (None, Some(value)) => match value.into_string() {
            Ok(text) => (text, format!("${var}")),
            Err(_) => bail!("${var} is not text"),
        },
        (None, None) => return Ok(None),
    };
    let text = Zeroizing::new(text);
    let trimmed = Zeroizing::new(text.trim().to_owned());
    if trimmed.is_empty() {
        if file.is_none() && var == TOKEN_VAR {
            bail!("{from} is empty (`nibwarden run` does not pass an access token on)");
        }
        bail!("{from} is empty");
    }
    Ok(Some(trimmed))
}

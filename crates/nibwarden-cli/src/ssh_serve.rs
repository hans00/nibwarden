//! `nibwarden ssh serve`: an SSH agent for programs running unattended. The daemon's own
//! agent asks the user about every signature, and the agent protocol has no place for a
//! grant; so this one runs beside the program, with the grant or access token it was given.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail};
use nibwarden_cli::connect_with;
use nibwarden_core::{MachineAccount, MachineSshKey};
use nibwarden_ipc::{GrantToken, Request, SshListResult, ValueResult};
use nibwarden_platform::{
    peer::Peer,
    signal,
    transport::{Listener, Stream},
};
use nibwarden_ssh_agent::{Backend, Identity, Purpose, serve};
use tokio::sync::Mutex;
use zeroize::Zeroizing;

use crate::access::{Access, MachineLogin};

pub async fn run(access: Access, socket: Option<PathBuf>, listen: &Path) -> Result<()> {
    let backend: Arc<dyn Backend> = match access {
        Access::User => bail!(
            "`ssh serve` needs a grant or an access token; nibwardend itself serves your own \
             keys (see `nibwarden status`)"
        ),
        Access::Grant(token) => {
            // Fails now rather than at the first signature.
            connect_with(socket.as_deref(), "nibwarden-ssh-serve", Some(&token)).await?;
            Arc::new(Granted { token, socket })
        }
        Access::Machine(login) => {
            let machine = Machine {
                login,
                keys: Mutex::new(None),
            };
            machine.refresh().await?;
            Arc::new(machine)
        }
    };
    let listener = Listener::bind(listen)
        .await
        .with_context(|| format!("cannot listen on {}", listen.display()))?;
    eprintln!("SSH_AUTH_SOCK={}", listen.display());
    let accept = async {
        loop {
            match listener.accept().await {
                Ok(stream) => drop(tokio::spawn(connection(stream, backend.clone()))),
                Err(e) => {
                    eprintln!("nibwarden: accept failed: {e}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
        }
    };
    // Dropping the listener removes its socket.
    tokio::select! {
        () = accept => {}
        result = signal::shutdown_requested() => result?,
    }
    Ok(())
}

async fn connection(stream: Stream, backend: Arc<dyn Backend>) {
    if Peer::identify_owner(&stream).is_some() {
        let _ = serve(stream, backend.as_ref()).await;
    }
}

fn identities(keys: impl Iterator<Item = (String, String)>) -> Vec<Identity> {
    keys.filter_map(
        |(public_key, name)| match Identity::from_openssh(&public_key, &name) {
            Ok(identity) => Some(identity),
            Err(e) => {
                eprintln!("nibwarden: skipping the SSH key {name:?}: {e}");
                None
            }
        },
    )
    .collect()
}

/// Keys in a grant's folders. Asks the daemon every time, so that locking the vault and
/// revoking the grant take effect at once.
struct Granted {
    token: GrantToken,
    socket: Option<PathBuf>,
}

impl Granted {
    async fn list(&self) -> Result<SshListResult> {
        let mut client = self.connect().await?;
        Ok(client.call(Request::SshList).await?)
    }

    async fn connect(&self) -> Result<nibwarden_ipc::Client> {
        let socket = self.socket.as_deref();
        connect_with(socket, "nibwarden-ssh-serve", Some(&self.token)).await
    }

    async fn read(&self, key_blob: &[u8]) -> Result<Option<Zeroizing<String>>> {
        let Some(key) = self.list().await?.keys.into_iter().find(|k| {
            Identity::from_openssh(&k.public_key, "")
                .is_ok_and(|identity| identity.blob == key_blob)
        }) else {
            return Ok(None);
        };
        let request = Request::ItemGet {
            folder: None,
            item: key.id,
            field: "private_key".to_owned(),
        };
        let value: ValueResult = self.connect().await?.call(request).await?;
        Ok(Some(value.value))
    }
}

#[async_trait::async_trait]
impl Backend for Granted {
    async fn identities(&self) -> Vec<Identity> {
        match self.list().await {
            Ok(result) => identities(result.keys.into_iter().map(|k| (k.public_key, k.name))),
            Err(e) => {
                eprintln!("nibwarden: cannot list SSH keys: {e:#}");
                Vec::new()
            }
        }
    }

    async fn private_key(&self, key_blob: &[u8], _: &Purpose) -> Option<Zeroizing<String>> {
        self.read(key_blob).await.unwrap_or_else(|e| {
            eprintln!("nibwarden: cannot sign: {e:#}");
            None
        })
    }
}

/// How long keys from Secrets Manager are used before asking the server again. It limits
/// requests, and every connection of ssh asks for the keys.
const KEEP: Duration = Duration::from_secs(5 * 60);

/// Keys among an access token's secrets. Which ones are keys shows only in their values, so
/// all of them are read; the keys are kept in memory for [`KEEP`].
struct Machine {
    login: MachineLogin,
    keys: Mutex<Option<Loaded>>,
}

struct Loaded {
    at: Instant,
    account: MachineAccount,
    keys: Arc<Vec<MachineSshKey>>,
}

impl Machine {
    async fn refresh(&self) -> Result<Arc<Vec<MachineSshKey>>> {
        let mut loaded = self.keys.lock().await;
        if let Some(loaded) = &*loaded
            && loaded.at.elapsed() < KEEP
        {
            return Ok(loaded.keys.clone());
        }
        // Forgotten first: after a failure (a revoked token) nothing is signed.
        let account = match loaded.take() {
            Some(old) => old.account,
            None => crate::machine::login(&self.login).await?,
        };
        let ids: Vec<String> = account.list().await?.into_iter().map(|s| s.id).collect();
        let secrets = account.read(&ids).await?;
        let keys = Arc::new(secrets.iter().filter_map(|s| s.ssh_key()).collect());
        *loaded = Some(Loaded {
            at: Instant::now(),
            account,
            keys: Arc::clone(&keys),
        });
        Ok(keys)
    }

    async fn keys(&self) -> Arc<Vec<MachineSshKey>> {
        self.refresh().await.unwrap_or_else(|e| {
            eprintln!("nibwarden: cannot read the SSH keys: {e:#}");
            Arc::default()
        })
    }
}

#[async_trait::async_trait]
impl Backend for Machine {
    async fn identities(&self) -> Vec<Identity> {
        let keys = self.keys().await;
        identities(keys.iter().map(|k| (k.public_key.clone(), k.name.clone())))
    }

    async fn private_key(&self, key_blob: &[u8], _: &Purpose) -> Option<Zeroizing<String>> {
        let keys = self.keys().await;
        keys.iter()
            .find(|k| Identity::from_openssh(&k.public_key, "").is_ok_and(|i| i.blob == key_blob))
            .map(|k| k.private_key.clone())
    }
}

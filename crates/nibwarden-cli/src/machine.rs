//! The commands that work with a Secrets Manager access token. They talk to the server
//! directly: no daemon, vault, unlocking or approval is involved.

use std::{collections::HashMap, ffi::OsString, path::PathBuf};

use anyhow::{Context as _, Result, anyhow, bail};
use nibwarden_core::{MachineAccount, MachineSecret, MachineSecretInfo};
use nibwarden_ipc::{ItemInfo, Reference};
use nibwarden_platform::paths;
use zeroize::Zeroizing;

use crate::{
    Command,
    access::{MachineLogin, TOKEN_VAR},
    child_env, exec, fill_in, print_items, print_secret, references,
};

pub async fn login(login: &MachineLogin) -> Result<MachineAccount> {
    let sessions = paths::data_dir().ok().map(|dir| dir.join("machine"));
    Ok(MachineAccount::login(&login.server, &login.token, sessions.as_deref()).await?)
}

pub async fn run(access: &MachineLogin, command: Command) -> Result<()> {
    match command {
        Command::Status { json } => {
            let account = login(access).await?;
            if json {
                let status = serde_json::json!({
                    "state": "unlocked",
                    "access_token": true,
                    "server": access.server_name,
                    "organization_id": account.organization_id(),
                });
                println!("{}", serde_json::to_string_pretty(&status)?);
            } else {
                println!(
                    "Secrets Manager access token for organization {} on {}",
                    account.organization_id(),
                    access.server_name
                );
            }
            Ok(())
        }
        Command::List {
            search,
            folder,
            json,
        } => {
            let search = search.map(|s| s.to_lowercase());
            let items: Vec<ItemInfo> = login(access)
                .await?
                .list()
                .await?
                .into_iter()
                .filter(|s| folder.as_ref().is_none_or(|f| s.in_project(f)))
                .filter(|s| {
                    search
                        .as_ref()
                        .is_none_or(|q| s.name.to_lowercase().contains(q))
                })
                .map(item_info)
                .collect();
            if json {
                println!("{}", serde_json::to_string_pretty(&items)?);
            } else {
                print_items(&items);
            }
            Ok(())
        }
        Command::Get {
            item,
            field,
            folder,
            no_newline,
        } => {
            let reference = if Reference::is_reference(&item) {
                item.parse()?
            } else {
                Reference {
                    folder,
                    item,
                    field,
                }
            };
            print_secret(&read_one(access, &reference).await?, no_newline)
        }
        Command::Read {
            reference,
            no_newline,
        } => print_secret(&read_one(access, &reference.parse()?).await?, no_newline),
        Command::Totp { item, folder } => {
            let reference = Reference {
                folder,
                item,
                field: "totp".to_owned(),
            };
            print_secret(&read_one(access, &reference).await?, false)
        }
        Command::Run { env_file, command } => run_command(access, &env_file, &command).await,
        _ => bail!(
            "this command does not work with an access token, only status, list, get, read, \
             totp, run and `ssh serve` do; unset NIBWARDEN_ACCESS_TOKEN to use the vault"
        ),
    }
}

fn item_info(secret: MachineSecretInfo) -> ItemInfo {
    ItemInfo {
        id: secret.id,
        name: secret.name,
        kind: "secret".to_owned(),
        subtitle: String::new(),
        folder: secret.projects.into_iter().next().map(|(_, name)| name),
        uris: Vec::new(),
        has_totp: false,
        favorite: false,
        trashed: false,
    }
}

/// The secrets the references mean, by reference: one listing and one read for all.
async fn read_all<'a>(
    access: &MachineLogin,
    wanted: impl Iterator<Item = (String, &'a Reference)>,
) -> Result<HashMap<String, Zeroizing<String>>> {
    let account = login(access).await?;
    let known = account.list().await?;
    let mut found: Vec<(String, &Reference, String)> = Vec::new();
    for (key, reference) in wanted {
        let info = MachineSecretInfo::find(&known, reference.folder.as_deref(), &reference.item)
            .with_context(|| format!("resolving {reference}"))?;
        found.push((key, reference, info.id.clone()));
    }
    let mut ids: Vec<String> = found.iter().map(|(_, _, id)| id.clone()).collect();
    ids.sort();
    ids.dedup();
    let secrets: HashMap<String, MachineSecret> = account
        .read(&ids)
        .await?
        .into_iter()
        .map(|s| (s.id.clone(), s))
        .collect();
    found
        .into_iter()
        .map(|(key, reference, id)| {
            let secret = secrets
                .get(&id)
                .ok_or_else(|| anyhow!("the server did not return {reference}"))?;
            Ok((key, secret.field(&reference.field)?))
        })
        .collect()
}

async fn read_one(access: &MachineLogin, reference: &Reference) -> Result<Zeroizing<String>> {
    let mut values = read_all(access, std::iter::once((String::new(), reference))).await?;
    Ok(values.remove("").expect("one was asked for"))
}

async fn run_command(
    access: &MachineLogin,
    env_files: &[PathBuf],
    command: &[OsString],
) -> Result<()> {
    let mut env = child_env(None, env_files)?;
    // Empty rather than absent, which is an error to a nibwarden the command starts: with
    // neither, that would have the user's own access where a daemon runs.
    if !env.iter().any(|(key, _)| *key == *TOKEN_VAR) {
        env.push((TOKEN_VAR.into(), OsString::new()));
    }
    let found = references(&env)?;
    if !found.is_empty() {
        let wanted = found.iter().map(|(_, text, r)| (text.clone(), r));
        let values = read_all(access, wanted).await?;
        fill_in(&mut env, &values);
    }
    exec(env, command)
}

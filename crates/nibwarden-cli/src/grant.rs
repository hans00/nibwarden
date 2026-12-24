//! `nibwarden grant`: standing permission for agents and services.

use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Result;
use clap::Subcommand;
use nibwarden_ipc::{Client, GrantCreated, GrantInfo, GrantListResult, Request};

#[derive(Subcommand)]
pub enum GrantCommand {
    /// Make a grant and print its token, for the NIBWARDEN_GRANT variable of the agent.
    /// Asks for the master password.
    Create {
        /// What it is for; grants are listed and revoked by this name.
        name: String,
        /// A folder (name or id) whose items it may read; repeatable. Folders nested in it
        /// are not included.
        #[arg(long, required = true)]
        folder: Vec<String>,
        /// Stop working after this many days.
        #[arg(long)]
        expires_days: Option<u64>,
        /// Read the master password from the first line of stdin instead of the terminal.
        #[arg(long)]
        password_stdin: bool,
    },
    /// List the grants in force.
    List {
        #[arg(long)]
        json: bool,
    },
    /// End a grant, by name or id.
    Revoke { grant: String },
}

pub async fn run(client: &mut Client, command: GrantCommand) -> Result<()> {
    match command {
        GrantCommand::Create {
            name,
            folder,
            expires_days,
            password_stdin,
        } => {
            let master_password = crate::read_secret("Master password: ", password_stdin)?;
            let created: GrantCreated = client
                .call(Request::GrantCreate {
                    name,
                    folders: folder,
                    expires_in: expires_days.map(|days| days.saturating_mul(24 * 60 * 60)),
                    master_password,
                })
                .await?;
            eprintln!(
                "Whoever has this token can read everything in {}. It is not shown again.",
                created.grant.folders.join(", ")
            );
            if created.bypassable {
                eprintln!(
                    "Note: the settings also let programs running as you read secrets without a \
                     grant when no window can be shown. To make agents depend on the grant, set \
                     read_secret = \"ask\" and without_window = \"deny\" under [approval]."
                );
            }
            crate::print_secret(&created.token, false)
        }
        GrantCommand::List { json } => {
            let result: GrantListResult = client.call(Request::GrantList).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&result.grants)?);
            } else if result.grants.is_empty() {
                eprintln!("No grants.");
            } else {
                for grant in &result.grants {
                    println!("{}", line(grant));
                }
            }
            Ok(())
        }
        GrantCommand::Revoke { grant } => {
            client.call::<()>(Request::GrantRevoke { grant }).await?;
            eprintln!("Revoked.");
            Ok(())
        }
    }
}

fn line(grant: &GrantInfo) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let expires = match grant.expires {
        Some(at) => format!(
            "expires in {} days",
            at.saturating_sub(now).div_ceil(24 * 60 * 60)
        ),
        None => "no expiry".to_owned(),
    };
    format!(
        "{}  ({})  {expires}  {}",
        grant.name,
        grant.folders.join(", "),
        grant.id
    )
}

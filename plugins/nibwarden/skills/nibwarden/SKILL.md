---
name: nibwarden
description: Read passwords, usernames, one-time codes, API keys and other secrets from the user's Bitwarden / Vaultwarden vault through the `nibwarden` CLI, inject them into commands with `nibwarden run` and `nw://` references, generate passwords, and use the vault's SSH keys. Use when the user mentions nibwarden, `nw://` references, or asks for a credential, token or TOTP from their password manager on a Linux machine where `nibwarden` is installed. nibwarden is not the Bitwarden CLI (`bw`) and not 1Password (`op`); their commands and session variables do not work here.
license: GPL-3.0-only
compatibility: Linux desktop with the nibwarden package installed (the `nibwarden` command and the `nibwardend` systemd user service).
metadata: {"homepage": "https://github.com/hans00/nibwarden", "openclaw": {"emoji": "🔐", "os": ["linux"], "homepage": "https://github.com/hans00/nibwarden", "requires": {"bins": ["nibwarden"]}}}
---

# nibwarden

nibwarden is a Bitwarden-compatible password manager for the Linux desktop, modelled on
1Password's desktop app. A per-user daemon, `nibwardend`, keeps the vault unlocked for the
desktop session; the `nibwarden` CLI asks it for values over a local socket. The vault
itself lives on a Bitwarden or Vaultwarden server.

What this means for you as an agent:

- **There is no session token.** Do not look for `BW_SESSION`, `bw unlock`, `op signin` or
  `OP_SERVICE_ACCOUNT_TOKEN`. If the daemon is unlocked, `nibwarden get` just works.
- **The user approves reads in a desktop window.** When a program (your shell) reads a
  secret, nibwardend may show the user an approval window and your command **waits** until
  they answer (up to 2 minutes). This is expected; it is not a hang.
- **You never handle the master password.** Unlocking, logging in, two-step codes and
  SSH authorization are typed by the user, in nibwarden's window or their own terminal.

## Quick start

```sh
nibwarden status --json          # {"state": "unlocked" | "locked" | "logged_out", ...}
nibwarden list github            # find items: names, kinds, folders, URIs, ids (no secrets)
nibwarden get GitHub             # the password (default field)
nibwarden get GitHub -f username
nibwarden totp GitHub            # current one-time code
nibwarden read nw://Work/Database/password
GITHUB_TOKEN=nw://GitHub/token nibwarden run -- gh repo list   # preferred, see below
```

Always find the item with `list` first instead of guessing names. `list` never prints
secrets, so it is safe to run freely. Add `--json` for `id`, `name`, `kind`, `subtitle`,
`folder`, `uris`, `has_totp`, `favorite`.

## Running unattended (a grant or access token)

If `NIBWARDEN_GRANT` or `NIBWARDEN_ACCESS_TOKEN` (or their `..._FILE` forms) is set, you
were given access of your own: reads need no approval and nobody will see a window.
The commands are the same (`status`, `list`, `get`, `read`, `totp`, `run`); others are refused.

- `nibwarden list` shows everything you may read. An item or folder that is "not found" is
  outside your scope: tell the user which one you need, do not look for another way.
- **Never unset, change or print these variables**, and do not pass them to other programs
  or services. Do not create grants yourself.
- `the grant is unknown, expired or revoked`, or exit 4 with an access token: stop and tell
  the user.
- With an access token, the "folder" is a Secrets Manager project and the secret is the
  field `value`: `nw://Project/Secret/value`.
- SSH: `nibwarden ssh serve --listen SOCKET` runs an agent with the keys in your scope
  (use `SSH_AUTH_SOCK=SOCKET`); the daemon's own agent would wait for the user.

## Keep secrets out of the transcript

Anything a command prints ends up in your context and in logs. Prefer, in order:

1. **`nibwarden run`**: put `nw://` references in the environment and let nibwarden
   replace them just before it `exec`s the command. The secret never appears in your
   command line or output.

   ```sh
   DB_PASSWORD=nw://Work/Database/password nibwarden run -- ./migrate.sh
   nibwarden run --env-file .env.nw -- npm start
   ```

   `.env.nw` holds `KEY=VALUE` lines (`#` comments, optional `export `, one pair of quotes
   stripped); values that start with `nw://` are resolved, the rest are passed as is.
   Later `--env-file`s win over earlier ones and over the inherited environment.
   A file of references contains no secrets and can be committed; never commit resolved
   values.

2. **Command substitution into a pipe or a flag**, when the tool cannot read an
   environment variable: `nibwarden read -n nw://Registry/password | docker login -u me --password-stdin registry.example.com`.
   Use `-n` (`--no-newline`) when the exact bytes matter.

3. **Printing the value** (`nibwarden get ...` on its own) only when the user asked to see
   it or you must inspect it. Do not repeat it back in your reply unless asked.

Never write a secret to a file in the repository, a commit, an issue, a chat message or
any external service unless the user explicitly asks for exactly that.

## `nw://` references

```
nw://[folder/]item/field
```

- `item`: the item's name or id. Match order: id, exact name, then case-insensitive name.
- `folder` (optional): a folder name or id; `*` or leaving it out means any folder.
- `field`: see below. Built-in names are case-insensitive.
- A `/` or `%` inside a segment is written `%2F` / `%25`; spaces and non-ASCII text are fine
  (quote the argument in the shell). Example: `nw://工作/a%2Fb/API key`.

`nibwarden get` takes the same pieces as arguments: `nibwarden get ITEM -f FIELD --folder FOLDER`,
and also accepts a full `nw://` reference as `ITEM`.

### Fields

| Item kind | Fields |
|---|---|
| Any | `name`, `notes`, any custom field by its name (exact first, then case-insensitive) |
| Login | `password` (default), `username`, `totp` (prints the current code), `uri` (also `url`, `website`: the first URI), `password_history_0` (the last replaced password), `password_history_1`, ... |
| Card | `number` (`card_number`), `code` (`cvv`, `security_code`), `cardholder`, `brand`, `expiry` (`MM/YYYY`) |
| SSH key | `private_key`, `public_key`, `fingerprint` |
| Identity | the identity's form fields, e.g. `first_name`, `email`, `phone` |

A custom field with the same name as a built-in one wins only when the item has no
section of that kind (e.g. a login's custom field `code`). Linked custom fields cannot be
read; ask for the field they link to.

## Locked, logged out, denied: what to do

Check `nibwarden status --json` first when unsure. Exit codes:

| Code | Meaning | What you do |
|---|---|---|
| 0 | OK | |
| 3 | Vault locked and could not be unlocked here | Ask the user to unlock: in nibwarden's window, or `nibwarden unlock` in their own terminal. Then retry once. |
| 4 | Not logged in | Ask the user to log in: the nibwarden app's window, or `nibwarden login --email ...` in their terminal (it asks for the master password and two-step code interactively). |
| 2 | Usage error | Fix the command; see [references/cli.md](references/cli.md). |
| 1 | Anything else | Read the message on stderr. |

Common messages with exit 1:

- `request denied`, `cancelled in the window`: the user refused. **Do not retry**; ask
  them what they want instead.
- `the window timed out`: nobody answered for 2 minutes. Tell the user and retry only
  when they say so.
- `this needs a confirmation, but ...`: no approval window can be shown (e.g. over SSH)
  and the user's settings refuse reads without one. The user must run the command
  themselves or change `[approval] without_window`.
- `N items match "X": ...; use the id or a folder`: pick the right id from the message
  or from `nibwarden list X --json`, then use the id or `--folder`.
- `no item named "X"` / `"X" has no field "f"`: run `nibwarden list` to check the name;
  run `nibwarden sync` if the item was just added on another device.
- `the organisation does not allow viewing secrets of "X"`: the item is shared from an
  organisation that hides its password. Cannot be bypassed.
- `nibwardend is not running ...`: `systemctl --user start nibwardend`, then
  `journalctl --user -u nibwardend -n 50` if it fails.
- `no runtime directory for the socket (XDG_RUNTIME_DIR is unset)`: you are in an
  environment without the user's session (a sandbox, a container, `sudo`). The socket is
  `$XDG_RUNTIME_DIR/nibwarden/daemon.sock` (usually `/run/user/$(id -u)/nibwarden/daemon.sock`);
  pass it with `--socket` or `NIBWARDEN_SOCKET`. If your sandbox blocks access to it,
  ask the user to allow it rather than working around it.

When the vault is locked, a read does not fail at once: nibwardend shows its unlock
window and the command continues after the user unlocks (unlocking for a request also
approves it). With no window and a terminal on stdin, the CLI asks for the master password
on that terminal. Agent shells normally have no terminal, so you get the window or exit 3.

Items marked "master password re-prompt" always ask for the master password in a window,
and are refused where no window can be shown.

## Never do these

- Never ask the user to paste their master password, PIN or a two-step code into the
  chat, and never pipe one into `--password-stdin`. Those flags exist for the user's own
  scripts. Ask the user to type it into nibwarden's window or their terminal instead (in
  Claude Code they can run `! nibwarden unlock`).
- Never try to get around an approval window: don't call the daemon's socket directly,
  read nibwarden's cache files in `~/.local/share/nibwarden`, or change `[approval]` in
  `~/.config/nibwarden/config.toml` to `allow` without being asked.
- Never loop retries on a denied or timed-out request; every retry pops another window
  on the user's screen.
- Don't use `bw` / `op` syntax (`bw get item`, `op read op://...`, `--session`); it does
  not exist here.

## Ask before

These change state outside the current task or send data out. Confirm with the user first:

| Command | Why |
|---|---|
| `nibwarden logout` | Deletes the local session and vault cache; the user must log in again (with two-step login). |
| `nibwarden lock` | Harmless but interrupts the user; every later read needs an unlock. |
| `nibwarden send create NAME` | Publishes the text on stdin (or `--file`) at a public Bitwarden Send link. Defaults: deleted after 7 days, no password. |
| `nibwarden export -o FILE` | Writes the whole vault to a file (`json`/`csv` are plain text); asks for the master password again. Let the user run it. |
| `nibwarden import FILE` | Adds every item of the file to the vault. |
| `nibwarden ssh agent-setup`, `ssh git-setup [--global]`, `browser enable [--replace]` | Edit `~/.ssh/config`, the git config, or browser registrations. |

## What the CLI cannot do

- **No creating, editing or deleting vault items.** There is no `create`, `edit` or
  `delete` command. Ask the user to do it in the nibwarden window (`nibwarden-gui`), or
  build a Bitwarden JSON/CSV file for `nibwarden import` if they agree.
- No organisation management, no attachments, no creating passkeys.
- Linux only.

## Other tasks

- **Generate a password** (works while locked, needs no approval):
  `nibwarden generate -l 32 --special`, `nibwarden generate --passphrase --words 6 --capitalize`.
- **SSH**: the daemon runs an SSH agent with the vault's SSH keys. `nibwarden ssh list`
  shows them and the agent socket (`SSH_AUTH_SOCK=...` to use it from your shell). Every
  signature (an `ssh` login, a signed `git commit`) is approved by the user in a window;
  expect `ssh`/`git commit` to wait for it. Over SSH, where no window can be shown,
  signatures are refused until the user runs `nibwarden ssh authorize` in that terminal
  (it asks for their master password).
- **Bitwarden Send**: `nibwarden send list`, `send get NAME` (the link), `send get NAME --text`,
  `send delete NAME`. `send create` publishes; see "Ask before".
- **Sync**: the daemon syncs on its own (live notifications, plus every 5 minutes);
  `nibwarden sync` forces it now.

Full command and option reference: [references/cli.md](references/cli.md). The installed
man page is `man nibwarden`.

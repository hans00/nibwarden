# nibwarden CLI reference

`nibwarden [--socket PATH] COMMAND [OPTIONS]`. `--socket` (or `NIBWARDEN_SOCKET`) is the
daemon's control socket; default `$XDG_RUNTIME_DIR/nibwarden/daemon.sock`. With the
default socket, the CLI asks systemd to start `nibwardend.service` when it is not running.

Values are printed on stdout; messages ("Unlocked.", hints) go to stderr.

Legend: **[A]** may show the user an approval window (on by default for reads, always for
SSH signatures). **[U]** needs the vault unlocked; when it is locked the daemon shows its
unlock window and the command continues after the user unlocks. **[U]** commands are
the ones that touch the vault; `status`, `generate`, `lock`, `logout`, `browser` are not.

## Account

| Command | Notes |
|---|---|
| `status [--json]` | Login and lock state, server, last sync, auto-lock, SSH agent socket. JSON `state` is `logged_out`, `locked` or `unlocked`; `session_ended: true` means the server ended the login. |
| `login --email ADDR [--server S] [--method authenticator\|email] [--password-stdin]` | **User only.** `S` is `bitwarden.com` (default), `bitwarden.eu` or a self-hosted base URL. Two-step and new-device codes are read from the terminal. |
| `logout` | Deletes the local session and the encrypted vault cache. |
| `unlock [--password-stdin \| --gui \| --terminal]` | **User only.** Window when one can be shown, else the terminal. `--gui` / `--terminal` force one. |
| `lock` | Lock now. |
| `sync [--force]` | Sync with the server now. `--force` refetches even if nothing changed. |

## Reading the vault

| Command | Notes |
|---|---|
| `list [SEARCH] [--folder NAME] [--json]` | **[U]** Case-insensitive match on name, subtitle or URI. Never prints secrets; no approval. Text output: `name  [kind]  subtitle  (folder)  id`. |
| `get ITEM [-f\|--field F] [--folder NAME] [-n\|--no-newline]` | **[U][A]** One field; `F` defaults to `password`. `ITEM` is a name, an id, or a full `nw://` reference. |
| `read REF [-n\|--no-newline]` | **[U][A]** Value of `nw://[folder/]item/field`. |
| `totp ITEM [--folder NAME]` | **[U][A]** Current code on stdout; `(valid for Ns)` on stderr when it is a terminal. |
| `run [--env-file FILE]... -- COMMAND...` | **[U][A]** Replaces every environment value that starts with `nw://` (inherited or from the files) and `exec`s `COMMAND`. Each distinct reference is fetched once. Fails before running anything if one reference cannot be resolved. |
| `generate [options]` | Password: `-l\|--length N` (20), `--special`, `--no-uppercase`, `--no-lowercase`, `--no-numbers`, `--avoid-ambiguous`. Passphrase: `--passphrase`, `--words N` (5), `--separator S` (`-`), `--capitalize`, `--include-number`. Works while locked. |

## SSH and git

| Command | Notes |
|---|---|
| `ssh list [--json]` | **[U]** `name  fingerprint  id` of each SSH key the agent offers, plus a hint how to point ssh at the agent. |
| `ssh authorize [--password-stdin]` | **User only.** Allows SSH signatures from this terminal session with the master password, where no window can be shown (over SSH). Lasts until the vault locks. |
| `ssh agent-setup [--remove]` | Adds (or removes) a `Host *` / `IdentityAgent` block in `~/.ssh/config`. |
| `ssh git-setup [--key NAME] [--global] \| --remove` | Makes git sign commits with a vault SSH key through `nibwarden-ssh-sign` (`gpg.format=ssh`, `commit.gpgsign=true`); local repo config unless `--global`. `--key` is needed when the vault has more than one SSH key. |

Signatures through the agent (`ssh host`, `git commit -S`) are **[A]** every time the
approval is not remembered.

## Unattended access

| Command | Notes |
|---|---|
| `grant create NAME --folder FOLDER... [--expires-days N] [--password-stdin]` | **User only** (master password). Prints a token for `NIBWARDEN_GRANT`: reads of those folders' items (not nested folders) without approval. |
| `grant list [--json]` | Name, folders, expiry, id. |
| `grant revoke GRANT` | **User only.** By name or id; at once. |
| `ssh serve --listen SOCKET` | SSH agent in the foreground with the keys of the grant or access token in the environment; signs without asking. |

Global options: `--profile NAME` (`NIBWARDEN_PROFILE`): a separate account with its own
daemon, `nibwardend@NAME.service`. `--grant-file FILE` (`NIBWARDEN_GRANT_FILE`),
`--access-token-file FILE` (`NIBWARDEN_ACCESS_TOKEN_FILE`), `--access-token-server SERVER`
(`NIBWARDEN_ACCESS_TOKEN_SERVER`, default `bitwarden.com`).

With a grant: `status`, `list`, `get`, `read`, `totp`, `run`, `generate`, `ssh list`, `ssh serve`.
With an access token: `status`, `list`, `get`, `read`, `totp`, `run`, `ssh serve`; fields are
`value` (= `password`), `note`, `name`, and `totp` / `private_key`, `public_key`,
`fingerprint` when the value is a one-time code secret / an SSH key. Exit 4: token refused.

## Browser extension

| Command | Notes |
|---|---|
| `browser enable [--replace]` | Registers `nibwarden-browser-host` for Firefox, Chrome, Chromium, Edge, Vivaldi, Brave, so the official Bitwarden extension's "Unlock with biometrics" asks nibwarden. `--replace` also where Bitwarden's desktop app is registered. |
| `browser disable` | Removes the registration. |
| `browser status` | What each browser starts for the extension. |

## Bitwarden Send

Reading, creating and deleting a Send is confirmed in a window every time, whatever the
`[approval]` settings, and refused where no window can be shown.

| Command | Notes |
|---|---|
| `send list [--json]` | **[U]** Names, kinds, dates; never content or link. No approval. |
| `send create NAME [--file PATH] [--hidden] [--days N] [--max-access N] [--password] [--hide-email] [--notes TEXT]` | **[U][A]** Publishes stdin text (or a file up to 10 MiB) and prints the link. `--days` 1-31 (default 7). `--password` asks on the terminal. |
| `send get SEND [--text]` | **[U][A]** The link, or the text. |
| `send delete SEND` | **[U][A]** The link stops working. |

## Export and import

| Command | Notes |
|---|---|
| `export -o\|--output FILE [--format encrypted-json\|json\|csv] [--force] [--password-stdin]` | **User only** (asks for the master password again; `encrypted-json`, the default, also asks for a file password). `json`/`csv` are plain text; CSV has only logins and secure notes. File created mode 0600; existing file replaced only with `--force`. |
| `import FILE [--password-stdin]` | **[U][A]** Always confirmed in a window (refused where none can be shown). Adds the items of a Bitwarden JSON/CSV export (also password-protected) or a KeePass `.kdbx`. Format detected; asks for the file's password when it has one. Max 10 MiB. |

## Exit status

`0` success, `1` other error, `2` usage error, `3` locked (and could not be unlocked),
`4` not logged in.

## Files

- `~/.config/nibwarden/config.toml`: settings (also in the settings window). The
  `[approval]` section decides when reads are confirmed: `read_secret = "ask" | "allow"`,
  `without_window = "allow"` (reads allowed where no window can be shown, e.g. over SSH),
  `remember = "application" | "terminal" | "request"`. An approval for "application" lasts
  until that application (e.g. the terminal or IDE the agent runs in) exits or the vault
  locks. Do not change these without the user asking.
- `journalctl --user -u nibwardend`: the daemon's log.

## Mapping from other password-manager CLIs

| Bitwarden CLI (`bw`) / 1Password CLI (`op`) | nibwarden |
|---|---|
| `bw unlock` + `export BW_SESSION=...`, `op signin` | nothing; the daemon is already unlocked, or the user unlocks in a window |
| `bw status`, `op whoami` | `nibwarden status --json` |
| `bw list items --search X`, `op item list` | `nibwarden list X --json` |
| `bw get password X`, `op item get X --fields password` | `nibwarden get X` |
| `bw get username X` | `nibwarden get X -f username` |
| `bw get totp X`, `op item get X --otp` | `nibwarden totp X` |
| `op read op://Vault/Item/field` | `nibwarden read nw://Folder/Item/field` (folder, not vault) |
| `op run --env-file .env -- cmd` | `nibwarden run --env-file .env -- cmd` |
| `bw generate -uln --length 20` | `nibwarden generate -l 20` |
| `bw send ...` | `nibwarden send ...` |
| `bw sync` | `nibwarden sync` |
| `bw create item`, `op item create`, `edit`, `delete` | not available; the user uses the nibwarden window |

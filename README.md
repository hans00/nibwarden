# nibwarden

A Bitwarden-compatible password manager for the Linux desktop, in Rust.

nibwarden keeps your Bitwarden (or Vaultwarden) vault unlocked for your desktop session
and lets your programs use it — the command line, scripts, `ssh`, `git` and the official
Bitwarden browser extension — while asking you in a window before anything reads a
secret. It is modelled on 1Password's desktop app.

[正體中文說明](README.zh-TW.md)

![Main window](docs/screenshots/main-window.png)

> nibwarden is an independent project. It is not affiliated with or endorsed by
> Bitwarden, Inc. It talks to Bitwarden servers through Bitwarden's own
> [SDK](https://github.com/bitwarden/sdk-internal).

## Features

- **Main window**: browse, search and edit the vault (logins, cards, identities, secure
  notes, SSH keys), favourites and trash, a password generator, Bitwarden Send, import and
  export. Sign in or create an account from the window, with two-step login and new
  device verification.
- **Quick access**: a keyboard-driven search window (Ctrl+Shift+Space) that copies a
  username, password or one-time code. Copied secrets are cleared from the clipboard after
  a while.
- **SSH agent** with the vault's SSH keys, and git commit signing with them
  (`nibwarden ssh git-setup`).
- **Secrets for the command line**: `nibwarden get`, `nibwarden read nw://folder/item/field`
  and `nibwarden run -- command` with `nw://` references in the environment.
- **Approvals**: a program that wants a secret or a signature is shown in a window,
  identified by the operating system, not by what it claims. An approval can cover one
  request, the application, or one terminal tab, until the vault locks or for a set time.
- **Locking**: when idle (or log out instead), when the screen locks and before suspend.
  While locked, requests wait for you to unlock in a window instead of failing. Unlock
  with the master password, a PIN, or the system's authentication (password or
  fingerprint through polkit).
- **Live sync** with the server's notifications, falling back to periodic sync.
- **Browser extension**: the official Bitwarden extension's "Unlock with biometrics" asks
  in nibwarden's window instead of Bitwarden's desktop app.
- **System tray** icon, light and dark themes, English, 正體中文 and 简体中文.

| Quick access | Approval |
|---|---|
| ![Quick access](docs/screenshots/quick-access.png) | ![Approving an SSH signature](docs/screenshots/approve-ssh.png) |

## Status

nibwarden is young software (0.1). It runs on Linux (GNOME and other Wayland or X11
desktops); macOS and Windows are not supported yet. It is tested end to end against
Vaultwarden and has been used with bitwarden.com. Keep an export of your vault, and
report problems in the [issue tracker](https://github.com/hans00/nibwarden/issues).

Not supported yet: managing organisations' items, creating passkeys (existing ones are
kept when an item is edited), two-step login other than an authenticator app or email,
and autofill other than through the official browser extension.

## How it works

```
nibwarden (CLI) ─┐
nibwarden-gui ───┤                ┌─ Bitwarden / Vaultwarden server
ssh, git ────────┼─ nibwardend ───┤
browser host ────┘   (daemon)     └─ encrypted vault cache on disk
```

`nibwardend` is a per-user daemon, started on demand by a systemd user unit. It is the
only program that holds the vault's keys, and only in memory; nothing secret is stored on
disk unencrypted. The CLI, the windows, the SSH agent socket and the browser host all talk
to it over a socket only you can open. Windows that ask for your master password or an
approval are started by the daemon itself, so no other program can answer them.

The design is described in detail (in Chinese) in [docs/architecture](docs/architecture).

## Installing

Each [release](https://github.com/hans00/nibwarden/releases) has packages for x86_64
and aarch64:

| Distribution | Install |
|---|---|
| Debian 12+, Ubuntu 22.04+ | `sudo apt install ./nibwarden_<version>_amd64.deb` |
| Fedora | `sudo dnf install ./nibwarden-<version>-1.x86_64.rpm` |
| Arch Linux | the `PKGBUILD` of the release (for the AUR): `makepkg -si` |
| Nix | `nix run github:hans00/nibwarden -- status`; on NixOS add the flake's package to `environment.systemPackages` and `systemd.packages` |
| Other | `sudo tar -C /usr/local --strip-components=1 -xzf nibwarden-<version>-x86_64-linux.tar.gz` |

Check downloads against the release's `SHA256SUMS`.

### From source

You need Rust 1.92 or newer, `pkg-config`, and the fontconfig and freetype development
files (`libfontconfig-dev libfreetype-dev` on Debian and Ubuntu).

```sh
cargo xtask dist        # builds the packages into target/dist
sudo apt install ./target/dist/nibwarden_*.deb          # or the .rpm, or:
sudo tar -C /usr/local --strip-components=1 -xzf target/dist/nibwarden-*-linux.tar.gz
```

`dist` writes the .deb, .rpm, binary and source tarballs, the PKGBUILD and `SHA256SUMS`,
without needing any distribution's packaging tools. For other recipes,
`cargo xtask install --destdir STAGING --prefix /usr` puts the programs, the systemd user
unit, the desktop entry, icons and man pages into a staging directory.

## Getting started

```sh
nibwarden login --email you@example.com    # bitwarden.com; --server bitwarden.eu or a URL
nibwarden list
nibwarden get GitHub -f totp
```

Or open **nibwarden** from your applications menu and sign in there.

- **SSH and git signing**: Settings → SSH and Git: "Use the SSH agent" points ssh at
  nibwarden's agent (`~/.ssh/config`), "Sign git commits with an SSH key" sets up git.
  The same from a terminal: `nibwarden ssh agent-setup`, `nibwarden ssh git-setup --global`.
  Programs that read `SSH_AUTH_SOCK` instead (e.g. `ssh-add`) can use
  `/usr/share/doc/nibwarden/examples/60-nibwarden-ssh-agent.conf` in
  `~/.config/environment.d/`.
- **Quick access shortcut**: Settings → Quick access → Set up (GNOME), or bind
  `nibwarden-gui quick` to a key yourself.
- **Browser extension**: Settings → Browser, or `nibwarden browser enable`; then turn on
  "Unlock with biometrics" in the extension's settings.

Settings live in `~/.config/nibwarden/config.toml` and can be changed in the settings
window. See `man nibwarden` for every command and option.

## AI agents

The [`nibwarden` skill](plugins/nibwarden/skills/nibwarden/SKILL.md) teaches coding agents
(Claude Code, Codex, OpenClaw and others that read `SKILL.md`) how to use the CLI: finding
items, `nibwarden run` with `nw://` references so secrets stay out of the transcript, what
the approval window and the exit codes mean, and what to leave to you (the master
password, logging in, exports).

```sh
npx skills add hans00/nibwarden                 # any agent supported by `skills`
claude plugin marketplace add hans00/nibwarden  # Claude Code
claude plugin install nibwarden@nibwarden
codex plugin marketplace add hans00/nibwarden   # Codex
codex plugin add nibwarden@nibwarden
```

For OpenClaw, copy `plugins/nibwarden/skills/nibwarden` into its skills directory, or use
`npx skills add`.

## Agents and services without a desktop

A program that runs with nobody there to approve gets its own limited access, in an
environment variable its harness sets. Both work with `nw://` references, `nibwarden run`,
one-time codes and SSH keys (`nibwarden ssh serve`).

| | Grant | Access token |
|---|---|---|
| Reads | the items in some folders of your vault | the secrets of a Bitwarden Secrets Manager machine account |
| Needs | `nibwardend`, logged in and unlocked | nothing running; bitwarden.com, bitwarden.eu or a self-hosted server with Secrets Manager (not Vaultwarden) |
| Set | `NIBWARDEN_GRANT` | `NIBWARDEN_ACCESS_TOKEN` |

```sh
export NIBWARDEN_GRANT=$(nibwarden grant create deploy-bot --folder Agents --expires-days 90)
nibwarden list                          # only what is in the folder "Agents"
nibwarden ssh serve --listen ~/.deploy-bot/agent.sock &   # its SSH keys, signing unasked
nibwarden grant revoke deploy-bot       # from your own terminal; ends it at once
```

Several agents of one user can use different folders, and different accounts through
*profiles*, each with a daemon, login and settings of its own. The grant names its
profile, so the agent needs no other setting:

```sh
nibwarden --profile work login --email you@work.example    # starts nibwardend@work.service
nibwarden --profile work grant create ci-bot --folder CI   # nwg.work.…
```

What a grant does and does not protect:

- By default, programs running as you may read secrets when no window can be shown, so an
  agent that drops the variable gets *more*. Set `without_window = "deny"` under
  `[approval]` in that profile's `config.toml`.
- Agents running as the same user can read each other's environment, and could act as
  you in other ways. Where that matters, run the agent as another user and start the daemon
  with `--grant-socket`, which serves programs of any user but only with a grant.
- The vault has to be unlocked after a restart, and `idle_minutes = 0` keeps it from
  locking when idle.

## Security

- The vault's keys exist only in the daemon's memory, which is protected from core dumps
  and from other programs' tracing where the system allows it.
- Your master password is typed either in the terminal or in a window started by the
  daemon; it is never stored.
- Approvals identify programs by what the operating system reports. A program running as
  you that can trace or inject into other programs can still get around them, as with any
  desktop password manager. Prefer a Wayland session: on X11 any program can read the
  keyboard.

Please report security problems privately as described in [SECURITY.md](SECURITY.md).

## Development

The workspace has one crate per component (`crates/`): `nibwarden-core` wraps the
Bitwarden SDK and is the only crate that uses it; `nibwarden-daemon`, `nibwarden-cli`,
`nibwarden-gui` (Slint), `nibwarden-ipc`, `nibwarden-platform` (everything OS-specific),
`nibwarden-ssh-agent` and `nibwarden-config`.

```sh
cargo xtask check                      # formatting, clippy and unit tests
cargo xtask check --target x86_64-pc-windows-gnu   # also compile for another platform
scripts/e2e.sh                         # end to end, against Vaultwarden in docker
scripts/e2e-headless.sh                # the same for grants, profiles and access tokens
cargo run -p nibwarden-gui --example snapshot -- /tmp/shots   # render every window to PNG
```

CI runs the same checks, compiles the workspace on macOS and Windows, and runs the end to
end tests. Pushing a tag `v<version>` builds the packages and drafts a release. See
[CONTRIBUTING.md](CONTRIBUTING.md).

## License

[GPL-3.0-only](LICENSE).

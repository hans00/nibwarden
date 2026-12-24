# nibwarden

以 Rust 撰寫、與 Bitwarden 相容的 Linux 桌面密碼管理器。

nibwarden 在你的桌面工作階段裡保持 Bitwarden（或 Vaultwarden）密碼庫解鎖，讓你的程式使用它：命令列、腳本、`ssh`、`git`，以及官方的 Bitwarden 瀏覽器擴充套件。任何程式讀取秘密之前，都會先開視窗問你。設計上參考 1Password 的桌面程式。

[English](README.md)

![主視窗](docs/screenshots/main-window-zh_TW-dark.png)

> nibwarden 是獨立專案，與 Bitwarden, Inc. 沒有關係，也未經其背書。它透過 Bitwarden 自己的 [SDK](https://github.com/bitwarden/sdk-internal) 與 Bitwarden 伺服器溝通。

## 功能

- **主視窗**：瀏覽、搜尋、編輯密碼庫（登入資訊、付款卡、身分、安全筆記、SSH 金鑰），我的最愛與垃圾桶、密碼產生器、Bitwarden Send、匯入與匯出。可以直接在視窗裡登入或建立帳號，支援兩步驟驗證與新裝置驗證。
- **快速存取**：以鍵盤操作的搜尋視窗（Ctrl+Shift+Space），複製使用者名稱、密碼或驗證碼；複製的秘密一段時間後會從剪貼簿清除。
- **SSH agent**：提供密碼庫裡的 SSH 金鑰，也能用它們簽署 git commit（`nibwarden ssh git-setup`）。
- **給命令列的秘密**：`nibwarden get`、`nibwarden read nw://資料夾/項目/欄位`，以及把環境變數中的 `nw://` 參照換成實際值的 `nibwarden run -- 指令`。
- **使用前確認**：程式要讀秘密或簽章時，視窗會顯示是哪個程式（由作業系統認定，不是程式自稱）。核准可以只限這一次、整個應用程式或一個終端機分頁，直到上鎖或一段時間後失效。
- **自動上鎖**：閒置時（或改為登出）、螢幕鎖定時、休眠前。上鎖時程式的請求會等你在視窗裡解鎖，而不是直接失敗。可以用主密碼、PIN 碼或系統驗證（透過 polkit 的密碼或指紋）解鎖。
- **即時同步**：接收伺服器的通知，連不上時退回定期同步。
- **瀏覽器擴充套件**：官方 Bitwarden 擴充套件的生物辨識解鎖改由 nibwarden 的視窗確認，不需要 Bitwarden 桌面版。
- **系統匣**圖示、淺色與深色主題、English、正體中文、简体中文。

| 快速存取 | 使用前確認 |
|---|---|
| ![快速存取](docs/screenshots/quick-access.png) | ![確認 SSH 簽章](docs/screenshots/approve-ssh.png) |

## 狀態

nibwarden 還很年輕（0.1）。目前只支援 Linux（GNOME 與其他 Wayland 或 X11 桌面），macOS 與 Windows 尚未支援。端對端測試以 Vaultwarden 進行，也在 bitwarden.com 上使用過。請保留一份密碼庫的匯出檔，遇到問題請回報到 [issue tracker](https://github.com/hans00/nibwarden/issues)。

尚未支援：管理組織的項目、建立通行金鑰（編輯項目時會保留既有的）、驗證器 App 與電子郵件以外的兩步驟驗證方式、透過官方擴充套件以外的自動填入。

## 運作方式

```
nibwarden（CLI）─┐
nibwarden-gui ───┤                ┌─ Bitwarden／Vaultwarden 伺服器
ssh、git ────────┼─ nibwardend ───┤
瀏覽器 host ─────┘   （daemon）    └─ 磁碟上加密的密碼庫快取
```

`nibwardend` 是每個使用者各一個的 daemon，由 systemd user unit 按需啟動。只有它持有密碼庫的金鑰，而且只放在記憶體裡；磁碟上沒有未加密的秘密。CLI、視窗、SSH agent socket 與瀏覽器 host 都透過只有你能連的 socket 與它溝通。要求主密碼或確認的視窗由 daemon 自己啟動，其他程式無法代為回答。

詳細設計見 [docs/architecture](docs/architecture)。

## 安裝

每個 [release](https://github.com/hans00/nibwarden/releases) 都附有 x86_64 與 aarch64 的套件：

| 發行版 | 安裝 |
|---|---|
| Debian 12+、Ubuntu 22.04+ | `sudo apt install ./nibwarden_<版本>_amd64.deb` |
| Fedora | `sudo dnf install ./nibwarden-<版本>-1.x86_64.rpm` |
| Arch Linux | release 附的 `PKGBUILD`（給 AUR 用）：`makepkg -si` |
| Nix | `nix run github:hans00/nibwarden -- status`；NixOS 上把 flake 的套件加到 `environment.systemPackages` 與 `systemd.packages` |
| 其他 | `sudo tar -C /usr/local --strip-components=1 -xzf nibwarden-<版本>-x86_64-linux.tar.gz` |

下載後可以用 release 附的 `SHA256SUMS` 核對。

### 從原始碼

需要 Rust 1.92 以上、`pkg-config`，以及 fontconfig 與 freetype 的開發檔（Debian、Ubuntu 為 `libfontconfig-dev libfreetype-dev`）。

```sh
cargo xtask dist        # 把套件建置到 target/dist
sudo apt install ./target/dist/nibwarden_*.deb          # 或 .rpm，或：
sudo tar -C /usr/local --strip-components=1 -xzf target/dist/nibwarden-*-linux.tar.gz
```

`dist` 產生 .deb、.rpm、執行檔與原始碼 tarball、PKGBUILD 以及 `SHA256SUMS`，不需要任何發行版的打包工具。其他打包配方可以用 `cargo xtask install --destdir 暫存目錄 --prefix /usr`，把程式、systemd user unit、桌面項目、圖示與 man page 放進暫存目錄。

## 開始使用

```sh
nibwarden login --email you@example.com    # bitwarden.com；--server bitwarden.eu 或自架網址
nibwarden list
nibwarden get GitHub -f totp
```

也可以從應用程式選單開啟 **nibwarden**，在視窗裡登入。

- **SSH 與 git 簽章**：設定 → SSH 與 Git：「使用 SSH agent」讓 ssh 使用 nibwarden 的 agent（寫入 `~/.ssh/config`），「用 SSH 金鑰簽署 git commit」設定 git。終端機也可以：`nibwarden ssh agent-setup`、`nibwarden ssh git-setup --global`。只看 `SSH_AUTH_SOCK` 的程式（例如 `ssh-add`）可以把 `/usr/share/doc/nibwarden/examples/60-nibwarden-ssh-agent.conf` 放進 `~/.config/environment.d/`。
- **快速存取快捷鍵**：設定 → 快速存取 → 設定（GNOME），或自行把 `nibwarden-gui quick` 綁到按鍵。
- **瀏覽器擴充套件**：設定 → 瀏覽器，或 `nibwarden browser enable`；接著在擴充套件的設定中開啟生物辨識解鎖（英文介面為 "Unlock with biometrics"）。

設定存在 `~/.config/nibwarden/config.toml`，也可以在設定視窗修改。所有指令與選項見 `man nibwarden`。

## AI agent

[`nibwarden` skill](plugins/nibwarden/skills/nibwarden/SKILL.md) 教 coding agent（Claude
Code、Codex、OpenClaw 等會讀 `SKILL.md` 的工具）怎麼用 CLI：先找項目、用 `nibwarden run`
與 `nw://` 參照讓秘密不出現在對話紀錄裡、確認視窗與結束碼的意思，以及哪些事要留給你自己做（主密碼、登入、匯出）。

```sh
npx skills add hans00/nibwarden                 # `skills` 支援的任何 agent
claude plugin marketplace add hans00/nibwarden  # Claude Code
claude plugin install nibwarden@nibwarden
codex plugin marketplace add hans00/nibwarden   # Codex
codex plugin add nibwarden@nibwarden
```

OpenClaw 可以把 `plugins/nibwarden/skills/nibwarden` 複製到它的 skills 目錄，或用 `npx skills add`。

## 沒有桌面的 agent 與服務

執行時沒有人能按確認的程式，可以拿到自己的有限權限，由 harness 設定一個環境變數即可。兩種方式都支援 `nw://` 參照、`nibwarden run`、一次性驗證碼與 SSH 金鑰（`nibwarden ssh serve`）。

| | 授權（grant） | Access token |
|---|---|---|
| 能讀 | 密碼庫中指定資料夾的項目 | Bitwarden Secrets Manager machine account 的秘密 |
| 需要 | 已登入且解鎖的 `nibwardend` | 不需要常駐程式；bitwarden.com、bitwarden.eu 或有 Secrets Manager 的自架伺服器（Vaultwarden 不支援） |
| 設定 | `NIBWARDEN_GRANT` | `NIBWARDEN_ACCESS_TOKEN` |

```sh
export NIBWARDEN_GRANT=$(nibwarden grant create deploy-bot --folder Agents --expires-days 90)
nibwarden list                          # 只看得到「Agents」資料夾
nibwarden ssh serve --listen ~/.deploy-bot/agent.sock &   # 資料夾中的 SSH 金鑰，簽章不詢問
nibwarden grant revoke deploy-bot       # 在你自己的終端機執行，立即失效
```

同一個使用者的多個 agent 可以各用不同資料夾；要用不同帳號則使用 *profile*，每個 profile 有自己的 daemon、登入與設定。授權碼裡帶有 profile 名稱，所以 agent 不需要其他設定：

```sh
nibwarden --profile work login --email you@work.example    # 啟動 nibwardend@work.service
nibwarden --profile work grant create ci-bot --folder CI   # nwg.work.…
```

授權能保護與不能保護的範圍：

- 預設情況下，無法顯示視窗時，以你的身分執行的程式可以讀取秘密，所以 agent 拿掉變數反而能讀*更多*。請在該 profile 的 `config.toml` 的 `[approval]` 設定 `without_window = "deny"`。
- 以同一個使用者執行的 agent 可以讀到彼此的環境變數，也能以其他方式冒用你的身分。在意這點時，讓 agent 以另一個使用者執行，並用 `--grant-socket` 啟動 daemon：這個 socket 接受任何使用者的程式，但必須持有授權。
- 重新啟動後需要解鎖密碼庫；`idle_minutes = 0` 可以避免閒置時上鎖。

## 安全性

- 密碼庫的金鑰只存在 daemon 的記憶體中，並在系統允許的範圍內防止被 core dump 或被其他程式追蹤。
- 主密碼只在終端機或 daemon 啟動的視窗中輸入，不會被儲存。
- 使用前確認以作業系統回報的資訊辨識程式。以你的身分執行、能追蹤或注入其他程式的惡意程式仍可能繞過，這點與任何桌面密碼管理器相同。建議使用 Wayland 工作階段：在 X11 上任何程式都能讀取鍵盤輸入。

安全問題請依 [SECURITY.md](SECURITY.md) 私下回報。

## 開發

每個元件是一個 crate（`crates/`）：`nibwarden-core` 包裝 Bitwarden SDK，是唯一使用 SDK 的 crate；另有 `nibwarden-daemon`、`nibwarden-cli`、`nibwarden-gui`（Slint）、`nibwarden-ipc`、`nibwarden-platform`（所有與作業系統相關的部分）、`nibwarden-ssh-agent`、`nibwarden-config`。

```sh
cargo xtask check                      # 格式、clippy 與單元測試
cargo xtask check --target x86_64-pc-windows-gnu   # 另外檢查能否為其他平台編譯
scripts/e2e.sh                         # 端對端測試，使用 docker 中的 Vaultwarden
scripts/e2e-headless.sh                # 同上，測試授權、profile 與 access token
cargo run -p nibwarden-gui --example snapshot -- /tmp/shots   # 把每個視窗畫成 PNG
```

CI 執行同樣的檢查、在 macOS 與 Windows 上編譯整個 workspace，並跑端對端測試。推送 `v<版本>` 標籤會建置套件並建立 release 草稿。另見 [CONTRIBUTING.md](CONTRIBUTING.md)。

## 授權

[GPL-3.0-only](LICENSE)。

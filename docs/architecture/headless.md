# 無人值守的存取：profile、授權與 access token

桌面版的安全模型以「使用者在視窗中確認」為前提（[phase2.md](phase2.md) §4）。agent 與服務執行時沒有人可以確認，這份文件記錄替代的做法與理由。

## 1. 需求

- agent 不該拿到主密碼，也不該讀到整個密碼庫。
- 同一個 Linux 使用者可能有多個 agent，登入的 Bitwarden 帳號也可能不同。
- harness 會在 agent 執行的每個指令強制設定環境變數，權限要能只靠它決定。

## 2. 決定

### 2.1 授權（grant）

- 環境變數放的是無法偽造的授權碼 `nwg.<profile>.<id>.<secret>`，不是資料夾名稱：名稱可以由 agent 自己改掉。資料夾由 daemon 記錄。
- 建立時需要主密碼，否則以使用者身分執行的 agent 可以自己建立。
- daemon 只存 secret 的 SHA-256（`grants.json`，僅擁有者可讀）。secret 有 244 個隨機位元，不需要慢速雜湊。
- 範圍以資料夾 id 記錄，改名不影響；不含巢狀資料夾。把項目移進資料夾就等於授權。
- 帶授權的連線走獨立的允許清單（`dispatch_granted`）：沒有列出的請求一律拒絕，之後新增的請求預設也是拒絕。範圍外的項目回報為不存在，不透露其名稱。
- 每個請求都重新檢查授權，撤銷立即生效。每次讀取都記錄授權名稱、項目 id 與欄位。
- 需要再次輸入主密碼的項目（reprompt）一律拒絕。
- 舊版 daemon 會忽略 `hello` 中不認識的欄位，等於沒有限制；因此回應必須帶回授權，client 收不到就中止。
- 變數為空、格式錯誤、檔案不存在都是錯誤，不退回使用者自己的權限。`run` 會把授權留給子程序，理由相同；access token 則換成空值：指令拿不到 token，其中的 nibwarden 也會報錯，而不是改用使用者自己的權限。

### 2.2 Profile

每個 profile 是獨立的 daemon、帳號、設定與 socket（各目錄下的 `profiles/<name>`，`nibwardend@<name>.service`）。沒有選擇讓一個 daemon 管理多個帳號：鎖定、同步、確認視窗與 SSH agent 都以單一帳號為前提，分開也讓一個帳號的問題不影響另一個。授權碼帶有 profile，所以 agent 只需要一個變數。瀏覽器整合只屬於預設 profile。

### 2.3 Access token

Secrets Manager 的 machine account 不能讀密碼庫，所以沒有取代授權，兩者並存。CLI 直接連伺服器，不經過 daemon。秘密的值是 SSH 私鑰或 `otpauth://` 時，另外提供金鑰與驗證碼欄位。SDK 的 `bitwarden-sm` crate 採用不允許這種散布方式的授權條款，因此只用 GPL 的 `bitwarden-core`、`bitwarden-auth` 與 API client。

### 2.4 `ssh serve`

SSH agent 協定無法攜帶授權，daemon 的 agent 每次簽章也都要詢問，所以另外在 agent 旁邊執行一個前景的 SSH agent。使用授權時每次簽章都重新向 daemon 讀取，鎖定與撤銷立即生效；使用 access token 時金鑰在記憶體中保留最多 5 分鐘。

## 3. 限制

- 同一個 uid 的程式可以讀到彼此的環境變數（`/proc/<pid>/environ`），也可以連到控制 socket。`without_window` 的預設值是 `allow`，拿掉變數反而得到較多權限；`grant create` 會提示改成 `deny`。
- 真正的邊界是另一個 uid：`--grant-socket` 接受任何使用者，但只服務持有授權的連線，也不會為它們顯示視窗。
- daemon 重新啟動後必須由使用者解鎖。
- 撤銷 access token 後，伺服器已發出的工作階段可能在到期前（約一小時）仍然有效。

## 4. 測試

`scripts/e2e-headless.sh`：兩個帳號與四個授權對 Vaultwarden；另一個 uid 以容器測試。access token 對 `scripts/e2e/mock-secrets-manager` 測試，加密由 Python 與 openssl 另外實作。mock 對錯誤憑證的回應與 bitwarden.com 相同，但尚未以真正的 machine account 測試成功的路徑。

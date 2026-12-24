#!/usr/bin/env bash
# End-to-end test of what programs running unattended use: profiles, grants and `ssh serve`
# against a throwaway Vaultwarden in docker, and access tokens against a mock Secrets
# Manager (scripts/e2e/mock-secrets-manager). Exits non-zero on the first failed check.
# Independent of scripts/e2e.sh; both can run at the same time. Uses the same tools, and
# openssl.
set -euo pipefail

cd "$(dirname "$0")/.."
VW_IMAGE=${NIBWARDEN_E2E_IMAGE:-vaultwarden/server:1.37.4}
cargo build -q --bins
BIN=$PWD/target/debug
N=$BIN/nibwarden

TMP=$(mktemp -d /tmp/nw-e2eh.XXXXXX)
CONTAINER=
PIDS=()
cleanup() {
    # A failure in here must not end the cleanup.
    set +e
    for pid in "${PIDS[@]}"; do kill "$pid" 2>/dev/null && wait "$pid" 2>/dev/null; done
    [[ -n $CONTAINER ]] && docker rm -f "$CONTAINER" >/dev/null
    rm -rf "$TMP"
}
trap cleanup EXIT

PASSED=0
fail() { echo "FAIL: $*" >&2; tail -n 8 "$TMP"/*.log >&2 2>/dev/null; exit 1; }
ok() { PASSED=$((PASSED + 1)); echo "ok   $*"; }
expect_eq() { [[ $2 == "$3" ]] && ok "$1" || fail "$1: expected [$3], got [$2]"; }
# expect_fail <name> <exit code> <stderr substring> -- cmd...
expect_fail() {
    local name=$1 code=$2 needle=$3; shift 4
    local out rc=0
    out=$("$@" 2>&1 >/dev/null) || rc=$?
    [[ $rc == "$code" ]] || fail "$name: expected exit $code, got $rc ($out)"
    [[ $out == *"$needle"* ]] || fail "$name: expected stderr to mention [$needle], got [$out]"
    ok "$name"
}
random() { head -c 18 /dev/urandom | base64 | tr -d '/+='; }
wait_for() { for _ in $(seq 100); do [[ -e $1 ]] && return; sleep 0.1; done; fail "no $1"; }
totp_at() {
    python3 -I - "$1" "$2" <<'PY'
import base64, hmac, struct, sys, time
key = base64.b32decode(sys.argv[1])
h = hmac.new(key, struct.pack(">Q", int(time.time()) // 30 + int(sys.argv[2])), "sha1").digest()
o = h[-1] & 15
print("%06d" % ((struct.unpack(">I", h[o:o + 4])[0] & 0x7FFFFFFF) % 10**6))
PY
}
is_totp() { [[ $2 == "$(totp_at "$3" 0)" || $2 == "$(totp_at "$3" -1)" ]] && ok "$1" || fail "$1: got $2"; }

# Everything lives in the test directory, and nothing of the user's session is reachable. A
# fake systemctl records which unit would have been started.
for var in $(compgen -e | grep '^NIBWARDEN_'); do unset "$var"; done
unset DBUS_SESSION_BUS_ADDRESS WAYLAND_DISPLAY DISPLAY SSH_AUTH_SOCK
export XDG_RUNTIME_DIR=$TMP/r XDG_DATA_HOME=$TMP/data XDG_CONFIG_HOME=$TMP/config
mkdir -m 700 "$TMP/r"
mkdir "$TMP/bin" "$TMP/keys"
printf '#!/bin/sh\necho "$*" >>"%s/systemctl"\nexit 1\n' "$TMP" >"$TMP/bin/systemctl"
chmod +x "$TMP/bin/systemctl"
export PATH=$TMP/bin:$PATH
nw() { setsid -w "$N" "$@" </dev/null; }

CONTAINER=$(docker run -d -e SIGNUPS_ALLOWED=true -e SIGNUPS_VERIFY=false \
    -e I_REALLY_WANT_VOLATILE_STORAGE=true \
    -e DOMAIN=http://127.0.0.1 -e ROCKET_PORT=80 -p 127.0.0.1::80 "$VW_IMAGE")
SERVER=http://$(docker port "$CONTAINER" 80/tcp | head -1)
for _ in $(seq 50); do curl -fs "$SERVER/alive" >/dev/null && break; sleep 0.2; done
curl -fs "$SERVER/alive" >/dev/null || fail "Vaultwarden did not come up"

# --- two accounts of one user, each in a profile of its own ---
MASTER=$(random)
export NIBWARDEN_PASSWORD=$MASTER
TOTP_SECRET=JBSWY3DPEHPK3PXP
declare -A V # the secrets
for k in agents nested private bank home; do V[$k]=$k-$(random); done
for k in agents private machine; do ssh-keygen -q -t ed25519 -N '' -C '' -f "$TMP/keys/$k"; done
# Both at once: deriving the keys takes seconds in a debug build.
make_account() {
    local who=$1 P AGENTS NESTED PRIVATE
    P="$BIN/nibwarden-probe --data-dir $TMP/probe-$who"
    $P register --server "$SERVER" --email "$who@example.test" >/dev/null
    $P login --server "$SERVER" --email "$who@example.test" >/dev/null
    AGENTS=$($P add-folder --name Agents)
    if [[ $who == home ]]; then
        $P add-login --name Token --username h --secret "${V[home]}" --folder-id "$AGENTS" >/dev/null
        return
    fi
    NESTED=$($P add-folder --name Agents/Deploy)
    PRIVATE=$($P add-folder --name Private)
    $P add-login --name Token --username a --secret "${V[agents]}" --totp "$TOTP_SECRET" --folder-id "$AGENTS" >/dev/null
    $P add-login --name Token --username n --secret "${V[nested]}" --folder-id "$NESTED" >/dev/null
    $P add-login --name Token --username p --secret "${V[private]}" --folder-id "$PRIVATE" >/dev/null
    $P add-login --name Loose --username l --secret "${V[private]}" >/dev/null
    $P add-login --name Bank --username b --secret "${V[bank]}" --reprompt --folder-id "$AGENTS" >/dev/null
    $P add-ssh-key --name "agents key" --private-key-file "$TMP/keys/agents" --folder-id "$AGENTS" >/dev/null
    $P add-ssh-key --name "private key" --private-key-file "$TMP/keys/private" --folder-id "$PRIVATE" >/dev/null
}
make_account work & MAKING=$!
make_account home
wait "$MAKING" || fail "could not make the test accounts"
unset NIBWARDEN_PASSWORD

mkdir -p "$TMP/config/nibwarden/profiles/work" "$TMP/shared"
printf '[approval]\nwithout_window = "deny"\n' >"$TMP/config/nibwarden/profiles/work/config.toml"
start_work() {
    RUST_LOG=trace "$BIN/nibwardend" --profile work --grant-socket "$TMP/shared/g.sock" \
        --sync-interval 0 >>"$TMP/work.log" 2>&1 &
    WORK=$!
    PIDS+=("$WORK")
    wait_for "$TMP/r/nibwarden/profiles/work/daemon.sock"
}
expect_fail "a profile's daemon is started through its own unit" 1 "" -- nw --profile work status
expect_eq "... nibwardend@work" "$(sort -u "$TMP/systemctl")" "--user start nibwardend@work.service"
start_work
NIBWARDEN_PROFILE=home RUST_LOG=trace "$BIN/nibwardend" --sync-interval 0 >>"$TMP/home.log" 2>&1 &
PIDS+=($!)
wait_for "$TMP/r/nibwarden/profiles/home/daemon.sock"
for who in work home; do
    printf '%s\n' "$MASTER" | setsid -w "$N" --profile $who login --server "$SERVER" --email $who@example.test --password-stdin 2>/dev/null
done
expect_eq "two accounts at once" \
    "$(nw --profile work status --json | jq -r .email) $(NIBWARDEN_PROFILE=home nw status --json | jq -r .email)" \
    "work@example.test home@example.test"
expect_fail "a bad profile name is refused" 1 "bad profile name" -- nw --profile ../work status
expect_fail "an empty profile is not the default one" 1 "bad profile name" -- env NIBWARDEN_PROFILE= "$N" status

# --- grants ---
expect_fail "no window, no grant: refused (without_window = deny)" 1 "" -- nw --profile work get Loose
grant() { printf '%s\n' "$MASTER" | setsid -w "$N" --profile "$1" grant create "${@:2}" --password-stdin 2>"$TMP/note"; }
expect_fail "a grant takes the master password" 1 "wrong master password" -- \
    sh -c "echo nope | '$N' --profile work grant create x --folder Agents --password-stdin"
expect_fail "... and a folder that exists" 1 "no folder named" -- \
    sh -c "echo '$MASTER' | '$N' --profile work grant create x --folder Agent --password-stdin"
BOT=$(grant work bot --folder Agents)
! grep -q '^Note:' "$TMP/note" && ok "no warning where agents depend on the grant" || fail "$(cat "$TMP/note")"
DEPLOY=$(grant work deploy --folder Agents/Deploy)
HOMEBOT=$(grant home bot --folder Agents)
grep -q '^Note:.*without_window' "$TMP/note" && ok "a warning where they do not" || fail "$(cat "$TMP/note")"
expect_eq "grant list" "$(nw --profile work grant list --json | jq -c 'map([.name, .folders])')" \
    '[["bot",["Agents"]],["deploy",["Agents/Deploy"]]]'

# The variable alone decides account and scope.
as() { NIBWARDEN_GRANT=$1 setsid -w "$N" "${@:2}" </dev/null; }
expect_eq "agent 1 reads its folder" "$(as "$BOT" get Token)" "${V[agents]}"
expect_eq "agent 2 of the same account reads another" "$(as "$DEPLOY" get Token)" "${V[nested]}"
expect_eq "agent 3 reads another account" "$(as "$HOMEBOT" get Token)" "${V[home]}"
expect_eq "list shows the folder only" "$(as "$BOT" list --json | jq -c 'map(.name) | sort')" '["Bank","Token","agents key"]'
is_totp "totp" "$(as "$BOT" totp Token)" "$TOTP_SECRET"
expect_eq "run" "$(X=nw://Agents/Token/password as "$BOT" run -- sh -c 'printf %s "$X"')" "${V[agents]}"
expect_eq "... leaves the command with the same grant" \
    "$(as "$BOT" run -- "$N" list --json | jq length)" 3
ID=$(nw --profile work list --folder Private --json | jq -r '.[] | select(.name == "Token") | .id')
expect_fail "outside the scope, by id" 1 "no item" -- as "$BOT" get "$ID"
expect_fail "... by folder" 1 "no folder named" -- as "$BOT" read nw://Private/Token/password
expect_fail "... in a nested folder" 1 "no folder named" -- as "$BOT" get Token --folder Agents/Deploy
expect_fail "... in no folder" 1 "no item" -- as "$BOT" get Loose
expect_fail "an item that asks for the master password" 1 "master password" -- as "$BOT" get Bank
for cmd in lock logout sync "grant list" "grant revoke bot" "send list"; do
    # shellcheck disable=SC2086
    expect_fail "not with a grant: $cmd" 1 "only reads items" -- as "$BOT" $cmd
done
expect_eq "status does not name the account" "$(as "$BOT" status --json | jq -c '[.state, .email, .server]')" '["unlocked",null,null]'

echo "$BOT" >"$TMP/bot.grant"
expect_eq "a grant in a file" "$(nw --grant-file "$TMP/bot.grant" get Token)" "${V[agents]}"
# Without the variable, a command started by `run` would have the user's own access.
expect_eq "... stays with the command run starts" \
    "$(nw --grant-file "$TMP/bot.grant" run -- "$N" status --json | jq -c '[.state, .email]')" '["unlocked",null]'
echo "$DEPLOY" >"$TMP/deploy.grant"
expect_eq "... instead of one in the environment" \
    "$(NIBWARDEN_GRANT=$BOT NIBWARDEN_GRANT_FILE=$TMP/bot.grant nw --grant-file "$TMP/deploy.grant" run -- "$N" get Token)" \
    "${V[nested]}"
expect_fail "a made-up secret" 1 "unknown, expired or revoked" -- as "${BOT%.*}.$(random)" get Token
expect_fail "a grant sent to another profile" 1 "unknown, expired or revoked" -- as "nwg.home.${BOT#nwg.work.}" get Token
expect_fail "not a grant" 1 "not a nibwarden grant" -- as Agents get Token
expect_fail "an empty variable is not the user's own access" 1 "empty" -- as "" --profile home get Token
expect_fail "an empty file variable neither" 2 "" -- env NIBWARDEN_GRANT_FILE= "$N" --profile home get Token
expect_fail "a missing file" 1 "cannot read" -- nw --grant-file "$TMP/nope" --profile home get Token
SHORT=$(grant work short --folder Agents --expires-days 0)
expect_fail "an expired grant" 1 "unknown, expired or revoked" -- as "$SHORT" get Token

# --- the grant socket, for a user of its own: the only one that uid can open ---
expect_eq "grant socket" "$(as "$BOT" --socket "$TMP/shared/g.sock" get Token)" "${V[agents]}"
expect_fail "... takes nobody without a grant" 1 "only for programs with a grant" -- nw --socket "$TMP/shared/g.sock" get Token
# The host's /usr, so that the program finds the libraries it was linked with.
other_uid() {
    docker run --rm --user 12345 --network none -e NIBWARDEN_GRANT="$BOT" --entrypoint "$N" \
        -v /usr:/usr:ro -v "$BIN:$BIN:ro" -v "$TMP/shared:$TMP/shared" -v "$TMP/r:$TMP/r" "$VW_IMAGE" "$@"
}
expect_eq "... serves another uid" "$(other_uid --socket "$TMP/shared/g.sock" get Token)" "${V[agents]}"
expect_fail "... which cannot open the owner's socket" 1 "ermission denied" -- \
    other_uid --socket "$TMP/r/nibwarden/profiles/work/daemon.sock" get Token

# --- ssh serve ---
sign() { # <agent socket> <key>
    rm -f "$TMP/payload.sig"
    echo payload >"$TMP/payload"
    mkdir -p "$TMP/pub"
    cp "$TMP/keys/$2.pub" "$TMP/pub/$2.pub"
    SSH_AUTH_SOCK=$1 ssh-keygen -q -Y sign -n git -f "$TMP/pub/$2.pub" "$TMP/payload" </dev/null 2>/dev/null || return 1
    echo "e2e@example.test $(cut -d' ' -f1,2 "$TMP/pub/$2.pub")" >"$TMP/signers"
    ssh-keygen -q -Y verify -f "$TMP/signers" -I e2e@example.test -n git -s "$TMP/payload.sig" <"$TMP/payload" >/dev/null
}
mkdir -m 700 "$TMP/a"
expect_fail "ssh serve needs a grant or token" 1 "needs a grant" -- nw --profile work ssh serve --listen "$TMP/a/x.sock"
NIBWARDEN_GRANT=$BOT "$N" ssh serve --listen "$TMP/a/grant.sock" 2>"$TMP/serve-grant.log" &
PIDS+=($!)
wait_for "$TMP/a/grant.sock"
expect_eq "ssh serve offers the folder's key only" \
    "$(SSH_AUTH_SOCK=$TMP/a/grant.sock ssh-add -L | cut -d' ' -f1,2)" "$(cut -d' ' -f1,2 "$TMP/keys/agents.pub")"
sign "$TMP/a/grant.sock" agents && ok "... and signs with it" || fail "ssh serve: sign"
! sign "$TMP/a/grant.sock" private && ok "... not with another" || fail "signed with a key outside the grant"

# --- locking, restarting, revoking ---
nw --profile work lock 2>/dev/null
expect_fail "locked: exit 3, and no question on the terminal" 3 "unlock" -- as "$BOT" get Token
! sign "$TMP/a/grant.sock" agents && ok "locked: no signatures" || fail "signed while locked"
kill "$WORK"; wait "$WORK" 2>/dev/null || true
start_work
printf '%s\n' "$MASTER" | setsid -w "$N" --profile work unlock --password-stdin 2>/dev/null
expect_eq "grants outlive the daemon" "$(as "$BOT" get Token)" "${V[agents]}"
sign "$TMP/a/grant.sock" agents && ok "... and ssh serve goes on" || fail "ssh serve after a restart"
nw --profile work grant revoke bot 2>/dev/null
expect_fail "a revoked grant" 1 "unknown, expired or revoked" -- as "$BOT" get Token
! sign "$TMP/a/grant.sock" agents && ok "revoked: no signatures" || fail "signed after revoking"
expect_eq "... while the others go on" "$(as "$DEPLOY" get Token)" "${V[nested]}"

grep -q "read with a grant.*grant=\"\?deploy" <(sed 's/\x1b\[[0-9;]*m//g' "$TMP/work.log") \
    && ok "reads are logged with the grant's name" || fail "no record of the reads"
for secret in "$MASTER" "${V[@]}" "${BOT##*.}" "${DEPLOY##*.}" "${HOMEBOT##*.}" "$(sed -n 3p "$TMP/keys/agents")"; do
    ! grep -rqF -- "$secret" "$TMP/data" "$TMP"/*.log || fail "secret in a log or data directory"
done
ok "no secrets or grant tokens in logs or on disk"

# --- Secrets Manager: an access token, no daemon ---
DB=postgres://$(random)
jq -n --arg db "$DB" --rawfile key "$TMP/keys/machine" --arg t "otpauth://totp/x?secret=$TOTP_SECRET" '[
    {name: "DB", value: $db, note: "a note", project: "Prod"},
    {name: "DB", value: "staging-db", project: "Staging"},
    {name: "OTP", value: $t, project: "Prod"},
    {name: "Deploy key", value: $key, project: "Prod"}]' >"$TMP/secrets.json"
scripts/e2e/mock-secrets-manager "$TMP/secrets.json" "$TMP/sm" "$TMP/sm-requests" 2>"$TMP/sm.log" &
PIDS+=($!)
wait_for "$TMP/sm"
read -r PORT TOKEN <"$TMP/sm"
export NIBWARDEN_ACCESS_TOKEN_SERVER=http://127.0.0.1:$PORT XDG_RUNTIME_DIR=$TMP/r2
mkdir -m 700 "$TMP/r2"
rm -f "$TMP/systemctl"
sm() { NIBWARDEN_ACCESS_TOKEN=$TOKEN setsid -w "$N" "$@" </dev/null; }
expect_eq "token: status" "$(sm status --json | jq -c '[.state, .access_token]')" '["unlocked",true]'
expect_eq "token: list" "$(sm list --json | jq -c 'map([.name, .folder]) | sort')" \
    '[["DB","Prod"],["DB","Staging"],["Deploy key","Prod"],["OTP","Prod"]]'
expect_eq "token: list a project" "$(sm list --folder staging --json | jq length)" 1
expect_eq "token: read by project" "$(sm read nw://Prod/DB/value)" "$DB"
expect_eq "token: password means the value" "$(sm get DB --folder Staging)" staging-db
expect_eq "token: note" "$(sm get DB --folder Prod -f note)" "a note"
expect_fail "token: an ambiguous name" 1 "2 " -- sm get DB
expect_fail "token: an unknown name" 1 "no " -- sm get Nope
is_totp "token: totp" "$(sm totp OTP)" "$TOTP_SECRET"
: >"$TMP/sm-requests"
expect_eq "token: run, which keeps the token from the command" \
    "$(A=nw://Prod/DB/value B=nw://Staging/DB/value sm run -- sh -c 'printf %s "$A $B ${NIBWARDEN_ACCESS_TOKEN:-none}"')" \
    "$DB staging-db none"
expect_eq "... with one listing and one read, and no new login" "$(cut -d/ -f2-3,5- "$TMP/sm-requests" | tr '\n' ' ')" \
    "api/organizations/secrets api/secrets "
echo "$TOKEN" >"$TMP/token"
# With an unlocked daemon in reach, which would answer.
expect_eq "... (the user's own access works here)" "$(XDG_RUNTIME_DIR=$TMP/r nw --profile home get Token)" "${V[home]}"
for how in "env NIBWARDEN_ACCESS_TOKEN=$TOKEN $N" "$N --access-token-file $TMP/token"; do
    # shellcheck disable=SC2086
    expect_fail "token: a nibwarden started by run does not get the user's own access" 1 "does not pass" -- \
        env XDG_RUNTIME_DIR="$TMP/r" $how run -- "$N" --profile home get Token
done
expect_eq "token: from a file" "$(nw --access-token-file "$TMP/token" get DB --folder Staging)" staging-db
expect_fail "token: vault commands are refused" 1 "does not work with an access token" -- sm lock
expect_fail "token and grant together" 1 "use one" -- env NIBWARDEN_GRANT="$DEPLOY" NIBWARDEN_ACCESS_TOKEN="$TOKEN" "$N" list
expect_fail "token: empty" 1 "empty" -- env NIBWARDEN_ACCESS_TOKEN= "$N" list
expect_fail "token: malformed" 1 "" -- env NIBWARDEN_ACCESS_TOKEN=nonsense "$N" list
NIBWARDEN_ACCESS_TOKEN=$TOKEN "$N" ssh serve --listen "$TMP/a/sm.sock" 2>"$TMP/serve-sm.log" &
PIDS+=($!)
wait_for "$TMP/a/sm.sock"
sign "$TMP/a/sm.sock" machine && ok "token: ssh serve signs" || fail "ssh serve with a token"
[[ ! -e $TMP/systemctl ]] && ok "token: no daemon was started" || fail "asked systemd for a daemon"
touch "$TMP/sm-requests.revoked"
expect_fail "token: revoked, exit 4" 4 "" -- sm list
rm -rf "$TMP/data/nibwarden/machine"
expect_fail "token: refused at login, exit 4" 4 "" -- sm list
rm "$TMP/sm-requests.revoked"
sm list >/dev/null || fail "list after the outage"
for secret in "$DB" staging-db "$TOKEN" "$(cut -d. -f3 <<<"${TOKEN%%:*}")" "$(sed -n 3p "$TMP/keys/machine")"; do
    ! grep -rqF -- "$secret" "$TMP/data" || fail "plaintext secret in the session cache"
done
[[ $(find "$TMP/data/nibwarden/machine" -type f -perm /077 | wc -l) == 0 ]] && ok "token: the cached session is private and encrypted" \
    || fail "the session cache is readable by others: $(ls -lR "$TMP/data/nibwarden/machine")"
echo "all $PASSED checks passed"

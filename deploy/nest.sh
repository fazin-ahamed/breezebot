#!/usr/bin/env bash
# Run from the repository root on Linux x86_64. Deploy only Breezy's files.
set -euo pipefail
: "${NEST_SSH:?Set NEST_SSH to your Nest login}"
: "${NEST_KEY:?Set NEST_KEY to the SSH identity file}"
ssh_opts=(-o BatchMode=yes -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes -i "$NEST_KEY")
cargo build --release --locked
umask 077
bundle=$(mktemp -d)
trap 'rm -rf "$bundle"' EXIT
install -m755 target/release/breezy "$(command -v instabox)" "$bundle/"
install -m644 deploy/breezy.service "$bundle/"
grep -E '^(SLACK_BOT_TOKEN|SLACK_SIGNING_SECRET|SLACK_TEAM_ID|SLACK_OWNER_ID|SLACK_OWNER_SEARCH_TOKEN|CHANNEL_ID|AI_CHANNEL_ID|OPENAI_API_KEY|OPENAI_MODEL|GITHUB_TOKEN|GITHUB_REPOS|INSTABOX_API_KEY|INSTABOX_MACHINE_ID|BREEZY_PUBLIC_PROFILE|BREEZY_TEST_COMMAND|AGENTMAIL_API_KEY|AGENTMAIL_INBOX|GITHUB_APP_SLUG|GITHUB_APP_CLIENT_ID|GITHUB_APP_CLIENT_SECRET|CREDENTIALS_KEY)=' .env > "$bundle/breezy.env"
tar -C "$bundle" -cf - breezy instabox breezy.service breezy.env | ssh "${ssh_opts[@]}" "$NEST_SSH" '
    set -eu
    umask 077
    work=$(mktemp -d)
    trap '\''rm -rf "$work"'\'' EXIT
    tar -xf - -C "$work"
    "$work/breezy" --check-runtime
    if ! getent passwd breezy >/dev/null; then
        useradd --system --user-group --home-dir /var/lib/breezy --shell /usr/sbin/nologin breezy
    fi
    install -d -m755 /opt/breezy
    for bin in breezy instabox; do
        install -m755 "$work/$bin" "/opt/breezy/$bin.next"
        mv "/opt/breezy/$bin.next" "/opt/breezy/$bin"
    done
    # Keep host-only integration secrets and the encryption key across binary upgrades.
    if [ -f /etc/breezy.env ]; then
        for k in SLACK_OWNER_SEARCH_TOKEN CREDENTIALS_KEY GITHUB_APP_SLUG GITHUB_APP_CLIENT_ID GITHUB_APP_CLIENT_SECRET AGENTMAIL_API_KEY AGENTMAIL_INBOX; do
            if grep -q "^${k}=." /etc/breezy.env && ! grep -q "^${k}=." "$work/breezy.env"; then
                sed -i "/^${k}=/d" "$work/breezy.env"
                grep "^${k}=" /etc/breezy.env >> "$work/breezy.env"
            fi
        done
    fi
    install -m600 "$work/breezy.env" /etc/breezy.env
    install -m644 "$work/breezy.service" /etc/systemd/system/breezy.service
    systemctl daemon-reload
    systemctl enable breezy.service
    systemctl restart breezy.service
    curl -fsS --retry-connrefused --retry 6 --retry-delay 2 --max-time 5 http://127.0.0.1:8083/healthz
    echo
    systemctl show breezy -p ActiveState -p MemoryCurrent -p NRestarts
'

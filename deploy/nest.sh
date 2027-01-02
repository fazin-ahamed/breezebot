#!/usr/bin/env bash
# Run from the repository root on Linux x86_64. Puts this build live on Nest,
# replacing the Rust bot or an earlier build. Touches only Breezy's files.
#   NEST_SSH=user@host NEST_KEY=~/.ssh/key deploy/nest.sh          switch over
#   NEST_SSH=user@host NEST_KEY=~/.ssh/key deploy/nest.sh rollback  back to Rust
set -euo pipefail
: "${NEST_SSH:?Set NEST_SSH to your Nest login}"
: "${NEST_KEY:?Set NEST_KEY to the SSH identity file}"
ssh_opts=(-o BatchMode=yes -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes -i "$NEST_KEY")

if [ "${1:-}" = rollback ]; then
    ssh "${ssh_opts[@]}" "$NEST_SSH" '
        set -eu
        test -f /etc/systemd/system/breezy.service.rust
        cp /etc/systemd/system/breezy.service.rust /etc/systemd/system/breezy.service
        systemctl daemon-reload
        systemctl restart breezy.service
        systemctl show breezy -p ActiveState -p MemoryCurrent'
    exit 0
fi

bunx tsc --noEmit
BUN_JSC_useJIT=false bun --no-env-file --smol scripts/quality.ts
python3 -B -m unittest discover -s deploy -p "test_*.py"
bun test
bun run build
umask 077
bundle=$(mktemp -d)
trap 'rm -rf "$bundle"' EXIT
install -m755 "$(command -v bun)" "$bundle/"
install -m644 dist/breezy.js deploy/breezy.service "$bundle/"
cp -R assets/gorkie-skills "$bundle/"
bun scripts/runtime-deps.ts "$bundle"

tar -C "$bundle" -cf - . | ssh "${ssh_opts[@]}" "$NEST_SSH" '
    set -eu
    umask 022
    work=$(mktemp -d)
    trap '\''rm -rf "$work"'\'' EXIT
    tar --no-same-owner -xf - -C "$work"
    chmod -R a+rX "$work"
    # Prove the bundle and native parts load here before anything is touched.
    "$work/bun" --smol "$work/breezy.js" --check-runtime

    install -d -m755 /opt/breezy
    rm -rf /opt/breezy/mastra.next
    install -d -m755 /opt/breezy/mastra.next
    cp -a "$work/bun" "$work/breezy.js" "$work/gorkie-skills" "$work/node_modules" /opt/breezy/mastra.next/
    # The instabox CLI already in /opt/breezy is kept and used.

    # Start it once under the same limits as the service, still touching nothing live.
    unit=/etc/systemd/system/breezy.service
    limits=""
    for p in MemoryMax TasksMax; do limits="$limits -p $p=$(sed -n "s/^$p=//p" "$work/breezy.service")"; done
    settings=$(sed -n "s/^Environment=\([A-Za-z0-9_]*=[^ ]*\)$/-E \1/p" "$work/breezy.service")
    systemd-run --quiet --wait --pipe -p User=breezy $limits $settings /opt/breezy/mastra.next/bun --smol /opt/breezy/mastra.next/breezy.js --check-runtime
    # Keep the Rust unit once, so rollback always returns to it.
    [ -f "$unit.rust" ] || cp "$unit" "$unit.rust"
    cp "$unit" "$work/unit.before"

    old=$(sed -n "s/^BREEZY_DB=//p" /etc/breezy.env | tr -d "\"'\''")
    old=${old:-/var/lib/breezy/.breezy/state.db}
    case "$old" in /*) ;; *) old=/var/lib/breezy/$old ;; esac

    new=/var/lib/breezy/breezy.db
    had_new=0; [ -f "$new" ] && had_new=1
    swapped=0
    back() {
        echo "switch failed, restoring the previous service" >&2
        systemctl stop breezy.service || true
        # Drop what this attempt imported, so the next one reads fresh data.
        [ "$had_new" = 1 ] || rm -f "$new" "$new-wal" "$new-shm"
        cp "$work/unit.before" "$unit"
        # Put the previous version back too, or the old unit would run the new code.
        if [ "$swapped" = 1 ] && [ -d /opt/breezy/mastra.prev ]; then rm -rf /opt/breezy/mastra; mv /opt/breezy/mastra.prev /opt/breezy/mastra; fi
        systemctl daemon-reload
        systemctl restart breezy.service
        exit 1
    }
    # Rehearse the data import on a copy first. Only counts are printed.
    if [ -f "$old" ]; then
        cp "$old" "$work/rehearsal.db"
        STATE_DIRECTORY="$work/rehearsal" "$work/bun" --smol "$work/breezy.js" --import-rust "$work/rehearsal.db"
    fi

    systemctl stop breezy.service
    backup=/var/lib/breezy-backup-$(date +%Y%m%d-%H%M%S)
    cp -a /var/lib/breezy "$backup" || back
    rm -rf /opt/breezy/mastra.prev
    if [ -d /opt/breezy/mastra ]; then mv /opt/breezy/mastra /opt/breezy/mastra.prev; fi
    mv /opt/breezy/mastra.next /opt/breezy/mastra
    swapped=1
    # First switch only: carry consent, notes, bans and schedules across.
    if [ -f "$old" ] && [ "$had_new" = 0 ]; then
        runuser -u breezy -- env STATE_DIRECTORY=/var/lib/breezy /opt/breezy/mastra/bun --smol /opt/breezy/mastra/breezy.js --import-rust "$old" || back
    fi
    install -m644 "$work/breezy.service" "$unit"
    systemctl daemon-reload
    systemctl enable breezy.service
    systemctl restart breezy.service || back
    curl -fsS --retry-connrefused --retry 10 --retry-delay 2 --max-time 5 http://127.0.0.1:8083/healthz || back
    echo
    sleep 8
    systemctl is-active --quiet breezy.service || back
    echo "data backup: $backup"
    systemctl show breezy -p ActiveState -p MemoryCurrent -p NRestarts
'

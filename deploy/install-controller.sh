#!/usr/bin/env bash
# Owner bootstrap after a manual deployment. Pin only a published, matching build.
set -euo pipefail
: "${NEST_SSH:?}" "${NEST_KEY:?}"
test -z "$(git status --porcelain)"
revision=$(git rev-parse HEAD)
hash=$(sha256sum dist/breezy.js |cut -d" " -f1)
ssh -o BatchMode=yes -o StrictHostKeyChecking=yes -o IdentitiesOnly=yes -i "$NEST_KEY" "$NEST_SSH" "bash -se -- $revision $hash" <<'REMOTE'
set -eu
cd /opt/breezy
test "$(sha256sum mastra/breezy.js |cut -d' ' -f1)" = "$2"
if [ ! -d source ];then git clone -q https://github.com/fazin-ahamed/breezebot.git source;fi
git -C source fetch -q origin main
test "$(git -C source rev-parse FETCH_HEAD)" = "$1"
systemctl stop breezy-release.timer 2>/dev/null || true
test "$(systemctl is-active breezy-release.service || true)" != activating
git -C source checkout -q --detach "$1"
id breezy-build >/dev/null 2>&1 || useradd --system --no-create-home --shell /usr/sbin/nologin breezy-build
if ! cmp -s source/bun.lock build/bun.lock || ! test -d build/node_modules; then
  temp=$(mktemp -d /opt/breezy/dependencies.XXXXXX)
  cp source/{bun.lock,package.json} "$temp/"
  chown breezy-build "$temp"
  (cd "$temp" && runuser -u breezy-build -- env -i HOME="$PWD" PATH=/usr/bin:/bin:/opt/breezy/mastra bun --no-env-file install --frozen-lockfile --ignore-scripts)
  chown -R root:root "$temp"
  chmod -R go-w "$temp"
  chmod 755 "$temp"
  if [ -d build ];then mv build build."$(date +%s)";fi
  mv "$temp" build
fi
chown -R root:root mastra source
chmod -R go-w mastra source
install -d -m755 control
install -m644 source/deploy/{policy,controller}.py control/
install -m644 source/deploy/breezy-release.{timer,service} /etc/systemd/system/
(umask 077; grep '^GITHUB_TOKEN=' /etc/breezy.env >/etc/breezy-release.env)
chmod 600 /etc/breezy-release.env
python3 -B control/controller.py pin
systemctl daemon-reload
systemctl enable --now breezy-release.timer
systemctl start breezy-release.service
systemctl is-active breezy-release.timer
test "$(systemctl show breezy-release.service -p Result --value)" = success
exit 0
REMOTE

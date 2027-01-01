#!/usr/bin/env bash
# Cross-compiles ordspel for Raspberry Pi (aarch64-unknown-linux-gnu via zig)
# and deploys it with systemd to erik@raspberrypi5.lan.
set -euo pipefail
cd "$(dirname "$0")"

PI_HOST="${PI_HOST:-erik@raspberrypi5.lan}"
TARGET="${TARGET:-aarch64-unknown-linux-gnu}"
PORT="${PORT:-3000}"

command -v zig >/dev/null || { echo "zig not found: sudo dnf install zig" >&2; exit 1; }

# Build wrappers matching horizon-pi/build.sh (link against glibc 2.36 for Debian bookworm+)
wrappers=$(mktemp -d)
trap 'rm -rf "$wrappers"' EXIT
for tool in cc c++; do
  cat >"$wrappers/$tool" <<EOF
#!/usr/bin/env bash
args=()
for a in "\$@"; do
  case "\$a" in
    --target=*|-Wl,--fix-cortex-a53-843419|--fix-cortex-a53-843419) ;;
    *) args+=("\$a") ;;
  esac
done
exec zig $tool -target aarch64-linux-gnu.2.36 "\${args[@]}"
EOF
done
printf '#!/bin/sh\nexec zig ar "$@"\n' >"$wrappers/ar"
chmod +x "$wrappers"/*

export CC_aarch64_unknown_linux_gnu="$wrappers/cc"
export CXX_aarch64_unknown_linux_gnu="$wrappers/c++"
export AR_aarch64_unknown_linux_gnu="$wrappers/ar"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER="$wrappers/cc"

echo "==> Cross-compiling ordspel for $TARGET..."
cargo build --release --target "$TARGET"

bin="target/$TARGET/release/ordspel"
file "$bin"

echo "==> Uploading to $PI_HOST..."
staging=$(ssh "$PI_HOST" mktemp -d)
scp -q "$bin" deploy/ordspel.service "$PI_HOST:$staging/"

echo "==> Installing and restarting ordspel.service on $PI_HOST..."
ssh "$PI_HOST" "STAGING=$staging PORT=$PORT bash -s" <<'EOF'
set -euo pipefail

id ordspel >/dev/null 2>&1 ||
  sudo useradd --system --home-dir /var/lib/ordspel --no-create-home --shell /usr/sbin/nologin ordspel

sudo install -d -m 755 /opt/ordspel/bin
sudo install -m 755 "$STAGING/ordspel" /opt/ordspel/bin/ordspel
sudo chown -R root:root /opt/ordspel
sudo install -m 644 "$STAGING/ordspel.service" /etc/systemd/system/ordspel.service
rm -rf "$STAGING"

sudo systemctl daemon-reload
sudo systemctl enable ordspel
sudo systemctl restart ordspel

sleep 1
systemctl is-active ordspel
curl -sf "http://127.0.0.1:${PORT}/api/health"
echo
EOF

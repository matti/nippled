#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")" && pwd)"
BIN_SRC="${1:-$ROOT/target/release/nippled}"
UNIT_DIR="$HOME/.config/systemd/user"

if [[ ! -x "$BIN_SRC" ]]; then
    echo "ERROR: binary not found at $BIN_SRC (build first with: cargo build --release)" >&2
    exit 1
fi

echo "==> Installing binary to ~/.local/bin/nippled"
mkdir -p "$HOME/.local/bin"
install -m 0755 "$BIN_SRC" "$HOME/.local/bin/nippled"

echo "==> Installing udev rule for Sensel hidraw (requires sudo)"
sudo install -m 0644 "$ROOT/systemd/99-nippled-sensel.rules" /etc/udev/rules.d/99-nippled-sensel.rules
sudo udevadm control --reload-rules
sudo udevadm trigger --subsystem-match=hidraw || true

if ! id -nG "$USER" | tr ' ' '\n' | grep -qx input; then
    sudo usermod -aG input "$USER"
    NEED_RELOGIN=1
else
    NEED_RELOGIN=0
fi

echo "==> Installing systemd --user service"
mkdir -p "$UNIT_DIR"
cp "$ROOT/systemd/nippled.service" "$UNIT_DIR/nippled.service"
systemctl --user daemon-reload
systemctl --user enable --now nippled.service

echo ""
echo "Done!"
if [[ "$NEED_RELOGIN" -eq 1 ]]; then
    echo "Log out and back in so your input group membership takes effect."
fi
echo "Verify with: nippled status"

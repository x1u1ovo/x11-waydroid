#!/bin/bash
# Install x11-waydroid: build (if needed) and patch the running Waydroid 1.6.x
# to use the Rust session manager with a nested Weston on X11 desktops.
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
STAMP="$(date +%Y%m%d-%H%M%S)"

USER_HOME="$(eval echo ~${SUDO_USER:-$USER})"
BK="$USER_HOME/.local/share/x11-waydroid/backup/$STAMP"

if [ "$(id -u)" -ne 0 ]; then
  echo "请 sudo 运行: sudo $0 $*"
  exit 1
fi

echo "== x11-waydroid install =="

# 0. build binaries if missing
for crate in waydroid-session waydroid-x11; do
  bin="$REPO/crates/$crate/target/release/$crate"
  if [ ! -x "$bin" ]; then
    echo "构建 $crate ..."
    cargo build --release --manifest-path "$REPO/crates/$crate/Cargo.toml"
  fi
done

# 1. backup everything we will overwrite (manifest keeps paths reversible)
mkdir -p "$BK"
echo "备份原文件 -> $BK"
: > "$BK/manifest"
i=0
for f in /usr/lib/waydroid/waydroid-session \
         /usr/lib/waydroid/tools/actions/session_manager.py \
         /usr/lib/waydroid/tools/services/user_manager.py \
         /usr/lib/waydroid/tools/session_services.py; do
  if [ -e "$f" ]; then
    cp -a "$f" "$BK/$i"
    echo "$f" >> "$BK/manifest"
    i=$((i+1))
  fi
done
echo "$BK" > "$USER_HOME/.local/share/x11-waydroid/.latest-backup"

# 2. install system pieces
install -m 755 "$REPO/crates/waydroid-session/target/release/waydroid-session" \
                /usr/lib/waydroid/waydroid-session
cp "$REPO/patches/session_manager.py.patched" /usr/lib/waydroid/tools/actions/session_manager.py
cp "$REPO/patches/user_manager.py.patched" /usr/lib/waydroid/tools/services/user_manager.py
cp "$REPO/patches/session_services.py" /usr/lib/waydroid/tools/session_services.py

# 3. install user-space launcher + CLI + desktop entry + icon
install -d -m 755 "$USER_HOME/.local/bin" \
                  "$USER_HOME/.local/share/applications" \
                  "$USER_HOME/.local/share/icons"
install -m 755 "$REPO/crates/waydroid-x11/target/release/waydroid-x11" \
                "$USER_HOME/.local/bin/waydroid-x11"
install -m 755 "$REPO/scripts/waydroid-x11-launch" "$USER_HOME/.local/bin/waydroid-x11-launch"
install -m 644 "$REPO/scripts/waydroid-x11.png" "$USER_HOME/.local/share/icons/waydroid-x11.png"
sed -e "s#@LAUNCHER@#$USER_HOME/.local/bin/waydroid-x11-launch#" \
    -e "s#@ICON@#$USER_HOME/.local/share/icons/waydroid-x11.png#" \
    "$REPO/scripts/waydroid-x11.desktop.in" \
    > "$USER_HOME/.local/share/applications/waydroid-x11.desktop"

echo "完成。运行: waydroid session stop && waydroid-x11-launch"
echo "回滚: sudo $REPO/scripts/uninstall.sh"

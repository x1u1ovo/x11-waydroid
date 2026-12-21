#!/bin/bash
# Restore files backed up by install.sh, then remove the installed pieces.
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
USER_HOME="$(eval echo ~${SUDO_USER:-$USER})"
BKFILE="$USER_HOME/.local/share/x11-waydroid/.latest-backup"

if [ "$(id -u)" -ne 0 ]; then
  echo "请 sudo 运行: sudo $0"
  exit 1
fi

if [ ! -f "$BKFILE" ]; then
  echo "没找到备份记录: $BKFILE"
  exit 1
fi
BK="$(cat "$BKFILE")"
if [ ! -d "$BK" ] || [ ! -f "$BK/manifest" ]; then
  echo "备份目录/清单不存在: $BK"
  exit 1
fi

echo "== x11-waydroid uninstall =="
echo "从 $BK 还原"

i=0
while IFS= read -r orig; do
  [ -n "$orig" ] || continue
  echo "restore $orig"
  cp -a "$BK/$i" "$orig"
  i=$((i+1))
done < "$BK/manifest"

# remove installed user-space pieces (system files are restored above)
rm -f "$USER_HOME/.local/bin/waydroid-x11" \
      "$USER_HOME/.local/bin/waydroid-x11-launch" \
      "$USER_HOME/.local/share/applications/waydroid-x11.desktop" \
      "$USER_HOME/.local/share/icons/waydroid-x11.png"
echo "完成。运行 waydroid session stop 再重新启动一次以恢复原版会话。"

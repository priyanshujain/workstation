set -eu
state="${XDG_STATE_HOME:-$HOME/.local/state}"
if [ "$(uname)" = Darwin ]; then
  data="$HOME/Library/Application Support"
  cache="$HOME/Library/Caches"
else
  data="${XDG_DATA_HOME:-$HOME/.local/share}"
  cache="${XDG_CACHE_HOME:-$HOME/.cache}"
fi

move() {
  [ -e "$1" ] || return 0
  mkdir -p "$(dirname "$2")"
  [ -e "$2" ] || mv "$1" "$2"
}

move "$data/wsctl/disk-report.json" "$data/workstation/disk-report.json"
move "$state/wsctl/shares" "$state/workstation/shares"
rm -rf "$data/wsctl" "$state/wsctl" "$cache/wsctl"
rm -f "$HOME"/Library/Logs/wsctl-*.log "$HOME/Library/Logs/clipsync.log" "$HOME/Library/Logs/docker-proxy.log"
rm -f "${XDG_CONFIG_HOME:-$HOME/.config}/wsctl/share-secret"
rmdir "${XDG_CONFIG_HOME:-$HOME/.config}/wsctl" 2>/dev/null || true

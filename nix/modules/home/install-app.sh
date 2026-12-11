set -eu
source="$1"
identity="$2"
dest="$HOME/Applications/Workstation.app"
stamp="${XDG_STATE_HOME:-$HOME/.local/state}/wsctl/app-source"

[ "$(cat "$stamp" 2>/dev/null)" = "$source" ] && [ -d "$dest" ] && exit 0

/usr/bin/pkill -x workstation || true
mkdir -p "$HOME/Applications" "$(dirname "$stamp")"
rm -rf "$dest"
cp -R "$source/Applications/Workstation.app" "$dest"
chmod -R u+w "$dest"
if [ -n "$identity" ]; then
  /usr/bin/codesign --force --sign "$identity" "$dest"
fi
echo "$source" > "$stamp"
/usr/bin/open -g "$dest"

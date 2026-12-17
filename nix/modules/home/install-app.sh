set -eu
source="$1"
identity="$2"
state="${XDG_STATE_HOME:-$HOME/.local/state}/workstation"
app="$HOME/Applications/Workstation.app"
stamp="$state/app-source"

mkdir -p "$HOME/Library/Logs/workstation"
[ -d "$app" ] && [ "$(cat "$stamp" 2>/dev/null)" = "$source $identity" ] && exit 0

mkdir -p "$HOME/Applications" "$state"
rm -rf "$app.new"
cp -R "$source/Applications/Workstation.app" "$app.new"
chmod -R u+w "$app.new"
for tool in wsctl wsctl-askpass; do
  /usr/bin/codesign --force --sign "$identity" --identifier "dev.workstation.$tool" "$app.new/Contents/MacOS/$tool"
done
/usr/bin/codesign --force --sign "$identity" "$app.new"
rm -rf "$app"
mv "$app.new" "$app"
echo "$source $identity" > "$stamp"

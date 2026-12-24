set -eu
source="$1"
identity="$2"
state="${XDG_STATE_HOME:-$HOME/.local/state}/workstation"
app="$HOME/Applications/Workstation.app"
stamp="$state/app-source"

mkdir -p "$HOME/Library/Logs/workstation"
[ ! -e "$app.new" ] || chmod -R u+w "$app.new"
rm -rf "$app.new"

if [ -d "$app" ] && [ "$(cat "$stamp" 2>/dev/null)" = "$source $identity" ]; then
  rm -rf "$app.old"
  exit 0
fi

mkdir -p "$HOME/Applications" "$state"
cp -R "$source/Applications/Workstation.app" "$app.new"
chmod -R u+w "$app.new"
for tool in wsctl wsctl-askpass; do
  /usr/bin/codesign --force --sign "$identity" --identifier "dev.workstation.$tool" "$app.new/Contents/MacOS/$tool"
done
/usr/bin/codesign --force --sign "$identity" "$app.new"
rm -f "$stamp"
if [ -e "$app" ]; then
  rm -rf "$app.old"
  mv "$app" "$app.old"
fi
mv "$app.new" "$app"
echo "$source $identity" > "$stamp"
rm -rf "$app.old"

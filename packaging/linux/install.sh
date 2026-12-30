#!/bin/sh
# Puts Kaeru on a server, so that it is always there. It runs as you, not as root, and gets into no folder that you do not name.
#
#   sudo ./install.sh FOLDER...              installs it, or lets it into more folders
#   sudo ./install.sh --user NAME FOLDER...  it runs as this user
#   sudo ./install.sh                        only brings newer programs
#   sudo ./install.sh ~/.ssh                 offsite backups may use your ssh keys. Kaeru can only read them
#   sudo ./install.sh remove                 takes it away. Your folders and Kaeru's notes stay
set -eu

unit=/etc/systemd/system/kaeru.service
bin=/usr/local/bin
here=$(cd "$(dirname "$0")" && pwd)

stop() { echo "$1" >&2; exit 1; }

[ "$(id -u)" = 0 ] || stop "Only an administrator can do this: sudo ./install.sh FOLDER..."
[ -d /run/systemd/system ] || stop "This system does not use systemd. Start \"kaeru-service stay\" in its own way, or use the container."

if [ "${1:-}" = remove ]; then
    systemctl disable --now kaeru.service 2>/dev/null || true
    rm -f "$unit" "$bin/kaeru" "$bin/kaeru-service"
    systemctl daemon-reload
    echo "Kaeru is gone. Your folders are as they were. Its notes are still in .local/share/kaeru of the user it ran as."
    exit 0
fi

# Whom it runs as: the one who was named, the one from before, or the one who asked for this.
user=
if [ "${1:-}" = --user ]; then
    user=${2:?"--user needs a name"}
    shift 2
elif [ -f "$unit" ]; then
    user=$(sed -n 's/^User=//p' "$unit")
fi
user=${user:-${SUDO_USER:-}}
[ -n "$user" ] && [ "$user" != root ] || stop "Which user should Kaeru run as? sudo ./install.sh --user NAME FOLDER..."
id "$user" >/dev/null 2>&1 || stop "There is no user $user here."
home=$(getent passwd "$user" | cut -d: -f6)
[ -d "$home" ] || stop "$user has no home folder."

case $(uname -m) in
    x86_64) from=$here/amd64 ;;
    aarch64 | arm64) from=$here/arm64 ;;
    *) stop "There is no Kaeru for this processor: $(uname -m)" ;;
esac
[ -f "$from/kaeru-service" ] || stop "$from/kaeru-service is missing. Unpack everything again."

# The folders from before stay. A drive that is not connected keeps nothing from starting.
line() { printf 'BindPaths="-%s"\nReadWritePaths="-%s"\n' "$1" "$1"; }
folders=
[ ! -f "$unit" ] || folders=$(grep -E '^(BindPaths|ReadWritePaths|BindReadOnlyPaths)=' "$unit" | grep -vF "\"$home/.local/share/kaeru\"" || true)
for folder in "$@"; do
    [ -d "$folder" ] || stop "There is no folder $folder."
    folder=$(cd "$folder" && pwd -P)
    case $folder in
        / | /bin | /boot | /dev | /etc | /home | /proc | /root | /run | /sys | /usr | /var | "$home") stop "$folder is too much. Name the folders in it." ;;
        *[\"\\%\$]*) stop "systemd cannot take a folder with one of \" \\ % \$ in its name: $folder" ;;
    esac
    if [ "$folder" = "$home/.ssh" ]; then
        keys="BindReadOnlyPaths=\"-$folder\""
        printf '%s\n' "$folders" | grep -qxF "$keys" || folders=$(printf '%s\n%s' "$folders" "$keys")
        continue
    fi
    printf '%s\n' "$folders" | grep -qxF "BindPaths=\"-$folder\"" || folders=$(printf '%s\n%s' "$folders" "$(line "$folder")")
    if ! setpriv --reuid="$user" --regid="$(id -g "$user")" --init-groups test -w "$folder"; then
        echo "Careful: $user may not write into $folder. Until that is allowed, Kaeru cannot keep it the same."
    fi
done

as_user() { setpriv --reuid="$user" --regid="$(id -g "$user")" --init-groups env HOME="$home" "$@"; }
notes=$home/.local/share/kaeru
as_user mkdir -p "$notes"

# One that somebody has started by hand would stand in the way.
systemctl stop kaeru.service 2>/dev/null || true
[ ! -x "$bin/kaeru" ] || as_user "$bin/kaeru" quit || true

install -m 755 "$from/kaeru" "$from/kaeru-service" "$bin/"
all=$(printf 'BindPaths="%s"\nReadWritePaths="%s"\n%s\n' "$notes" "$notes" "$folders" | sed '/^$/d')
new=$(mktemp "$unit.XXXXXX")
while IFS= read -r text; do
    case $text in
        @FOLDERS@) printf '%s\n' "$all" ;;
        User=@USER@) printf 'User=%s\n' "$user" ;;
        *) printf '%s\n' "$text" ;;
    esac
done <"$here/kaeru.service" >"$new"
chmod 644 "$new"
mv "$new" "$unit"

systemctl daemon-reload
systemctl enable --quiet kaeru.service
systemctl start kaeru.service
echo "Kaeru $(as_user "$bin/kaeru" version | cut -d' ' -f2) runs as $user, also after a restart."
echo "Nothing listens to the network yet. As $user:"
echo "  kaeru sync on       your other computers can reach it"
echo "  kaeru sync code     shows a code for one of them"
echo "  kaeru sync help     everything else"

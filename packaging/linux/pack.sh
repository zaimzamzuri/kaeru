#!/bin/sh
# Puts everything for Linux into one file: ./pack.sh FOLDER-FOR-X86_64 FOLDER-FOR-AARCH64 kaeru-linux.tar.gz
set -eu
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -r "$work"' EXIT
to=$work/kaeru
mkdir -p "$to/notes"
for pair in "amd64 $1" "arm64 $2"; do
    mkdir "$to/${pair%% *}"
    install -m 755 "${pair#* }/kaeru-cli" "$to/${pair%% *}/kaeru"
    install -m 755 "${pair#* }/kaeru-service" "$to/${pair%% *}/kaeru-service"
done
install -m 755 "$here/install.sh" "$to/"
install -m 644 "$here/../../LICENSE" "$here/../licences.txt" "$here/kaeru.service" "$here/Dockerfile" "$here/compose.yaml" "$to/"
tar -C "$work" --owner=0 --group=0 --numeric-owner --sort=name -czf "$3" kaeru

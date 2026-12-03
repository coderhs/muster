#!/bin/sh
# Check that every place recording Muster's version agrees, and optionally that it
# matches a release tag.
#
#   scripts/check-version.sh          the files agree with each other
#   scripts/check-version.sh v0.1.7   ...and with this tag
#
# A release bumps all of them together: Cargo.toml (the crates, so `muster doctor`
# and the daemon), app/src-tauri/Cargo.toml, app/src-tauri/tauri.conf.json (the app
# and the .deb), app/package.json and app/package-lock.json.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"

toml() { sed -n 's/^version = "\(.*\)"$/\1/p' "$1" | head -1; }
json() { sed -n "${2:-4}"'s/^ *"version": "\(.*\)",$/\1/p' "$1"; }

want=$(toml Cargo.toml)
status=0
check() {
  if [ "$2" != "$want" ]; then
    echo "$1 says ${2:-nothing}, Cargo.toml says $want" >&2
    status=1
  fi
}
check app/src-tauri/Cargo.toml "$(toml app/src-tauri/Cargo.toml)"
check app/src-tauri/tauri.conf.json "$(json app/src-tauri/tauri.conf.json)"
check app/package.json "$(json app/package.json)"
check app/package-lock.json "$(json app/package-lock.json 3)"

if [ $# -gt 0 ]; then
  tag=${1#v}
  if [ "$tag" != "$want" ]; then
    echo "tag $1 does not match version $want: bump the version files first" >&2
    status=1
  fi
fi
[ $status -eq 0 ] && echo "version $want"
exit $status

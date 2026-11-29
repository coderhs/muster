#!/bin/sh
# Print the Homebrew cask for a release of Muster, for the coderhs/homebrew-tap tap.
#
#   scripts/homebrew-cask.sh v0.1.4 > Casks/muster.rb
#
# It reads the release's macOS zip with gh, so the release must already have it attached.
# The Homebrew workflow (.github/workflows/homebrew.yml) runs this on every published
# release and commits the result to the tap, which is what `brew upgrade` picks up.
set -eu
tag=${1:?usage: scripts/homebrew-cask.sh <tag>}
repo=${GITHUB_REPOSITORY:-coderhs/muster}
version=${tag#v}

zip=$(gh release view "$tag" -R "$repo" --json assets \
  -q '[.assets[].name | select(test("^Muster-.*-macos-arm64\\.zip$"))] | first // empty')
[ -n "$zip" ] || { echo "release $tag has no Muster-*-macos-arm64.zip" >&2; exit 1; }

dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
gh release download "$tag" -R "$repo" -p "$zip" -D "$dir" >&2
sha=$(shasum -a 256 "$dir/$zip" | cut -d' ' -f1)
# The zip is named after its commit, which the cask's url cannot derive from the version.
commit=$(printf '%s' "$zip" | sed -E 's/^Muster-(.*)-macos-arm64\.zip$/\1/')

cat <<RUBY
cask "muster" do
  version "$version,$commit"
  sha256 "$sha"

  url "https://github.com/$repo/releases/download/v#{version.csv.first}/Muster-#{version.csv.second}-macos-arm64.zip"
  name "Muster"
  desc "Kanban board of coding-agent terminal sessions"
  homepage "https://github.com/$repo"

  depends_on arch: :arm64
  depends_on formula: "tmux"
  depends_on macos: :monterey

  app "Muster.app"
  binary "#{appdir}/Muster.app/Contents/MacOS/muster"

  # The app is signed ad hoc, not with a Developer ID, so Gatekeeper would block it.
  postflight_steps do
    run "/usr/bin/xattr", args: ["-dr", "com.apple.quarantine", "{{appdir}}/Muster.app"]
  end

  # On upgrade the old daemon is stopped so the new one starts with the app.
  # Sessions live in tmux and survive this.
  uninstall_preflight_steps do
    terminate_process "musterd"
  end

  uninstall quit: "dev.muster.desktop"

  zap launchctl: "com.muster.daemon",
      trash:     [
        "~/Library/Application Support/Muster",
        "~/Library/Caches/dev.muster.desktop",
        "~/Library/LaunchAgents/com.muster.daemon.plist",
        "~/Library/Logs/Muster",
        "~/Library/Preferences/dev.muster.desktop.plist",
        "~/Library/WebKit/dev.muster.desktop",
      ]
end
RUBY

#!/bin/bash
# Install or update Prisjam on a Mac with Apple Silicon:
#
#   curl -fsSL https://github.com/beyond009/prisjam/releases/latest/download/install-macos.sh | bash
#
# It downloads the latest release, checks its SHA-256 against the one GitHub lists for it, puts
# Prisjam.app in /Applications (or ~/Applications when /Applications can't be written) and opens
# it. A file curl downloads is not quarantined, so macOS opens the app without the warning it
# gives for unsigned apps from a browser.
#
# Environment:
#   PRISJAM_MIRROR   a prefix for the download URL, for a GitHub download mirror (from mainland
#                    China, e.g. PRISJAM_MIRROR=https://ghfast.top/). The checksum still comes from
#                    GitHub, so a mirror can't hand you a different file.
#   PRISJAM_VERSION  a version to install instead of the latest, e.g. 0.1.6.
#   PRISJAM_DEST     the folder to install into, instead of /Applications.
#   PRISJAM_NO_OPEN  set to 1 not to open the app afterwards.
set -euo pipefail

REPO=beyond009/prisjam
ASSET=Prisjam-macos-arm64.zip
APP=Prisjam.app

if [[ -t 1 ]]; then b=$'\033[1m' r=$'\033[31m' n=$'\033[0m'; else b='' r='' n=''; fi
say() { printf '%s\n' "$*"; }
die() { printf '%sPrisjam: %s%s\n' "$r" "$*" "$n" >&2; exit 1; }

[[ "$(uname -s)" == Darwin ]] || die "this script is for macOS. Windows builds: https://github.com/$REPO/releases/latest"
# under Rosetta uname -m says x86_64, so ask the hardware
[[ "$(sysctl -n hw.optional.arm64 2>/dev/null || echo 0)" == 1 ]] ||
  die "Prisjam needs a Mac with Apple Silicon (M1 or later); there is no Intel build yet."

if [[ -z "${PRISJAM_DEST:-}" && -d /opt/homebrew/Caskroom/prisjam ]]; then
  say "Prisjam was installed with Homebrew. Update it with:"
  say "  brew upgrade --cask prisjam"
  exit 0
fi

# The release, the asset's URL and its SHA-256, from GitHub's API. A stock Mac has no jq, and its
# /usr/bin/python3 only offers to install the developer tools, but plutil reads JSON.
if [[ -n "${PRISJAM_VERSION:-}" ]]; then
  api="https://api.github.com/repos/$REPO/releases/tags/v${PRISJAM_VERSION#v}"
else
  api="https://api.github.com/repos/$REPO/releases/latest"
fi
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
status=$(curl -sSL --retry 3 --connect-timeout 15 -H 'Accept: application/vnd.github+json' \
  -o "$tmp/release.json" -w '%{http_code}' "$api") || status=000
case $status in
  200) ;;
  404) die "there is no Prisjam ${PRISJAM_VERSION:-release} on GitHub." ;;
  *) die "could not reach GitHub ($api, HTTP $status). Check your network or proxy and try again." ;;
esac
field() { plutil -extract "$1" raw -o - "$tmp/release.json" 2>/dev/null; }
tag=$(field tag_name) || die "GitHub's answer has no release in it."
url="" sha=""
count=$(field assets || echo 0)
for ((i = 0; i < count; i++)); do
  if [[ "$(field "assets.$i.name")" == "$ASSET" ]]; then
    url=$(field "assets.$i.browser_download_url")
    sha=$(field "assets.$i.digest" || true)
    sha=${sha#sha256:}
    break
  fi
done
[[ -n "$url" ]] || die "release $tag has no $ASSET."
version=${tag#v}

dest=${PRISJAM_DEST:-/Applications}
mkdir -p "$dest" 2>/dev/null || true
if [[ ! -w "$dest" ]]; then
  dest="$HOME/Applications"
  mkdir -p "$dest"
fi
installed=""
if [[ -f "$dest/$APP/Contents/Info.plist" ]]; then
  installed=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$dest/$APP/Contents/Info.plist" 2>/dev/null || true)
fi
if [[ "$installed" == "$version" ]]; then
  say "Prisjam $version is already installed in $dest."
  [[ "${PRISJAM_NO_OPEN:-}" == 1 ]] || open "$dest/$APP"
  exit 0
fi

say "${b}Downloading Prisjam $version${n}${PRISJAM_MIRROR:+ (through $PRISJAM_MIRROR)}"
curl -fL --retry 3 --connect-timeout 15 --progress-bar -o "$tmp/$ASSET" "${PRISJAM_MIRROR:-}$url" ||
  die "the download failed. From mainland China, try again with PRISJAM_MIRROR=https://ghfast.top/ before bash."

if [[ -n "${sha:-}" ]]; then
  got=$(shasum -a 256 "$tmp/$ASSET" | cut -d' ' -f1)
  [[ "$got" == "$sha" ]] || die "the download's SHA-256 is $got, but GitHub lists $sha. Nothing was installed."
else
  say "GitHub lists no checksum for this release, so the download is not checked."
fi

ditto -x -k "$tmp/$ASSET" "$tmp/out"
[[ -d "$tmp/out/$APP" ]] || die "the download has no $APP in it."

# only the copy being replaced: a second one elsewhere (Homebrew's, a test copy) is left alone
running() { pgrep -f "^$dest/$APP/Contents/MacOS/" >/dev/null; }
if running; then
  say "Quitting the running Prisjam"
  pkill -TERM -f "^$dest/$APP/Contents/MacOS/" || true
  for _ in {1..20}; do running || break; sleep 0.5; done
  running && die "Prisjam is still running. Quit it and run this again."
fi

rm -rf "$dest/$APP"
ditto "$tmp/out/$APP" "$dest/$APP"
xattr -dr com.apple.quarantine "$dest/$APP" 2>/dev/null || true

if [[ -n "$installed" ]]; then
  say "${b}Prisjam updated from $installed to $version${n} in $dest."
else
  say "${b}Prisjam $version installed${n} in $dest."
  say "On first start it asks to download its stem splitter (115 MB). Your songs and settings live in"
  say "~/Library/Application Support/dev.prisjam.app."
fi
[[ "${PRISJAM_NO_OPEN:-}" == 1 ]] || open "$dest/$APP"

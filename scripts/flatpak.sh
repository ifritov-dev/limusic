#!/usr/bin/env bash
# Build Limusic as a Flatpak on this machine. Linux only: flatpak-builder needs a Linux kernel, user
# namespaces and a desktop runtime, none of which exist on macOS or Windows.
#
#   scripts/flatpak.sh              build, leave the single-file bundle in flatpak/build/
#   scripts/flatpak.sh --install    build, then install it for this user
#
# Everything about the build is in flatpak/com.limusic.desktop.yml. This script only installs the
# runtime it needs, picks the build and state directories, and turns the result into a bundle.
# .github/workflows/flatpak-release.yml runs exactly this script for a release.
#
# The first run compiles ffmpeg, libplacebo and libmpv from source before it gets to the app, so it
# takes 20 to 30 minutes on a laptop. Later runs reuse flatpak-builder's state directory and only
# rebuild what changed (the app module always does, because its source is the working tree).
set -euo pipefail

APP_ID="com.limusic.desktop"
RUNTIME="org.gnome.Platform//51"
SDK="org.gnome.Sdk//51"
RUST_EXT="org.freedesktop.Sdk.Extension.rust-stable//25.08"

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MANIFEST="$ROOT/flatpak/$APP_ID.yml"
# Under flatpak/ so the state dir and the build dir are on one filesystem, which flatpak-builder
# requires. The manifest skips both from its dir source, so neither is ever copied into the build.
BUILD="$ROOT/flatpak/.build"
STATE="$ROOT/flatpak/.flatpak-builder"
REPO_DIR="$ROOT/flatpak/build-repo"

die() { echo "error: $*" >&2; exit 1; }

INSTALL=0
for arg in "$@"; do
  case "$arg" in
    --install) INSTALL=1 ;;
    *) die "unknown argument: $arg (only --install is understood)" ;;
  esac
done

[ "$(uname -s)" = Linux ] || die "a Flatpak can only be built on Linux, and this is $(uname -s)"
command -v flatpak >/dev/null 2>&1 || die "flatpak is not installed.
  Debian/Ubuntu: sudo apt install flatpak flatpak-builder
  Fedora:        sudo dnf install flatpak flatpak-builder
  Arch:          sudo pacman -S flatpak flatpak-builder"
command -v flatpak-builder >/dev/null 2>&1 || die "flatpak-builder is not installed (same packages as flatpak)"
[ -f "$MANIFEST" ] || die "no manifest at $MANIFEST"

# --user throughout: no root, and the 1.5 GB runtime lands in ~/.local/share/flatpak.
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo

MISSING=()
for ref in "$RUNTIME" "$SDK" "$RUST_EXT"; do
  flatpak info --user "$ref" >/dev/null 2>&1 || MISSING+=("$ref")
done
if [ "${#MISSING[@]}" -gt 0 ]; then
  echo "==> Installing ${MISSING[*]} (about 1.5 GB, once per machine)"
  flatpak install --user --noninteractive -y flathub "${MISSING[@]}" \
    || die "could not install the runtime; run it by hand to see why: flatpak install --user flathub ${MISSING[*]}"
fi

ARGS=(--user --force-clean --state-dir="$STATE" --repo="$REPO_DIR")
# rofiles-fuse is an optimisation that needs /dev/fuse. Containers and minimal CI images often have
# none, and flatpak-builder fails rather than falling back.
[ -e /dev/fuse ] || ARGS+=(--disable-rofiles-fuse)

echo "==> Building $APP_ID"
echo "    build dir: $BUILD"
flatpak-builder "${ARGS[@]}" "$BUILD" "$MANIFEST"

VERSION="$(sed -n 's/^ *"version": "\([^"]*\)".*/\1/p' "$ROOT/src-tauri/tauri.conf.json" | head -1)"
[ -n "$VERSION" ] || die "no version in src-tauri/tauri.conf.json"
ARCH="$(flatpak --default-arch)"
BUNDLE="$ROOT/flatpak/build/$APP_ID-$VERSION-$ARCH.flatpak"
mkdir -p "$(dirname "$BUNDLE")"

# --runtime-repo means the bundle carries Flathub's URL, so `flatpak install` pulls the GNOME runtime
# itself instead of stopping with "runtime not installed".
echo "==> Bundling $BUNDLE"
flatpak build-bundle \
  --arch="$ARCH" \
  --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo \
  "$REPO_DIR" "$BUNDLE" "$APP_ID"
echo "    $(du -h "$BUNDLE" | cut -f1)"

if [ "$INSTALL" = 1 ]; then
  flatpak install --user --noninteractive -y --reinstall "$BUNDLE"
  echo "==> Installed. Run it with: flatpak run $APP_ID"
fi

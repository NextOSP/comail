#!/usr/bin/env bash
# Copy the current Linux packages into ./build and update its app launcher.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
bundle="$root/src-tauri/target/release/bundle"
dest="$root/build"
version="$(node -p 'require(process.argv[1]).version' "$root/src-tauri/tauri.conf.json")"

# Pick the most recent AppImage for this release with a matching Debian package.
appimage=""
deb=""
for candidate in "$bundle"/appimage/"Slim Email_${version}"_*.AppImage; do
  name="${candidate##*/}"
  stem="${name%.AppImage}"
  case "$stem" in
    *_aarch64) stem="${stem%_aarch64}_arm64" ;;
  esac
  candidate_deb="$stem.deb"
  if [[ -f "$candidate" && -f "$bundle/deb/$candidate_deb" && "$candidate" -nt "$appimage" ]]; then
    appimage="$candidate"
    deb="$candidate_deb"
  fi
done
if [[ -z "$appimage" ]]; then
  echo "error: missing Slim Email $version package pair in $bundle" >&2
  exit 1
fi

name="${appimage##*/}"
mkdir -p "$dest"
if [[ -e "$dest/Slim-Email.AppImage" && ! -L "$dest/Slim-Email.AppImage" ]]; then
  echo "error: $dest/Slim-Email.AppImage already exists as a regular file or directory" >&2
  exit 1
fi
stage="$(mktemp -d "$dest/.comail-package.XXXXXX")"
trap 'rm -rf -- "$stage"' EXIT
cp "$appimage" "$bundle/deb/$deb" "$stage/"
chmod +x "$stage/$name"
mv -f "$stage/$name" "$stage/$deb" "$dest/"
ln -sfn "$name" "$dest/Slim-Email.AppImage"

echo "Copied $name and $deb to build/."

# Refresh desktop + icon caches so the launcher and app menu show the current
# icon/metadata instead of a cached older one.
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$HOME/.local/share/applications" 2>/dev/null || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f "$HOME/.local/share/icons/hicolor" 2>/dev/null || true
fi
echo "Launch with build/Slim-Email.AppImage."

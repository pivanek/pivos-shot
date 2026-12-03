#!/usr/bin/env bash
# Builds the pivos-shot package and a pacman repository "pivos" around it.
# Output: out/repo/ with the package, pivos.db and pivos.files (real files, not
# symlinks, so they can be uploaded as release assets or served over HTTP).
# Usage: tools/build-repo.sh   (as a normal user; needs base-devel and cargo)
set -euo pipefail

die() { echo "ERROR: $*" >&2; exit 1; }

ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT=$ROOT/out/repo
BUILD=$ROOT/out/build
(( EUID != 0 )) || die "makepkg refuses root: run as a normal user"
command -v makepkg >/dev/null || die "makepkg is missing (base-devel)"
command -v cargo >/dev/null || die "cargo is missing"

rm -rf "$OUT" "$BUILD"
mkdir -p "$OUT" "$BUILD"
cd "$ROOT/packaging"
# BUILDDIR/PKGDEST keep makepkg's src/ and pkg/ out of the project
BUILDDIR=$BUILD PKGDEST=$OUT SRCDEST=$BUILD makepkg --force --cleanbuild --noconfirm "$@"

cd "$OUT"
pkg=$(ls -1 pivos-shot-*.pkg.tar.zst | grep -v -- '-debug-' | tail -1)
repo-add -q pivos.db.tar.gz "$pkg"
# replace repo-add's symlinks with copies
for f in pivos.db pivos.files; do
  rm -f "$f"
  cp "$f.tar.gz" "$f"
done
echo "Repository ready in $OUT:"
ls -1 "$OUT"

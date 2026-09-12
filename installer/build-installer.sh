#!/usr/bin/env bash
# Builds Mullion's release exe and packages it into dist/Mullion-Setup.exe.
#
# Runs entirely from WSL/Linux: the exe is cross-compiled with the mingw
# toolchain and NSIS cross-builds the installer, so there's no step that has
# to happen on a Windows box. That's the main reason this project uses NSIS
# rather than WiX/MSI, which would need a Windows host to package.
#
# Prerequisites:
#   rustup target add x86_64-pc-windows-gnu
#   sudo apt install -y mingw-w64 nsis
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET="x86_64-pc-windows-gnu"
EXE="$REPO_ROOT/target/$TARGET/release/mullion.exe"
DIST="$REPO_ROOT/dist"

die() { echo "error: $*" >&2; exit 1; }

command -v makensis >/dev/null 2>&1 \
  || die "makensis not found. Install it with: sudo apt install -y nsis"
command -v x86_64-w64-mingw32-gcc >/dev/null 2>&1 \
  || die "mingw linker not found. Install it with: sudo apt install -y mingw-w64"

# Version comes from the workspace manifest, so the installer, the exe's
# version resource and Add/Remove Programs can never drift apart.
VERSION="$(grep -m1 '^version' "$REPO_ROOT/Cargo.toml" | sed 's/.*"\(.*\)".*/\1/')"
[ -n "$VERSION" ] || die "could not read version from Cargo.toml"

echo "==> Regenerating icon"
python3 "$REPO_ROOT/assets/generate_icon.py" >/dev/null

echo "==> Building mullion.exe $VERSION ($TARGET, release)"
cargo build --manifest-path "$REPO_ROOT/Cargo.toml" \
  --target "$TARGET" --release -p mullion-core

[ -f "$EXE" ] || die "expected $EXE to exist after the build"

mkdir -p "$DIST"
OUTFILE="$DIST/Mullion-Setup-$VERSION.exe"

echo "==> Packaging installer"
# NSIS resolves relative paths against the .nsi's own directory, so these are
# passed as absolute to keep the script runnable from anywhere.
makensis -V2 \
  "-DVERSION=$VERSION" \
  "-DSOURCE_EXE=$EXE" \
  "-DICON_FILE=$REPO_ROOT/assets/mullion.ico" \
  "-DOUTFILE=$OUTFILE" \
  "$REPO_ROOT/installer/nsis/mullion.nsi"

# The installer ships unsigned, so a checksum is the only way for someone
# to confirm the download matches what was built here. Written next to the
# installer and published alongside it on the release.
( cd "$DIST" && sha256sum "$(basename "$OUTFILE")" > "$(basename "$OUTFILE").sha256" )

echo
echo "Built $OUTFILE"
du -h "$OUTFILE" | cut -f1 | xargs echo "Size:"
echo "SHA256: $(cut -d' ' -f1 < "$OUTFILE.sha256")"

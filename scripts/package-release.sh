#!/usr/bin/env bash
# Package the Unix release with the executable at the tarball root for both
# installers. The smoke test requires the .sha256 file from sha256sum or shasum.
set -euo pipefail

: "${TARGET:?TARGET is required}"
: "${VERSION:?VERSION is required}"
BIN_NAME="${BIN_NAME:-frigg}"
OUT_DIR="${OUT_DIR:-dist}"

resolve_target_dir() {
  if [[ -n "${CARGO_TARGET_DIR:-}" ]]; then
    printf '%s\n' "$CARGO_TARGET_DIR"
    return
  fi

  local metadata_target_dir
  metadata_target_dir="$(
    cargo metadata --format-version 1 --no-deps 2>/dev/null \
      | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p' \
      | head -n 1
  )"

  if [[ -n "$metadata_target_dir" ]]; then
    printf '%s\n' "$metadata_target_dir"
  else
    printf 'target\n'
  fi
}

TARGET_DIR="$(resolve_target_dir)"

mkdir -p "$OUT_DIR"

BIN_PATH="${TARGET_DIR}/${TARGET}/release/${BIN_NAME}"
if [[ -f "${BIN_PATH}.exe" ]]; then
  echo "Windows binary detected; use scripts/package-release.ps1 instead." >&2
  exit 1
fi

if [[ ! -f "$BIN_PATH" ]]; then
  echo "Binary not found: $BIN_PATH" >&2
  exit 1
fi

ARCHIVE_NAME="${BIN_NAME}-v${VERSION}-${TARGET}.tar.gz"

tar -C "${TARGET_DIR}/${TARGET}/release" -czf "${OUT_DIR}/${ARCHIVE_NAME}" "$BIN_NAME"

if command -v sha256sum >/dev/null 2>&1; then
  (cd "$OUT_DIR" && sha256sum "$ARCHIVE_NAME" > "$ARCHIVE_NAME.sha256")
elif command -v shasum >/dev/null 2>&1; then
  (cd "$OUT_DIR" && shasum -a 256 "$ARCHIVE_NAME" > "$ARCHIVE_NAME.sha256")
fi

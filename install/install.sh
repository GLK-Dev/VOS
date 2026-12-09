#!/usr/bin/env sh
# One-line standalone installer for VOS (Linux & macOS).
# Usage: curl -fsSL https://raw.githubusercontent.com/GLK-Dev/VOS/main/install/install.sh | sh
set -eu

REPO="${VOS_REPO:-GLK-Dev/VOS}"
VERSION="${VOS_VERSION:-latest}"
INSTALL_DIR="${VOS_INSTALL_DIR:-$HOME/.vos/bin}"

OS="$(uname -s)"
ARCH="$(uname -m)"

case "$OS" in
  Linux)
    case "$ARCH" in
      x86_64|amd64) TARGET="x86_64-unknown-linux-gnu" ;;
      *) TARGET="" ;;
    esac
    ;;
  Darwin)
    case "$ARCH" in
      arm64|aarch64) TARGET="aarch64-apple-darwin" ;;
      x86_64) TARGET="x86_64-apple-darwin" ;;
      *) TARGET="" ;;
    esac
    ;;
  *) TARGET="" ;;
esac

mkdir -p "$INSTALL_DIR"

fallback_cargo() {
  echo "==> Falling back to cargo install --git https://github.com/${REPO}.git vos-cli..."
  if ! command -v cargo >/dev/null 2>&1; then
    echo "error: prebuilt binary unavailable for ${OS}/${ARCH} and cargo is not installed." >&2
    exit 1
  fi
  cargo install --git "https://github.com/${REPO}.git" vos-cli --locked --force
  exit 0
}

if [ -z "$TARGET" ]; then
  fallback_cargo
fi

if [ "$VERSION" = "latest" ]; then
  API_URL="https://api.github.com/repos/${REPO}/releases/latest"
else
  API_URL="https://api.github.com/repos/${REPO}/releases/tags/${VERSION}"
fi

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

TAG="$(curl -fsSL "$API_URL" | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1 || true)"
if [ -z "$TAG" ]; then
  fallback_cargo
fi

ASSET="vos-${TAG}-${TARGET}.tar.gz"
URL="https://github.com/${REPO}/releases/download/${TAG}/${ASSET}"
echo "==> Downloading ${URL}..."
if ! curl -fsSL "$URL" -o "${TMP_DIR}/${ASSET}"; then
  fallback_cargo
fi

tar -xzf "${TMP_DIR}/${ASSET}" -C "$TMP_DIR"
BIN_PATH="$(find "$TMP_DIR" -name vos -type f | head -n 1)"
if [ -z "$BIN_PATH" ]; then
  fallback_cargo
fi

chmod +x "$BIN_PATH"
cp "$BIN_PATH" "${INSTALL_DIR}/vos"

echo "==> Installed VOS to ${INSTALL_DIR}/vos"
case ":${PATH}:" in
  *":${INSTALL_DIR}:"*) ;;
  *) echo "    Add to PATH: export PATH=\"${INSTALL_DIR}:\$PATH\"" ;;
esac
"${INSTALL_DIR}/vos" --version
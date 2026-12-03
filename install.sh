#!/usr/bin/env sh
# music-cli installer for Linux and macOS
# Usage: curl -fsSL https://raw.githubusercontent.com/noobsera13-hash/music-cli/main/install.sh | sh

set -eu

OWNER="${OWNER:-noobsera13-hash}"
REPO="${REPO:-music-cli}"
REF="${REF:-main}"
BIN_DIR="${BIN_DIR:-${HOME}/.local/bin}"
BIN_PATH="${BIN_DIR}/music"

OS="$(uname -s)"
ARCH="$(uname -m)"

case "$OS" in
    Linux)
        case "$ARCH" in
            x86_64|amd64) ASSET="music-linux-x86_64" ;;
            aarch64|arm64) ASSET="music-linux-aarch64" ;;
            *)
                echo "Unsupported architecture: $ARCH" >&2
                echo "Build from source instead: cargo build --release" >&2
                exit 1
                ;;
        esac
        ;;
    Darwin)
        # macOS builds are published by the "macOS (arm64 + Intel)" CI job.
        case "$ARCH" in
            arm64) ASSET="music-macos-arm64" ;;
            x86_64) ASSET="music-macos-x86_64" ;;
            *)
                echo "Unsupported architecture: $ARCH" >&2
                exit 1
                ;;
        esac
        ;;
    *)
        echo "Unsupported OS: $OS" >&2
        echo "Windows: use install.ps1" >&2
        exit 1
        ;;
esac

DOWNLOAD_URL="https://github.com/${OWNER}/${REPO}/releases/latest/download/${ASSET}"

echo "Installing music-cli (${OS} ${ARCH})..."
mkdir -p "$BIN_DIR"

TMP_FILE="${BIN_PATH}.tmp"
rm -f "$TMP_FILE"

fetch() {
    if command -v curl >/dev/null 2>&1; then
        curl -fsSL "$1" -o "$2"
    elif command -v wget >/dev/null 2>&1; then
        wget -qO "$2" "$1"
    else
        echo "Error: curl or wget is required." >&2
        return 1
    fi
}

if fetch "$DOWNLOAD_URL" "$TMP_FILE" 2>/dev/null && [ -s "$TMP_FILE" ]; then
    chmod +x "$TMP_FILE"
    mv -f "$TMP_FILE" "$BIN_PATH"
else
    rm -f "$TMP_FILE"
    if [ "$OS" != "Darwin" ]; then
        echo "Could not download ${ASSET} from ${DOWNLOAD_URL}" >&2
        exit 1
    fi
    # No macOS binary in the latest release yet: build it from source instead.
    echo "No prebuilt macOS binary in the latest release, building from source..."
    SRC_TMP="$(mktemp -d "${TMPDIR:-/tmp}/music-cli.XXXXXX")"
    trap 'rm -rf "$SRC_TMP"' EXIT
    fetch "https://codeload.github.com/${OWNER}/${REPO}/tar.gz/refs/heads/${REF}" "$SRC_TMP/src.tar.gz" || {
        echo "Could not download the source archive from GitHub." >&2
        exit 1
    }
    tar -xzf "$SRC_TMP/src.tar.gz" -C "$SRC_TMP"
    SRC_DIR="$(find "$SRC_TMP" -maxdepth 1 -type d -name "${REPO}-*" | head -n 1)"
    [ -n "$SRC_DIR" ] || { echo "Source archive layout not understood." >&2; exit 1; }
    BIN_DIR="$BIN_DIR" sh "$SRC_DIR/scripts/build-macos.sh"
    exit 0
fi

echo ""
echo "Done! music-cli installed to: ${BIN_PATH}"

case ":${PATH}:" in
    *":${BIN_DIR}:"*)
        echo "Run: music"
        ;;
    *)
        echo ""
        echo "Add ${BIN_DIR} to your PATH (for bash/zsh):"
        echo "  export PATH=\"\$HOME/.local/bin:\$PATH\""
        echo "Then run: music"
        ;;
esac

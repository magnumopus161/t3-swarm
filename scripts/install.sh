#!/usr/bin/env sh
set -eu

REPO="${T3_SWARM_REPO:-magnumopus161/t3-swarm}"
INSTALL_DIR="${T3_SWARM_BIN_DIR:-${XDG_DATA_HOME:-$HOME/.local/share}/t3-swarm/bin}"
SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
SOURCE_ROOT="$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)"
TARGET_BIN="$INSTALL_DIR/t3-swarm"

mkdir -p "$INSTALL_DIR"

if [ -f "$SOURCE_ROOT/Cargo.toml" ] && [ "${SKIP_BUILD:-0}" != "1" ]; then
  echo "Building UI assets..."
  (cd "$SOURCE_ROOT/ui" && pnpm install --frozen-lockfile && pnpm run build)
  echo "Building t3-swarm release binary..."
  (cd "$SOURCE_ROOT" && cargo build --release)
  SRC_BIN="$SOURCE_ROOT/target/release/t3-swarm"
elif [ -f "$SOURCE_ROOT/target/release/t3-swarm" ]; then
  SRC_BIN="$SOURCE_ROOT/target/release/t3-swarm"
else
  OS="$(uname -s | tr '[:upper:]' '[:lower:]')"
  ARCH="$(uname -m)"
  case "$OS" in
    linux) TARGET_KEY="linux" ;;
    darwin) TARGET_KEY="macos" ;;
    *) echo "Unsupported OS: $OS" >&2; exit 1 ;;
  esac
  case "$ARCH" in
    x86_64|amd64) ARCH_KEY="x86_64" ;;
    arm64|aarch64) ARCH_KEY="aarch64" ;;
    *) echo "Unsupported architecture: $ARCH" >&2; exit 1 ;;
  esac
  TMP_DIR="$(mktemp -d)"
  trap 'rm -rf "$TMP_DIR"' EXIT
  ASSET_URL="$(curl -fsSL "https://api.github.com/repos/$REPO/releases/latest" \
    | grep -o "https://[^\"]*${TARGET_KEY}[^\"]*${ARCH_KEY}[^\"]*\.tar\.gz" | head -n 1 || true)"
  if [ -z "$ASSET_URL" ]; then
    echo "No matching release asset found for ${TARGET_KEY}-${ARCH_KEY}. Run from a source checkout." >&2
    exit 1
  fi
  echo "Downloading $ASSET_URL..."
  curl -fsSL "$ASSET_URL" -o "$TMP_DIR/t3-swarm.tar.gz"
  tar -xzf "$TMP_DIR/t3-swarm.tar.gz" -C "$TMP_DIR"
  SRC_BIN="$(find "$TMP_DIR" -type f -name t3-swarm | head -n 1)"
  if [ -z "$SRC_BIN" ]; then
    echo "t3-swarm binary not found in archive" >&2
    exit 1
  fi
fi

if [ -x "$TARGET_BIN" ]; then
  "$TARGET_BIN" stop >/dev/null 2>&1 || true
fi

cp "$SRC_BIN" "$TARGET_BIN"
chmod +x "$TARGET_BIN"
echo "Installed: $TARGET_BIN"

if ! "$TARGET_BIN" install-skill --force; then
  if [ -f "$SOURCE_ROOT/skill/SKILL.md" ]; then
    for sub in ".claude/skills/t3-swarm" ".codex/skills/t3-swarm" ".agents/skills/t3-swarm"; do
      mkdir -p "$HOME/$sub"
      cp "$SOURCE_ROOT/skill/SKILL.md" "$HOME/$sub/SKILL.md"
      echo "Installed skill: $HOME/$sub/SKILL.md"
    done
  fi
fi

cat <<EOF

Register t3-swarm in T3 Code using t3_mcp_server_update:
{
  "name": "t3-swarm",
  "enabled": true,
  "command": "$TARGET_BIN",
  "args": ["mcp"]
}
EOF

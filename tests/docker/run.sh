#!/usr/bin/env bash
#
# Run lazydns Docker integration tests.
#
# Builds the lazydns binary for the current platform, assembles test containers,
# runs the test suite, and cleans up.
#
# Usage: ./tests/docker/run.sh
#
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/../.." && pwd)"

# Detect Docker socket (macOS Docker Desktop)
if [ -S "$HOME/.docker/run/docker.sock" ]; then
    export DOCKER_HOST="unix://$HOME/.docker/run/docker.sock"
fi

# Detect host architecture for cross-compilation target
ARCH=$(uname -m)
case "$ARCH" in
    x86_64)          PLATFORM="linux/amd64" ;;
    aarch64|arm64)   PLATFORM="linux/arm64" ;;
    *)               echo "Unsupported architecture: $ARCH"; exit 1 ;;
esac

echo "==> Building lazydns binary for $PLATFORM..."
# Build with cross using minimal profile. The cross_build.sh applies UPX which
# can cause issues on some platforms, so we build directly with cross instead.
export PATH="/opt/homebrew/bin:$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$HOME/.cargo/bin:$PATH"

# Determine Rust target triple
case "$PLATFORM" in
    linux/amd64) TARGET="x86_64-unknown-linux-musl" ;;
    linux/arm64) TARGET="aarch64-unknown-linux-musl" ;;
esac

cross build --target "$TARGET" --profile minimal --no-default-features --features log
mkdir -p "$PROJECT_DIR/target/bin/$PLATFORM"
cp "$PROJECT_DIR/target/$TARGET/minimal/lazydns" "$PROJECT_DIR/target/bin/$PLATFORM/lazydns"

echo "==> Copying binary to test build context..."
cp "$PROJECT_DIR/target/bin/$PLATFORM/lazydns" "$SCRIPT_DIR/lazydns/lazydns"

echo "==> Starting test environment..."
docker compose -f "$SCRIPT_DIR/docker-compose.yml" up \
    --build \
    --abort-on-container-exit \
    --exit-code-from test-runner
rc=$?

echo "==> Cleaning up..."
docker compose -f "$SCRIPT_DIR/docker-compose.yml" down -v --remove-orphans 2>/dev/null || true
rm -f "$SCRIPT_DIR/lazydns/lazydns"

exit $rc

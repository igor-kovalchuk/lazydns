#!/usr/bin/env bash
#
# Build lazydns distroless OCI images for MikroTik RouterOS containers.
#
# Cross-compiles a static musl binary with all features (including embedded
# web UI), packages it in a scratch image, and exports as a single-platform
# .tar for RouterOS upload.
#
# Prerequisites:
#   - cross: cargo install cross  (requires Docker)
#   - node/npm: for building the WebUI assets
#   - Docker daemon running
#
# Usage:
#   ./routeros/build.sh arm64    # RB5009 and other arm64 devices
#   ./routeros/build.sh amd64    # CHR and other x86_64 devices
#   ./routeros/build.sh all      # both architectures (default)
#
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
ARCH="${1:-all}"

# Detect Docker socket (macOS Docker Desktop)
if [ -S "$HOME/.docker/run/docker.sock" ]; then
    export DOCKER_HOST="unix://$HOME/.docker/run/docker.sock"
fi

build_webui() {
    if [ -d "$PROJECT_DIR/webui/dist" ]; then
        echo "    WebUI already built, skipping (rm webui/dist to force rebuild)"
        return
    fi
    echo "    Building WebUI..."
    (cd "$PROJECT_DIR/webui" && npm ci --silent && npm run build)
}

build_image() {
    local target="$1"
    local output_tar="$2"
    local tag="$3"

    echo "==> Building lazydns ($tag) for $target"

    # Cross-compile static binary with all features
    echo "    [1/3] Cross-compiling..."
    cross build --target "$target" --profile minimal --all-features

    # Copy binary next to Dockerfile
    cp "$PROJECT_DIR/target/$target/minimal/lazydns" "$SCRIPT_DIR/lazydns"

    # Build image and export as tar
    echo "    [2/3] Building image..."
    docker build -t "lazydns:routeros-$tag" "$SCRIPT_DIR"

    echo "    [3/3] Exporting to $output_tar..."
    docker save "lazydns:routeros-$tag" > "$SCRIPT_DIR/$output_tar"
    docker rmi "lazydns:routeros-$tag" >/dev/null 2>&1 || true

    rm -f "$SCRIPT_DIR/lazydns"

    local size
    size=$(du -h "$SCRIPT_DIR/$output_tar" | cut -f1)
    echo "==> Done: $output_tar ($size)"
}

echo "lazydns RouterOS image builder"
echo ""

# Build WebUI assets once (shared by both architectures)
build_webui
echo ""

if [[ "$ARCH" == "arm64" || "$ARCH" == "all" ]]; then
    build_image "aarch64-unknown-linux-musl" "lazydns-routeros-arm64.tar" "arm64"
    echo ""
fi

if [[ "$ARCH" == "amd64" || "$ARCH" == "all" ]]; then
    build_image "x86_64-unknown-linux-musl" "lazydns-routeros-amd64.tar" "amd64"
    echo ""
fi

echo "Done. Upload .tar and config.yaml to your RouterOS device:"
echo "  scp routeros/lazydns-routeros-arm64.tar admin@<router>:/disk1/"
echo "  scp routeros/config.yaml admin@<router>:/disk1/lazydns/config/config.yaml"

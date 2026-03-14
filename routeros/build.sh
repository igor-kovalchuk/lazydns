#!/usr/bin/env bash
#
# Build lazydns distroless OCI images for MikroTik RouterOS containers.
#
# Cross-compiles a static musl binary, packages it in a scratch image,
# and exports as a single-platform .tar for RouterOS upload.
#
# Prerequisites:
#   - cross: cargo install cross  (requires Docker)
#   - Docker daemon running
#
# Usage:
#   ./routeros/build.sh minimal   # arm64 image for RB5009
#   ./routeros/build.sh full      # x86_64 image for CHR
#   ./routeros/build.sh all       # both images
#
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

MINIMAL_FEATURES="--no-default-features --features log,cron,dot"
FULL_FEATURES="--all-features"
PROFILE="${1:-all}"

# Detect Docker socket (macOS Docker Desktop)
if [ -S "$HOME/.docker/run/docker.sock" ]; then
    export DOCKER_HOST="unix://$HOME/.docker/run/docker.sock"
fi

build_webui() {
    if [ -f "$PROJECT_DIR/webui/package.json" ]; then
        echo "    Building WebUI..."
        (cd "$PROJECT_DIR/webui" && npm ci --silent && npm run build)
    fi
}

build_image() {
    local target="$1"
    local features="$2"
    local output_tar="$3"
    local tag="$4"

    echo "==> Building lazydns for $target"

    # Build WebUI assets if full features requested
    if echo "$features" | grep -q "all-features\|web-embed"; then
        build_webui
    fi

    # Cross-compile static binary
    echo "    [1/3] Cross-compiling..."
    cross build --target "$target" --profile minimal $features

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

if [[ "$PROFILE" == "minimal" || "$PROFILE" == "all" ]]; then
    build_image "aarch64-unknown-linux-musl" "$MINIMAL_FEATURES" \
        "lazydns-routeros-arm64.tar" "arm64"
    echo ""
fi

if [[ "$PROFILE" == "full" || "$PROFILE" == "all" ]]; then
    build_image "x86_64-unknown-linux-musl" "$FULL_FEATURES" \
        "lazydns-routeros-amd64.tar" "amd64"
    echo ""
fi

echo "Done. Upload .tar and config.yaml to your RouterOS device:"
echo "  scp routeros/lazydns-routeros-arm64.tar admin@<router>:/disk1/"
echo "  scp routeros/config.yaml admin@<router>:/disk1/lazydns/config/config.yaml"

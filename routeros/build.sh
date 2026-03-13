#!/usr/bin/env bash
#
# Build lazydns distroless OCI images for MikroTik RouterOS containers.
#
# Uses melange (APK builder) + apko (OCI image assembler) from Chainguard.
# Produces single-platform .tar files ready for RouterOS upload.
#
# The resulting images are truly distroless: only the static binary + config.
# No shell, no package manager, no CA bundle, no libc, no Alpine system files.
#
# Prerequisites:
#   - melange: brew install melange  OR  go install chainguard.dev/melange@latest
#   - apko:    brew install apko     OR  go install chainguard.dev/apko@latest
#   - cross:   cargo install cross   (for cross-compilation, requires Docker)
#   - Docker:  running daemon (used by both cross and melange)
#
# Usage:
#   ./routeros/build.sh minimal   # arm64 image for RB5009
#   ./routeros/build.sh full      # x86_64 image for CHR
#   ./routeros/build.sh all       # both images
#
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
WORK_DIR="$SCRIPT_DIR/.build"

# Feature sets
MINIMAL_FEATURES="--no-default-features --features log,cron,dot"
FULL_FEATURES="--all-features"

PROFILE="${1:-all}"

# Detect Docker socket (macOS Docker Desktop uses ~/.docker/run/)
if [ -S "$HOME/.docker/run/docker.sock" ]; then
    export DOCKER_HOST="unix://$HOME/.docker/run/docker.sock"
fi

cleanup() {
    rm -rf "$WORK_DIR"
}

build_image() {
    local arch="$1"
    local platform="$2"
    local features="$3"
    local melange_yaml="$4"
    local apko_yaml="$5"
    local output_tar="$6"

    echo "==> Building lazydns for $platform ($arch)"

    # Prepare clean workspace
    rm -rf "$WORK_DIR"
    mkdir -p "$WORK_DIR/packages"

    # Step 0: Generate signing keypair for APK
    echo "    [0/4] Generating melange signing key..."
    melange keygen "$WORK_DIR/melange.rsa" 2>/dev/null

    # Step 1: Cross-compile the binary
    echo "    [1/4] Cross-compiling for $platform..."
    (cd "$PROJECT_DIR" && make build-for PLATFORM="$platform" EXTRA="$features")

    # Step 2: Copy artifacts into build workspace
    echo "    [2/4] Preparing workspace..."
    cp "$PROJECT_DIR/target/bin/$platform/lazydns" "$WORK_DIR/lazydns"
    cp "$SCRIPT_DIR/config.yaml" "$WORK_DIR/config.yaml"

    # Step 3: Build APK with melange
    echo "    [3/4] Building APK with melange..."
    melange build "$SCRIPT_DIR/$melange_yaml" \
        --arch "$arch" \
        --out-dir "$WORK_DIR/packages/" \
        --workspace-dir "$WORK_DIR/melange-workspace" \
        --source-dir "$WORK_DIR/" \
        --signing-key "$WORK_DIR/melange.rsa" \
        --runner docker

    # Step 4: Build distroless OCI image with apko
    echo "    [4/4] Assembling distroless OCI image with apko..."
    apko build "$SCRIPT_DIR/$apko_yaml" \
        "lazydns:routeros-$arch" \
        "$SCRIPT_DIR/$output_tar" \
        --arch "$arch" \
        --repository-append "$WORK_DIR/packages" \
        --keyring-append "$WORK_DIR/melange.rsa.pub"

    local size bin_size
    size=$(du -h "$SCRIPT_DIR/$output_tar" | cut -f1)
    bin_size=$(du -h "$PROJECT_DIR/target/bin/$platform/lazydns" | cut -f1)
    echo "==> Built $output_tar (image: $size, binary: $bin_size)"
    echo "    Image contents: lazydns binary + config.yaml (distroless, no OS packages)"
}

# ── Main ─────────────────────────────────────────────────────────────

echo "lazydns RouterOS image builder (melange + apko)"
echo "Produces distroless single-platform OCI images for RouterOS containers"
echo ""

if [[ "$PROFILE" == "minimal" || "$PROFILE" == "all" ]]; then
    build_image "aarch64" "linux/arm64" \
        "$MINIMAL_FEATURES" \
        "melange-minimal.yaml" "apko-minimal.yaml" \
        "lazydns-routeros-arm64.tar"
    echo ""
fi

if [[ "$PROFILE" == "full" || "$PROFILE" == "all" ]]; then
    build_image "x86_64" "linux/amd64" \
        "$FULL_FEATURES" \
        "melange-full.yaml" "apko-full.yaml" \
        "lazydns-routeros-amd64.tar"
    echo ""
fi

cleanup

echo "Done. Upload .tar files to your RouterOS device:"
echo "  scp routeros/lazydns-routeros-arm64.tar admin@<router>:/disk1/"
echo "  scp routeros/lazydns-routeros-amd64.tar admin@<router>:/disk1/"

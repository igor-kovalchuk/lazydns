#!/usr/bin/env bash
# Patch entrypoint for Apple Silicon / non-KVM environments.
# Replaces "-cpu host" with "-cpu max" when KVM is not available.
set -euo pipefail

ENTRYPOINT="/routeros/entrypoint.sh"

if [ ! -e /dev/kvm ]; then
    # Replace "-cpu host" with "-cpu max" for software emulation
    sed -i 's/-cpu host/-cpu max/g' "$ENTRYPOINT"
fi

exec "$ENTRYPOINT" "$@"

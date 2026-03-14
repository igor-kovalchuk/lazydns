#!/bin/bash
# RouterOS CHR entrypoint — QEMU x86_64 launcher with user-mode networking.
#
# Uses hostfwd for port forwarding: container ports → RouterOS VM ports.
# No bridge, no DHCP, no TAP — QEMU handles everything.
set -euo pipefail

RAM="${QEMU_RAM:-512}"
CPUS="${QEMU_CPUS:-4}"
IMAGE="/routeros/chr.img"

# Port forwarding: bind on 0.0.0.0 so other containers can connect
HOSTFWD=""
HOSTFWD="${HOSTFWD},hostfwd=tcp:0.0.0.0:22-:22"
HOSTFWD="${HOSTFWD},hostfwd=tcp:0.0.0.0:80-:80"
HOSTFWD="${HOSTFWD},hostfwd=tcp:0.0.0.0:443-:443"
HOSTFWD="${HOSTFWD},hostfwd=tcp:0.0.0.0:8728-:8728"

CPU="-cpu max"
KVM_OPTS=""
if [ -e /dev/kvm ]; then
    echo "KVM available — using hardware acceleration"
    KVM_OPTS="-enable-kvm"
    CPU="-cpu host"
else
    echo "KVM not available — using software emulation"
fi

echo "Starting RouterOS CHR v${ROUTEROS_VERSION:-7.22} (x86_64)"

exec qemu-system-x86_64 \
    $CPU \
    $KVM_OPTS \
    -m "$RAM" \
    -smp "$CPUS" \
    -serial mon:stdio \
    -nographic \
    -drive file="$IMAGE",format=raw,if=virtio \
    -netdev user,id=net0${HOSTFWD} \
    -device virtio-net-pci,netdev=net0

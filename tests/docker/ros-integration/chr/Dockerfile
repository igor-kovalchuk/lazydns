# RouterOS CHR Docker image for integration testing.
# Inspired by EvilFreelancer/docker-routeros (MIT license).
#
# Uses QEMU with user-mode networking (hostfwd) — no bridge/DHCP/TAP complexity.
# x86_64 CHR is used by default — it boots fast everywhere:
#   - Apple Silicon: Docker Rosetta + QEMU x86 (~3s boot)
#   - Linux amd64 CI: QEMU with KVM (~1s boot)
#
# Build:  docker build -t routeros-chr .
# Run:    docker run --rm -p 8080:80 -p 2222:22 routeros-chr

ARG ROUTEROS_VERSION=7.22

FROM mirror.gcr.io/library/alpine:3.21

ARG ROUTEROS_VERSION

RUN apk add --no-cache \
    bash \
    qemu-system-x86_64 \
    && mkdir -p /routeros

# Download x86_64 CHR raw disk image from MikroTik CDN.
ADD https://download.mikrotik.com/routeros/${ROUTEROS_VERSION}/chr-${ROUTEROS_VERSION}.img.zip /tmp/chr.img.zip
RUN unzip -o /tmp/chr.img.zip -d /routeros/ \
    && rm /tmp/chr.img.zip \
    && mv /routeros/chr-*.img /routeros/chr.img \
    && ls -lh /routeros/chr.img

COPY entrypoint.sh /routeros/entrypoint.sh
RUN chmod +x /routeros/entrypoint.sh

EXPOSE 22 80 443 8728

ENTRYPOINT ["/routeros/entrypoint.sh"]

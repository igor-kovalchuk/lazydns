# Task: Deploy lazydns as a Container on MikroTik RouterOS v7

## Objective

Build and package lazydns as a minimal OCI container image for MikroTik RouterOS v7.22's container feature, targeting two hardware platforms:

- **CHR** (Cloud Hosted Router) — x86_64, runs in hypervisors (VMware, Hyper-V, KVM)
- **RB5009UPr+S+IN** — arm64 (Marvell Armada), 1GB RAM, 1GB NAND flash

## Constraints

### RouterOS Container Runtime
- RouterOS runs OCI containers but cannot pull from registries — images must be uploaded as `.tar` files via FTP/SFTP/USB
- Container feature requires: `/system/device-mode/update container=yes` (reboot), plus the `container` package
- Containers get networking via veth interfaces bridged to RouterOS
- Storage is limited (especially RB5009 NAND) — image size is critical
- No init system inside the container — the binary runs as PID 1
- stdout/stderr visible via `/container/log`

### Resource Budget
- **RB5009**: 1GB RAM total (RouterOS itself uses ~100-200MB), 1GB NAND — target image < 10MB, runtime RSS < 50MB
- **CHR**: resources vary by VM allocation — can afford larger feature set

### Binary Requirements
- Must be statically linked (musl) — scratch base image, no libc dependency
- Two feature profiles:
  - **Minimal** (RB5009): `--no-default-features --features "log,cron,dot"` — core DNS forwarding + cache + DoT upstream + cron for scheduled updates
  - **Full** (CHR): `--features full` — all features including web UI, metrics, admin API

## Build Tooling

Use **melange + apko** (Chainguard toolchain) instead of Dockerfile:
- **melange**: builds the pre-compiled lazydns binary into an APK package (YAML-based)
- **apko**: assembles a minimal OCI image from that APK (YAML-based, no shell, no package manager in final image)
- Both are declarative YAML, reproducible, multi-arch native, and output OCI `.tar` directly
- Produces truly distroless images: only the static binary + config, no CA bundle (rustls embeds root certs via webpki-roots), no libc, no shell, no Alpine system files

## Deliverables

### 1. Build Configuration
- `routeros/melange.yaml` — melange package definition for lazydns binary
- `routeros/apko-minimal.yaml` — apko image config for RB5009 (arm64, minimal features)
- `routeros/apko-full.yaml` — apko image config for CHR (x86_64, full features)
- `Makefile` targets: `make routeros-minimal`, `make routeros-full`, `make routeros-all`

### 2. RouterOS Configuration
- `routeros/README.md` — step-by-step setup guide:
  - Enable container mode on RouterOS
  - Upload and import the image
  - Create veth interface and bridge
  - Create the container with mounts and environment
  - Redirect DNS (dst-nat port 53 → container)
  - Verify resolution works
- `routeros/config.yaml` — lazydns config tuned for RouterOS (minimal logging, appropriate upstream servers, sensible cache size)
- `routeros/setup.rsc` — RouterOS script automating the container setup (veth, bridge, firewall rules, container creation)

### 3. Documentation
- Update `docs/en/03_INSTALLATION.md` with RouterOS container instructions
- Update `docs/en/16_CHANGELOG.md` when complete

## Verification

1. Build images for both architectures: `make routeros-all`
2. Confirm image sizes: minimal < 10MB, full < 15MB
3. Upload minimal `.tar` to RB5009, run container, query DNS — verify resolution
4. Upload full `.tar` to CHR, run container, verify web UI and metrics accessible
5. Test DNS redirect: external client queries router IP:53, gets lazydns response
6. Test persistence: reboot router, container auto-starts, DNS still works

## Out of Scope
- RouterOS scripting for dynamic container updates (pull new image)
- DoH/DoQ server termination on RouterOS (use DoT upstream only)
- Integration with RouterOS DNS static entries

# lazydns on MikroTik RouterOS

Run lazydns as a distroless container on MikroTik RouterOS v7.22+ for encrypted DNS forwarding with caching.

Images are truly distroless — they contain only the statically-linked lazydns binary. No config, no shell, no package manager, no CA bundle (rustls embeds root certificates), no libc (musl statically linked). Configuration is mounted from the router's filesystem at runtime.

## Supported Platforms

| Device | Architecture | Image |
|--------|-------------|-------|
| RB5009UPr+S+IN | arm64 (aarch64) | `lazydns-routeros-arm64.tar` |
| CHR (Cloud Hosted Router) | x86_64 | `lazydns-routeros-amd64.tar` |

Both images include all features: DNS forwarding, cache, DoT/DoH/DoQ, embedded web UI, metrics, admin API, cron. Runtime overhead of the web UI is ~0.7 MB RAM — negligible on RB5009's 1 GB.

## Prerequisites

### RouterOS
- RouterOS v7.22 or later
- Container package installed (System > Packages > download `container`)
- External storage recommended (USB drive or disk1) — internal NAND has limited write endurance
- Physical access to enable container mode (one-time setup)

### Build Host
- [cargo-make](https://github.com/sagiegurari/cargo-make) — `cargo install cargo-make`
- [cross](https://github.com/cross-rs/cross) — `cargo install cross` (requires Docker)
- Node.js/npm — for building the WebUI assets
- Docker daemon running

## Building

```bash
# Build both architectures
cargo make routeros

# Or build a single architecture
cargo make routeros-arm64    # RB5009
cargo make routeros-amd64    # CHR
```

The task graph handles dependencies automatically: `routeros-arm64` depends on `cross-arm64` which depends on `webui`. No need to build steps manually.

Output files appear in `routeros/`:
- `lazydns-routeros-arm64.tar` — for RB5009 and other arm64 RouterOS devices
- `lazydns-routeros-amd64.tar` — for CHR and other x86_64 RouterOS devices

## Deployment

### Step 1: Enable Container Mode (one-time)

```
/system/device-mode/update container=yes
```

Press the reset button on the device (or cold reboot for CHR/x86) to confirm. This is a security measure — physical access is required.

### Step 2: Upload the Image and Config

```bash
# From your build machine:
scp routeros/lazydns-routeros-arm64.tar admin@192.168.88.1:/disk1/
scp routeros/config.yaml admin@192.168.88.1:/disk1/lazydns/config/config.yaml
```

Or use Winbox: Files > drag and drop files to disk1.

The image contains only the binary — config.yaml must be uploaded to `disk1/lazydns/config/` and is mounted into the container at `/etc/lazydns/`.

### Step 3: Run the Setup Script

Upload and import the setup script:

```bash
scp routeros/setup.rsc admin@192.168.88.1:/
```

Then on the router:

```
/import file=setup.rsc
```

This creates:
- A `containers` bridge with gateway 172.17.0.1/24
- A `veth-lazydns` interface with address 172.17.0.2/24
- NAT masquerade for container internet access
- DNS redirect rules (port 53 UDP/TCP → container)
- The lazydns container with auto-start on boot

### Step 4: Verify

```bash
# From any client on the network:
dig @192.168.88.1 example.com

# On the router:
/container/print
/container/log name=lazydns
```

## Configuration

### Config

The image contains no config — you must provide `config.yaml` on the router's filesystem. A reference config is provided at `routeros/config.yaml` with:
- DNS cache (512 entries, lazy refresh)
- DoT upstreams: Cloudflare (1.1.1.1), Google (8.8.8.8), Quad9 (9.9.9.9)
- UDP + TCP listeners on port 53

The setup script mounts `disk1/lazydns/config/` to `/etc/lazydns/` inside the container.

### Environment Variables

Add environment variables via RouterOS:

```
/container/envs/add list=lazydns_env key=TZ value="America/New_York"
/container/envs/add list=lazydns_env key=LOG_LEVEL value="debug"
```

## Managing the Container

```
# Stop
/container/stop [find name=lazydns]

# Start
/container/start [find name=lazydns]

# View logs
/container/log name=lazydns

# Remove (to replace with updated image)
/container/stop [find name=lazydns]
/container/remove [find name=lazydns]
```

## Updating

1. Build a new image on your workstation
2. Upload the new .tar to the router
3. Stop and remove the old container
4. Create a new container from the new image (re-run setup.rsc or manually)

```bash
# On build machine:
make routeros-minimal
scp routeros/lazydns-routeros-arm64.tar admin@192.168.88.1:/disk1/

# On router:
/container/stop [find name=lazydns]
/container/remove [find name=lazydns]
# Wait for removal, then:
/container/add file=disk1/lazydns-routeros-arm64.tar \
    interface=veth-lazydns envlist=lazydns_env \
    root-dir=disk1/lazydns/root start-on-boot=yes \
    logging=yes hostname=lazydns name=lazydns
/container/start [find name=lazydns]
```

## Troubleshooting

### Container won't start
- Check `/container/print` for status and error messages
- Ensure the image architecture matches your device (arm64 for RB5009, x86_64 for CHR)
- Verify external storage is available: `/disk/print`

### DNS queries not reaching the container
- Check firewall rules: `/ip/firewall/nat/print`
- Verify veth is in the bridge: `/interface/bridge/port/print`
- Test directly: `dig @172.17.0.2 example.com` (from the router itself)

### Container image too large
- Use the minimal build profile for resource-constrained devices
- Ensure UPX compression ran during the build (check build output)

### No internet access from container
- Verify masquerade rule exists: `/ip/firewall/nat/print where comment=lazydns-masquerade`
- Check that the containers bridge has an IP: `/ip/address/print where interface=containers`

## Architecture

```
┌─────────────────────────────────────────────────────┐
│ RouterOS                                            │
│                                                     │
│  ┌─────────────┐   dst-nat    ┌──────────────────┐  │
│  │ Clients     │──── :53 ────>│ Container        │  │
│  │ (LAN/WAN)   │             │  lazydns :53     │  │
│  └─────────────┘             │  ┌────────────┐  │  │
│                              │  │ cache      │  │  │
│  ┌─────────────┐  masquerade │  │ forward    │──│──│──> DoT upstreams
│  │ containers  │<────────────│  │  (DoT)     │  │  │    1.1.1.1:853
│  │ bridge      │  172.17.0.1 │  └────────────┘  │  │    8.8.8.8:853
│  │ 172.17.0.1  │             │ veth-lazydns     │  │    9.9.9.9:853
│  └─────────────┘             │ 172.17.0.2       │  │
│                              └──────────────────┘  │
└─────────────────────────────────────────────────────┘
```

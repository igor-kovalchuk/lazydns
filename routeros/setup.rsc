# lazydns RouterOS Container Setup Script
#
# This script configures a lazydns DNS container on MikroTik RouterOS v7.
#
# Prerequisites:
#   1. RouterOS v7.22 or later
#   2. Container package installed (System > Packages)
#   3. Container mode enabled: /system/device-mode/update container=yes
#      (requires physical button press or cold reboot to confirm)
#   4. External storage recommended (USB or disk1)
#   5. lazydns image uploaded to disk1/ (e.g., lazydns-routeros-arm64.tar)
#   6. config.yaml uploaded to disk1/lazydns/config/config.yaml
#
# Usage:
#   Upload this script and run: /import file=setup.rsc
#
# Adjust IMAGE_FILE below to match your platform:
#   RB5009 (arm64): lazydns-routeros-arm64.tar
#   CHR (x86_64):   lazydns-routeros-amd64.tar

# ── Configuration Variables ──────────────────────────────────────────
:local imagefile "disk1/lazydns-routeros-arm64.tar"
:local containerName "lazydns"
:local vethName "veth-lazydns"
:local bridgeName "containers"
:local containerIP "172.17.0.2"
:local gatewayIP "172.17.0.1"
:local subnet "172.17.0.0/24"

# ── Container Tmpdir ─────────────────────────────────────────────────
/container/config/set tmpdir=disk1/tmp

# ── Bridge for Container Networking ──────────────────────────────────
:if ([:len [/interface/bridge/find where name=$bridgeName]] = 0) do={
    /interface/bridge/add name=$bridgeName protocol-mode=none
    :log info "Created bridge $bridgeName"
}
:if ([:len [/ip/address/find where interface=$bridgeName]] = 0) do={
    /ip/address/add address="$gatewayIP/24" interface=$bridgeName
    :log info "Assigned $gatewayIP/24 to $bridgeName"
}

# ── Virtual Ethernet Interface ───────────────────────────────────────
:if ([:len [/interface/veth/find where name=$vethName]] = 0) do={
    /interface/veth/add name=$vethName address="$containerIP/24" gateway=$gatewayIP
    :log info "Created veth $vethName with address $containerIP"
}
:if ([:len [/interface/bridge/port/find where interface=$vethName]] = 0) do={
    /interface/bridge/port/add bridge=$bridgeName interface=$vethName
    :log info "Added $vethName to bridge $bridgeName"
}

# ── Firewall: NAT for Container Internet Access ─────────────────────
:if ([:len [/ip/firewall/nat/find where comment="lazydns-masquerade"]] = 0) do={
    /ip/firewall/nat/add chain=srcnat action=masquerade \
        src-address=$subnet comment="lazydns-masquerade"
    :log info "Added masquerade rule for $subnet"
}

# ── Firewall: Redirect DNS Queries to Container ─────────────────────
:if ([:len [/ip/firewall/nat/find where comment="lazydns-dns-udp"]] = 0) do={
    /ip/firewall/nat/add chain=dstnat action=dst-nat protocol=udp \
        dst-port=53 to-addresses=$containerIP to-ports=53 \
        comment="lazydns-dns-udp"
    :log info "Added DNS UDP redirect to $containerIP"
}
:if ([:len [/ip/firewall/nat/find where comment="lazydns-dns-tcp"]] = 0) do={
    /ip/firewall/nat/add chain=dstnat action=dst-nat protocol=tcp \
        dst-port=53 to-addresses=$containerIP to-ports=53 \
        comment="lazydns-dns-tcp"
    :log info "Added DNS TCP redirect to $containerIP"
}

# ── Environment Variables ────────────────────────────────────────────
:if ([:len [/container/envs/find where list="lazydns_env" key="TZ"]] = 0) do={
    /container/envs/add list=lazydns_env key=TZ value="UTC"
}

# ── Mount: Config directory (required — image contains binary only) ──
:if ([:len [/container/mounts/find where list="lazydns_mnt"]] = 0) do={
    /container/mounts/add list=lazydns_mnt \
        src="disk1/lazydns/config" dst="/etc/lazydns"
    :log info "Added config mount disk1/lazydns/config -> /etc/lazydns"
    :log info "IMPORTANT: upload config.yaml to disk1/lazydns/config/ before starting"
}

# ── Create Container ────────────────────────────────────────────────
:if ([:len [/container/find where name=$containerName]] = 0) do={
    /container/add file=$imagefile \
        interface=$vethName \
        envlist=lazydns_env \
        mountlists=lazydns_mnt \
        root-dir="disk1/lazydns/root" \
        start-on-boot=yes \
        logging=yes \
        hostname=$containerName \
        name=$containerName
    :log info "Created container $containerName from $imagefile"
    :delay 5s
} else={
    :log info "Container $containerName already exists"
}

# ── Start Container ─────────────────────────────────────────────────
:local cid [/container/find where name=$containerName]
:if ([:len $cid] > 0) do={
    :local status [/container/get $cid status]
    :if ($status != "running") do={
        /container/start $cid
        :log info "Starting container $containerName"
        :delay 3s
    }
}

# ── Verify ───────────────────────────────────────────────────────────
/container/print where name=$containerName
:log info "lazydns container setup complete. Test with: dig @$gatewayIP example.com"

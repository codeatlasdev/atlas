---
name: atlas-infra
description: Manage CodeAtlas Proxmox VMs with the atlas infra commands (status, list, create, start, stop, destroy) on the internal 10.99.201.0/24 network. Use when the user asks to create, start, stop, list, or destroy a dev VM, check Proxmox host capacity, or pick a free IP for a VM. Needs WARP connected (see the warp skill).
metadata:
  version: "3.0.0"
---

# atlas infra

Proxmox VM management for CodeAtlas internal infrastructure. VMs live on `10.99.201.0/24` and are only reachable through Cloudflare WARP; see the `warp` skill if the host does not answer.

## Prerequisites

1. WARP connected to the `codeatlas` Zero Trust org.
2. `PROXMOX_TOKEN` set, for example `root@pam!atlas=<token-secret>` (required; atlas errors without it). `PROXMOX_HOST` defaults to `10.99.201.225`, set it only to override.
3. Run the commands from inside the atlas repository checkout: the VM registry is `infra/vms.json`, found by walking up from the current directory to the workspace `Cargo.toml` (falls back to the current directory).

Token: Proxmox UI (`https://10.99.201.225:8006`), Datacenter, Permissions, API Tokens, Add (user `root@pam`, token ID `atlas`). Never print or commit the secret.

## Commands

```bash
atlas infra status                 # host CPU/RAM and VM table
atlas infra list [--running]       # VMs, optionally only running ones
atlas infra create <name> [--cores 2] [--memory 2048] [--ip 10.99.201.X] [--tags dev,backend]
atlas infra start <vmid>
atlas infra stop <vmid>            # graceful shutdown
atlas infra destroy <vmid> [--yes] # permanent; --yes skips the prompt
```

Defaults: `--cores 2`, `--memory 2048` (MB). `--ip` and `--tags` only affect the registry.

## Rules

- `destroy` is irreversible. Run it with `--yes` only after the user named that exact VM; confirm the name with `atlas infra list` first.
- Use IPs from `10.99.201.10` upward and avoid `.225` (the Proxmox host). Check `atlas infra list` for taken IPs before `create`.
- `create` and `destroy` rewrite `infra/vms.json`; commit it so the team sees the change:
  ```bash
  git add infra/vms.json && git commit -m "infra: update VM registry"
  ```

## Workflows

New dev VM:

```bash
atlas infra status                                   # headroom
atlas infra create dev-<name> --cores 4 --memory 4096 --ip 10.99.201.X --tags dev
atlas infra start <vmid>
ssh root@10.99.201.X
```

Teardown:

```bash
atlas infra list --running
atlas infra destroy <vmid> --yes
git add infra/vms.json && git commit -m "infra: destroy dev-<name>"
```

## Troubleshooting

| Symptom | Fix |
|---|---|
| `PROXMOX_TOKEN not set` | Export it (shell rc), see Prerequisites |
| Timeout or no route to host | WARP is off or enrolled in the wrong team: `warp` skill |
| 401/403 from Proxmox | Token expired or wrong ID; recreate it in the UI |

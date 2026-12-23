---
name: warp
description: Set up and troubleshoot Cloudflare WARP for the CodeAtlas internal network 10.99.201.0/24 (Proxmox host, dev VMs). Use when a 10.99.201.x address or the Proxmox UI is unreachable, when ssh to an internal VM times out, when WARP is connected but access fails, or when setting up WARP for the first time.
metadata:
  version: "3.0.0"
---

# Cloudflare WARP: CodeAtlas internal network

WARP gives a device (Mac, Linux, iOS, Android) access to `10.99.201.0/24`, the internal Proxmox network where CodeAtlas VMs live. No VPN config files and no port forwarding.

## Set up (once)

```bash
brew install --cask cloudflare-warp     # macOS
```

iOS/Android: install "Cloudflare One Agent" from the store. Then:

1. Open the WARP app.
2. Preferences, Account, Login with Cloudflare Zero Trust.
3. Team name: `codeatlas`.
4. Authenticate with your `@codeatlas.com.br` Google account.

Connect by toggling WARP on. No route configuration is needed.

## What becomes reachable

| Resource | Address |
|---|---|
| Proxmox host | `10.99.201.225` (ssh, web UI on `:8006`) |
| Any VM | `10.99.201.x`, any port |

```bash
ssh root@10.99.201.225
open https://10.99.201.225:8006
```

## Diagnose

Start with a reachability test, then follow the first row that matches:

```bash
ping -c 2 10.99.201.225          # or: nc -vz 10.99.201.225 22
```

| Symptom | Fix |
|---|---|
| No answer at all | Confirm WARP is toggled on; toggle off and on |
| Connected but still no access | Probably enrolled in a personal team: Preferences, Account must show team `codeatlas` and a `@codeatlas.com.br` account. Log out and log in again via Zero Trust |
| Login loop or cannot authenticate | Use the `@codeatlas.com.br` Google SSO account. On a managed device, ask the team for the enrollment certificate |
| Works for ping, `atlas infra` fails | Not a network problem: check `PROXMOX_TOKEN` (see the `atlas-infra` skill) |

An agent cannot toggle or log in to WARP for the user; report which row matches and what the user should do.

---
name: warp-access
description: Connect to the CodeAtlas internal network from anywhere using Cloudflare WARP
version: 1.0.0
---

# warp-access

All internal servers (`10.99.201.0/24`) are accessible from anywhere via Cloudflare WARP.

## Setup

1. Install WARP:
   ```bash
   brew install --cask cloudflare-warp   # macOS
   # iOS/Android: "Cloudflare One Agent" on App Store / Play Store
   ```

2. Open the WARP app → **Preferences → Account → Login with Cloudflare Zero Trust**
   - Team name: `codeatlas`
   - Authenticate with your `@codeatlas.com.br` email

3. Connect WARP.

## Access

Once connected, reach any internal resource directly:

```bash
ssh root@10.99.201.225          # Proxmox host
https://10.99.201.225:8006      # Proxmox UI
ssh root@10.99.201.X            # any VM on the network
```

## Troubleshooting

**Can't reach 10.99.201.x** — confirm WARP is connected and enrolled in `codeatlas` (not a personal account).

**WARP connected but still no access** — check `WARP → Preferences → Account` shows your `@codeatlas.com.br` email.

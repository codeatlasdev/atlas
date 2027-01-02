---
title: "Local URLs without port numbers"
description: "Portless URLs on localhost: a name for every service (`http://api.shop.localhost`), the local proxy, automatic ports, `${api.url}`, HTTPS, a phone on the same Wi-Fi, and what to do when a port is already in use."
---

# Local URLs without port numbers

Every service Atlas runs has a name that does not change: `http://api.shop.localhost`. You never pick a port, remember one, or fix a collision between two copies of the project.

```yaml
name: shop
primary: web
services:
  api:
    command: bun run dev:api
    port: auto
  web:
    command: bun run dev:web
    port: auto
    env:
      VITE_API_URL: ${api.url}
```

```bash
atlas dev --detach
atlas dev url web     # http://shop.localhost:7980
atlas dev url api     # http://api.shop.localhost:7980
```

Three things work together: a **name** for each service, a **port** Atlas picks, and a **proxy** that connects them.

## The name

| Service | Address |
|---|---|
| any service | `<service>.<project>.localhost` |
| the `primary` one | `<project>.localhost` |
| in a git worktree called `coral` | `<service>.<project>--coral.localhost` |
| with `host: guide` | `guide.<project>.localhost` |

Two copies of the project never share a name, so two agents can test at the same time. Browsers send every `*.localhost` name to this computer: nothing is written to `/etc/hosts`. Full rules: [Hostnames](configuration.md#hostnames).

**Why there is a `:7980` at the end.** Port 80 needs special permission on most systems, and Atlas never asks for `sudo`. Where a normal user may listen on port 80, the address has no number at all. Do not guess it: `atlas dev url <service>` always prints the right one. `ATLAS_PROXY_PORT` picks another.

## The port

`port: auto` leases each copy of the project a port between 20000 and 29999 and keeps it until that copy is deleted. The service reads it from `PORT`.

- Vite, Astro, Angular, Expo, Wrangler and others that ignore `PORT` get the right flag added when the command is a plain call.
- In a compound command (`cd web && vite`), write it yourself: `cd web && vite --port ${self.port}`.
- A server with a variable of its own: `port_env: API_PORT`.

Use a fixed number only when something outside Atlas must know it, such as a compose file or a sign-in redirect. Details: [Automatic ports](configuration.md#automatic-ports).

## One service calling another

Never write another service's port. Use a reference, in `env:`, `command:`, `health:` or `open_url:`:

| Write | You get | For |
|---|---|---|
| `${api.url}` | `http://api.shop.localhost:7980` | a browser, a test, a person |
| `${api.internal_url}` | `http://127.0.0.1:20441` | one server calling another |
| `${api.port}` | `20441` | a connection string |
| `${self.port}` | the port of this same service | its own `health:` or flags |

Every service also receives `ATLAS_URL_API`, `ATLAS_URL_WEB` and so on. A file that still has numbers: `atlas config migrate --dry-run` shows what would change, without the flag it changes it.

## The proxy

`atlas dev` starts one proxy for the whole computer and stops it when nobody uses it. You do not install or configure it.

- **Hot reload works**: WebSockets go through.
- **A page opened during a restart waits** for the service, up to 30 seconds, instead of failing.
- **A failure explains itself**: the answer says which service is down, its last log lines and what to do. Programs get JSON, browsers a page.
- **A heavy service can sleep**: `autostart: on_request` starts it on the first visit, and `idle_stop: 900` stops it after 15 quiet minutes.
- **Requests are logged** in `.logs/proxy-<service>.log`.
- `http://atlas.localhost:7980` lists everything being served.

Turn it off with `proxy: false` in `atlas.yaml`, or `ATLAS_PROXY=0` for one run: addresses go back to `http://localhost:<port>`.

## HTTPS

```bash
atlas dev proxy trust
```

Run it once per computer. It asks for your password, because it tells the system to trust a certificate made on this computer and valid only for `localhost`. From then on the addresses are `https://`. An agent cannot do this step for you.

## Your phone, and people outside

- **A phone on the same Wi-Fi:** `atlas dev proxy start --lan`, then open `http://web-shop.local` on the phone. Anyone on that network can open it too.
- **A public address**, for a webhook or a reviewer: `atlas dev share web` gives an `https://….trycloudflare.com` link while it runs. An agent may do it only when `atlas.yaml` has `agents: { share: allow }`.

## Something Atlas does not run

A container's panel, a Storybook you started by hand:

```yaml
routes:
  mailpit: 8025      # http://mailpit.shop.localhost:7980
```

Outside any project: `atlas dev proxy alias storybook 6006`.

## When it does not work

| What you see | Why | Do |
|---|---|---|
| `port 3000 held by PID …` or `EADDRINUSE` | a fixed port, already taken | change it to `port: auto` |
| `atlas dev url` prints `http://localhost:…` | nothing is running, or the proxy is off | `atlas dev --detach`, and look for `proxy: false` |
| `502` | the service is not answering | read the page: it has the last log lines |
| `404 not_found` from the proxy | no service has that name | `atlas dev proxy status` lists the names |
| `508 loop_detected` | the dev server forwards to another service and keeps the old name | `changeOrigin: true` in its proxy settings |
| "Blocked request. This host is not allowed" | the server has a list of allowed names | allow `.localhost` in it |
| A program does not find `*.localhost` | it does not resolve these names as browsers do | use `${api.internal_url}` |

Every command and flag: [`atlas dev proxy`](cli.md#atlas-dev-proxy).

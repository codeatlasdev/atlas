---
description: Never start the interactive atlas dev stack from a tool; use the atlas MCP tools.
condition: '(?m)^\s*(?:\S*/)?atlas\s+dev(?!\s+--(?:status|ci|headless|help)\b)'
scope: ['tool:bash']
interruptMode: always
---
`atlas dev` is an interactive TUI the user starts. Do not run it. Use atlas_status / atlas_logs / atlas_restart_service / atlas_wait_ready (MCP), or `atlas dev --status`. If the stack is down, start it with atlas_up (MCP).

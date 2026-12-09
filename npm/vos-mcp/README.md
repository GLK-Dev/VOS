# `@glk-dev/vos-mcp`

Zero-dependency `npx` MCP wrapper for **VOS — Local-First Project Memory OS (`v4.0.0`)**.

## Quick Start

1. Install the standalone `vos` binary once:

```bash
# macOS / Linux
curl -fsSL https://raw.githubusercontent.com/GLK-Dev/VOS/main/install/install.sh | sh
```

```powershell
# Windows PowerShell
irm https://raw.githubusercontent.com/GLK-Dev/VOS/main/install/install.ps1 | iex
```

2. Connect Claude Desktop, Cursor, Windsurf, Gemini CLI, or Antigravity via `npx`:

```json
{
  "mcpServers": {
    "vos": {
      "command": "npx",
      "args": ["-y", "@glk-dev/vos-mcp", "--profile", "core"]
    }
  }
}
```

Or serve over **Streamable HTTP (`POST /mcp`)**:

```bash
npx -y @glk-dev/vos-mcp --http 127.0.0.1:4174 --token "$VOS_MCP_TOKEN"
```
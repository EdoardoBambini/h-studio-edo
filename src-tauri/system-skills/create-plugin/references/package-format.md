# Portable hStudio plugin package

Use a marketplace folder with a local plugin package, for example:

```text
my-marketplace/
  .agents/plugins/marketplace.json
  plugins/workspace-helper/
    plugin.json
    mcp.json
    skills/workspace-review/SKILL.md
    assets/icon.png
    LICENSE
```

The marketplace file:

```json
{
  "name": "workspace-tools",
  "plugins": [
    {"name": "workspace-helper", "source": {"source": "local", "path": "./plugins/workspace-helper"}}
  ]
}
```

The plugin's `plugin.json`:

```json
{
  "name": "workspace-helper",
  "version": "1.0.0",
  "description": "Review the workspace with documented project checks",
  "extensions": {
    "com.openai": {
      "interface": {
        "displayName": "Workspace helper",
        "shortDescription": "Project checks and review instructions"
      }
    }
  }
}
```

For an instruction-only plugin, omit `mcp.json` and include at least one valid skill. For actual tools, add an `mcp.json` with a `mcpServers` object whose HTTP URL or stdio command is verified against the real server documentation. Do not copy an example endpoint as a working service. Remote HTTP requires HTTPS; localhost may use HTTP. Legacy SSE transports are not supported.

A skill's folder contains `SKILL.md` with YAML `name` and `description` frontmatter. Name the directory after its lowercase, hyphenated skill name (up to 64 characters). Supporting resources stay inside that folder.

Paths must stay within the package. Exclude credentials, dependency trees, build outputs and unrelated files. Add real icons only when available and licensed for use; publishing metadata should describe actual contents. Read `references/marketplaces.md` for optional presentation fields, compatibility formats and limits before using them.

To install, add the marketplace root or `.agents/plugins/marketplace.json` through Extensions settings. hStudio reads the catalog automatically; open the plugin and review installation. Installing the plugin does not sign into external services.

---
name: create-plugin
description: Create or improve a portable hStudio plugin that bundles reusable skills and MCP tool connections, with reviewed packaging and setup.
---

# Create a plugin

Build a reviewable plugin folder for hStudio. A plugin packages skills and/or MCP configuration; it does not itself grant account access or add executable tools to this chat.

1. Establish the task, intended users, services, supported systems and whether instructions alone are sufficient. Prefer a skill for an instruction-only workflow. Use a plugin when several skills belong together or real MCP tools are needed.
2. Inspect existing project conventions and any upstream MCP documentation needed. Reuse an existing MCP server when it provides the required operations. Never invent endpoints, commands, credentials or OAuth client registrations. Explain any service dependency that is not portable to hStudio.
3. Read `references/package-format.md` before creating the package. Use `references/marketplaces.md` for the exact catalog schema or import flow, and `references/integrations.md` for transport, authorization and tool-discovery behavior.
4. Create the files in the project or another folder agreed with the user. Follow normal read/write/terminal approval rules. Keep names, descriptions and icons consistent. Link supporting skill resources and keep the main instructions concise; use the Create skill system skill when appropriate.
5. Include only the skills and MCP connections required. Use HTTPS for remote MCP endpoints, or a reviewed stdio command with explicit arguments and portable paths. Document required environment variables and per-user setup without embedding secrets. Do not silently install software, start commands, authorize accounts or import the plugin.
6. Validate JSON, package-relative paths and referenced files. Review every MCP command, URL and credential placeholder against its documentation. Check that skills have valid frontmatter and that the package contains portable features hStudio supports. Run a representative test only within the user's authorization; report untested OS or account dependencies honestly.
7. Explain how to add the local marketplace in Extensions settings and install the plugin through hStudio's review flow. Package creation, installation and account sign-in are separate actions; do not report installation or access as complete without confirmation from the app.

hStudio imports portable skills and MCP configuration. It does not execute plugin lifecycle hooks or automatically implement hosted ChatGPT apps, slash commands or bundled agent definitions. Do not promise those capabilities.

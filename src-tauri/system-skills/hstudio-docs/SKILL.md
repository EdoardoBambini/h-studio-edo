---
name: hstudio-docs
description: Explain or troubleshoot hStudio using the offline documentation bundled with this app version.
---

# hStudio documentation

Use the documentation shipped with this build before relying on memory or online material. The app version is included in each loaded resource. These documents describe the current version, not a promise that a particular machine has completed setup.

Load only the resource needed with `load_skill`, this skill ID and the relative resource name:

- `references/user-manual.md`: first setup, pages and everyday use.
- `references/agent.md`: chat tools, approvals, skills, token estimates and compaction.
- `references/integrations.md`: plugins, MCP transports and account setup.
- `references/marketplaces.md`: custom catalogs, package formats and installation requirements.
- `references/profiles.md`: model settings, variants, auxiliaries, metadata and inference settings.
- `references/connections.md`: local and network harness connections in Home → API access.
- `references/chat-remote.md`: chat sharing, pairing and remote access.
- `references/services.md`: normal provider and Provider before login.
- `references/startup-access.md`: OS startup, encryption and filesystem limitations.

Start from the user's actual task and platform. Explain the relevant controls and steps. Distinguish documented behavior from measured machine state. Use existing diagnostic tools or ask for the exact error when the documentation alone cannot establish the cause. Do not claim a setting is active, a service is installed or a model is accessible merely because the guide describes it.

For a task-specific answer, cite the document/section used. The user manual is available in the app's Help page. Use online sources only if the bundled guide does not cover the question or a current external service detail needs verification, and follow the chat's Internet permissions.

When intentionally linking a control, use an explicit Markdown link such as `[Settings](hstudio://page/settings)` or `[Image generation](hstudio://skill/builtin%3Aimage-generation)`. See `references/agent.md` for reference syntax. Ordinary mentions stay plain text; do not invent object IDs.

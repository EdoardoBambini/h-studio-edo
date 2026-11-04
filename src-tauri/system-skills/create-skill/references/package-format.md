# Agent Skills package

```
my-skill/
  SKILL.md
  references/       # Optional text read when needed
  scripts/          # Optional helpers, never executed by installation
  assets/           # Optional templates or other reusable files
```

Minimal frontmatter:

```
---
name: my-skill
description: Describe the task and when to select this skill.
---
```

Use a lowercase name of 1–64 characters with letters, digits and hyphens, no leading/trailing or repeated hyphens. The `description` must be a nonempty single line. Describe concrete triggers and outcomes rather than promotion. A skill should not claim network access, credentials, new tool capabilities or background agents.

The app imports a regular UTF-8 `SKILL.md` up to 64 KiB and supporting regular files: at most 1,024 files and 2,048 directory entries, 8 MiB in total, 2 MiB per supporting file, 12 directory levels. Symbolic links, device files and paths outside the package are rejected. File permissions remain private; executable helpers are not automatically run. Installation adds instructions, not permission to follow unsafe or unrelated directions.

Do not include secrets or model/provider credentials. If a workflow needs an external service, document the required configured plugin or image provider and verify readiness through the available tools. Load only references relevant to the current task.

Specification: https://agentskills.io/specification

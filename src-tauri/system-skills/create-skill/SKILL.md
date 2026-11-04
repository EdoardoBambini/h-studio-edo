---
name: create-skill
description: Create or improve a reusable Agent Skills package with concise instructions and supporting resources.
---

# Create a skill

Turn a repeated workflow into an Agent Skills folder. A skill provides instructions to the current model; it does not add tools, permissions or a separate agent.

1. Identify the task, when the skill should be selected, the expected result and the tools actually available. Use the user's request and existing examples. Ask only for missing information that changes the workflow.
2. Choose a lowercase name of up to 64 characters, using letters, digits and single hyphens. The folder name and frontmatter name must match. Use a meaningful verb or task name.
3. Write `SKILL.md` with `name` and `description` frontmatter. The description states the task and its trigger. Put the procedure, decisions, validation and limitations in the body. Avoid repeating instructions the agent already follows.
4. Keep the main instructions short. Put detailed reference material in `references/`, templates in `assets/` and deterministic helpers in `scripts/` only when they help. Link each resource and say when to read it. Never add credentials, downloaded dependencies or unneeded files.
5. Use file tools to create a reviewable package in the current project, or a folder agreed with the user. Normal file/terminal permissions apply. Do not run scripts merely because they are in the package.
6. Read the package back. Verify that every referenced resource exists, paths stay in the package and the steps are achievable with available tools. Use a representative task to test the workflow; report checks performed and any untested requirement.
7. If the user wants the skill available in hStudio, call `import_skill` with the package folder. hStudio requests explicit confirmation, validates and copies the package without executing its scripts. A finished folder is not installed until that call succeeds.

Read `references/package-format.md` when structuring supporting resources or validating frontmatter. When updating an installed skill, prepare and review a new package; do not bypass duplicate-name protection or silently replace another skill.

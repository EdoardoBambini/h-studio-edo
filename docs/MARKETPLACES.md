# Marketplaces

hStudio subscribes to catalogs separately from installed models, plugins and skills. Adding a catalog or its automatic background checks download metadata; it does not run a server, install a package, execute a script or authorize an account. Install the individual item after reviewing its source and configuration. Disabling or removing a source retains installed items.

The built-in sources are:

- **Hugging Face**: public GGUF and image generation repositories. Open a repository and choose a file. The download queue handles pause, resume and verification of the files required by that choice.
- **MCP Registry**: public MCP server metadata, including supported HTTPS endpoints and version-pinned npm packages. Registry publication does not grant trust. Review the command or endpoint and configure the required credentials separately.
- **OpenAI public plugins**: the public [`openai/plugins`](https://github.com/openai/plugins) repository. Portable skills and MCP configuration are supported. Packages that require ChatGPT-hosted app connections are marked incompatible; hStudio cannot supply those hosted services.
- **OpenAI community plugins**: the public [`openai/community-plugins`](https://github.com/openai/community-plugins) repository. Package licenses and supporting files are preserved. Hooks, agents and command registration are not executed or imported.
- **OpenAI public skills**: the curated folders in [`openai/skills`](https://github.com/openai/skills). This upstream repository is deprecated in favor of plugin examples; its existing public skills remain available. Each skill has its own license, which is preserved with the installed package. Neither catalog represents the full ChatGPT or Codex plugin directory.

A plugin may contain several MCP connections and skills. Installation saves the reviewed MCP configuration and copies the skill packages; it does not start those connections or complete service sign-in. Use the installed connection's controls to connect and, if required, authenticate. Imported scripts are ordinary skill resources and run only through the chat's tool permission policy.

Installed public connections keep their reviewed endpoint or command. Their credentials dialog accepts an HTTP bearer token and the environment variables or headers declared by the package or MCP Registry. Saved values are not displayed; leave a field unchanged to keep it, or clear it explicitly. Updating credentials disconnects the previous connection and clears its previous browser sign-in. Packages requiring other substitutions, such as `${API_KEY}` inside a recipe, or custom command arguments are marked as requiring manual setup before installation.

## Add a source

Choose **Add → Marketplace** in Models, Skills or Plugins, then enter a name and a location. Existing sources are managed by the settings button beside search; Models separates Folders and Marketplaces into tabs. Supported locations:

- A GitHub repository URL or `owner/repository` slug, optionally a `tree/<branch>/<path>` or `blob/<branch>/<manifest>` URL. GitHub packages are pinned to the resolved commit during refresh; installation downloads only the selected package's files and source license notices. The repository's default examples use `main`; specify another branch or tag in the URL when needed. Branch names containing `/` are currently unsupported. A skill source discovers `skills/.curated`, then `skills`, then skill folders at the selected root.
- A public HTTPS URL containing an hStudio JSON manifest.
- An absolute local file or directory path, or local `file:` URL. A directory is checked for `.agents/plugins/marketplace.json`, `.claude-plugin/marketplace.json`, then `marketplace.json`.

Catalog refresh uses public downloads without authentication or redirects. Remote addresses must resolve to public internet addresses; local catalogs use the explicit local path instead. Source credentials and private Git repositories are not supported. Use a local checkout for a private marketplace.

GitHub files within one refresh share a DNS-validated HTTP client and connection pool. A network or HTTP failure aborts the refresh and retains the previous snapshot; it is never saved as a plugin compatibility limitation.

Refreshing a catalog does not prevent dismissing its settings. The refresh can finish in the background; quitting the process that owns it cancels the network read before shutdown drains pending operations. A refresh has a 90-second deadline and retains the previous catalog on failure. For GitHub catalogs, an unchanged commit reuses the complete cache when its metadata schema is current, without downloading each entry's instructions and icons again.

Refresh updates the catalog snapshot. It does not upgrade installed packages. A changed package must be reviewed again before installation. Installation rejects a stale review, disabled source, changed local package, missing checksum or unsafe package path.

## Order and automatic checks

Drag a source card to set the discovery order for that catalog type. Keyboard
users can focus a card, press Space, use the arrow keys, and press Enter to save
or Escape to cancel. The order is saved and applies to search results too, including
the built-in Hugging Face source. Results appear as each source replies; a slow
or failed marketplace does not hold back ready entries. Entries retain their
relevance order within each source. Installed extension packages keep their source identity when the
source is disabled or removed; unknown sources follow the current sources.

Opening catalog settings and returning to the window check source metadata
automatically. Browsing also checks whether a source cache is stale. A successful
cache is reused for 15 minutes; transient failures use increasing retry delays.
Concurrent requests for one source share a refresh, and a failed refresh retains
the previous cache. Settings can be closed during these reads. Actual changes to
a source or installation still wait for their operation to complete. A stale
reorder request reloads the source list instead of overwriting a concurrent edit.

## Standard plugin marketplace

hStudio reads the documented [OpenAI plugin marketplace format](https://developers.openai.com/plugins/build/plugins), using `.agents/plugins/marketplace.json` and `.codex-plugin/plugin.json`. The compatible `.claude-plugin/plugin.json` manifest is also recognized. Paths in marketplace entries are resolved from the repository root, not the `.agents/plugins` directory.

```json
{
  "name": "team-tools",
  "interface": { "displayName": "Team tools" },
  "plugins": [
    {
      "name": "workspace-helper",
      "source": { "source": "local", "path": "./plugins/workspace-helper" }
    }
  ]
}
```

The plugin folder can contain:

```text
plugins/workspace-helper/
  .codex-plugin/plugin.json
  .mcp.json
  skills/review-workspace/SKILL.md
  skills/review-workspace/LICENSE.txt
  assets/icon.png
  LICENSE
```

Example plugin manifest:

```json
{
  "name": "workspace-helper",
  "version": "1.0.0",
  "description": "Review workspace changes.",
  "license": "MIT",
  "skills": "./skills",
  "mcpServers": "./.mcp.json",
  "interface": { "displayName": "Workspace helper", "logo": "./assets/icon.png" }
}
```

Example MCP configuration:

```json
{
  "mcpServers": {
    "workspace": { "type": "http", "url": "https://example.com/mcp" }
  }
}
```

Portable Agent Plugins can use root `plugin.json`, root `mcp.json`, and `skills/`. Root identity and components remain canonical. OpenAI presentation and hosted-app mappings are read from `extensions["com.openai"]`; an inline object replaces the separate `.codex-plugin/plugin.json` overlay rather than merging with it. Existing `.codex-plugin` and `.claude-plugin` manifests are also supported. Details distinguish bundled MCP connections and skills from registered ChatGPT app mappings, which do not provide a portable endpoint. Publisher, category, capabilities and policy links are displayed only when supplied by the package.

Supported connections are Streamable HTTP and stdio. Local scripts can use `${CLAUDE_PLUGIN_ROOT}`, `${CODEX_PLUGIN_ROOT}` or `${PLUGIN_ROOT}` for their package root. Relative `./` command arguments and working directories stay within the installed package. Public manifests must not embed API keys or other credentials; configure those in the installed connection. Unsupported transports, hosted-only apps and nonportable configuration are identified in the catalog.

Skill frontmatter and `agents/openai.yaml` presentation fields use YAML scalar syntax, including quoted and multiline descriptions. Metadata is limited to 64 KiB (32 KiB for presentation files), with bounded nesting and parsing work. Aliases, anchors, merge keys, custom tags, includes and interpolation are not supported; metadata never reads other files or environment values.

PNG, JPEG and WebP icons are copied into bounded image data URLs. SVG icons and remote image URLs are not executed or loaded. A generic icon is used when the package has no supported image.

Skill presentation also reads `interface.display_name`, `short_description`,
`icon_small` and `icon_large` from `agents/openai.yaml` when present. These labels
do not replace the skill's routing name or full description. Skill instructions
and package README content are loaded only when opening details, rather than
included in every catalog listing.

## hStudio manifest, version 1

Use this format for a custom model, plugin or skill catalog. The source's selected content type determines which entries are displayed. Entry IDs must be unique within that source.

```json
{
  "schemaVersion": 1,
  "entries": [
    {
      "id": "example-model-q4",
      "kind": "models",
      "name": "Example model Q4",
      "version": "1.0.0",
      "model": {
        "url": "https://downloads.example.com/example-q4.gguf",
        "sha256": "REPLACE_WITH_64_HEXADECIMAL_CHARACTERS",
        "fileName": "example-q4.gguf",
        "sizeBytes": 4294967296
      }
    },
    {
      "id": "review-workspace",
      "kind": "skills",
      "name": "Review workspace",
      "description": "Review changes against the project's conventions.",
      "license": "MIT",
      "package": {
        "url": "https://downloads.example.com/review-workspace.zip",
        "sha256": "REPLACE_WITH_64_HEXADECIMAL_CHARACTERS",
        "path": "review-workspace"
      }
    },
    {
      "id": "team-tools",
      "kind": "plugins",
      "name": "Team tools",
      "package": {
        "url": "https://downloads.example.com/team-tools.zip",
        "sha256": "REPLACE_WITH_64_HEXADECIMAL_CHARACTERS",
        "path": "team-tools"
      },
      "skills": ["skills/review-workspace"],
      "mcpServers": {
        "team": { "type": "http", "url": "https://tools.example.com/mcp" }
      }
    }
  ]
}
```

Replace the example checksums with the SHA-256 of each exact download. A direct
model download uses one `.gguf` filename and requires a positive `sizeBytes`.
Entries without a valid size remain visible with an explanation and cannot be
downloaded.

To list an image model from Hugging Face, use
`"model": {"imageRepository": "publisher/repository"}` in the entry. Opening it
uses the same file selection and package verification as Hugging Face search.
Hugging Face supplies the file sizes and checksums for that package.

A skill ZIP must contain `SKILL.md` at the selected package root. `package.path` selects a directory inside the ZIP; omit it if the package is at the archive root. Plugin skill paths are relative to the selected package root. A plugin containing only an HTTPS MCP configuration can omit `package` and `skills`.

A local manifest can use a local package directory relative to its own folder instead of `url` and `sha256`:

```json
{
  "schemaVersion": 1,
  "entries": [
    {
      "id": "local-review",
      "kind": "skills",
      "name": "Local review",
      "package": { "path": "./skills/local-review" }
    }
  ]
}
```

Local package contents are fingerprinted during refresh and checked again at installation. Absolute paths, `..` traversal and links that leave the source are rejected.

## Limits and persistence

- Up to 32 sources, 512 entries per cached source and 512 installation receipts.
- Manifest responses: 2 MiB; GitHub tree metadata: 8 MiB.
- Package ZIP downloads: 64 MiB compressed; selected packages: 32 MiB expanded, 2,048 files and 8 MiB per file.
- Individual imported skills allow 1,024 files, 8 MiB total and 2 MiB per file.
- Symlinks, archive traversal and unsupported special files are rejected. Package licenses and notices are preserved. No package installation runs lifecycle scripts, hooks or a shell.

Source configuration, snapshots, installation receipts and package caches are private files under hStudio's data directory. Completed installation receipts are checked against the actual connection and skill files, so removing an installed skill makes it available to install again. Catalog removal never removes models, connections or skill data.

Installed packages retain their source identity when a marketplace is disabled or removed. Uninstall removes receipt-owned MCP connections, their credentials, imported skills and the selected package cache; it does not remove unrelated connections or independently replaced skills with the same name. Private ownership markers are excluded from manual skill import and user-facing package contents. Disabling a package preserves its files and credentials.

---
name: image-generation
description: Generate an image through the image provider configured in hStudio, then show the actual saved result.
---

# Generate an image

This skill uses a separate image-generation provider. A text model or these instructions alone cannot generate an image file. Use `generate_image` only when it appears in the available tools. If it is missing, ask the user to configure Image generation in Skills, or enable Skills and Internet when an external provider requires them. Never ask for API keys in chat or claim a backend is configured without evidence.

1. Turn the user's request into a concrete visual prompt: subject, composition, style, lighting, palette and required text. Preserve constraints and reference the user's intended use. Avoid unnecessary clarification when a reasonable result can be generated directly.
2. Call `generate_image` with the prompt and, when useful, a supported size. Ask mode confirms each generation; Full access uses the already configured provider. The configured service receives the prompt and may charge according to its own plan.
3. Wait for the actual result. Do not claim success or describe an image while the request is pending. If it fails, explain the returned error and do not invent an artifact or silently retry a paid generation.
4. The result includes a saved artifact ID and a `hstudio-artifact:` URL. Show the real image with Markdown, for example `![Requested image](hstudio-artifact:RETURNED-UUID)`. Use the returned URL exactly; never invent IDs or embed base64 in the conversation.
5. Describe the result only as far as supported by the actual artifact and tool response. If the user requests revision, issue a new generation with the revised prompt; this backend supports text-to-image generation, not image editing or visual inspection unless separate tools provide them.

Image settings and credentials belong to the app, not the skill. Do not run unrelated local commands, install a different generator or send private files to the provider without the user's instruction.

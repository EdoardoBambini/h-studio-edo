---
name: image-generation
description: Generate an image through the local image configuration or remote image endpoint selected in Skills, then show the saved result.
---

# Generate an image

Use `generate_image` when the user asks for a new image or a visual variation that can be described in a text prompt. It uses the local image configuration or remote endpoint chosen in Skills, independently of the text model answering the chat. These instructions cannot generate an image file by themselves.

1. Turn the request into a concrete visual prompt with the subject, composition, style, lighting, palette and any exact text. Preserve the user's constraints and intended use. Generate directly when reasonable assumptions are sufficient.
2. Call `generate_image` only when it appears among the available tools. Provide the prompt. Omit width and height to use the configured default size unless the user requests another size. The app applies the chat's normal approval policy. A remote endpoint receives the prompt and may charge for generation.
3. Wait for the actual result. Progress for local generation may include steps and previews; a remote endpoint may provide no percentage. Do not claim success, invent a preview or describe a finished image while the request is pending.
4. The tool automatically attaches its saved result to the conversation. Do not call `attach_file` for it. If you refer to the image in Markdown, use its exact returned URL, for example `![Requested image](hstudio-artifact:RETURNED-UUID)`. Never invent an artifact ID, substitute a provider URL or embed base64 in the chat.
5. If generation fails, explain the returned error. Do not silently retry a request that may have been charged. A revision is a new generation using a revised text prompt. This tool generates from text; it does not edit, inspect or accept an existing image.

The host supplies current availability above these instructions and in the skill index. When it reports missing or unreadable configuration, or disabled Internet for a remote target, explain that exact setup requirement. Do not search for image plugins, install alternatives or attempt unrelated tools to bypass it unless the user explicitly asks for another solution.

If the tool is unavailable or its configuration is missing, explain that Image generation must be configured in Skills and Skills must be enabled. Remote generation also requires Internet access. Never request API keys in chat: the user enters them in the private settings form. Do not expose connection credentials, run unrelated commands, install another generator or send private files to the provider.

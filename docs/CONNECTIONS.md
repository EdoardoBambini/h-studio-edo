# Connecting coding agents

Llama Deck includes and runs **llama.cpp**. Agents connect to the server's OpenAI-compatible API; they do not send prompts through Hugging Face or a Llama Deck cloud service.

Connections exports **every enabled API profile**, including unloaded profiles, with each alias and allocated context. Select a profile in the harness; its requests trigger model loading and eviction. A single GGUF can have multiple profiles, for example ordinary inference and DFlash. The auxiliary draft is selected in that profile, not separately in the harness, and may live in another folder.

The examples below use `http://127.0.0.1:8082/v1` and illustrative aliases. Prefer the generated multi-profile configuration in the app or `GET /v1/models`; display names are not API aliases. For authenticated Internet access, see [HTTPS and router setup](REMOTE_ACCESS.md).

## Same computer

Use `http://127.0.0.1:8082/v1`. Bind the server to loopback when it is only needed locally. The API origin is the address without `/v1`; the provider base URL includes `/v1`.

```sh
curl http://127.0.0.1:8082/v1/models
```

## Mac or Windows client, Linux inference server

Keep the server bound to Linux loopback and create a normal SSH port forward on the client:

```sh
ssh -N -L 18082:127.0.0.1:8082 user@linux-server.local
```

Then configure the client with `http://127.0.0.1:18082/v1`. Keep that terminal open, or manage the tunnel with the client's operating system. An existing working SSH tunnel can be reused. The app does not need an account or a hosted relay.

Project files, terminal commands, extensions and permissions belong to the machine running the agent. Running OpenCode on a Mac with Linux inference does not transfer its workspace to Linux. To work on a Linux repository, run the agent on Linux, or connect to that workspace with an appropriate remote development setup.

## OpenCode

Merge this provider into `~/.config/opencode/opencode.json`; preserve existing providers and permissions. Replace `8082` with `18082` when using the SSH tunnel above.

```json
{
  "$schema": "https://opencode.ai/config.json",
  "model": "llama-deck/qwen3-coder-local",
  "provider": {
    "llama-deck": {
      "npm": "@ai-sdk/openai-compatible",
      "name": "Llama Deck",
      "options": {
        "baseURL": "http://127.0.0.1:8082/v1"
      },
      "models": {
        "qwen3-coder-local": {
          "name": "Qwen Coder",
          "limit": { "context": 32768, "output": 8192 }
        },
        "qwen3.8-dflash": {
          "name": "Qwen with DFlash",
          "limit": { "context": 32768, "output": 8192 }
        }
      }
    }
  }
}
```

Use the context actually allocated by the runner, rather than the architecture's advertised maximum. OpenCode's custom provider model list may need explicit entries even when `/v1/models` advertises more models. Avoid selecting a different `small_model` on a server constrained to one loaded model: background tasks can otherwise cause repeated model changes.

This follows [OpenCode's llama.cpp provider documentation](https://opencode.ai/docs/providers/#llamacpp). Tool calling and reasoning support depend on the selected model, its chat template, the runner, and the client version. A successful basic chat is not an agent compatibility test.

## Pi coding agent

Merge a provider into `~/.pi/agent/models.json`:

```json
{
  "providers": {
    "llama-deck": {
      "baseUrl": "http://127.0.0.1:8082/v1",
      "api": "openai-completions",
      "apiKey": "local",
      "models": [
        {
          "id": "qwen3-coder-local",
          "name": "Qwen Coder (local)",
          "reasoning": false,
          "input": ["text"],
          "contextWindow": 32768,
          "maxTokens": 8192,
          "cost": {
            "input": 0,
            "output": 0,
            "cacheRead": 0,
            "cacheWrite": 0
          }
        },
        {
          "id": "qwen3.8-dflash",
          "name": "Qwen with DFlash",
          "reasoning": true,
          "input": ["text"],
          "contextWindow": 32768,
          "maxTokens": 8192,
          "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 }
        }
      ]
    }
  }
}
```

`local` is a dummy value for a server with no authentication configured, not a credential. Use the real key if the server requires one. Set `reasoning` according to the actual model; the non-thinking Qwen Coder example does not describe every Qwen variant. Open `/model` in Pi after saving, or launch:

```sh
pi --provider llama-deck --model qwen3-coder-local
```

Pi also has a direct llama.cpp router integration. When Llama Deck already manages the process, the compatible endpoint configuration above avoids creating another runner on the same port or GPU. See the [Pi custom model configuration](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/models.md) and [llama.cpp integration](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/llama-cpp.md).

## DeepSeek Harness

DeepSeek Harness supports custom model APIs; it is distinct from the DeepSeek hosted model API. In its Web UI:

1. Open **Settings → Models → Add model provider**.
2. Select **Custom model API**.
3. Set the provider ID to `llama-deck`, the display name to `Llama Deck`, and the base URL to `http://127.0.0.1:8082/v1` (or the client tunnel address).
4. Choose **OpenAI Chat Completions** (`openai-completions`).
5. If its client requires a key for a local unauthenticated endpoint, use a dummy value such as `local`; use a real key for an authenticated runner.
6. Select **Fetch available models**, choose the advertised ID and save. If discovery is unsupported, add the exact model ID manually.
7. Set the model's context and output limits to the runner's allocation. Choose a workspace and start a session.

The upstream documentation also describes per-provider compatibility settings. Apply those only to a verified incompatibility, such as a rejected `developer` role or output cap field. The app does not automatically rewrite another program's credentials or configuration. See [DeepSeek Harness: Configure models](https://deepseek-harness.github.io/deepseek-harness/en/guide/providers), linked by [DeepSeek's official API documentation](https://api-docs.deepseek.com/).

## Where project work happens

Llama Deck serves inference and observes runner activity. Coding harnesses own the workspace, conversation history and command/file permissions. Install and run OpenCode, Pi or DeepSeek Harness on Linux to work directly on Linux projects, or run them on a client machine through the API tunnel. Llama Deck does not include an embedded coding harness, terminal or filesystem-editing agent.

## Troubleshooting

| Symptom | Check |
|---|---|
| Connection refused | Server state, bind address, port and SSH tunnel. |
| Model not found | Exact ID returned by `/v1/models`; provider display name is insufficient. |
| Server healthy but first prompt waits | The router can be healthy while a model is still loading. |
| GPU out of memory | Other loaded runners, context allocation, KV cache and quantization. Disk capacity is unrelated to available VRAM. |
| Chat works, tools fail | Model chat template, tool parser and the client's request format. |
| Available models differ from a harness menu | Refresh or edit that client's custom provider catalog. |
| Long pauses when switching clients | A one-model router may unload and reload when clients request different IDs. |

llama.cpp's slots describe inference work. They are not a complete inventory of OpenCode/Pi/DeepSeek conversation history, and they cannot identify a client's project or user unless that client explicitly supplies such information.

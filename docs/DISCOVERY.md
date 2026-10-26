# Model discovery and memory guidance

Discover searches public Hugging Face GGUF repositories after 300 ms without typing. The first page contains 24 repositories, sorted by downloads. **Load more repositories** follows the Hub's `Link: ... rel="next"` cursor; there is no 20-repository limit. New input invalidates both old search results and pending pagination. Native requests already in flight have a 20-second timeout; their stale results never replace the new query.

Pagination URLs are accepted only for HTTPS `huggingface.co/api/models`, with the same search, GGUF filter, sort, direction and page size. Userinfo, fragments, alternate hosts/ports, unknown parameters and duplicate parameters are rejected. The cursor is not a general remote-fetch API.

## File guidance

Each downloadable file has a memory label based on its published size, current local memory readings, default context and GPU setting. It is a disclosed heuristic. It does not reproduce LM Studio's private compatibility calculation and does not predict tokens per second.

All quantities in the estimate use GiB (1,024³ bytes):

```text
context allowance = max(1 GiB, context tokens / 32768 × 2 GiB)
working allowance = published file size × 1.10 + 1 GiB buffers + context allowance
RAM budget        = total RAM - used RAM - max(2 GiB, 5% of total RAM)
VRAM budget       = total VRAM - used VRAM - max(0.5 GiB, 5% of total VRAM)
```

The context allowance is a rough reserve, **not an architecture-specific KV-cache calculation**. Actual KV requirements depend on layer count, KV heads, head dimensions, cache precision, attention layout and sequence count. Drafts and vision projectors consume additional memory. A model may also use recurrent state or runtime-specific buffers that this heuristic cannot identify before loading.

- Green: the allowance fits the current VRAM budget; with no dedicated GPU telemetry, it fits the RAM budget instead and the label says so.
- Amber: CPU/RAM offload may be required; full GPU fit is not established.
- Red: the allowance exceeds the current combined dedicated-memory budgets. Freeing memory, reducing context or selecting another quantization may change the result.
- Neutral: missing hardware/size information, an auxiliary file that must be paired with a primary model, or a split shard that must be imported as a complete set.

Apple CPU/GPU shared memory is counted once. The Metal allocation limit is not measured and is called out in the explanation. CPU-only settings do not count dedicated VRAM. Already loaded models and other applications are included in the current used-memory readings, so this is deliberately conservative during inference.

The selected file's **How this estimate is calculated** section shows its full arithmetic, budgets and limitations. The label's tooltip contains the same explanation. A green memory label does not establish architecture support, model quality, successful tool use or runtime speed; llama.cpp establishes runtime compatibility when a client first requests the model.

Auxiliary GGUF files may be downloaded and paired with a primary model in Profiles. Individual split GGUF shards remain unavailable in the downloader: obtain the complete shard set and scan its folder. SHA-256 verification, immutable repository revisions, disk-space reservations, resumable partial files and protection against overwriting existing models apply to all downloads.

## Primary references

- [Hugging Face Hub API](https://huggingface.co/docs/hub/api)
- [Official Hugging Face pagination implementation](https://github.com/huggingface/huggingface_hub/blob/main/src/huggingface_hub/utils/_pagination.py)
- [Hugging Face GGUF metadata documentation](https://huggingface.co/docs/hub/gguf)
- [LM Studio load estimates](https://lmstudio.ai/docs/cli/local-models/load): `--estimate-only` accounts for load options such as context and GPU offload; this app's pre-download labels are a separate, explicitly approximate method.

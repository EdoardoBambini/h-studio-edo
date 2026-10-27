# Model discovery and memory guidance

Discover searches public Hugging Face GGUF repositories after 300 ms without typing. The first page contains 24 repositories, sorted by downloads. **Load more repositories** follows the Hub's `Link: ... rel="next"` cursor; there is no 20-repository limit. New input invalidates old search results and pending pagination. Native requests already in flight have a 20-second timeout; stale results never replace a newer query.

Pagination URLs are accepted only for HTTPS `huggingface.co/api/models`, with the same search, GGUF filter, sort, direction and page size. Userinfo, fragments, alternate hosts/ports, unknown parameters and duplicate parameters are rejected. The cursor is not a general remote-fetch API.

## Disk size and memory are different

A file's **Disk** value is its published download size in decimal GB. It is not the RAM or VRAM needed to run it. The selected file's memory panel uses **GiB** (1,024³ bytes) and separates:

- **Encoded weights:** tensor-data bytes when available; otherwise the complete GGUF file is an explicitly labelled proxy. The current header parser does not read the tensor table, so its result always uses the file proxy. Runtime repacking, padding and staging can change actual allocation. All MoE weights are counted, regardless of how many experts are active per token.
- **KV cache:** calculated from inspected attention dimensions and the preview context, using f16 K and V and one sequence. It is unknown until sufficient metadata is available.
- **Recurrent state:** for supported Qwen3.5-family hybrid layouts, f32 state is counted separately for the recurrent layers, with one sequence and no speculative rollback rows.
- **Working buffers:** a disclosed planning reserve for graphs, allocator overhead and other runtime memory. This is not a measurement of llama.cpp's actual buffers.
- **Estimated working set:** the sum of these components. If KV/state cannot be calculated, the total remains **Incomplete**, rather than displaying file size as runtime memory.

For supported, uniform full-attention models:

```text
cache tokens = ceil(context tokens / 256) × 256
KV bytes     = cache tokens × layers × KV heads × (K head dimensions + V head dimensions) × 2
buffer reserve = max(1 GiB, 10% of encoded weights) + 5% of known KV bytes
working set    = encoded weights + KV bytes + buffer reserve
```

Explicit key/value head dimensions are used when present; otherwise embedding length divided by attention heads is used only when exactly divisible. Missing or inconsistent dimensions remain unknown. Qwen3.5-family (`qwen35`, `qwen35moe`) hybrids use the explicit recurrent-layer mask, or the pinned runtime’s full-attention interval (default four) when the mask is absent. MTP prediction layers are excluded. Only full-attention layers get a KV cache. Their recurrent state is `recurrent layers × 4 × ((conv kernel − 1) × (inner size + 2 × groups × state size) + state size × inner size)`, matching the bundled runtime for one sequence without speculative rollback. Sliding-window attention, MLA, per-layer dimension arrays and other unsupported state layouts remain unknown. Context beyond the model's published training context gets a separate warning; memory capacity does not establish extended-context support.

This preview does not change profile settings. It assumes the app's current GPU-layer preference and the default f16 cache. Flash attention, batch size, multiple sequences, backend-specific allocations, drafts and vision projectors can change actual requirements. An auxiliary file therefore has no standalone fit classification. Memory guidance does not predict speed, quality, tool use or architecture support; llama.cpp checks runtime support when a client loads the model.

## Inspecting a file

Opening a repository queues all runnable file headers automatically, with two concurrent inspections and Q4_K_M priority. File rows immediately show provisional weight-capacity candidates, explicitly marked **checking context**; no unknown KV allocation is treated as zero for a complete estimate. Results replace those provisional badges per file. Failed inspections can be retried. No model weights are loaded: inspection requests a bounded header prefix rather than starting a full model download. Very small files may fit entirely inside that prefix. Results are cached for the immutable repository revision and file while the Discover view remains open. Selecting another file does not cancel the catalog inspection queue. Closing the dialog invalidates pending UI work; an in-flight native request remains bounded by its timeout.

Inspection requires a pinned 40-character repository revision and an exact published file size. Requests go to a fixed Hugging Face resolve URL. The reader fetches incremental, non-overlapping byte ranges, starting at 1 MiB and stopping as soon as the bounded GGUF parser succeeds. It transfers at most **32 MiB total**, with a 60-second overall timeout. Each response must be HTTP **206** with the exact requested `Content-Range`; HTTP 200 is rejected before the body is read. There is no fallback to downloading a whole model. Too-large or unsupported headers leave guidance incomplete and do not prevent downloading the model normally.

Partial metadata inspection cannot validate a complete model's SHA-256. Full SHA-256 verification happens after download. Immutable revisions, disk-space reservations, resumable partial files and protection against overwriting existing models remain part of the downloader. Individual split GGUF shards are not downloadable in this version: obtain the complete shard set and scan its folder.

## Capacity and current usage

The panel displays both capacity after a safety reserve and current available headroom:

```text
RAM capacity   = total RAM - max(2 GiB, 5% of total RAM)
VRAM capacity  = total VRAM - max(0.5 GiB, 5% of total VRAM)
available now  = capacity - current used memory, clamped to zero
```

Capacity determines the estimate's compatibility label; current usage is displayed separately. A resident primary model should not make every replacement appear incompatible: the router unloads it before loading another. A current-headroom warning still identifies memory pressure; unrelated applications may need to release memory. The buffers and capacity reserves are conservative planning choices, not values supplied by LM Studio or measured allocations.

- **Green — Fits GPU/RAM capacity · estimate:** the metadata-based working set fits the relevant capacity under the selected full-GPU or CPU-only placement. Full-GPU guidance also reserves host staging headroom. This remains an estimate, not a successful load test.
- **Amber:** incomplete state metadata, unknown GPU capacity, explicit split allocation, context beyond metadata, an unmeasured Metal allocation limit, or a full-GPU estimate that needs less offload/context. Partial offload requires an explicit configuration change; it is not promised automatically.
- **Red:** encoded weights alone, or the complete known working set, exceeds the applicable capacity. Dedicated RAM and VRAM are combined only as an upper bound for ruling out fit, never as an interchangeable pool to claim fit.
- **Neutral:** missing size/hardware, an auxiliary that needs a primary model, or an unsupported individual split shard.

Apple CPU/GPU shared memory is counted once. The Metal allocation limit is not measured, so shared-memory GPU placement stays amber. CPU-only estimates ignore dedicated VRAM. Layer counts alone cannot determine the memory split because layer and output-tensor sizes differ.

## How this compares with LM Studio

[LM Studio's official load documentation](https://lmstudio.ai/docs/cli/local-models/load) exposes `lms load --estimate-only`, which estimates total and GPU memory for a model and load configuration, including context/GPU options. Its [open-source CLI implementation](https://github.com/lmstudio-ai/lms/blob/main/src/subcommands/load.ts) calls `estimateResourcesUsage`; the [SDK forwards this to the runtime's `estimateModelUsage` RPC](https://github.com/lmstudio-ai/lmstudio.js/blob/main/packages/lms-client/src/modelShared/ModelNamespace.ts). The actual runtime estimator and precise GUI badge thresholds are not specified by those sources. Llama Deck does not claim to reproduce them: its pre-download guidance is a transparent, limited metadata calculation and explicit reserve.

The KV arithmetic follows the K/V tensor dimensions in [llama.cpp's KV-cache implementation](https://github.com/ggml-org/llama.cpp/blob/master/src/llama-kv-cache.cpp). Supported metadata keys are defined in [llama.cpp's GGUF constants](https://github.com/ggml-org/llama.cpp/blob/master/gguf-py/gguf/constants.py). The extra working-buffer reserve remains this app's heuristic; a runtime-specific allocation estimator would be needed for more precise backend-dependent guidance.

Other primary references: [Hugging Face Hub API](https://huggingface.co/docs/hub/api), [official pagination implementation](https://github.com/huggingface/huggingface_hub/blob/main/src/huggingface_hub/utils/_pagination.py), [GGUF metadata on the Hub](https://huggingface.co/docs/hub/gguf).

When the optional KV-head count is absent, it defaults to the attention-head count (standard multi-head attention), as in llama.cpp. Unsupported attention/state layouts retain an explicit architecture-specific explanation instead of a fabricated KV estimate.

The public LM Studio catalog contract exposes an already computed `fitEstimation` with `fullGPUOffload`, `partialGPUOffload`, `fitWithoutGPU` or `willNotFit` for each download option ([SDK contract](https://github.com/lmstudio-ai/lmstudio-js/blob/main/packages/lms-shared-types/src/repository/ModelSearch.ts)); the [CLI maps those values to badges](https://github.com/lmstudio-ai/lms/blob/main/src/subcommands/get.ts). Their underlying classifier is not in these public clients. Llama Deck follows the per-option, automatic presentation, but does not claim identical proprietary thresholds or replace unsupported state with an invented value.

## Local files and duplicate downloads

Catalog rows show **Downloaded** for a matching app receipt or an existing matching destination, **Found locally** for an imported file with the same filename and byte size, and **File already exists** for a destination conflict. Imported matches are not claimed to be hash-verified. Receipt hints survive restarts; candidate files are checked for actual presence before a catalog match or download refusal. Download history alone never marks a file installed. Active jobs show **Downloading** and cannot be started twice. A completed job refreshes the open catalog’s presence annotations.

After deletion, reopening the repository checks the filesystem again and re-enables downloading when no matching copy remains. The backend enforces the same duplicate check even if a stale client attempts the download. Registration and deletion share a file-operation gate to avoid a new destination racing a deletion rollback.

## Deleting a local model

Use the model row’s information arrow, then **Delete model**. The confirmation displays the file path and associated API profiles and states that deletion is permanent. Stop the runner first; the information dialog provides the Stop action. Deleting removes profiles referencing the file as either their main model or draft, including disabled profiles. A split model deletes its complete shard set. Only a model in the current scanned library is accepted, with size and modification-time checks to reject stale confirmations.

Files are staged by same-filesystem rename before saving the updated profiles. A failed settings save restores the staged files; if the filesystem prevents restoration, the error identifies the retained staging path. Rollback does not replace a new file created at the original name. Successful deletion removes the files and download receipts; any disk-cleanup failure is reported with its remaining staging path. A model already removed externally is not treated as present by stale receipt or job history.

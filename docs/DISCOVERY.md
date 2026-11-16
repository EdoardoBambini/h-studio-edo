# Model discovery and memory guidance

Discover searches public Hugging Face repositories for GGUF models and image generation models after 300 ms without typing. Results appear as each search returns. **Load more repositories** continues the search with the Hub's pagination cursors. New input invalidates old search results and pending pagination.

Pagination URLs are accepted only for HTTPS `huggingface.co/api/models`, with the same search, filter, sort, direction and page size. Userinfo, fragments, alternate hosts/ports, unknown parameters and duplicate parameters are rejected.

## Image generation downloads

Image repositories appear in the same results as chat models. Opening a
repository checks the weight files and the components required by their
architecture at a single pinned revision. The download dialog lists the complete
package for the selected file. A package with missing or ambiguous required
components shows a reason. When several verified packages are possible,
choose the required files in the download dialog. A single checkpoint can
already contain all the components. Each file in the package comes from the
selected repository revision.

One queue entry covers all required files, with pause and resume. hStudio
checks each file against its published SHA-256 and adds the model to the
library once the verified package is complete.

Image downloads use the same file list and memory panel as GGUF chat models.
The image panel estimates encoded weights, denoising and decoding buffers at
the selected resolution, and the engine's pre-load budget. The estimate uses
encoded tensor bytes when the header exposes them, or the published file size
as a proxy. Working buffers are a planning allowance. Attention kernels,
backend placement and tiling can change the amount allocated. The resolution
control changes the estimate only. Generation uses the model's defaults.

On a detected single dedicated Vulkan GPU, the admission check uses the
stored weights and working-buffer allowance. The image engine then measures
the components at load time and fits them under the available VRAM budget.
A packed INT8 text encoder can use CPU when the device lacks packed INT8 dot
products, while the image model still uses Vulkan.

## Disk size and memory are different

A file's **Disk** value is its published download size in decimal GB. It is not the RAM or VRAM needed to run it. The selected file's memory panel uses **GiB** (1,024³ bytes) and separates:

- **Encoded weights:** the exact encoded byte total from supported GGUF tensor types and shapes. This excludes the header, file padding and unused inactive MTP blocks; GPU output aliases/copies are accounted for by placement. If the tensor directory is unavailable, the file size remains an explicitly labelled proxy. Runtime repacking, alignment and staging can still change actual allocation. All stored MoE experts are counted, regardless of how many experts run per token.
- **KV cache:** calculated from inspected attention dimensions, context and the selected cache/Flash Attention configuration, for one sequence. The app currently configures f16 K/V; the estimator also supports the pinned runtime's listed quantized cache rows, including their block overhead.
- **Recurrent state:** f32 memory for supported convolution, recurrent, hybrid and compressed-attention layouts is counted separately. The estimate uses one sequence with no speculative rollback rows.
- **Working buffers:** an explicit planning allowance for graphs, allocator overhead and other runtime memory. It is at least `max(1 GiB, 10% of weights) + 5% of known KV`, and no smaller than the largest model-derived attention/activation buffer. The allowance responds to batch/micro-batch and confirmed Flash Attention. A CPU/GPU split includes an allowance for each compute backend. This is not a measurement of llama.cpp's backend scratch space or repacking.
- **Estimated working set:** the sum of these components. Unsupported cache/state/sharing layouts keep the total **Incomplete**. The app never treats unknown KV/state as zero to claim a complete fit.

For ordinary full attention, context is padded to 256 cache cells. K and V row byte counts use GGML's real block sizes, not fractional bytes per scalar. Explicit K/V head dimensions are used when present; embedding length divided by attention heads is used only when exactly divisible. Per-layer attention/KV-head counts are supported, including layers without a cache. Without confirmed Flash Attention, varying V dimensions use the native maximum-width cache layout. Unsupported per-layer K/V head-length arrays remain unknown because the pinned loader expects scalar head lengths.

Supported layouts additionally include:

- Sliding-window architectures with known masks or intervals, including Gemma, GPT-OSS, Llama 4, Cohere, EXAONE, Olmo, Granite and LFM2. Sliding caches allocate `pad256(min(context, window + micro-batch))` unless full-size SWA is selected. The estimator uses the pinned runtime's architecture-specific masks and accounts for shared Gemma KV rows.
- Compressed MLA and sparse attention, including DeepSeek V2/V3.2, GLM variants and Kimi Linear. The estimate uses declared KV rank, RoPE dimensions, indexer dimensions and sharing metadata. DeepSeek V4 and V4.1 use a separate calculation for compressed and raw sliding caches, compressor state, and V4.1 copies of shared cache across devices. With unresolved device placement, V4.1 uses an upper bound for those copies.
- Recurrent and hybrid layouts, including Mamba, RWKV, Qwen3-Next and Qwen3.5, LFM2, LFM2 MoE and LFM3, Jamba, Falcon-H1, Nemotron-H, Granite Hybrid, Plamo2, Kimi Linear and GLM5-Next. Their convolution or recurrent state is counted on the layers that allocate it. Encoder-only layouts such as BERT and EmbeddingGemma have no autoregressive cache. Inactive MTP blocks are excluded from text generation state where the runtime omits them.

Offload follows the pinned loader's actual tail indices, with input tensors on the CPU and output included in GPU layer numbering. It sums the encoded bytes of each selected layer/output rather than multiplying total file size by a layer fraction. Standard split GGUFs aggregate every verified shard, including later shards that omit architecture metadata and metadata-only first shards. No partial shard is treated as a complete model footprint.

The profile preview uses its effective context, device, GPU layers, Flash Attention and draft choices. Inherited context is capped at a known smaller model limit; explicit context overrides remain deliberate. Physical device identities are resolved before assigning a memory pool, and DFlash's implicit Flash Attention default matches the generated preset. A regular draft has independent native f16 cache defaults and its own planning allowance; its configured CPU/GPU placement is included when known. Automatic draft offload, DFlash/EAGLE/MTP sharing, and input-dependent projector activations remain explicitly incomplete/uncertain.

In the download dialog, **Context for estimate** sets the context used by the file badges and memory breakdown. It starts at the provider's configured context, or 8,192 tokens when the provider uses Auto. Set the context used for inference in the model settings. Context beyond the model's published training context receives a warning; available memory does not establish extended-context support.

## Inspecting a file

The bounded inspection reads the selected file's GGUF architecture and tensor
directory. Hugging Face's repository-level architecture can describe a
different file, so the catalog uses the pinned file header for estimates. If a
unique recognized metadata namespace identifies the family of a file missing
`general.architecture`, the dialog shows the inferred family and explains
that llama.cpp still requires the declaration.

The architecture table is generated from the pinned llama.cpp source. The
estimator uses its standard cache layouts with the geometry declared by the file.
Specialized caches have their own calculations. Unsupported architectures and
removed quantizations receive separate compatibility explanations. Projectors,
drafts and adapters are identified by their role, and image weights recognized
from tensor signatures open the image download dialog.

When updating `runtime.lock.json`, regenerate the table with
`node scripts/generate-llama-runtime-architectures.mjs /path/to/llama.cpp`.
The generator checks that the source checkout matches the pinned revision.

Opening a repository queues file headers automatically, including complete split sets, including auxiliary candidates and obsolete-format filename hints, with two concurrent inspections and Q4_K_M priority. File rows immediately show provisional weight-capacity candidates, explicitly marked **checking context**; no unknown KV allocation is treated as zero for a complete estimate. Results replace those provisional badges per file. If a calculation remains incomplete, the badge identifies why, such as **State metadata incomplete**, **State layout not modeled** or **Cache settings need review**. Failed inspections can be retried. No model weights are loaded: inspection requests a bounded header prefix rather than starting a full model download. Very small files may fit entirely inside that prefix. Results are cached for the immutable repository revision and file while the Discover view remains open. Selecting another file does not cancel the catalog inspection queue. Closing the dialog invalidates pending UI work; an in-flight native request remains bounded by its timeout.

Inspection requires a pinned 40-character repository revision and an exact published file size. Requests go to a fixed Hugging Face resolve URL. The reader fetches incremental, non-overlapping byte ranges, starting at 1 MiB and stopping as soon as the bounded GGUF parser succeeds. It transfers at most **32 MiB total per selected file or complete split set**, with a 60-second overall timeout. Each response must be HTTP **206** with the exact requested `Content-Range`; HTTP 200 is rejected before the body is read. There is no fallback to downloading a whole model. Too-large or unsupported headers leave guidance incomplete and do not prevent downloading the model normally.

Full SHA-256 verification happens after download. Immutable revisions, disk-space reservations, resumable partial files and protection against overwriting existing models remain part of the downloader. A standard split GGUF set appears once under its first filename, with the aggregate size and file count. Downloading requires every consecutively numbered shard, each with a published size and SHA-256 at the same immutable Hugging Face revision. The header's `split.no` and `split.count` identify parts even when the publisher uses an unconventional filename. Incomplete sets remain unavailable.

Header inspection and local profile preflight also validate the known tensor geometry and data span against the published or actual file length: duplicate tensor names, incompatible quantization row widths, signed shape/byte overflow, inconsistent native offsets and truncated weight data fail before loading. A bounded downloaded header prefix is never mistaken for the complete weight file. These checks do not certify every architecture's required tensor names, backend kernel support or model/draft combination; the engine still performs its final validation.

One persistent download entry coordinates all members sequentially. Pause, resume and app restart retain that entry and its completed/partial shards; reopening never resumes network traffic automatically. Every member passes SHA-256, GGUF payload-span and zero-based `split.no`/`split.count` checks. A same-filesystem staging folder stays outside model scans until the complete verified directory and aggregate source receipt are published atomically without replacing any existing destination. A crash after publication is recovered by local verification rather than redownloading the set. A damaged published set is preserved and reported as a destination conflict.

The queue reserves space for all remaining members and other active jobs plus the 2 GiB disk margin. Removing an unfinished set cleans only its owned staging files and reports progress; completed models remain when their history entry is removed. Unrecognized files, links, changed identities or another app instance's transfer lock prevent cleanup/publication rather than being overwritten. Custom marketplace manifests currently describe single files; import a complete local split folder for those sources.

## Optional model files

Select a primary GGUF in a Hugging Face repository to see available vision
projectors and acceleration drafts. Discovery checks headers from the selected
repository revision. Folder proximity and quantization help rank compatible
candidates. When the result is ambiguous, choose a file explicitly.

- **Include vision** starts on when hStudio can recommend a projector. Turn it off to download the model for text use.
- **Include acceleration** starts off. Enable it to choose a compatible draft. Embedded MTP uses the weights already in the primary GGUF.

The download size includes missing selected files. When the model is already on
disk, **Download auxiliaries** adds the missing files and **Use selected
auxiliaries** links a selection already on disk. A matching local file can be
reused after verification. Downloaded components can be paused or resumed in
the download queue. You can also select and download an auxiliary file by itself.
The linked files become available to the profile's automatic mode after
verification. Choose **Manual** or **Off** in the model settings to override it.

## Capacity and current usage

The panel displays both capacity after a safety reserve and current available headroom:

```text
RAM capacity   = total RAM - max(2 GiB, 5% of total RAM)
VRAM capacity  = total VRAM - max(0.5 GiB, 5% of total VRAM)
available now  = capacity - current used memory, clamped to zero
```

Capacity determines the estimate's compatibility label. Current usage is displayed separately. If a new model needs memory occupied by a resident model, the router can unload the resident model once it is idle. A current-headroom warning shows when other applications may need to release memory. The buffers and capacity reserves are planning estimates.

- **Green — Fits GPU/RAM capacity · estimate:** the metadata-based working set fits the relevant capacity under the selected full-GPU or CPU-only placement. Full-GPU guidance also reserves host staging headroom. This remains an estimate, not a successful load test.
- **Amber:** incomplete state/auxiliary metadata, unknown GPU allocation, context beyond metadata, a Metal recommended-budget warning, or an estimate that needs less offload/context. Known explicit split allocations can receive a fit estimate after their separate RAM/VRAM requirements are checked. Automatic offload is not predicted from layer fractions.
- **Red:** encoded weights alone, or the complete known working set, exceeds the applicable capacity. Dedicated RAM and VRAM are combined only as an upper bound for ruling out fit, never as an interchangeable pool to claim fit.
- **Neutral:** missing size/hardware, an auxiliary that needs a primary model, or an unsupported individual split shard.

Apple CPU/GPU shared memory is counted once in the combined estimate. For the pinned Metal mmap/no-copy path, a tied input/output embedding aliases the same mapped pages and is not charged twice to the shared pool; disabling mmap retains the conservative separate-copy count. This is an allocation-path assumption, not a measured physical-memory counter. GPU working-set views still include their mapped tensors.

On Metal, `recommendedMaxWorkingSetSize` supplies a performance guideline for the estimated GPU working set; it is not a physical VRAM capacity, hard allocation limit or guarantee. `maxBufferLength` is separately checked against the largest known GPU tensor/cache allocation. Backend graphs and aggregate buffer packing may impose additional limits, so a passing check is still an estimate. A true CPU-only device estimate ignores Metal and dedicated-VRAM budgets. Zero GPU weight layers alone can still let the native scheduler execute operations on the selected accelerator; that configuration leaves GPU compute memory uncertain rather than reporting zero VRAM. On discrete GPUs, known offload compares estimated RAM and VRAM separately; those pools are not interchangeable.

## How this compares with LM Studio

[LM Studio's official load documentation](https://lmstudio.ai/docs/cli/local-models/load) exposes `lms load --estimate-only`, which estimates total and GPU memory for a model and load configuration, including context/GPU options. Its [open-source CLI implementation](https://github.com/lmstudio-ai/lms/blob/main/src/subcommands/load.ts) calls `estimateResourcesUsage`; the [SDK forwards this to the runtime's `estimateModelUsage` RPC](https://github.com/lmstudio-ai/lmstudio-js/blob/main/packages/lms-client/src/modelShared/ModelNamespace.ts). The actual runtime estimator and precise GUI badge thresholds are not specified by those sources. hStudio does not claim to reproduce them: its pre-download guidance is a transparent, limited metadata calculation and explicit reserve.

The encoded tensor sizes, offload indices and state dimensions follow the pinned [llama.cpp KV-cache implementation](https://github.com/ggml-org/llama.cpp/blob/240d68fcfe0c2a1f298c8e18ca181368b1914259/src/llama-kv-cache.cpp) and [GGUF constants](https://github.com/ggml-org/llama.cpp/blob/240d68fcfe0c2a1f298c8e18ca181368b1914259/gguf-py/gguf/constants.py). The runtime's [no-allocation fitter](https://github.com/ggml-org/llama.cpp/blob/240d68fcfe0c2a1f298c8e18ca181368b1914259/common/fit.cpp) can size a native graph with local model metadata. Model discovery only uses bounded header inspection. Its working-buffer reserve is an estimate and runtime placement, scratch memory and repacking can change the allocation.

The regression fixtures contain metadata from 47 public GGUF models at pinned
Hugging Face revisions. The estimated cache and state matched the native fitter
at whole-MiB precision across 73 CPU measurements at 4,096, 8,192 and 32,768
tokens. These include Qwen3.8 Flash's QSA index and PLE history, per-layer
OpenELM attention and the sliding windows of PLaMo 3 and Laguna. A DeepSeek
V4.1 partial Metal offload also matched the native CPU/GPU state totals in
bytes. The measurements use one sequence and Flash Attention off. They validate
cache and state geometry. Model weights and full inference allocations were
outside those measurements.

Other primary references: [Hugging Face Hub API](https://huggingface.co/docs/hub/api), [official pagination implementation](https://github.com/huggingface/huggingface_hub/blob/main/src/huggingface_hub/utils/_pagination.py), [GGUF metadata on the Hub](https://huggingface.co/docs/hub/gguf).

When the optional KV-head count is absent, it defaults to the attention-head count (standard multi-head attention), as in llama.cpp. Unsupported attention and state layouts retain an explicit architecture-specific explanation.

[LM Studio Discover](https://lmstudio.ai/docs/app/basics/download-model) lists models supported by its runtimes. Its [SDK contract](https://github.com/lmstudio-ai/lmstudio-js/blob/main/packages/lms-shared-types/src/repository/ModelSearch.ts) exposes an already computed `fitEstimation` per file and the [CLI maps those values to badges](https://github.com/lmstudio-ai/lms/blob/main/src/subcommands/get.ts). The public clients do not expose the implementation of that classifier. hStudio combines the pinned runtime's architecture table with the geometry of each file inspected.

## Local files and duplicate downloads

Catalog rows show **Downloaded** for a matching app receipt or an existing matching destination, **Found locally** for an imported file with the same filename and byte size, and **File already exists** for a destination conflict. Imported matches are not claimed to be hash-verified. Receipt hints survive restarts; candidate files are checked for actual presence before a catalog match or download refusal. Download history alone never marks a file installed. Active jobs show **Downloading** and cannot be started twice. A completed job refreshes the open catalog’s presence annotations.

After deletion, reopening the repository checks the filesystem again and re-enables downloading when no matching copy remains. The backend enforces the same duplicate check even if a stale client attempts the download. Registration and deletion share a file-operation gate to avoid a new destination racing a deletion rollback.

## Deleting a local model

Use the model row's actions menu, then **Delete model**. The confirmation displays the file path and associated model configurations and states that deletion is permanent. Unrelated files and idle loaded models can be deleted while the provider remains online; an idle affected model is unloaded first. Deletion is disabled while the affected model is loading, unloading or serving a request, and while its catalog is changing. Deleting a primary model removes its configurations. Deleting a projector, draft, or LoRA adapter clears that binding from affected configurations while preserving their identities and other settings. A split model deletes its complete shard set. Only a model in the current scanned library is accepted, with size and modification-time checks to reject stale confirmations.

Files are staged by same-filesystem rename before saving the updated profiles. A failed settings save restores the staged files; if the filesystem prevents restoration, the error identifies the retained staging path. Rollback does not replace a new file created at the original name. Successful deletion removes the files and download receipts; any disk-cleanup failure is reported with its remaining staging path. A model already removed externally is not treated as present by stale receipt or job history.

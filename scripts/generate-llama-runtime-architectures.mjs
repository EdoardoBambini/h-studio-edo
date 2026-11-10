#!/usr/bin/env node
import {execFileSync} from "node:child_process";
import {readFileSync, readdirSync, writeFileSync} from "node:fs";
import {join, resolve} from "node:path";

const {commit} = JSON.parse(readFileSync(new URL("../runtime.lock.json", import.meta.url)));
const checkout = resolve(process.argv.slice(2).find(argument => argument !== "--check") ||
  `.runtime-build/policy-source-${commit.slice(0, 12)}`);
const git = (...args) => execFileSync("git", ["-C", checkout, ...args], {encoding: "utf8"}).trim();
if (git("rev-parse", "HEAD") !== commit || git("status", "--porcelain", "--", "src/llama-arch.cpp", "src/llama-model.cpp", "src/models")) {
  throw new Error("Use a clean checkout of the pinned llama.cpp source files.");
}

const source = relative => readFileSync(join(checkout, "src", relative), "utf8");
const strip = text => text.replace(/\/\*[\s\S]*?\*\/|\/\/[^\n]*/g, "");
const body = (text, signature) => {
  const start = text.indexOf(signature);
  const end = text.indexOf("\n}", start);
  if (start < 0 || end < 0) throw new Error(`Cannot read llama.cpp declaration ${signature}`);
  return text.slice(start, end);
};
const cases = text => new Set(Array.from(text.matchAll(/case LLM_ARCH_(\w+):/g), match => match[1]));
const archSource = strip(source("llama-arch.cpp"));
const modelSource = strip(source("llama-model.cpp"));
const mappings = new Map(Array.from(body(modelSource, "static llama_model * llama_model_mapping")
  .matchAll(/case LLM_ARCH_(\w+):\s*return new (llama_model_\w+)\(params\);/g), ([, id, model]) => [id, model]));
const memory = body(modelSource, "llama_memory_i * llama_model::create_memory");
const emptyCases = memory.match(/((?:\s*case LLM_ARCH_\w+:)+)\s*\{\s*res = nullptr;/);
if (!emptyCases) throw new Error("Cannot identify the native no-cache cases.");
const noCache = cases(emptyCases[1]);
const explicitCache = cases(memory.split("default:")[0]);
const hybrid = cases(body(archSource, "bool llm_arch_is_hybrid"));
const recurrent = cases(body(archSource, "bool llm_arch_is_recurrent"));
const inheritance = new Map(Array.from(source("models/models.h")
  .matchAll(/^struct (llama_model_\w+) : public (llama_model_\w+) \{/gm), ([, model, parent]) => [model, parent]));
const methods = new Map();
for (const file of readdirSync(join(checkout, "src/models")).filter(file => file.endsWith(".cpp"))) {
  const code = strip(source(`models/${file}`));
  for (const match of code.matchAll(/^void (llama_model_\w+)::load_arch_hparams\(/gm)) {
    methods.set(match[1], body(code, match[0]));
  }
}

const entries = Array.from(body(archSource, "static const std::map<llm_arch, const char *> LLM_ARCH_NAMES")
  .matchAll(/\{ LLM_ARCH_(\w+)\s*,\s*"([^"]+)"\s*\}/g))
  .filter(([, id]) => id !== "UNKNOWN");
if (!entries.length || !mappings.size) throw new Error("Cannot read the native architecture list.");

const architectures = Object.fromEntries(entries.map(([, id, name]) => {
  if (!mappings.has(id)) return [name, {cache: "unsupported"}];
  if (["CLIP", "DFLASH", "EAGLE3", "GEMMA4_ASSISTANT"].includes(id)) {
    return [name, {cache: "auxiliary"}];
  }
  if (noCache.has(id)) return [name, {cache: "none"}];
  if (explicitCache.has(id) || recurrent.has(id) || hybrid.has(id)) return [name, {cache: "special"}];

  // Ordinary cache construction still depends on the model's hparam loader.
  // Leave modified geometry, compressed attention and unfamiliar inheritance
  // to the explicit estimators, even when they use the default constructor.
  const loaders = [];
  for (let model = mappings.get(id); model && model !== "llama_model_base"; model = inheritance.get(model)) {
    if (methods.has(model)) loaders.push(methods.get(model));
  }
  const hparams = loaders.join("\n");
  if (!hparams ||
      /n_lora_kv|n_layer_all\s*[+=]|n_layer_nextn\s*[+=]|router_layer|kv_source_impl|n_head(?:_kv)?_arr|n_embd_head_[kv]_full\s*=|ATTENTION_KEY_LENGTH_MLA/.test(hparams)) {
    return [name, {cache: "special"}];
  }
  if (!/swa_type\s*=\s*LLAMA_SWA_TYPE_(?!NONE)/.test(hparams)) return [name, {cache: "kv"}];
  if (!/get_key\(LLM_KV_ATTENTION_SLIDING_WINDOW,\s*hparams.n_swa/.test(hparams) ||
      /hparams.n_swa\s*=\s*[1-9]/.test(hparams)) return [name, {cache: "special"}];

  const pattern = hparams.match(/load_swa_pattern\(ml,\s*(\d+)\s*(?:,\s*(true|false))?\s*\)/);
  const arrayOnly = !pattern && /get_arr\(LLM_KV_ATTENTION_SLIDING_WINDOW_PATTERN,\s*hparams.is_swa_impl/.test(hparams);
  if (!pattern && !arrayOnly) return [name, {cache: "special"}];
  return [name, {cache: "kv", sliding: {
    ...(pattern ? {interval: Number(pattern[1])} : {}),
    ...(pattern?.[2] === "true" ? {denseFirst: true} : {}),
    ...(!/get_key\(LLM_KV_ATTENTION_SLIDING_WINDOW,\s*hparams.n_swa,\s*false\)/.test(hparams) ? {required: true} : {}),
  }}];
}).sort(([left], [right]) => left < right ? -1 : left > right ? 1 : 0));
const output = new URL("../src/lib/llamaRuntimeArchitectures.json", import.meta.url);
const generated = `{\n  "commit": ${JSON.stringify(commit)},\n  "architectures": {\n${Object.entries(architectures)
  .map(([name, layout]) => `    ${JSON.stringify(name)}: ${JSON.stringify(layout)}`).join(",\n")}\n  }\n}\n`;
if (process.argv.includes("--check")) {
  if (readFileSync(output, "utf8") !== generated) throw new Error("The checked-in architecture table is stale.");
} else {
  writeFileSync(output, generated);
}

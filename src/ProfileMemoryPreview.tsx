import { useMemo } from "react";
import { Disclosure } from "./Disclosure";
import { modelFit } from "./lib/discovery";
import { profileMemoryConfiguration } from "./lib/memoryConfiguration";
import { configurationModel } from "./lib/modelConfigurations";
import { AUTO_CONTEXT_LABEL, isAutoContext } from "./lib/modelContext";
import type { RuntimeDeviceReport } from "./lib/runtimeDevices";
import type { AppSnapshot, ModelProfile, ScannedModel, Settings } from "./lib/types";
import "./profile-memory.css";

const amount = (bytes: number | null | undefined) => bytes == null ? "Unknown" : `≈${(bytes / 1024 ** 3).toFixed(2)} GiB`;
export function ProfileMemoryPreview({profile, settings, library, hardware, runtimeReport}: {
  profile: ModelProfile; settings: Settings; library: ScannedModel[];
  hardware: AppSnapshot["system"] | null; runtimeReport: RuntimeDeviceReport | null;
}) {
  const fit = useMemo(() => {
    const model = configurationModel(profile, library);
    if (!model) return null;
    const config = profileMemoryConfiguration(settings, profile, runtimeReport, hardware, model, library);
    const estimate = modelFit(model, config.hardware, config.contextTokens,
      profile.gpuLayers ?? settings.gpuLayers, model.memoryMetadata ?? null, config.options);
    return {...estimate, reason: `${config.deviceReason} ${estimate.reason}`.trim()};
  }, [profile, settings, library, hardware, runtimeReport]);
  if (!fit) return null;
  const autoContext = isAutoContext(profile, settings.contextSize);
  const memoryValues = [
    ["Weights", amount(fit.weightsBytes)],
    ["KV cache", autoContext ? AUTO_CONTEXT_LABEL : amount(fit.kvCacheBytes)],
    ["Working buffers", amount(fit.runtimeReserveBytes)],
    ...(profile.draft || profile.projectorPath || profile.lora ? [["Auxiliaries", amount(fit.auxiliaryBytes)]] : []),
  ];
  return <Disclosure className="profile-memory-preview" summary={<>
    <span>Memory estimate</span>
    <span className="profile-memory-summary">{fit.estimatedBytes === null || fit.confidence === "incomplete" ? "Partial estimate" : fit.placement === "shared"
      ? `${amount(fit.estimatedBytes)} shared`
      : `${amount(fit.ramEstimateBytes ?? (fit.placement === "cpu" ? fit.estimatedBytes : null))} RAM${fit.placement === "cpu" ? "" : ` · ${amount(fit.vramEstimateBytes)} VRAM`}`}</span>
  </>}>
    <dl className="profile-memory-values">
      {memoryValues.map(([label, value]) => <div key={label}><dt>{label}</dt><dd>{value}</dd></div>)}
    </dl>
    <p className="form-help">{fit.reason}</p>
  </Disclosure>;
}

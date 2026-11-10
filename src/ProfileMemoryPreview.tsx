import { useMemo } from "react";
import { Disclosure } from "./Disclosure";
import { modelFit } from "./lib/discovery";
import { profileMemoryConfiguration } from "./lib/memoryConfiguration";
import type { RuntimeDeviceReport } from "./lib/runtimeDevices";
import type { AppSnapshot, ModelProfile, ScannedModel, Settings } from "./lib/types";
import "./profile-memory.css";

const amount = (bytes: number | null | undefined) => bytes == null ? "Unknown" : `≈${(bytes / 1024 ** 3).toFixed(2)} GiB`;
export function ProfileMemoryPreview({profile, settings, library, hardware, runtimeReport}: {
  profile: ModelProfile; settings: Settings; library: ScannedModel[];
  hardware: AppSnapshot["system"] | null; runtimeReport: RuntimeDeviceReport | null;
}) {
  const fit = useMemo(() => {
    const model = library.find(file => file.path === profile.modelPath);
    if (!model) return null;
    const config = profileMemoryConfiguration(settings, profile, runtimeReport, hardware, model, library);
    const estimate = modelFit(model, config.hardware, config.contextTokens,
      profile.gpuLayers ?? settings.gpuLayers, model.memoryMetadata ?? null, config.options);
    return {...estimate, reason: `${config.deviceReason} ${estimate.reason}`.trim()};
  }, [profile, settings, library, hardware, runtimeReport]);
  if (!fit) return null;
  return <Disclosure className="profile-memory-preview" summary={<>
    <span>Memory estimate</span>
    <span className="profile-memory-summary">{fit.estimatedBytes === null || fit.confidence === "incomplete" ? "Incomplete" : fit.placement === "shared"
      ? `${amount(fit.estimatedBytes)} shared`
      : `${amount(fit.ramEstimateBytes ?? (fit.placement === "cpu" ? fit.estimatedBytes : null))} RAM${fit.placement === "cpu" ? "" : ` · ${amount(fit.vramEstimateBytes)} VRAM`}`}</span>
  </>}>
    <dl className="profile-memory-values">
      {[["Weights", fit.weightsBytes], ["KV cache", fit.kvCacheBytes], ["Working buffers", fit.runtimeReserveBytes], ...(profile.draft || profile.projectorPath || profile.lora ? [["Auxiliaries", fit.auxiliaryBytes]] : [])].map(([label, value]) => <div key={String(label)}><dt>{String(label)}</dt><dd>{amount(value as number | null)}</dd></div>)}
    </dl>
    <p className="form-help">{fit.reason}</p>
  </Disclosure>;
}

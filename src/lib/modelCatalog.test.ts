import { expect, it } from "vitest";
import { modelCatalogAvailability } from "./modelCatalog";
import type { ScannedModel, DownloadJob } from "./types";
it("uses actual local receipt hashes and active jobs for consistent card and review availability", () => {
  const sha = "a".repeat(64),
    model = { downloadSha256: sha } as ScannedModel;
  expect(modelCatalogAvailability(sha, [model], []).label).toBe("Downloaded");
  const job = { sha256: sha, state: "downloading" } as DownloadJob;
  expect(modelCatalogAvailability(sha, [], [job]).label).toBe("Downloading");
  expect(
    modelCatalogAvailability(sha, [], [{ ...job, state: "completed" }]).blocked,
  ).toBe(false);
  expect(
    modelCatalogAvailability(sha, [], [{ ...job, state: "paused" }]).blocked,
  ).toBe(false);
  expect(modelCatalogAvailability(undefined, [model], [job]).blocked).toBe(
    false,
  );
});

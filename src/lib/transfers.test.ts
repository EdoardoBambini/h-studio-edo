import { afterEach, expect, it, vi } from "vitest";
import { getAppTransfers } from "./transfers";
import { reportTransfer } from "./marketplaces";

afterEach(() => vi.unstubAllGlobals());
it("records a marketplace installation before publishing, without a mounted download panel", () => {
  const events = new EventTarget();
  vi.stubGlobal("window", events);
  const id = "marketplace:fixture:transfer-regression";
  let published = 0;
  events.addEventListener("hstudio-transfer", event => {
    const detail = (event as CustomEvent).detail;
    expect(getAppTransfers().find(transfer => transfer.id === id)?.state).toBe(detail.state);
    published++;
  });
  reportTransfer({id, label: "Example", kind: "plugin", state: "installing"});
  expect(getAppTransfers().some(transfer => transfer.id === id && transfer.state === "installing")).toBe(true);
  reportTransfer({id, label: "Example", kind: "plugin", state: "completed"});
  expect(getAppTransfers().filter(transfer => transfer.id === id)).toHaveLength(1);
  expect(getAppTransfers().find(transfer => transfer.id === id)?.state).toBe("completed");
  expect(published).toBe(2);
});

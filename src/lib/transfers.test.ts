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

it("removes only stopped transfers without changing another installation", async () => {
  const {recordAppTransfer, removeAppTransfer} = await import("./transfers");
  recordAppTransfer({id: "running-removal", label: "Running", kind: "skill", state: "installing"});
  recordAppTransfer({id: "failed-removal", label: "Failed", kind: "plugin", state: "failed"});
  expect(removeAppTransfer("running-removal")).toBe(false);
  expect(removeAppTransfer("failed-removal")).toBe(true);
  expect(getAppTransfers().some(item => item.id === "failed-removal")).toBe(false);
  expect(getAppTransfers().some(item => item.id === "running-removal")).toBe(true);
  recordAppTransfer({id: "running-removal", label: "Running", kind: "skill", state: "completed"});
  expect(removeAppTransfer("running-removal")).toBe(true);
});

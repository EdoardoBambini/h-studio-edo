import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
const mocks = vi.hoisted(() => ({ native: true, popup: vi.fn(), create: vi.fn() }));
vi.mock("./bridge", () => ({ isNative: () => mocks.native }));
vi.mock("@tauri-apps/api/menu", () => ({ Menu: { new: mocks.create } }));
import { initializeDesktopContextMenu } from "./desktopContextMenu";

class FakeElement { closest() { return this; } }
class FakeHTMLElement extends FakeElement { isContentEditable = false; }
class FakeInput extends FakeHTMLElement {
  type = "text";
  disabled = false;
  readOnly = false;
  focus = vi.fn();
}
class FakeTextarea extends FakeInput {}

describe("desktop context menus", () => {
  let handler: (event: MouseEvent) => void;
  let selection: string;
  beforeEach(() => {
    mocks.native = true;
    mocks.popup.mockClear();
    mocks.create.mockImplementation(async () => ({ popup: mocks.popup }));
    selection = "";
    handler = undefined!;
    vi.stubGlobal("Element", FakeElement);
    vi.stubGlobal("HTMLElement", FakeHTMLElement);
    vi.stubGlobal("HTMLInputElement", FakeInput);
    vi.stubGlobal("HTMLTextAreaElement", FakeTextarea);
    vi.stubGlobal("document", { addEventListener: vi.fn((_type, callback) => { handler = callback; }) });
    vi.stubGlobal("window", { getSelection: () => ({ toString: () => selection }) });
  });
  afterEach(() => vi.unstubAllGlobals());
  async function click(target = new FakeElement(), handled = false) {
    const event = { target, defaultPrevented: handled, clientX: 20, clientY: 30,
      preventDefault: vi.fn(), stopPropagation: vi.fn() };
    handler(event as unknown as MouseEvent);
    await new Promise(resolve => setTimeout(resolve, 0));
    expect(event.stopPropagation).not.toHaveBeenCalled();
    return event;
  }
  it("does not change browser or remote-chat context menus", () => {
    mocks.native = false;
    initializeDesktopContextMenu();
    expect(document.addEventListener).not.toHaveBeenCalled();
  });
  it("leaves an app-handled right click alone", async () => {
    initializeDesktopContextMenu();
    const event = await click(new FakeElement(), true);
    expect(event.preventDefault).not.toHaveBeenCalled();
    expect(mocks.popup).not.toHaveBeenCalled();
  });
  it("suppresses the browser fallback without stopping right-click propagation", async () => {
    initializeDesktopContextMenu();
    expect((await click()).preventDefault).toHaveBeenCalled();
    expect(mocks.popup).not.toHaveBeenCalled();
  });
  it("preserves native editing commands in text fields", async () => {
    initializeDesktopContextMenu();
    const input = new FakeInput();
    await click(input);
    expect(input.focus).toHaveBeenCalledWith({ preventScroll: true });
    expect(mocks.create).toHaveBeenCalledWith({ items: [{ item: "Cut" }, { item: "Copy" }, { item: "Paste" }, { item: "SelectAll" }] });
    expect(mocks.popup).toHaveBeenCalled();
  });
  it("preserves copying selected text", async () => {
    initializeDesktopContextMenu();
    selection = "Selected message";
    await click();
    expect(mocks.create).toHaveBeenCalledWith({ items: [{ item: "Copy" }] });
    expect(mocks.popup).toHaveBeenCalled();
  });
  it("allows paste but no copying from password fields", async () => {
    initializeDesktopContextMenu();
    const input = new FakeInput(); input.type = "password";
    await click(input);
    expect(mocks.create).toHaveBeenCalledWith({ items: [{ item: "Paste" }, { item: "SelectAll" }] });
  });
});

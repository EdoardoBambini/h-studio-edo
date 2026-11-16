import { describe, expect, it, vi } from "vitest";
import { catalogMenuActions, type CatalogMenuItem } from "./CatalogControls";
import { runMenuAction } from "./lib/actionMenu";

describe("catalog action submenus", () => {
  it("retains variant children and the separated final creation action", async () => {
    const edit = vi.fn(), create = vi.fn();
    const items: CatalogMenuItem[] = [{id: "variants", label: "Variants", items: [
      {id: "variant:stable-id", label: "Code & review", icon: "settings", onSelect: edit},
      {id: "create-variant", label: "Create variant", icon: "plus", separatorBefore: true, onSelect: create},
    ]}];
    const [parent] = catalogMenuActions(items);
    expect(parent.action).toBeUndefined();
    expect(parent.items?.map(item => item.id)).toEqual(["variant:stable-id", "create-variant"]);
    expect(parent.items?.[1].separatorBefore).toBe(true);
    await runMenuAction(parent.items![0]);
    expect(edit).toHaveBeenCalledOnce();
    expect(create).not.toHaveBeenCalled();
    await runMenuAction(parent.items![1]);
    expect(create).toHaveBeenCalledOnce();
    expect(items[0].items?.[0].label).toBe("Code & review");
  });

  it("keeps creation restrictions on the leaf without blocking existing variants", async () => {
    const edit = vi.fn(), create = vi.fn();
    const [parent] = catalogMenuActions([{id: "variants", label: "Variants", items: [
      {id: "existing", label: "Existing", onSelect: edit},
      {id: "create", label: "Create variant", disabled: true, reason: "Model is loading", onSelect: create},
    ]}]);
    expect(parent.disabled).toBeUndefined();
    expect(parent.items?.[1].reason).toBe("Model is loading");
    await runMenuAction(parent.items![1]);
    expect(create).not.toHaveBeenCalled();
    await runMenuAction(parent.items![0]);
    expect(edit).toHaveBeenCalledOnce();
  });
});

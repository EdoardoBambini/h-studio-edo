import { createElement, type ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { ChatModelMenuRow, type ChatModelOption } from "./ChatModelPicker";

const external: ChatModelOption = {
  alias: "external:remote-qwen",
  source: "external",
  label: "Remote Qwen",
  efforts: [],
};

describe("model menu actions", () => {
  it("selects an external model independently from editing its connection", () => {
    const onChoose = vi.fn();
    const onEdit = vi.fn();
    const row = ChatModelMenuRow({ option: external, selected: false, onChoose, onEdit });
    const [selection, edit] = row.props.children as ReactElement<{ onClick: () => void }>[];
    selection.props.onClick();
    expect(onChoose).toHaveBeenCalledWith(external);
    expect(onEdit).not.toHaveBeenCalled();
    edit.props.onClick();
    expect(onEdit).toHaveBeenCalledWith(external.alias);
    expect(onChoose).toHaveBeenCalledTimes(1);
  });

  it("offers the same reasoning submenu semantics for internal and external models", () => {
    for (const source of ["internal", "external"] as const) {
      const html = renderToStaticMarkup(createElement(ChatModelMenuRow, {
        option: { ...external, source, efforts: ["low", "high"] },
        selected: true,
        onChoose: () => {},
        onEdit: () => {},
      }));
      expect(html).toContain('class="chat-model-select" role="menuitem" aria-haspopup="menu"');
      expect(html).not.toContain('aria-checked=');
      expect(html.includes('aria-label="Edit Remote Qwen"')).toBe(source === "external");
    }
  });

  it("keeps selection and configuration as separate accessible controls", () => {
    const html = renderToStaticMarkup(createElement(ChatModelMenuRow, {
      option: external, selected: true, onChoose: () => {}, onEdit: () => {},
    }));
    expect(html).toContain('role="menuitemradio" aria-checked="true"');
    expect(html).toContain('class="chat-model-edit" role="menuitem" aria-label="Edit Remote Qwen" aria-haspopup="dialog"');
    expect(html.match(/<button/g)).toHaveLength(2);
  });
});

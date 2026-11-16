import { createElement, type ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { ChatModelMenuRow, ChatModelPicker, type ChatModelOption } from "./ChatModelPicker";

const external: ChatModelOption = {
  alias: "external:remote-qwen",
  source: "external",
  label: "Remote Qwen",
  efforts: [],
};

describe("model menu actions", () => {
  it("opens model settings by the same stable configuration identity used for selection", () => {
    const option = { ...external, alias: "configuration:local-qwen", source: "internal" as const };
    const onChoose = vi.fn(), onEdit = vi.fn();
    const row = ChatModelMenuRow({ option, selected: false, onChoose, onEdit });
    const [selection, edit] = row.props.children as ReactElement<{ onClick: () => void }>[];
    edit.props.onClick();
    expect(onEdit).toHaveBeenCalledWith("configuration:local-qwen");
    expect(onChoose).not.toHaveBeenCalled();
    selection.props.onClick();
    expect(onChoose).toHaveBeenCalledWith(option);
  });
  it("disables model settings using the supplied library restriction", () => {
    const html = renderToStaticMarkup(createElement(ChatModelMenuRow, {
      option: { ...external, source: "internal", editDisabledReason: "The model catalog is updating." },
      selected: false, onChoose: () => {}, onEdit: () => {},
    }));
    expect(html).toContain('aria-haspopup="dialog" disabled=""');
  });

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
      expect(html).toContain('aria-label="Edit Remote Qwen"');
    }
  });

  it("keeps selection and configuration as separate accessible controls", () => {
    const html = renderToStaticMarkup(createElement(ChatModelMenuRow, {
      option: external, selected: true, onChoose: () => {}, onEdit: () => {},
    }));
    expect(html).toContain('role="menuitemradio" aria-checked="true"');
    expect(html).toContain('class="chat-model-edit" role="menuitem" aria-label="Edit Remote Qwen" aria-haspopup="dialog"');
    expect(html).toContain('data-icon="settings"');
    expect(html.match(/<button/g)).toHaveLength(2);
  });

  it("does not show an internal identifier as the label when its configuration was removed", () => {
    const html = renderToStaticMarkup(createElement(ChatModelPicker, {
      options: [], value: "configuration:removed-id", effort: null, disabled: false,
      onSelect: () => {},
    }));
    expect(html).toContain("Unavailable model");
    expect(html).not.toContain("configuration:removed-id");
  });
});

import { createElement, type ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { ChatImageSizeOptions, ChatModelMenuRow, ChatModelPicker, type ChatModelOption } from "./ChatModelPicker";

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


describe("image model defaults in chat", () => {
  const option: ChatModelOption = {alias:"configuration:image", label:"Image model", efforts:[], imageModel:true, defaultImageSize:{width:512,height:384}};
  it("shows the saved model resolution in the closed model selector", () => {
    const render=(imageSize?:{width:number;height:number}|null) => renderToStaticMarkup(createElement(ChatModelPicker,{
      options:[option],value:option.alias,effort:null,imageSize,disabled:false,onSelect:()=>{},
    }));
    expect(render(null)).toContain("512 × 384");
    expect(render({width:256,height:256})).toContain("256 × 256");
    expect(render(null)).not.toContain("256 × 256");
  });
  it("opens on the inherited model ratio and keeps the model default explicitly identified", () => {
    const html=renderToStaticMarkup(createElement(ChatImageSizeOptions,{option,imageSize:null,disabled:false,onChoose:()=>{}}));
    expect(html).toMatch(/aria-checked="true">4:3<\/button>/);
    expect(html).toContain("Model default<small>512 × 384</small>");
    expect(html).not.toMatch(/aria-checked="true">1:1<\/button>/);
  });
  it("uses a chat override while retaining the saved default as a selectable alternative", () => {
    const html=renderToStaticMarkup(createElement(ChatImageSizeOptions,{option,imageSize:{width:256,height:256},disabled:false,onChoose:()=>{}}));
    expect(html).toMatch(/aria-checked="true">1:1<\/button>/);
    expect(html).toContain("Model default<small>512 × 384</small>");
    expect(html).toContain('aria-checked="true"><span>256 × 256</span>');
  });
  it("preserves a native resolution and ratio outside the standard presets", () => {
    const native={...option,defaultImageSize:{width:640,height:512}};
    const html=renderToStaticMarkup(createElement(ChatImageSizeOptions,{option:native,imageSize:null,disabled:false,onChoose:()=>{}}));
    expect(html).toMatch(/aria-checked="true">5:4<\/button>/);
    expect(html).toContain("Model default<small>640 × 512</small>");
    expect(html).toContain("<span>640 × 512</span>");
  });
});

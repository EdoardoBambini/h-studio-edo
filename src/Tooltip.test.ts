import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { Tooltip } from "./Tooltip";
import { ControlHint } from "./ui";
describe("empty tooltip content", () => {
  it.each(["", "  "])("does not create a tooltip or extra tab stop for %j", content => {
    const button=createElement("button",null,"Delete chat");
    expect(renderToStaticMarkup(createElement(Tooltip,{content,focusable:true,children:button}))).toBe("<button>Delete chat</button>");
    expect(renderToStaticMarkup(createElement(ControlHint,{reason:content,children:button}))).toBe("<button>Delete chat</button>");
  });
  it("can preserve an optional hint's trigger without exposing empty information", () => {
    const html=renderToStaticMarkup(createElement(Tooltip,{content:"",focusable:true,keepMounted:true,children:createElement("button",null,"Toggle")}));
    expect(html).toContain('class="tooltip-trigger ');
    expect(html).toContain("<button>Toggle</button>");
    expect(html).not.toMatch(/tabindex|aria-description|aria-describedby|role="tooltip"/);
  });
});

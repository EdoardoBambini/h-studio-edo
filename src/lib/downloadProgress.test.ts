import {describe,it,expect} from "vitest";
import {downloadPhase, overallDownloadProgress, remainingDownloadTime} from "./downloadProgress";
import type {DownloadJob} from "./types";
const model=(bytes:number,total:number|null,state="downloading")=>({downloadedBytes:bytes,totalBytes:total,state} as DownloadJob);
describe("toolbar download progress",()=>{
  it("weights known model downloads by bytes and excludes terminal rows",()=>{
    expect(overallDownloadProgress([model(42,100),model(1000,1000,"completed")],[])).toBe(42);
    expect(overallDownloadProgress([model(50,100),model(0,300)],[])).toBe(12.5);
  });
  it("does not invent progress for unknown or incompatible units",()=>{
    expect(overallDownloadProgress([model(5,null)],[])).toBeNull();
    expect(overallDownloadProgress([model(100,100,"removing")],[])).toBeNull();
    expect(overallDownloadProgress([model(5,10)], [{id:"x",kind:"skill",label:"Install",state:"installing",progress:75}])).toBeNull();
    expect(overallDownloadProgress([],[])).toBeNull();
  });
  it("supports actual skill and plugin percentages",()=>{
    expect(overallDownloadProgress([], [{id:"x",kind:"plugin",label:"Install",state:"installing",progress:75}])).toBe(75);
    expect(overallDownloadProgress([], [{id:"x",kind:"plugin",label:"Install",state:"checking"}])).toBeNull();
  });
  it("keeps malformed or out-of-range progress out of the display",()=>{
    expect(overallDownloadProgress([model(120,100)],[])).toBe(100);
    expect(overallDownloadProgress([model(Number.NaN,100)],[])).toBeNull();
  });
});

it("uses hashed bytes instead of received bytes during verification", () => {
  const verifying = {...model(100, 100, "verifying"), verification: {
    processedBytes: 25, totalBytes: 100, bytesPerSecond: 5,
  }};
  expect(downloadPhase(verifying)?.processedBytes).toBe(25);
  expect(overallDownloadProgress([verifying], [])).toBe(25);
  expect(overallDownloadProgress([verifying, model(5, 10)], [])).toBeNull();
  expect(overallDownloadProgress([model(100, 100, "verifying")], [])).toBeNull();
});

it("estimates remaining time only while work and a usable rate remain", () => {
  expect(remainingDownloadTime(25, 100, 5)).toBe("~15s left");
  expect(remainingDownloadTime(0, 650, 10)).toBe("~2m left");
  expect(remainingDownloadTime(0, 3600, 1)).toBe("~1h left");
  expect(remainingDownloadTime(100, 100, 5)).toBeNull();
  expect(remainingDownloadTime(25, 100, 0)).toBeNull();
});

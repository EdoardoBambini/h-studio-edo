#!/usr/bin/env node
/** Acquire only exact, integrity-pinned upstream packages; no compiler or GPU SDK. */
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {acquireRuntime} from './runtime-packages.mjs';

export function runtimeArguments(args) {
  // Source launches and distributed builds share the small, immediately usable
  // baseline. Optional acceleration is installed explicitly from the app.
  const options={mode:'baseline'};
  for (const argument of args) {
    if(argument==='--baseline')options.mode='baseline';
    else if(argument==='--all-backends')options.mode='all';
    else if(argument==='--auto')options.mode='auto';
    else if(argument==='--force')options.force=true;
    else if(argument.startsWith('--backend='))options.backend=argument.slice(10);
    else if(argument.startsWith('--cuda-major='))options.cudaMajor=argument.slice(13);
    else if(argument.startsWith('--target='))options.target=path.resolve(argument.slice(9));
    else throw Error(`Unknown runtime argument: ${argument}`);
  }
  return options;
}

export async function main(args=process.argv.slice(2)) {
  const root=path.resolve(path.dirname(fileURLToPath(import.meta.url)),'..');
  await acquireRuntime({root,...runtimeArguments(args)});
}
if(process.argv[1]&&path.resolve(process.argv[1])===fileURLToPath(import.meta.url)) {
  try{await main();}catch(error){console.error(error instanceof Error?error.message:String(error));process.exitCode=1;}
}

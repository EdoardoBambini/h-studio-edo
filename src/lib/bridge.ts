import {invoke} from '@tauri-apps/api/core';
import type {AppSnapshot,Settings,ScannedModel,HubModel,HubFile,DownloadJob} from './types';
export const isNative=()=>typeof window!=='undefined'&&'__TAURI_INTERNALS__' in window;
async function call<T>(command:string,args:Record<string,unknown>={}):Promise<T>{if(!isNative())throw new Error('Open the desktop app to access the bundled runner and local files.');return invoke<T>(command,args);}
export const api={
 getSnapshot:()=>call<AppSnapshot>('get_snapshot'),getSettings:()=>call<Settings>('get_settings'),saveSettings:(settings:Settings)=>call<Settings>('save_settings',{settings}),
 chooseDirectories:()=>call<string[]>('choose_directories'),scanModels:()=>call<ScannedModel[]>('scan_models'),
 startRunner:()=>call<void>('start_runner'),stopRunner:()=>call<void>('stop_runner'),
 loadModel:(modelId:string)=>call<void>('model_action',{modelId,action:'load'}),unloadModel:(modelId:string)=>call<void>('model_action',{modelId,action:'unload'}),
 searchModels:(query:string)=>call<HubModel[]>('search_models',{query}),listRepositoryFiles:(repo:string)=>call<HubFile[]>('list_repository_files',{repo}),
 startDownload:(repo:string,file:string,revision:string)=>call<DownloadJob>('start_download',{repo,file,revision}),cancelDownload:(id:string)=>call<void>('cancel_download',{id}),

};
export const DEFAULT_SETTINGS:Settings={apiPort:8082,runnerPath:'',modelDirectories:[],downloadDirectory:'',runnerAutostart:false,appAutostart:false,startMinimized:false,closeToTray:true,contextSize:32768,gpuLayers:'all',device:'',amdVulkanWorkaround:false,exposedModelPaths:[]};

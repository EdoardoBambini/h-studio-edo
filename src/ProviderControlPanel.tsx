import { useCallback, useEffect, useState } from "react";
import { api } from "./lib/bridge";
import type { AppSnapshot, ScannedModel, Settings } from "./lib/types";
import { idleLabel, modelAction, modelActionBlocked, modelControlState, type ProviderModels } from "./lib/providerControl";
import { chatProfileModelReason } from "./lib/draftModels";
import { Button, Modal } from "./ui";
import { Icon } from "./icons";
import "./provider-control.css";

export function ProviderControlPanel({snapshot,settings,busy=false,onStart,onStop,onRefresh,onNotify,onClose,onManageModels,deviceName}:{
  snapshot:(Pick<AppSnapshot,"runner"> & Partial<Pick<AppSnapshot,"library">>)|null;settings?:Settings;busy?:boolean;onStart:()=>void|Promise<void>;onStop:()=>void|Promise<void>;
  onRefresh?:()=>void|Promise<void>;onNotify:(message:string,error?:boolean)=>void;onClose:()=>void;onManageModels?:(model?:ScannedModel)=>void;deviceName?:string;
}) {
  const [confirmStop,setConfirmStop]=useState(false);
  const [models,setModels]=useState<ProviderModels|null>(null);
  const [working,setWorking]=useState<Record<string,"load"|"unload">>({});
  const [error,setError]=useState<string|null>(null);
  const [now,setNow]=useState(Date.now());
  const [sampled,setSampled]=useState(Date.now());
  const refresh=useCallback(async()=>{
    const result=await api.providerModels();
    setModels(result);setSampled(Date.now());setError(null);
  },[]);
  useEffect(()=>{
    let active=true;let fetching=false;
    const poll=async()=>{if(fetching)return;fetching=true;try{const result=await api.providerModels();if(active){setModels(result);setSampled(Date.now());setError(null);}}catch(reason){if(active)setError(String(reason));}finally{fetching=false;}};
    void poll();const timer=window.setInterval(()=>void poll(),2500);const clock=window.setInterval(()=>setNow(Date.now()),1000);
    return()=>{active=false;clearInterval(timer);clearInterval(clock);};
  },[]);
  const running=models?.providerRunning??!!snapshot?.runner.active;
  const transitioning=busy||["starting","stopping"].includes(snapshot?.runner.state||"");
  const change=async(alias:string,action:"load"|"unload")=>{
    setWorking(previous=>({...previous,[alias]:action}));
    try{await(action==="load"?api.loadProviderModel(alias):api.unloadProviderModel(alias));await refresh();await onRefresh?.();}
    catch(reason){onNotify(String(reason),true);}
    finally{setWorking(previous=>{const next={...previous};delete next[alias];return next;});}
  };
  const listed=new Set(settings?.modelProfiles.map(profile=>profile.modelPath)||[]);
  const withoutProfile=settings?snapshot?.library?.filter(model=>!chatProfileModelReason(model)&&!listed.has(model.path))||[]:[];
  const providerAction=async(start:boolean)=>{
    try {
      await (start ? onStart() : onStop());
    } catch (reason) {
      onNotify(String(reason), true);
      return;
    }
    try {
      await onRefresh?.();
      await refresh();
    } catch {
      // The panel polls the catalog and reports persistent read errors separately.
    }
  };
  const imageProfiles = models?.imageProfiles ?? settings?.imageProfiles ?? [];
  const imageJob = models?.imageJob ?? snapshot?.runner.imageJob;
  const requestStop=()=>{
    if(imageJob || models?.models.some(model=>["loaded","loading","transitioning"].includes(model.state))||(snapshot?.runner.mutation?.activeRequests||0)>0) setConfirmStop(true);
    else void providerAction(false);
  };
  if(confirmStop){
    const names=[...(models?.models.filter(model=>["loaded","loading","transitioning"].includes(model.state)).map(model=>model.name)||[]), ...(imageJob ? [imageJob.modelName] : [])];
    return <Modal title={deviceName?`Stop the provider on ${deviceName}?`:"Stop the provider?"} onClose={()=>setConfirmStop(false)}
      footer={<><Button disabled={busy} onClick={()=>setConfirmStop(false)}>Cancel</Button><Button variant="danger" busy={busy} onClick={()=>void providerAction(false).then(()=>setConfirmStop(false))}>Stop provider</Button></>}>
      <p>{names.length?`${names.join(", ")} ${names.length===1?"is":"are"} loaded. `:""}Stopping the provider will unload its models and interrupt any generations in progress.</p>
    </Modal>;
  }
  return <Modal title="Provider control panel" onClose={onClose} className="provider-control-panel">
    <div className="provider-control-summary">
      <div className="provider-control-identity"><span className={`status-dot ${running?((imageJob || models?.models.some(model=>model.state==="loaded"))?"ready":"online"):""}`}/><strong>{transitioning?(snapshot?.runner.state==="stopping"?"Stopping provider":"Starting provider"):running?"Provider online":"Provider stopped"}</strong>
        {models&&<small>Up to {models.maxLoadedModels} text models can stay loaded · {models.idleTimeoutSeconds?`Release after ${models.idleTimeoutSeconds}s idle`:"Automatic release off"}</small>}
      </div>
      <div className="provider-control-action"><Button variant={running ? "" : "primary"} icon={running?"stop":"play"} busy={transitioning} disabled={Object.keys(working).length>0} disabledReason="Wait for the model operation to finish." onClick={()=>{if(running)requestStop();else void providerAction(true);}}>{running?"Stop provider":"Start provider"}</Button></div>
    </div>
    {models?.sharedMemoryScheduling&&<p className="form-help">Idle models may be released before loading another.</p>}
    {error&&!transitioning&&<p className="form-help" role="status">{error}</p>}
    <div className="provider-control-models">
      {models?.models.map(model=>{
        const action=modelAction(model);const blocked=modelActionBlocked(model,running)|| (transitioning?"Wait for the provider to finish starting or stopping.":null);
        const local=working[model.id];const remaining=model.idleRemainingSeconds===null?null:Math.max(0,model.idleRemainingSeconds-Math.max(0,now-sampled)/1000);
        return <div className="provider-control-model" key={model.id}>
          <span className="provider-control-icon"><Icon name="model"/></span>
          <div className="provider-control-model-info"><strong title={model.name}>{model.name}</strong><span>{local && model.state !== "loading" ? (local === "load" ? "Loading" : "Unloading") : modelControlState(model)}{model.contextSize?` · ${model.contextSize.toLocaleString()} context`:""}</span>
            {remaining!==null&&model.state==="loaded"&&model.activeRequests===0&&<small>{idleLabel(remaining)}</small>}
            {model.error&&<small className="danger-text">{model.error}</small>}
          </div>
          <div className="provider-control-action"><Button small icon={action==="load"?"play":"stop"} busy={!!local} disabled={!!blocked} disabledReason={blocked||undefined} onClick={()=>void change(model.id,action)}>{action==="load"?"Load":"Unload"}</Button></div>
        </div>;
      })}
      {imageProfiles.map(profile => {
        const active = imageJob?.profileAlias === profile.apiAlias;
        return <div className="provider-control-model" key={`image:${profile.id}`}>
          <span className="provider-control-icon"><Icon name="imageGeneration"/></span>
          <div className="provider-control-model-info">
            <strong title={profile.name || profile.apiAlias}>{profile.name || profile.apiAlias}</strong>
            <span>{active ? `Generating · ${imageJob.width} × ${imageJob.height}` : "Loads on request"}</span>
            {active && <small>Released after generation</small>}
          </div>
        </div>;
      })}
      {withoutProfile.map(model=><div className="provider-control-model" key={model.id}><span className="provider-control-icon"><Icon name="model"/></span><div className="provider-control-model-info"><strong title={model.name}>{model.name}</strong><span className="form-help">Preparing model settings…</span></div>{onManageModels&&<div className="provider-control-action"><Button small icon="settings" title="Model settings" onClick={()=>onManageModels(model)}/></div>}</div>)}
      {models&&!models.models.length&&!imageProfiles.length&&!withoutProfile.length&&<div className="provider-control-empty"><Icon name="model"/><p>No models on this computer</p>{onManageModels&&<Button onClick={()=>onManageModels()}>Find models</Button>}</div>}
    </div>
  </Modal>;
}

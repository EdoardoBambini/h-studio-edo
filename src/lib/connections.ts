/** Provider snippets use the allocated context, never a model's training maximum. */
export function connectionConfig(port:number,modelId:string|undefined,contextSize:number,remote=false){
 const api=`http://127.0.0.1:${remote?18082:port}/v1`;
 const model=modelId||'your-model-id';
 const context=Math.max(512,Math.floor(contextSize));
 const output=Math.min(8192,Math.max(256,context-1024));
 const opencode=JSON.stringify({$schema:'https://opencode.ai/config.json',model:`llama-deck/${model}`,provider:{'llama-deck':{npm:'@ai-sdk/openai-compatible',name:'Llama Deck',options:{baseURL:api,apiKey:'local'},models:{[model]:{name:model,tool_call:true,limit:{context,output}}}}}},null,2);
 const pi=JSON.stringify({providers:{'llama-deck':{baseUrl:api,api:'openai-completions',apiKey:'local',models:[{id:model,name:model,reasoning:false,input:['text'],contextWindow:context,maxTokens:output,cost:{input:0,output:0,cacheRead:0,cacheWrite:0}}]}}},null,2);
 const payload=JSON.stringify({model,messages:[{role:'user',content:'Hello from Llama Deck.'}],stream:true});
 const shellQuoted=payload.replaceAll("'", "'\\''");
 const curl=`curl ${api}/chat/completions \\\n  -H 'Content-Type: application/json' \\\n  -d '${shellQuoted}'`;
 return {api,model,context,output,opencode,pi,curl};
}

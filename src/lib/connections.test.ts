import {describe,it,expect} from 'vitest';
import {connectionConfig} from './connections';
describe('harness connection exports',()=>{
 it('keeps exact API aliases and allocated context across clients',()=>{
  const x=connectionConfig(8082,'Qwen3-Coder-Q4-a127',32768);const oc=JSON.parse(x.opencode);const pi=JSON.parse(x.pi);
  expect(oc.model).toBe('llama-deck/Qwen3-Coder-Q4-a127');expect(oc.provider['llama-deck'].models['Qwen3-Coder-Q4-a127'].limit.context).toBe(32768);
  expect(pi.providers['llama-deck'].models[0].id).toBe('Qwen3-Coder-Q4-a127');expect(pi.providers['llama-deck'].models[0].contextWindow).toBe(32768);
  expect(oc.provider['llama-deck'].options.baseURL).toBe('http://127.0.0.1:8082/v1');
 });
 it('cannot export an output budget larger than a small context',()=>{
  for(const context of [512,1024,2048,4096,8192,32768]){
   const x=connectionConfig(8082,'small-model',context);const oc=JSON.parse(x.opencode).provider['llama-deck'].models['small-model'].limit;
   const pi=JSON.parse(x.pi).providers['llama-deck'].models[0];expect(oc.output).toBeLessThan(oc.context);expect(pi.maxTokens).toBeLessThan(pi.contextWindow);
  }
 });
 it('points remote client configs at the forwarded loopback endpoint',()=>{
  const x=connectionConfig(11435,undefined,32768,true);expect(x.api).toBe('http://127.0.0.1:18082/v1');expect(x.model).toBe('your-model-id');expect(JSON.parse(x.pi).providers['llama-deck'].baseUrl).toBe(x.api);
 });
 it('escapes apostrophes in generated shell JSON',()=>{
  const x=connectionConfig(8082,"publisher's model",32768);expect(x.curl).toContain("publisher'\\''s model");expect(JSON.parse(x.opencode).model).toBe("llama-deck/publisher's model");
 });
});

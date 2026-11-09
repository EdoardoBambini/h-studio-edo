/** Audited hStudio extension to the pinned engine's per-device Vulkan allocator.
 * Auto retains upstream detection. On/Off are explicit overrides, never a GPU
 * vendor heuristic. Upstream archives do not advertise this capability.
 */
import {spawn, spawnSync} from 'node:child_process';
import {readFile, writeFile, mkdir, access} from 'node:fs/promises';
import path from 'node:path';

export const VULKAN_POLICY_FEATURE = 'auto-on-off-v1';
export const VULKAN_POLICY_ENV = 'HSTUDIO_VULKAN_MEMORY_WORKAROUND';
export function runtimePolicyReleaseTag(engine) {
  if (!/^b\d+$/.test(engine.tag) || !Number.isSafeInteger(engine.recipeVersion) || engine.recipeVersion < 1)
    throw Error('Invalid engine or runtime recipe for module publication.');
  return `runtime-${engine.tag}-r${engine.recipeVersion}-policy-v1`;
}
export async function runtimeCommand(binary,args,{cwd,env=process.env,capture=false,trim=true}={}) {
  return new Promise((resolve,reject)=>{
    let output='';const child=spawn(binary,args,{cwd,env,stdio:capture?['ignore','pipe','inherit']:'inherit',windowsHide:true});
    if(capture)child.stdout.on('data',chunk=>{output+=chunk;if(output.length>1024*1024)child.kill();});
    child.once('error',reject);child.once('close',code=>code===0?resolve(trim?output.trim():output):reject(Error(`${binary} exited with status ${code}`)));
  });
}
async function exists(file){try{await access(file);return true;}catch{return false;}}
export function patchVulkanPolicySource(text) {
  if(text.includes('hStudio Vulkan memory policy v1'))return text;
  if(!text.includes('static bool ggml_vk_has_rebar(')) {
    const anchor='vk_device ggml_vk_get_device(size_t idx) {';
    if(text.split(anchor).length!==2)throw Error('Pinned Vulkan device initialization changed.');
    const upstream=String.raw`// Upstream #31658, commit 80088fa60b439dd285206b9b665465a8337c59b6.
static bool ggml_vk_has_rebar(const vk::PhysicalDevice & physical_device) {
    const vk::PhysicalDeviceMemoryProperties mem_props = physical_device.getMemoryProperties();
    const vk::MemoryPropertyFlags hvv = vk::MemoryPropertyFlagBits::eDeviceLocal |
                                        vk::MemoryPropertyFlagBits::eHostVisible |
                                        vk::MemoryPropertyFlagBits::eHostCoherent;
    uint32_t vram_heap = UINT32_MAX;
    for (uint32_t i = 0; i < mem_props.memoryTypeCount; i++) {
        const vk::MemoryType & t = mem_props.memoryTypes[i];
        if (vram_heap == UINT32_MAX && (t.propertyFlags & vk::MemoryPropertyFlagBits::eDeviceLocal)) {
            vram_heap = t.heapIndex;
        }
        if ((t.propertyFlags & hvv) == hvv && t.heapIndex == vram_heap) {
            return true;
        }
    }
    return false;
}

`;
    text=text.replace(anchor,upstream+anchor);
    const init='        device->uma = device->properties.deviceType == vk::PhysicalDeviceType::eIntegratedGpu;';
    if(text.split(init).length!==2)throw Error('Pinned Vulkan UMA initialization changed.');
    text=text.replace(init,init+'\n        device->rebar = ggml_vk_has_rebar(device->physical_device);');
  }
  const marker='        device->rebar = ggml_vk_has_rebar(device->physical_device);';
  if(text.split(marker).length!==2)throw Error('Pinned Vulkan allocator changed; review the hStudio memory-policy patch before building.');
  return text.replace(marker,marker+String.raw`
        // hStudio Vulkan memory policy v1: preserve upstream's per-device Auto,
        // and allow a genuine Off override even when ReBAR is unavailable.
        const char * hstudio_policy = getenv("HSTUDIO_VULKAN_MEMORY_WORKAROUND");
        const std::string hstudio_mode = hstudio_policy ? hstudio_policy : "auto";
        if (hstudio_mode == "on") {
            device->disable_host_visible_vidmem = true;
        } else if (hstudio_mode == "off") {
            device->disable_host_visible_vidmem = false;
            device->rebar = true; // force the original host-visible-first path
        } else if (hstudio_mode != "auto") {
            throw std::runtime_error("Invalid HSTUDIO_VULKAN_MEMORY_WORKAROUND; expected auto, on or off");
        }
        GGML_LOG_INFO("ggml_vulkan: hStudio memory workaround: mode=%s, effective=%s\n",
                      hstudio_mode.c_str(), (!device->uma && (!device->rebar || device->disable_host_visible_vidmem)) ? "on" : "off");
`);
}
export async function patchedRuntimeSource(root,engine) {
  if(!/^[a-f0-9]{40}$/.test(engine.commit)||!/^b\d+$/.test(engine.tag)||engine.repository!=='https://github.com/ggml-org/llama.cpp.git')throw Error('Invalid pinned runtime source.');
  const source=path.join(root,'.runtime-build',`policy-source-${engine.commit.slice(0,12)}`);
  await mkdir(path.dirname(source),{recursive:true});
  if(!await exists(path.join(source,'.git')))await runtimeCommand('git',['clone','--config','core.autocrlf=false','--depth','1','--branch',engine.tag,'--recurse-submodules',engine.repository,source]);
  const actual=await runtimeCommand('git',['-C',source,'rev-parse','HEAD'],{capture:true});
  if(actual!==engine.commit)throw Error('The runtime source cache does not match its exact pin.');
  const paths=['ggml/src/ggml-vulkan/ggml-vulkan-types.h','ggml/src/ggml-vulkan/ggml-vulkan-buffers.cpp','ggml/src/ggml-vulkan/ggml-vulkan.cpp'];
  const changed=await runtimeCommand('git',['-C',source,'status','--porcelain','--untracked-files=all'],{capture:true,trim:false});
  if(changed.split('\n').filter(Boolean).some(line=>!paths.includes(line.slice(3))))throw Error('The pinned runtime source cache contains unrelated edits. Preserve those edits separately before building.');
  for(const relative of paths) {
    const original=await runtimeCommand('git',['-C',source,'show',`HEAD:${relative}`],{capture:true,trim:false});
    let patched=original;
    if(relative.endsWith('ggml-vulkan-types.h')) {
      if(original.split('    bool uma;').length!==2)throw Error('Pinned Vulkan device structure changed.');
      patched=original.replace('    bool uma;','    bool uma;\n    bool rebar;');
    } else if(relative.endsWith('ggml-vulkan-buffers.cpp')) {
      const condition='} else if (device->disable_host_visible_vidmem) {';
      if(original.split(condition).length!==2)throw Error('Pinned Vulkan allocation decision changed.');
      patched=original.replace(condition,'} else if (!device->rebar || device->disable_host_visible_vidmem) {');
    } else {patched=patchVulkanPolicySource(original);}
    const file=path.join(source,relative);
    const checkout=await readFile(file,'utf8');
    // Existing Git for Windows caches may have checked out CRLF from LF blobs.
    const actual=checkout.replaceAll('\r\n','\n');
    if(actual!==original&&actual!==patched)throw Error(`The runtime source cache has an unrecognized patch: ${relative}`);
    const output=checkout.includes('\r\n')?patched.replaceAll('\n','\r\n'):patched;
    if(checkout!==output)await writeFile(file,output);
  }
  return source;
}
export function vulkanSdkAvailable({platform=process.platform,env=process.env,run=spawnSync}={}) {
  if(platform==='darwin')return false;
  if(run('cmake',['--version'],{stdio:'ignore',windowsHide:true,env}).status!==0)return false;
  if(env.VULKAN_SDK)return true;
  return platform==='linux'&&run('pkg-config',['--exists','vulkan'],{stdio:'ignore',env}).status===0&&run('glslc',['--version'],{stdio:'ignore',env}).status===0;
}

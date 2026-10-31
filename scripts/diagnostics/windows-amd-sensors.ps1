$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class HStudioAmdSensors {
 [UnmanagedFunctionPointer(CallingConvention.Cdecl)] delegate IntPtr Allocate(int bytes);
 static Allocate alloc = bytes => Marshal.AllocHGlobal(bytes);
 [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Ansi)] struct AdapterInfo {
  public int size,index;
  [MarshalAs(UnmanagedType.ByValTStr, SizeConst=256)] public string udid;
  public int bus,device,function,vendor;
  [MarshalAs(UnmanagedType.ByValTStr, SizeConst=256)] public string name;
  [MarshalAs(UnmanagedType.ByValTStr, SizeConst=256)] public string displayName;
  public int present,exist;
  [MarshalAs(UnmanagedType.ByValTStr, SizeConst=256)] public string path;
  [MarshalAs(UnmanagedType.ByValTStr, SizeConst=256)] public string pathExt;
  [MarshalAs(UnmanagedType.ByValTStr, SizeConst=256)] public string pnp;
  public int displayIndex;
 }
 [StructLayout(LayoutKind.Sequential)] struct Sensor { public int supported,value; }
 [StructLayout(LayoutKind.Sequential)] struct PmLog {
  public int size;
  [MarshalAs(UnmanagedType.ByValArray, SizeConst=256)] public Sensor[] sensors;
 }
 [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
 [DllImport("atiadlxx.dll", CallingConvention=CallingConvention.Cdecl)] static extern int ADL2_Main_Control_Create(Allocate callback,int connected,out IntPtr context);
 [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
 [DllImport("atiadlxx.dll", CallingConvention=CallingConvention.Cdecl)] static extern int ADL2_Main_Control_Destroy(IntPtr context);
 [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
 [DllImport("atiadlxx.dll", CallingConvention=CallingConvention.Cdecl)] static extern int ADL2_Adapter_NumberOfAdapters_Get(IntPtr context,out int count);
 [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
 [DllImport("atiadlxx.dll", CallingConvention=CallingConvention.Cdecl)] static extern int ADL2_Adapter_AdapterInfo_Get(IntPtr context,IntPtr adapters,int size);
 [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
 [DllImport("atiadlxx.dll", CallingConvention=CallingConvention.Cdecl)] static extern int ADL2_New_QueryPMLogData_Get(IntPtr context,int adapter,ref PmLog output);
 [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
 [DllImport("atiadlxx.dll", CallingConvention=CallingConvention.Cdecl)] static extern int ADL2_Overdrive6_CurrentPower_Get(IntPtr context,int adapter,int type,out int power);
 public static string[] Read() {
  var output = new System.Collections.Generic.List<string>();
  IntPtr ctx;
  int status = ADL2_Main_Control_Create(alloc,1,out ctx);
  output.Add("Create="+status);
  if (status!=0 || ctx==IntPtr.Zero) return output.ToArray();
  try {
   int count;
   if (ADL2_Adapter_NumberOfAdapters_Get(ctx,out count)!=0 || count<1 || count>128) return output.ToArray();
   int size=Marshal.SizeOf(typeof(AdapterInfo));
   output.Add("AdapterInfo size="+size+" PmLog size="+Marshal.SizeOf(typeof(PmLog)));
   IntPtr info=Marshal.AllocHGlobal(size*count);
   try {
    for(int i=0;i<count;i++) Marshal.StructureToPtr(new AdapterInfo {size=size}, IntPtr.Add(info,size*i),false);
    status=ADL2_Adapter_AdapterInfo_Get(ctx,info,size*count);
    output.Add("Inventory="+status);
    if (status!=0) return output.ToArray();
    for(int i=0;i<count;i++) {
     var adapter=(AdapterInfo)Marshal.PtrToStructure(IntPtr.Add(info,size*i),typeof(AdapterInfo));
     output.Add("Adapter="+adapter.name+" index="+adapter.index+" BDF="+adapter.bus+":"+adapter.device+"."+adapter.function+" present="+adapter.present+" exist="+adapter.exist);
     var log=new PmLog {size=Marshal.SizeOf(typeof(PmLog)),sensors=new Sensor[256]};
     try {
      status=ADL2_New_QueryPMLogData_Get(ctx,adapter.index,ref log);
      output.Add("PMLog="+status);
      if(status==0) foreach(int sensor in new int[]{8,23,73}) output.Add("  Sensor="+sensor+" supported="+log.sensors[sensor].supported+" value="+log.sensors[sensor].value);
     } catch(EntryPointNotFoundException) {output.Add("PMLog export missing");}
     int power;
     try {status=ADL2_Overdrive6_CurrentPower_Get(ctx,adapter.index,0,out power);output.Add("OD6="+status+" raw="+power+" watts="+(power/256.0));}
     catch(EntryPointNotFoundException) {output.Add("OD6 export missing");}
    }
   } finally {Marshal.FreeHGlobal(info);}
  } finally {ADL2_Main_Control_Destroy(ctx);}
  return output.ToArray();
 }
}
'@
[HStudioAmdSensors]::Read()

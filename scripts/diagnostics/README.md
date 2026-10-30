# Read-only diagnostics

## AMD GPU sensors on Windows

From the repository directory, open a normal Windows PowerShell terminal and run:

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\diagnostics\windows-amd-sensors.ps1
```

The execution-policy option applies only to that child PowerShell process. It does
not change the machine's policy, require an SSH server or grant administrator
permissions. Enterprise policy can still prevent local scripts from running.

This diagnostic uses the installed AMD display driver's `atiadlxx.dll` from
System32. It lists AMD adapters and their PCI bus/device/function addresses, then
reads the same optional PMLog and Overdrive6 sensor APIs used by Llama Deck.
It does not start the provider, load a model, install software or change GPU
settings. It creates a temporary in-process ADL context and releases it on exit.

Useful output:

- `AdapterInfo size=1572 PmLog size=2052`: native data layouts expected by the app.
- `PMLog=0`: the driver accepted the PMLog query. Sensor `8` is edge temperature
  in Celsius, `23` is ASIC power in watts and `73` is board power in watts.
  A sensor is usable only when its `supported` field is nonzero.
- `OD6=0`: the driver accepted the older power query. Its raw value has eight
  fractional bits; the script also prints the converted watts.
- Missing DLL/export or nonzero status: that driver does not expose that query
  successfully. A failed query's raw value is not a consumption reading.

Share the text output when investigating a missing reading. It contains the GPU
model and local PCI addresses, and does not include API keys, model paths or chat
content. This diagnostic covers AMD sensor availability; it does not validate the
Windows utilization counter or inference speed.

API references: [AMD PMLog](https://gpuopen-librariesandsdks.github.io/adl/group__OVERDRIVE8API.html),
[AMD Overdrive6](https://gpuopen-librariesandsdks.github.io/adl/group__OVERDRIVE6API.html).

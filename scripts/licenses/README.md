# Packaged runtime licences

`llama.cpp-LICENSE` is the MIT licence from the engine revision in
`runtime.lock.json`. Its SHA-256 is checked before staging.

The NVIDIA CUDA EULAs are text extractions of NVIDIA's official, versioned PDFs:

- CUDA 12.4: https://docs.nvidia.com/cuda/archive/12.4.1/pdf/EULA.pdf
- CUDA 12.8: https://docs.nvidia.com/cuda/archive/12.8.1/pdf/EULA.pdf
- CUDA 13.4: https://docs.nvidia.com/cuda/archive/13.4.1/pdf/EULA.pdf

The matching EULA is included only when that CUDA variant is packaged. The
redistributable CUDA runtime and BLAS libraries remain under NVIDIA's terms;
they are not MIT-licensed. The asset lock pins the packaged EULA text hashes.

Windows additionally includes the Microsoft VC runtime notice. Distribution
requires the rights granted by the applicable Visual Studio licence; see the
links in that notice. The build verifies the DLLs' Microsoft signatures and
preserves the files unmodified. Packaging a DLL does not confer redistribution
rights beyond the vendor's licence.

Other licence and notice files contained in upstream archives are retained in
separate per-package folders. GPU drivers and complete vendor SDKs are not
redistributed by these scripts.

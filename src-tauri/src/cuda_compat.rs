//! Read-only CUDA driver compatibility, independent of any CUDA toolkit/runtime.
//! Only enumeration APIs are called: no context, model or device buffer is created.

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CudaCompatibility {
    /// CUDA's driver API encoding: 1000 * major + 10 * minor.
    pub driver_version: u32,
    /// Names, rather than ordinals, match llama.cpp after visibility remapping.
    /// Identical cards may legitimately have the same name.
    pub devices: Vec<CudaDeviceCompatibility>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CudaDeviceCompatibility {
    pub name: String,
    pub compute_major: u32,
    pub compute_minor: u32,
}

/// Incomplete, unsupported or uninitialized drivers do not establish that a
/// packaged CUDA backend can run. The caller can try another verified backend.
pub(crate) fn query() -> Option<CudaCompatibility> {
    #[cfg(any(windows, target_os = "linux"))]
    {
        let library = Library::driver()?;
        let api = unsafe { DriverApi::load(&library) }?;
        api.query()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        None
    }
}

#[cfg(any(windows, target_os = "linux", test))]
use std::ffi::{c_char, c_int, CStr};

#[cfg(any(windows, target_os = "linux", test))]
const MAX_DEVICES: c_int = 64;
#[cfg(any(windows, target_os = "linux", test))]
const NAME_BYTES: usize = 256;
#[cfg(any(windows, target_os = "linux", test))]
const COMPUTE_CAPABILITY_MAJOR: c_int = 75;
#[cfg(any(windows, target_os = "linux", test))]
const COMPUTE_CAPABILITY_MINOR: c_int = 76;

// CUDAAPI is __stdcall on Windows and the normal C ABI elsewhere. "system"
// matches both and does not require headers or linking a toolkit library.
#[cfg(any(windows, target_os = "linux", test))]
#[derive(Clone, Copy)]
struct DriverApi {
    init: unsafe extern "system" fn(u32) -> c_int,
    version: unsafe extern "system" fn(*mut c_int) -> c_int,
    count: unsafe extern "system" fn(*mut c_int) -> c_int,
    device: unsafe extern "system" fn(*mut c_int, c_int) -> c_int,
    name: unsafe extern "system" fn(*mut c_char, c_int, c_int) -> c_int,
    attribute: unsafe extern "system" fn(*mut c_int, c_int, c_int) -> c_int,
}

#[cfg(any(windows, target_os = "linux", test))]
impl DriverApi {
    /// Symbols are copied only into the documented CUDA driver function types.
    /// The caller must retain `library` until the returned API has been queried.
    unsafe fn load(library: &Library) -> Option<Self> {
        Some(unsafe {
            Self {
                init: library.symbol(c"cuInit")?,
                version: library.symbol(c"cuDriverGetVersion")?,
                count: library.symbol(c"cuDeviceGetCount")?,
                device: library.symbol(c"cuDeviceGet")?,
                name: library.symbol(c"cuDeviceGetName")?,
                attribute: library.symbol(c"cuDeviceGetAttribute")?,
            }
        })
    }

    fn query(self) -> Option<CudaCompatibility> {
        let mut version = 0;
        let mut count = 0;
        // All pointers refer to initialized local storage, sizes match the
        // documented int ABI and each result is checked before using outputs.
        unsafe {
            if (self.init)(0) != 0
                || (self.version)(&mut version) != 0
                || !(1000..=999_990).contains(&version)
                || version % 10 != 0
                || (self.count)(&mut count) != 0
                || !(1..=MAX_DEVICES).contains(&count)
            {
                return None;
            }
            let mut devices = Vec::with_capacity(count as usize);
            for ordinal in 0..count {
                let mut device = -1;
                let mut name = [0u8; NAME_BYTES];
                let mut major = 0;
                let mut minor = 0;
                if (self.device)(&mut device, ordinal) != 0
                    || device < 0
                    || (self.name)(name.as_mut_ptr().cast(), NAME_BYTES as c_int, device) != 0
                    || (self.attribute)(&mut major, COMPUTE_CAPABILITY_MAJOR, device) != 0
                    || (self.attribute)(&mut minor, COMPUTE_CAPABILITY_MINOR, device) != 0
                    || !(1..=99).contains(&major)
                    || !(0..=9).contains(&minor)
                {
                    return None;
                }
                let name = CStr::from_bytes_until_nul(&name)
                    .ok()?
                    .to_str()
                    .ok()?
                    .trim();
                if name.is_empty() || name.chars().any(char::is_control) {
                    return None;
                }
                devices.push(CudaDeviceCompatibility {
                    name: name.to_owned(),
                    compute_major: major as u32,
                    compute_minor: minor as u32,
                });
            }
            Some(CudaCompatibility {
                driver_version: version as u32,
                devices,
            })
        }
    }
}

#[cfg(any(windows, target_os = "linux", test))]
struct Library(usize);

#[cfg(any(windows, target_os = "linux", test))]
impl Library {
    #[cfg(windows)]
    fn driver() -> Option<Self> {
        use windows_sys::Win32::System::LibraryLoader::{
            LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
        };
        // Do not search the working directory, project or user DLL paths.
        let name: Vec<_> = "nvcuda.dll".encode_utf16().chain(Some(0)).collect();
        let handle = unsafe {
            LoadLibraryExW(
                name.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        (!handle.is_null()).then(|| Self(handle as usize))
    }

    #[cfg(target_os = "linux")]
    fn driver() -> Option<Self> {
        Self::open(c"libcuda.so.1")
    }

    #[cfg(unix)]
    fn open(name: &CStr) -> Option<Self> {
        let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        (!handle.is_null()).then(|| Self(handle as usize))
    }

    unsafe fn symbol<T: Copy>(&self, name: &CStr) -> Option<T> {
        #[cfg(windows)]
        let pointer = unsafe {
            windows_sys::Win32::System::LibraryLoader::GetProcAddress(
                self.0 as _,
                name.as_ptr().cast(),
            )
        }?;
        #[cfg(unix)]
        let pointer = {
            let pointer = unsafe { libc::dlsym(self.0 as _, name.as_ptr()) };
            if pointer.is_null() {
                return None;
            }
            pointer
        };
        assert_eq!(std::mem::size_of::<T>(), std::mem::size_of_val(&pointer));
        Some(unsafe { std::mem::transmute_copy(&pointer) })
    }
}

#[cfg(any(windows, target_os = "linux", test))]
impl Drop for Library {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::Foundation::FreeLibrary(self.0 as _);
        }
        #[cfg(unix)]
        unsafe {
            libc::dlclose(self.0 as _);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[test]
    fn enumeration_requires_complete_data_for_every_device() {
        static CASE: AtomicU32 = AtomicU32::new(0);
        unsafe extern "system" fn init(flags: u32) -> c_int {
            i32::from(flags != 0)
        }
        unsafe extern "system" fn version(value: *mut c_int) -> c_int {
            unsafe {
                *value = if CASE.load(Ordering::SeqCst) == 3 {
                    0
                } else {
                    13000
                };
            }
            0
        }
        unsafe extern "system" fn count(value: *mut c_int) -> c_int {
            unsafe {
                *value = if CASE.load(Ordering::SeqCst) == 2 {
                    65
                } else {
                    2
                };
            }
            0
        }
        unsafe extern "system" fn device(value: *mut c_int, ordinal: c_int) -> c_int {
            unsafe {
                *value = 17 - ordinal;
            }
            0
        }
        unsafe extern "system" fn name(value: *mut c_char, size: c_int, device: c_int) -> c_int {
            let name: &[u8] = if device == 17 {
                b"First GPU\0"
            } else {
                b"Second GPU\0"
            };
            if size < name.len() as c_int {
                return 1;
            }
            unsafe {
                std::ptr::copy_nonoverlapping(name.as_ptr(), value.cast(), name.len());
            }
            0
        }
        unsafe extern "system" fn attribute(
            value: *mut c_int,
            attribute: c_int,
            device: c_int,
        ) -> c_int {
            if CASE.load(Ordering::SeqCst) == 1 && device == 16 {
                return 1;
            }
            unsafe {
                *value = match attribute {
                    COMPUTE_CAPABILITY_MAJOR => {
                        if device == 17 {
                            8
                        } else {
                            6
                        }
                    }
                    COMPUTE_CAPABILITY_MINOR => {
                        if device == 17 {
                            9
                        } else {
                            1
                        }
                    }
                    _ => return 1,
                };
            }
            0
        }
        let api = DriverApi {
            init,
            version,
            count,
            device,
            name,
            attribute,
        };
        let compatible = api.query().unwrap();
        assert_eq!(compatible.driver_version, 13000);
        assert_eq!(compatible.devices[0].name, "First GPU");
        assert_eq!(compatible.devices[0].compute_major, 8);
        assert_eq!(compatible.devices[1].compute_major, 6);
        for case in 1..=3 {
            CASE.store(case, Ordering::SeqCst);
            assert!(api.query().is_none());
        }
        CASE.store(0, Ordering::SeqCst);
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    #[test]
    fn unsupported_hosts_do_not_guess_cuda_support() {
        assert!(query().is_none());
    }

    #[cfg(unix)]
    #[test]
    fn real_c_driver_abi_rejects_incomplete_queries_and_retains_device_capabilities() {
        use std::{ffi::CString, fs, process::Command};
        let root =
            std::env::temp_dir().join(format!("hstudio-cuda-query-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let source = root.join("driver.c");
        let binary = root.join(if cfg!(target_os = "macos") {
            "driver.dylib"
        } else {
            "driver.so"
        });
        fs::write(&source, r#"
#include <string.h>
static int test_case;
void testSetCase(int value) { test_case = value; }
int cuInit(unsigned int flags) { return test_case == 1 || flags != 0 ? 1 : 0; }
int cuDriverGetVersion(int *value) {
    *value = test_case == 2 ? 0 : test_case == 3 ? 13001 : 13000;
    return test_case == 4 ? 1 : 0;
}
int cuDeviceGetCount(int *value) {
    *value = test_case == 5 ? 65 : test_case == 6 ? 0 : test_case == 7 ? -1 : 2;
    return test_case == 8 ? 1 : 0;
}
int cuDeviceGet(int *device, int ordinal) {
    *device = test_case == 9 ? -1 : 10 - ordinal;
    return test_case == 10 && ordinal == 1 ? 1 : 0;
}
int cuDeviceGetName(char *name, int size, int device) {
    if (test_case == 11) return 1;
    if (test_case == 12) { memset(name, 'A', size); return 0; }
    if (test_case == 13) { name[0] = (char)255; name[1] = 0; return 0; }
    if (test_case == 14) { name[0] = 0; return 0; }
    if (test_case == 15) { strcpy(name, "Bad\nGPU"); return 0; }
    const char *value = device == 10 ? "NVIDIA Pascal" : "NVIDIA Ada";
    if (test_case == 20) value = "NVIDIA identical";
    if ((int)strlen(value) + 1 > size) return 1;
    strcpy(name, value); return 0;
}
int cuDeviceGetAttribute(int *value, int attribute, int device) {
    if (test_case == 16) return 1;
    if (attribute == 75) *value = test_case == 17 ? 0 : test_case == 18 ? 100 : device == 10 ? 6 : 8;
    else if (attribute == 76) *value = test_case == 19 ? 10 : device == 10 ? 1 : 9;
    else return 1;
    return 0;
}
"#).unwrap();
        let output = Command::new("cc")
            .args(if cfg!(target_os = "macos") {
                vec!["-dynamiclib"]
            } else {
                vec!["-shared", "-fPIC"]
            })
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "Fake C driver build failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let path = CString::new(binary.as_os_str().as_encoded_bytes()).unwrap();
        let library = Library::open(&path).unwrap();
        let api = unsafe { DriverApi::load(&library) }.unwrap();
        let set_case: unsafe extern "system" fn(c_int) =
            unsafe { library.symbol(c"testSetCase") }.unwrap();
        let result = api.query().unwrap();
        assert_eq!(result.driver_version, 13000);
        assert_eq!(
            result.devices,
            [
                CudaDeviceCompatibility {
                    name: "NVIDIA Pascal".into(),
                    compute_major: 6,
                    compute_minor: 1
                },
                CudaDeviceCompatibility {
                    name: "NVIDIA Ada".into(),
                    compute_major: 8,
                    compute_minor: 9
                },
            ]
        );
        for case in 1..=19 {
            unsafe { set_case(case) };
            assert!(
                api.query().is_none(),
                "Incomplete driver query {case} was accepted"
            );
        }
        unsafe { set_case(20) };
        let identical = api.query().unwrap();
        assert_eq!(identical.devices.len(), 2);
        assert_eq!(identical.devices[0].name, identical.devices[1].name);
        assert_ne!(
            identical.devices[0].compute_major,
            identical.devices[1].compute_major
        );
        assert!(
            unsafe { library.symbol::<unsafe extern "system" fn()>(c"not_a_cuda_symbol") }
                .is_none()
        );
        drop(library);
        fs::remove_dir_all(root).unwrap();
    }
}

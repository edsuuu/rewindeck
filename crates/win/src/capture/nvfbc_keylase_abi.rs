//! ABI Windows x64 do Capture SDK 5.0 (INvFBCToSys_v3).
//! Fonte: https://github.com/joelngwt/CloudyNvCapture/tree/master/inc/NvFBC
//! CreateParams também conferido no nvfbcdefs.h de keylase/nvidia-patch.
use std::ffi::c_void;

pub const TO_SYS: u32 = 0x1204;
pub const DRIVER_FAILURE: i32 = -5;
pub const PROTECTED_CONTENT: i32 = -4;
pub const INVALIDATED_SESSION: i32 = -3;
pub const NOWAIT: u32 = 0x1;
/// `bWithHWCursor`, o primeiro bit de `SetupParams::flags`.
pub const WITH_CURSOR: u32 = 0x1;
pub const WAIT_WITH_TIMEOUT: u32 = 0x10;
pub fn version<T>(revision: u32) -> u32 {
    size_of::<T>() as u32 | revision << 16 | 0x50 << 24
}

#[repr(C)]
pub struct CreateParams {
    pub version: u32,
    pub interface_type: u32,
    pub max_width: u32,
    pub max_height: u32,
    pub device: *mut c_void,
    pub private_data: *mut c_void,
    pub private_size: u32,
    pub interface_version: u32,
    pub object: *mut Object,
    pub adapter: u32,
    pub api_version: u32,
    pub cuda: *mut c_void,
    pub private_data2: *mut c_void,
    pub private_size2: u32,
    pub reserved: [u32; 55],
    pub pointers: [*mut c_void; 27],
}
#[repr(C)]
pub struct SetupParams {
    pub version: u32,
    pub flags: u32,
    pub format: u32,
    pub reserved1: u32,
    pub buffer: *mut *mut c_void,
    pub diff: *mut *mut c_void,
    pub cursor_event: *mut c_void,
    pub reserved: [u32; 58],
    pub pointers: [*mut c_void; 29],
}
#[repr(C)]
pub struct GrabParams {
    pub version: u32,
    pub flags: u32,
    pub width: u32,
    pub height: u32,
    pub x: u32,
    pub y: u32,
    pub mode: u32,
    pub wait: u32,
    pub info: *mut GrabInfo,
    pub reserved: [u32; 56],
    pub pointers: [*mut c_void; 31],
}
#[repr(C)]
pub struct GrabInfo {
    pub width: u32,
    pub height: u32,
    pub buffer_width: u32,
    pub reserved: u32,
    pub overlay: i32,
    pub recreate: i32,
    pub first: i32,
    pub cursor_visible: i32,
    pub protected: i32,
    pub driver_error: u32,
    pub stereo: i32,
    pub igpu: i32,
    pub source_pid: u32,
    pub reserved3: u32,
    pub reserved2: [u32; 13],
}
#[repr(C)]
pub struct Object {
    pub vtable: *const Vtable,
}
#[repr(C)]
pub struct Vtable {
    pub setup: unsafe extern "system" fn(*mut Object, *mut SetupParams) -> i32,
    pub grab: unsafe extern "system" fn(*mut Object, *mut GrabParams) -> i32,
    pub cursor: unsafe extern "system" fn(*mut Object, *mut c_void) -> i32,
    pub sleep: unsafe extern "system" fn(*mut Object, i64) -> i32,
    pub release: unsafe extern "system" fn(*mut Object) -> i32,
}
pub type Create = unsafe extern "system" fn(*mut CreateParams) -> i32;
pub fn result_name(code: i32) -> &'static str {
    const NAMES: [&str; 23] = [
        "NVFBC_SUCCESS",
        "NVFBC_ERROR_GENERIC",
        "NVFBC_ERROR_INVALID_PARAM",
        "NVFBC_ERROR_INVALIDATED_SESSION",
        "NVFBC_ERROR_PROTECTED_CONTENT",
        "NVFBC_ERROR_DRIVER_FAILURE",
        "NVFBC_ERROR_CUDA_FAILURE",
        "NVFBC_ERROR_UNSUPPORTED",
        "NVFBC_ERROR_HW_ENC_FAILURE",
        "NVFBC_ERROR_INCOMPATIBLE_DRIVER",
        "NVFBC_ERROR_UNSUPPORTED_PLATFORM",
        "NVFBC_ERROR_OUT_OF_MEMORY",
        "NVFBC_ERROR_INVALID_PTR",
        "NVFBC_ERROR_INCOMPATIBLE_VERSION",
        "NVFBC_ERROR_OPT_CAPTURE_FAILURE",
        "NVFBC_ERROR_INSUFFICIENT_PRIVILEGES",
        "NVFBC_ERROR_INVALID_CALL",
        "NVFBC_ERROR_SYSTEM_ERROR",
        "NVFBC_ERROR_INVALID_TARGET",
        "NVFBC_ERROR_NVAPI_FAILURE",
        "NVFBC_ERROR_DYNAMIC_DISABLE",
        "NVFBC_ERROR_IPC_FAILURE",
        "NVFBC_ERROR_CURSOR_CAPTURE_FAILURE",
    ];
    code.checked_neg()
        .and_then(|index| usize::try_from(index).ok())
        .and_then(|index| NAMES.get(index))
        .copied()
        .unwrap_or("NVFBC_ERROR_UNKNOWN")
}
#[cfg(all(test, target_pointer_width = "64"))]
mod tests {
    use super::*;
    #[test]
    fn windows_x64_layouts_match_sdk() {
        assert_eq!(size_of::<CreateParams>(), 512);
        assert_eq!(size_of::<SetupParams>(), 504);
        assert_eq!(size_of::<GrabParams>(), 512);
        assert_eq!(size_of::<GrabInfo>(), 108);
        assert_eq!(std::mem::offset_of!(CreateParams, object), 40);
        assert_eq!(std::mem::offset_of!(SetupParams, buffer), 16);
        assert_eq!(std::mem::offset_of!(GrabParams, info), 32);
        assert_eq!(version::<CreateParams>(2), 0x5002_0200);
    }
    #[test]
    fn error_names_handle_any_driver_result() {
        assert_eq!(result_name(-4), "NVFBC_ERROR_PROTECTED_CONTENT");
        for unknown in [i32::MIN, i32::MAX, 1, -23] {
            assert_eq!(result_name(unknown), "NVFBC_ERROR_UNKNOWN");
        }
    }
}

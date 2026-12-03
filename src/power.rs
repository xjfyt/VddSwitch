use std::{
    ffi::c_void,
    ptr::null_mut,
    sync::atomic::{AtomicU8, Ordering},
};
use windows_sys::Win32::{
    Foundation::HANDLE,
    System::{
        Power::{
            DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, POWERBROADCAST_SETTING,
            PowerSettingRegisterNotification, PowerSettingUnregisterNotification,
        },
        SystemServices::GUID_LIDSWITCH_STATE_CHANGE,
    },
    UI::WindowsAndMessaging::{DEVICE_NOTIFY_CALLBACK, PBT_POWERSETTINGCHANGE},
};

static LID: AtomicU8 = AtomicU8::new(0);

unsafe extern "system" fn lid_event(_: *const c_void, kind: u32, setting: *const c_void) -> u32 {
    if kind == PBT_POWERSETTINGCHANGE && !setting.is_null() {
        // POWERBROADCAST_SETTING ends in a variably sized data buffer supplied by Windows.
        let payload = setting.cast::<POWERBROADCAST_SETTING>();
        let length = unsafe { std::ptr::addr_of!((*payload).DataLength).read_unaligned() };
        if length >= 4 {
            let value = unsafe {
                std::ptr::addr_of!((*payload).Data)
                    .cast::<u32>()
                    .read_unaligned()
            };
            let state = match value {
                0 => 2,
                1 => 1,
                _ => 0,
            };
            LID.store(state, Ordering::Relaxed);
        }
    }
    0
}

pub struct LidNotification(HANDLE);

impl LidNotification {
    pub fn register() -> Self {
        let mut subscription = DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
            Callback: Some(lid_event),
            Context: null_mut(),
        };
        let mut handle = null_mut();
        let result = unsafe {
            PowerSettingRegisterNotification(
                &GUID_LIDSWITCH_STATE_CHANGE,
                DEVICE_NOTIFY_CALLBACK,
                (&mut subscription as *mut DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS).cast(),
                &mut handle,
            )
        };
        if result != 0 {
            handle = null_mut();
        }
        Self(handle)
    }

    pub fn closed(&self) -> Option<bool> {
        match LID.load(Ordering::Relaxed) {
            1 => Some(false),
            2 => Some(true),
            _ => None,
        }
    }
}

impl Drop for LidNotification {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                PowerSettingUnregisterNotification(self.0 as isize);
            }
        }
    }
}

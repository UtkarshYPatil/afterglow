//! A Windows event: lets one thread wake another that is waiting.

use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

use windows::{
    Win32::{
        Foundation::HANDLE,
        System::Threading::{CreateEventW, SetEvent},
    },
    core::Result,
};

pub struct Event(OwnedHandle);

impl Event {
    /// Wakes one wait per signal, then resets itself.
    pub fn new() -> Result<Self> {
        Self::create(false)
    }

    /// Stays signaled forever once set.
    pub fn latching() -> Result<Self> {
        Self::create(true)
    }

    fn create(stays_set: bool) -> Result<Self> {
        let handle = unsafe { CreateEventW(None, stays_set, false, None)? };
        // SAFETY: we just created this handle and nothing else owns it.
        Ok(Self(unsafe { OwnedHandle::from_raw_handle(handle.0) }))
    }

    pub fn set(&self) {
        // Fails only for an invalid handle, and we own this one.
        let _ = unsafe { SetEvent(self.handle()) };
    }

    pub fn handle(&self) -> HANDLE {
        HANDLE(self.0.as_raw_handle())
    }
}

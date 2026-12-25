//! A Windows event: lets one thread wake another that is waiting.

use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

use windows::{
    Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE},
        System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject},
    },
    core::{HSTRING, Result},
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

    /// The same event for everyone in this Windows session who uses this name, and whether we are
    /// the first.
    pub fn shared(name: &str) -> Result<(Self, bool)> {
        let name = HSTRING::from(name);
        let handle = unsafe { CreateEventW(None, false, false, &name)? };
        let is_first = unsafe { GetLastError() } != ERROR_ALREADY_EXISTS;
        // SAFETY: we just got this handle and nothing else owns it.
        let event = Self(unsafe { OwnedHandle::from_raw_handle(handle.0) });
        Ok((event, is_first))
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

    pub fn wait(&self) {
        // Fails only for an invalid handle, and we own this one.
        unsafe { WaitForSingleObject(self.handle(), INFINITE) };
    }

    pub fn handle(&self) -> HANDLE {
        HANDLE(self.0.as_raw_handle())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_copy_finds_the_first_and_can_wake_it() {
        let name = format!("afterglow-test-{}", std::process::id());
        let (first, is_first) = Event::shared(&name).unwrap();
        assert!(is_first);
        let (second, is_first) = Event::shared(&name).unwrap();
        assert!(!is_first);
        second.set();
        first.wait();
        drop((first, second));
        assert!(Event::shared(&name).unwrap().1, "both are gone");
    }
}

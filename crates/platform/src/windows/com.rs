//! Objects of Windows, as far as they are needed: made, asked and let go.

use std::ffi::c_void;
use std::io;
use std::ptr::{null, null_mut};
use windows_sys::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance, CoInitializeEx,
    CoUninitialize,
};
use windows_sys::core::{GUID, HRESULT};

pub type This = *mut c_void;
pub type Plain = unsafe extern "system" fn(This) -> HRESULT;

/// The start of every object of this kind: a pointer to the list of its functions.
#[repr(C)]
pub struct Object {
    pub does: *const *const c_void,
}

/// An object of Windows, let go when nobody needs it any more.
pub struct Com(pub This);
impl Com {
    /// # Safety
    /// COM has to be ready in this thread.
    pub unsafe fn new(class: &GUID, kind: &GUID) -> io::Result<Com> {
        let mut out = null_mut();
        // SAFETY: two valid ids and a place for the answer.
        good(unsafe { CoCreateInstance(class, null_mut(), CLSCTX_INPROC_SERVER, kind, &mut out) })?;
        Ok(Com(out))
    }
    /// The function at this place of its list.
    ///
    /// # Safety
    /// `F` has to be the type that Windows documents for this place.
    pub unsafe fn at<F: Copy>(&self, place: usize) -> F {
        // SAFETY: a living object starts with a pointer to its functions, and the caller vouches for the type.
        unsafe { (*self.0.cast::<Object>()).does.add(place).cast::<F>().read() }
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: the third function of every object lets it go.
        unsafe { self.at::<unsafe extern "system" fn(This) -> u32>(2)(self.0) };
    }
}

pub fn good(e: HRESULT) -> io::Result<()> {
    // What Windows means is in the lower half when it is one of its usual errors.
    if e >= 0 {
        Ok(())
    } else if (e as u32) >> 16 == 0x8007 {
        Err(io::Error::from_raw_os_error(e & 0xffff))
    } else {
        Err(io::Error::other(format!("Windows says {:#010x}", e as u32)))
    }
}

/// Does something in a thread of its own, in which COM is ready and nobody else is.
pub fn apart<T: Send>(work: impl FnOnce() -> io::Result<T> + Send) -> io::Result<T> {
    let all = || {
        // SAFETY: this thread was made for this alone, and everything of `work` is gone before the end.
        good(unsafe { CoInitializeEx(null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32) })?;
        let done = work();
        // SAFETY: as above.
        unsafe { CoUninitialize() };
        done
    };
    std::thread::scope(|s| s.spawn(all).join()).unwrap_or_else(|_| Err(io::Error::other("It stopped halfway.")))
}

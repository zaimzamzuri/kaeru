//! The line to the network and the plug: whether something large should wait.

use super::com::{Com, This, apart, good};
use std::ffi::c_void;
use std::ptr::null_mut;
use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows_sys::core::{GUID, HRESULT};

const NETWORKS: GUID = GUID::from_u128(0xdcb00c01_570f_4a9b_8d69_199fdba5723b);
const COSTS: GUID = GUID::from_u128(0xdcb00008_570f_4a9b_8d69_199fdba5723b);
/// The line has a limit, is paid by what goes over it, is over its limit, or belongs to somebody else's network.
const COSTLY: u32 = 0x2 | 0x4 | 0x1_0000 | 0x4_0000;

/// What goes over the line now costs something or has a limit. This is what the user or Windows has said of the network.
pub fn is_metered() -> bool {
    let cost = apart(|| {
        let mut cost = 0;
        // SAFETY: COM is ready in this thread, the function at this place is `GetCost`, and without an address it means the
        // whole computer.
        unsafe {
            let costs = Com::new(&NETWORKS, &COSTS)?;
            let get = costs.at::<unsafe extern "system" fn(This, *mut u32, *mut c_void) -> HRESULT>(3);
            good(get(costs.0, &mut cost, null_mut()))?;
        }
        Ok(cost)
    });
    cost.is_ok_and(|c| c & COSTLY != 0)
}

/// No plug, and so every byte takes something of the battery.
pub fn on_battery() -> bool {
    let mut now = SYSTEM_POWER_STATUS::default();
    // SAFETY: the structure is as large as it has to be.
    let known = unsafe { GetSystemPowerStatus(&mut now) } != 0;
    // 0 is a battery, 1 the plug, and 255 that nobody knows.
    known && now.ACLineStatus == 0
}

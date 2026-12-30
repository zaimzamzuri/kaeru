//! What Windows has noted about itself.

use super::{letters, read};
use windows_sys::Win32::System::EventLog::{
    EvtClose, EvtNext, EvtQuery, EvtQueryChannelPath, EvtQueryReverseDirection, EvtRender, EvtRenderEventXml,
};

/// Gives the notes that fit this question, the newest first, until somebody has heard enough and says false.
pub(super) fn notes(what: &str, mut each: impl FnMut(&str) -> bool) {
    // SAFETY: the texts end with a zero, the system is told how much room there is, and what it gives is closed again.
    unsafe {
        let flags = EvtQueryChannelPath | EvtQueryReverseDirection;
        let all = EvtQuery(0, letters("System").as_ptr(), letters(what).as_ptr(), flags);
        if all == 0 {
            return;
        }
        let (mut one, mut count, mut more) = (0isize, 0, true);
        while more && EvtNext(all, 1, &mut one, 500, 0, &mut count) != 0 && count == 1 {
            let mut room = vec![0u16; 1 << 15];
            let (mut used, mut parts) = (0, 0);
            let long = size_of_val(&room[..]) as u32;
            if EvtRender(0, one, EvtRenderEventXml, long, room.as_mut_ptr().cast(), &mut used, &mut parts) != 0 {
                more = each(&read(&room));
            }
            EvtClose(one);
        }
        EvtClose(all);
    }
}

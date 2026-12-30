//! What is in the clipboard: to hear when it changes, to take it, and to put something back.

use super::clipboard::Open;
use super::{Names, letters, program, read};
use std::io;
use std::mem::{size_of, zeroed};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use windows_sys::Win32::Foundation::{GlobalFree, HANDLE, HWND};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, GetDC, GetDIBits, GetObjectW, ReleaseDC,
};
use windows_sys::Win32::System::DataExchange::{
    AddClipboardFormatListener, EmptyClipboard, GetClipboardData, GetClipboardOwner, IsClipboardFormatAvailable,
    RegisterClipboardFormatW, RemoveClipboardFormatListener, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows_sys::Win32::System::Ole::{CF_BITMAP, CF_DIB, CF_HDROP, CF_UNICODETEXT, DROPEFFECT_COPY};
use windows_sys::Win32::UI::Shell::DROPFILES;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, GetMessageW, GetWindowThreadProcessId, HWND_MESSAGE, KillTimer,
    MSG, PostMessageW, SetTimer, WM_APP, WM_CLIPBOARDUPDATE, WM_TIMER,
};

/// Dots, each with red, green, blue and how solid it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub dots: Vec<u8>,
}

/// One thing that somebody copied, in the forms that are worth keeping.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Clip {
    pub text: Option<String>,
    /// The same text with its looks, as Windows writes them.
    pub html: Option<Vec<u8>>,
    pub rtf: Option<Vec<u8>>,
    /// A picture as a file in the PNG format, if the program gave one.
    pub png: Option<Vec<u8>>,
    pub picture: Option<Picture>,
    pub files: Vec<PathBuf>,
}

#[derive(Debug)]
pub enum Heard {
    /// Something was copied. The program that did it, if Windows knows: its file and what people call it.
    Copied(Box<Clip>, Option<(String, String)>),
    /// The program asked not to keep it, as password managers do.
    KeepOut,
    /// It is larger than wanted.
    TooLarge,
}

fn format(name: &str) -> u32 {
    // SAFETY: the text ends with a zero.
    unsafe { RegisterClipboardFormatW(letters(name).as_ptr()) }
}

fn has(format: u32) -> bool {
    // SAFETY: a question with a number.
    format != 0 && unsafe { IsClipboardFormatAvailable(format) } != 0
}

/// Something in the clipboard as it is. The clipboard has to be open. None: it is not there. Err: it is too large.
fn take(format: u32, most: usize) -> Result<Option<Vec<u8>>, ()> {
    if !has(format) {
        return Ok(None);
    }
    // SAFETY: the clipboard is open, so what it hands out stays valid until it is closed. It is only read, and only as far as
    // it says that it is long.
    unsafe {
        let there = GetClipboardData(format);
        if there.is_null() {
            return Ok(None);
        }
        let long = GlobalSize(there);
        if long > most {
            return Err(());
        }
        let at = GlobalLock(there).cast::<u8>();
        if at.is_null() {
            return Ok(None);
        }
        let out = std::slice::from_raw_parts(at, long).to_vec();
        GlobalUnlock(there);
        Ok(Some(out))
    }
}

fn picture(most: usize) -> Result<Option<Picture>, ()> {
    if !has(CF_BITMAP.into()) {
        return Ok(None);
    }
    // SAFETY: the clipboard is open, so the picture stays valid. Windows is told how large the room for the dots is, and it is
    // exactly as large as such a picture is.
    unsafe {
        let there = GetClipboardData(CF_BITMAP.into());
        let mut about: BITMAP = zeroed();
        if there.is_null() || GetObjectW(there, size_of::<BITMAP>() as i32, (&raw mut about).cast()) == 0 {
            return Ok(None);
        }
        let (width, height) = (about.bmWidth.max(0) as u32, about.bmHeight.unsigned_abs());
        let long = width as usize * height as usize * 4;
        if long == 0 {
            return Ok(None);
        }
        // Before it is made smaller, a picture is much larger than what is kept of it.
        if long > most.saturating_mul(8) {
            return Err(());
        }
        let mut dots = vec![0u8; long];
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            // From top to bottom.
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..zeroed()
        };
        let screen = GetDC(null_mut());
        let lines = GetDIBits(screen, there, 0, height, dots.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS);
        ReleaseDC(null_mut(), screen);
        if lines as u32 != height {
            return Ok(None);
        }
        for dot in dots.as_chunks_mut::<4>().0 {
            dot.swap(0, 2);
            // Windows does not say here how solid a dot is.
            dot[3] = 255;
        }
        Ok(Some(Picture { width, height, dots }))
    }
}

/// Marks with which a program asks others to look away.
fn keep_out() -> bool {
    let no = |name: &str| {
        let data = take(format(name), 64).ok().flatten();
        data.is_some_and(|d| d.first_chunk::<4>().is_some_and(|n| u32::from_le_bytes(*n) == 0))
    };
    has(format("ExcludeClipboardContentFromMonitorProcessing"))
        || has(format("Clipboard Viewer Ignore"))
        || no("CanIncludeInClipboardHistory")
}

/// The number of a program, its file and what people call it.
type By = (u32, Option<(String, String)>);

fn copied_by() -> Option<By> {
    let mut pid = 0;
    // SAFETY: Windows checks the window itself. If there is none, the number stays 0.
    unsafe { GetWindowThreadProcessId(GetClipboardOwner(), &mut pid) };
    (pid != 0).then(|| {
        let about = program(pid, &Names::default());
        (pid, about.and_then(|p| Some((p.path?.file_name()?.to_string_lossy().into_owned(), p.name))))
    })
}

fn look(most: usize, by: Option<By>) -> io::Result<Option<Heard>> {
    if by.as_ref().is_some_and(|b| b.0 == std::process::id()) {
        return Ok(None);
    }
    let _open = Open::new()?;
    if keep_out() {
        return Ok(Some(Heard::KeepOut));
    }
    Ok(match taken(most) {
        Err(()) => Some(Heard::TooLarge),
        Ok(clip) if clip == Clip::default() => None,
        Ok(clip) => Some(Heard::Copied(Box::new(clip), by.and_then(|b| b.1))),
    })
}

/// What is in the clipboard right now, whoever has put it there. None: nothing that is worth anything.
pub fn copied_now(most: usize) -> io::Result<Option<Heard>> {
    look(most, None)
}

fn taken(most: usize) -> Result<Clip, ()> {
    let mut clip = Clip::default();
    if has(CF_HDROP.into()) {
        clip.files = super::clipboard::files_in_it();
        return Ok(clip);
    }
    if let Some(raw) = take(CF_UNICODETEXT.into(), most)? {
        let wide: Vec<u16> = raw.as_chunks().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        let text = read(&wide);
        if !text.is_empty() {
            clip.text = Some(text);
            // The looks are an extra. Without them the text is still worth keeping.
            let extra = |name| take(format(name), most.min(4 << 20)).ok().flatten();
            (clip.html, clip.rtf) = (extra("HTML Format"), extra("Rich Text Format"));
            return Ok(clip);
        }
    }
    for name in ["PNG", "image/png"] {
        if let Some(png) = take(format(name), most)?.filter(|p| p.starts_with(b"\x89PNG\r\n\x1a\n")) {
            clip.png = Some(png);
            return Ok(clip);
        }
    }
    clip.picture = picture(most)?;
    Ok(clip)
}

/// Gives a block of memory to the clipboard, which is open and belongs to a window of ours.
fn give(format: u32, data: &[u8]) -> io::Result<()> {
    // SAFETY: the memory is as large as what is written into it. If the clipboard takes it, it belongs to the clipboard, and
    // otherwise it is released here.
    unsafe {
        let room = GlobalAlloc(GMEM_MOVEABLE, data.len().max(1));
        if room.is_null() {
            return Err(io::Error::last_os_error());
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), GlobalLock(room).cast::<u8>(), data.len());
        GlobalUnlock(room);
        if SetClipboardData(format, room as HANDLE).is_null() {
            let e = io::Error::last_os_error();
            GlobalFree(room);
            return Err(e);
        }
    }
    Ok(())
}

fn bytes(wide: impl IntoIterator<Item = u16>) -> Vec<u8> {
    wide.into_iter().flat_map(u16::to_le_bytes).collect()
}

/// A picture as programs without PNG know it: from bottom to top, over white where it is not solid.
fn plain_picture(p: &Picture) -> Vec<u8> {
    let line = (p.width as usize * 3).div_ceil(4) * 4;
    let head = [40, p.width, p.height, 1 | 24 << 16, 0, (line * p.height as usize) as u32, 0, 0, 0, 0];
    let mut out: Vec<u8> = head.iter().flat_map(|n: &u32| n.to_le_bytes()).collect();
    for row in p.dots.chunks_exact(p.width as usize * 4).rev() {
        let start = out.len();
        for d in row.as_chunks::<4>().0 {
            let over = |c: u8| ((u32::from(c) * u32::from(d[3]) + 255 * (255 - u32::from(d[3]))) / 255) as u8;
            out.extend([over(d[2]), over(d[1]), over(d[0])]);
        }
        out.resize(start + line, 0);
    }
    out
}

fn put(window: HWND, clip: &Clip) -> io::Result<()> {
    let _open = Open::of(window)?;
    // SAFETY: the clipboard is open for a window of ours, so it belongs to us from here on.
    super::worked(unsafe { EmptyClipboard() })?;
    if !clip.files.is_empty() {
        let head = DROPFILES { pFiles: size_of::<DROPFILES>() as u32, fWide: 1, ..Default::default() };
        // SAFETY: a plain structure of numbers without gaps in it.
        let mut data =
            unsafe { std::slice::from_raw_parts((&raw const head).cast::<u8>(), size_of::<DROPFILES>()) }.to_vec();
        for file in &clip.files {
            data.extend(bytes(letters(&file.to_string_lossy())));
        }
        data.extend([0, 0]);
        give(CF_HDROP.into(), &data)?;
        // Never a move, also if they were cut once: they may have been moved since then.
        return give(format("Preferred DropEffect"), &DROPEFFECT_COPY.to_le_bytes());
    }
    if let Some(text) = &clip.text {
        for (name, data) in [("HTML Format", &clip.html), ("Rich Text Format", &clip.rtf)] {
            if let Some(data) = data {
                give(format(name), data)?;
            }
        }
        return give(CF_UNICODETEXT.into(), &bytes(letters(text)));
    }
    if let Some(png) = &clip.png {
        give(format("PNG"), png)?;
    }
    clip.picture.as_ref().map_or(Ok(()), |p| give(CF_DIB.into(), &plain_picture(p)))
}

type Wish = (Clip, Sender<io::Result<()>>);

/// Hears of everything that is copied, as long as it lives.
pub struct Watch {
    window: isize,
    wishes: Sender<Wish>,
    thread: Option<JoinHandle<()>>,
}

const PUT: u32 = WM_APP + 1;
const END: u32 = WM_APP + 2;
/// Many programs fill the clipboard in several steps.
const CALM: u32 = 120;

impl Watch {
    /// `most`: what is larger, in bytes, is not taken.
    pub fn start(most: usize, hear: impl Fn(Heard) + Send + 'static) -> io::Result<Watch> {
        let (wishes, wanted) = channel::<Wish>();
        let (tell, told) = channel();
        let thread = std::thread::Builder::new().name("clipboard".into()).spawn(move || {
            // SAFETY: a window without a picture, for messages only. It is used on this thread alone, and taken down on it.
            let window = unsafe {
                let class = letters("STATIC");
                let (none, own) = (null_mut(), HWND_MESSAGE);
                CreateWindowExW(0, class.as_ptr(), null(), 0, 0, 0, 0, 0, own, none, none, null())
            };
            // SAFETY: the window is the one from above, or there is none and Windows says no.
            let fine = super::worked(unsafe { AddClipboardFormatListener(window) });
            let ready = fine.is_ok();
            let _ = tell.send(fine.map(|()| window as isize));
            if ready {
                listen(window, most, &hear, &wanted);
            }
            // SAFETY: as above.
            unsafe {
                RemoveClipboardFormatListener(window);
                DestroyWindow(window);
            }
        })?;
        let window = told.recv().map_err(io::Error::other)??;
        Ok(Watch { window, wishes, thread: Some(thread) })
    }

    /// Puts something into the clipboard. That is not heard as something new.
    pub fn put(&self, clip: Clip) -> io::Result<()> {
        let (done, wait) = channel();
        self.wishes.send((clip, done)).map_err(io::Error::other)?;
        // SAFETY: a message without anything in it, to a window that lives as long as this.
        super::worked(unsafe { PostMessageW(self.window as HWND, PUT, 0, 0) })?;
        wait.recv().map_err(io::Error::other)?
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: as above.
        unsafe { PostMessageW(self.window as HWND, END, 0, 0) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn listen(window: HWND, most: usize, hear: &impl Fn(Heard), wanted: &Receiver<Wish>) {
    // SAFETY: the message is filled by Windows before it is looked at, and the clock belongs to the window of this thread.
    unsafe {
        let mut message: MSG = zeroed();
        // None: nothing has changed since the last look.
        let mut changed: Option<Option<By>> = None;
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            match message.message {
                WM_CLIPBOARDUPDATE => {
                    // At once, because the program may be gone a moment later.
                    let by = copied_by();
                    if by.is_some() || changed.is_none() {
                        changed = Some(by);
                    }
                    SetTimer(window, 1, CALM, None);
                }
                WM_TIMER => {
                    KillTimer(window, 1);
                    match look(most, changed.take().flatten()) {
                        Ok(Some(heard)) => hear(heard),
                        Ok(None) => {}
                        // What it was about is never written down.
                        Err(e) => eprintln!("the clipboard could not be read: {e}"),
                    }
                }
                PUT => {
                    while let Ok((clip, done)) = wanted.try_recv() {
                        let _ = done.send(put(window, &clip));
                    }
                }
                END => return,
                _ => drop(DispatchMessageW(&message)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_for_old_programs() {
        let p = Picture { width: 1, height: 2, dots: vec![10, 20, 30, 255, 0, 0, 0, 0] };
        let dib = plain_picture(&p);
        assert_eq!((dib.len(), &dib[14..16]), (40 + 8, &24u16.to_le_bytes()[..]));
        // The last line first, blue before red, and nothing solid is white.
        assert_eq!(&dib[40..], [255, 255, 255, 0, 30, 20, 10, 0]);
    }
}

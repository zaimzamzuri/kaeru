//! The Recycle Bin.
//!
//! Windows deletes for good what its bin cannot take, and says so only in a dialog. Nobody is there to see one, so somebody
//! listens along here who stops everything before that happens.

use super::com::{Com, Object, Plain, This, apart, good};
use super::{letters, long, plain, wide};
use std::cell::{Cell, RefCell};
use std::ffi::{OsString, c_void};
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{E_ABORT, E_NOINTERFACE, S_OK};
use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::UI::Shell::SHCreateItemFromParsingName;
use windows_sys::core::{GUID, HRESULT, PWSTR};

/// Whether this system has one that programs can use.
pub const HAS_BIN: bool = true;
/// What is larger than this part of its drive would push everything else out of the bin.
const PART: u64 = 50;

const FILE_OPERATION: GUID = GUID::from_u128(0x3ad05575_8857_4850_9277_11b85bdb8e09);
const I_FILE_OPERATION: GUID = GUID::from_u128(0x947aab5f_0a5c_4c13_b4d6_4bf7836fc9f8);
const I_SHELL_ITEM: GUID = GUID::from_u128(0x43826d1e_e718_42ee_bc55_a1e261c37bfe);
const I_SINK: GUID = GUID::from_u128(0x04b0f1a7_9490_44bc_96e1_4296a31252e2);
const I_UNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);

/// No window of any kind, into the bin, and an end at the first thing that goes wrong.
const HOW: u32 = 0x0004 | 0x0010 | 0x0400 | 0x0200 | 0x0008_0000 | 0x0010_0000;
/// Windows says this before it takes something: it goes to the bin, and not away.
const GOES_TO_BIN: u32 = 0x80;
const SIGDN_FILESYSPATH: i32 = 0x8005_8000_u32 as i32;

/// Whoever listens along. It lives on the stack of `now`, longer than everything that knows of it.
#[repr(C)]
struct Sink {
    does: *const Does,
    /// Where it lies in the bin.
    place: RefCell<Option<PathBuf>>,
    refused: Cell<bool>,
}

/// The functions that Windows calls. Those that only have to say yes take no notice of what they are told, which the way of
/// calling on 64 bit allows.
#[repr(C)]
struct Does {
    query: unsafe extern "system" fn(This, *const GUID, *mut This) -> HRESULT,
    hold: unsafe extern "system" fn(This) -> u32,
    release: unsafe extern "system" fn(This) -> u32,
    /// Start, finish, and before and after another name, another place and a copy.
    before: [Plain; 8],
    pre_delete: unsafe extern "system" fn(This, u32, This) -> HRESULT,
    post_delete: unsafe extern "system" fn(This, u32, This, HRESULT, This) -> HRESULT,
    /// Before and after something new, and four about the progress.
    after: [Plain; 6],
}

static DOES: Does = Does { query, hold, release, before: [yes; 8], pre_delete, post_delete, after: [yes; 6] };

unsafe extern "system" fn yes(_: This) -> HRESULT {
    S_OK
}
unsafe extern "system" fn hold(_: This) -> u32 {
    1
}
unsafe extern "system" fn release(_: This) -> u32 {
    1
}
unsafe extern "system" fn query(this: This, id: *const GUID, out: *mut This) -> HRESULT {
    // SAFETY: Windows gives a valid id and a place for the answer.
    unsafe {
        let id = &*id;
        let same = |o: &GUID| (id.data1, id.data2, id.data3, id.data4) == (o.data1, o.data2, o.data3, o.data4);
        let known = same(&I_SINK) || same(&I_UNKNOWN);
        *out = if known { this } else { null_mut() };
        if known { S_OK } else { E_NOINTERFACE }
    }
}
unsafe extern "system" fn pre_delete(this: This, flags: u32, _: This) -> HRESULT {
    if flags & GOES_TO_BIN != 0 {
        return S_OK;
    }
    // SAFETY: `this` is the Sink that was given to Windows, and it is still there.
    unsafe { (*this.cast::<Sink>()).refused.set(true) };
    E_ABORT
}
unsafe extern "system" fn post_delete(this: This, _: u32, _: This, done: HRESULT, new: This) -> HRESULT {
    if done >= 0 && !new.is_null() {
        let mut name: PWSTR = null_mut();
        // SAFETY: `new` is an IShellItem that lives as long as this call, and its sixth function gives its path. The text is
        // ours to free. `this` as above.
        unsafe {
            let get = (*new.cast::<Object>())
                .does
                .add(5)
                .cast::<unsafe extern "system" fn(This, i32, *mut PWSTR) -> HRESULT>();
            if get.read()(new, SIGDN_FILESYSPATH, &mut name) >= 0 && !name.is_null() {
                let size = (0..).take_while(|n| *name.add(*n) != 0).count();
                let path = PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(name, size)));
                *(*this.cast::<Sink>()).place.borrow_mut() = Some(path);
                CoTaskMemFree(name.cast());
            }
        }
    }
    S_OK
}

/// Everything in a file or folder. None: more than this, or not everything can be seen.
fn size_up_to(at: &Path, most: u64) -> Option<u64> {
    let (mut all, mut todo) = (0, vec![long(at)]);
    while let Some(at) = todo.pop() {
        let meta = std::fs::symlink_metadata(&at).ok()?;
        if meta.is_dir() && !super::is_link(&meta) {
            for entry in std::fs::read_dir(&at).ok()? {
                todo.push(entry.ok()?.path());
            }
        }
        all += meta.len();
        if all > most {
            return None;
        }
    }
    Some(all)
}

/// # Safety
/// COM has to be ready in this thread.
unsafe fn ask(at: &Path) -> io::Result<PathBuf> {
    let sink = Sink { does: &DOES, place: RefCell::new(None), refused: Cell::new(false) };
    // SAFETY: the places and types of the functions are those of IFileOperation in shobjidl_core.h. `sink` outlives `work`.
    unsafe {
        let work = Com::new(&FILE_OPERATION, &I_FILE_OPERATION)?;
        good(work.at::<unsafe extern "system" fn(This, u32) -> HRESULT>(5)(work.0, HOW))?;
        let mut item = null_mut();
        // The shell only knows the short form of a path.
        let name = letters(plain(at).to_str().ok_or(io::ErrorKind::InvalidFilename)?);
        good(SHCreateItemFromParsingName(name.as_ptr(), null_mut(), &I_SHELL_ITEM, &mut item))?;
        let item = Com(item);
        let listens = (&raw const sink).cast_mut().cast::<c_void>();
        good(work.at::<unsafe extern "system" fn(This, This, This) -> HRESULT>(18)(work.0, item.0, listens))?;
        let done = good(work.at::<Plain>(21)(work.0));
        if sink.refused.get() {
            return Err(io::Error::new(io::ErrorKind::Unsupported, "The Recycle Bin cannot take it."));
        }
        done?;
    }
    sink.place.take().ok_or_else(|| io::Error::other("It did not go to the Recycle Bin."))
}

/// Moves something to the Recycle Bin. An error means that it is where it was.
pub fn to_bin(at: &Path) -> io::Result<()> {
    put(at).map(drop)
}

fn put(at: &Path) -> io::Result<PathBuf> {
    let (mut all, folder) = (0, wide(at.parent().unwrap_or(at)));
    // SAFETY: a path that ends with a zero, and a place for one number.
    if unsafe { GetDiskFreeSpaceExW(folder.as_ptr(), null_mut(), &mut all, null_mut()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if size_up_to(at, all / PART).is_none() {
        return Err(io::Error::new(io::ErrorKind::Unsupported, "It is too large for the Recycle Bin."));
    }
    // SAFETY: `apart` has made COM ready.
    apart(|| unsafe { ask(at) })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This puts something into the real bin for a moment, and takes exactly that out again.
    #[test]
    fn it_goes_to_the_bin_or_stays() {
        let dir = tempfile::tempdir().unwrap();
        // The bin notes long names. The temporary folder may be written with short ones.
        let home = super::super::true_path(dir.path()).unwrap();
        let (one, two) = (home.join("Kaeru test ä.txt"), home.join("Kaeru test folder"));
        std::fs::write(&one, "one").unwrap();
        std::fs::create_dir_all(two.join("inside")).unwrap();
        std::fs::write(two.join("inside/two.txt"), "two").unwrap();
        for (at, inside) in [(&one, ""), (&two, "inside/two.txt")] {
            let place = put(at).unwrap();
            assert!(
                !at.exists() && place.to_string_lossy().to_lowercase().contains("$recycle.bin"),
                "{}",
                place.display()
            );
            let name = place.file_name().unwrap().to_string_lossy().into_owned();
            assert!(name.starts_with("$R"), "{name}");
            let note = place.with_file_name(name.replacen("$R", "$I", 1));
            let told: Vec<u8> = at.to_string_lossy().encode_utf16().flat_map(u16::to_le_bytes).collect();
            assert!(
                std::fs::read(&note).unwrap().windows(told.len()).any(|w| w == told),
                "it can be put back from there"
            );
            if inside.is_empty() {
                assert_eq!(std::fs::read_to_string(&place).unwrap(), "one");
                std::fs::remove_file(&place).unwrap();
            } else {
                assert_eq!(std::fs::read_to_string(place.join(inside)).unwrap(), "two");
                std::fs::remove_dir_all(&place).unwrap();
            }
            std::fs::remove_file(&note).unwrap();
        }
        assert!(to_bin(&one).is_err(), "it is gone already");
        // What is open in another program stays where it is.
        std::fs::write(&one, "one").unwrap();
        let open = std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::OpenOptions::new().read(true), 1)
            .open(&one)
            .unwrap();
        assert!(to_bin(&one).is_err() && one.exists());
        drop(open);
        // Another drive in the network has no bin. This way to the same file is one for Windows.
        let far = one.to_string_lossy().replacen("C:", r"\\localhost\C$", 1);
        if one.to_string_lossy().starts_with("C:") && Path::new(&far).exists() {
            assert!(to_bin(Path::new(&far)).is_err() && one.exists());
        }
        assert_eq!((size_up_to(&one, 3), size_up_to(&one, 2)), (Some(3), None));
    }
}

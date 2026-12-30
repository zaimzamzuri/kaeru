//! How a disk is, as far as it or Windows says so. Kaeru only asks: nothing is read from the disk, and nothing is tested.
#![allow(non_upper_case_globals, reason = "Windows calls its kinds so")]

use super::log::notes;
use super::only_ask_device as ask;
use serde::Serialize;
use std::fs::File;
use std::mem::{offset_of, size_of};
use std::os::windows::io::AsRawHandle;
use std::ptr::null_mut;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Storage::FileSystem::{BusTypeAta, BusTypeNvme, BusTypeSata, BusTypeUsb};
use windows_sys::Win32::Storage::Nvme::{NVME_HEALTH_INFO_LOG, NVME_LOG_PAGE_HEALTH_INFO};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::*;
use windows_sys::Win32::System::SystemInformation::GetTickCount64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Health {
    /// Nobody says. That is not the same as healthy.
    Unknown,
    Healthy,
    Warning,
    Failing,
}

/// What Windows noted about a disk in the last 30 days.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Errors {
    pub count: u32,
    /// Milliseconds since 1970.
    pub last: i64,
    pub what: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Disk {
    pub number: u32,
    /// What its maker calls it.
    pub name: String,
    pub bus: &'static str,
    pub size: u64,
    pub spins: Option<bool>,
    pub health: Health,
    pub why: Vec<String>,
    pub celsius: Option<i16>,
    /// Percent of what its maker promises that can be written to it. It can be more than 100.
    pub used: Option<u8>,
    pub hours: Option<u64>,
    pub written: Option<u64>,
    /// So often the power went away without a warning.
    pub sudden: Option<u64>,
    pub errors: Option<Errors>,
}

/// So many places are looked at. Numbers can be missing in between.
const MOST: u32 = 64;
const DAYS: u64 = 30;

/// Asks a device, and gives back how many bytes it said.
fn device(disk: &File, code: u32, question: &[u32], answer: &mut [u64]) -> Option<usize> {
    let mut got = 0u32;
    // SAFETY: both buffers are as large as it is said, and live longer than the call.
    let fine = unsafe {
        DeviceIoControl(
            disk.as_raw_handle(),
            code,
            question.as_ptr().cast(),
            size_of_val(question) as u32,
            answer.as_mut_ptr().cast(),
            size_of_val(answer) as u32,
            &mut got,
            null_mut(),
        )
    } != 0;
    fine.then_some(got as usize)
}

fn property(disk: &File, which: STORAGE_PROPERTY_ID, more: &[u32], answer: &mut [u64]) -> Option<usize> {
    let mut question = vec![which as u32, PropertyStandardQuery as u32];
    question.extend(if more.is_empty() { &[0] } else { more });
    device(disk, IOCTL_STORAGE_QUERY_PROPERTY, &question, answer)
}

/// The beginning of an answer as such a structure.
fn as_a<T: Copy>(answer: &[u64], from: usize) -> T {
    assert!(from + size_of::<T>() <= size_of_val(answer));
    // SAFETY: there are enough bytes, and it is only used for structures of plain numbers, of which every pattern is one.
    unsafe { answer.as_ptr().byte_add(from).cast::<T>().read_unaligned() }
}

/// A text inside of an answer, that begins at this place and ends with a zero.
fn text_at(answer: &[u64], from: u32, got: usize) -> String {
    let bytes: Vec<u8> = answer.iter().flat_map(|n| n.to_ne_bytes()).take(got).skip(from as usize).collect();
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    if from == 0 { String::new() } else { String::from_utf8_lossy(&bytes[..end]).trim().to_string() }
}

/// The page that every NVMe disk keeps about itself.
fn page(disk: &File) -> Option<NVME_HEALTH_INFO_LOG> {
    let mut answer = [0u64; 128];
    let head = size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>() as u32;
    let size = size_of::<NVME_HEALTH_INFO_LOG>() as u32;
    let mut question =
        vec![ProtocolTypeNvme as u32, NVMeDataTypeLogPage as u32, NVME_LOG_PAGE_HEALTH_INFO as u32, 0, head, size];
    question.resize((head + size) as usize / 4, 0);
    let got = property(disk, StorageDeviceProtocolSpecificProperty, &question, &mut answer)?;
    let inside = offset_of!(STORAGE_PROTOCOL_DATA_DESCRIPTOR, ProtocolSpecificData);
    let said: STORAGE_PROTOCOL_SPECIFIC_DATA = as_a(&answer, inside);
    let from = inside + said.ProtocolDataOffset as usize;
    let whole = said.ProtocolDataLength >= size && from + size as usize <= got;
    whole.then(|| as_a(&answer, from))
}

fn large(number: [u8; 16]) -> u64 {
    u64::try_from(u128::from_le_bytes(number)).unwrap_or(u64::MAX)
}

/// A disk that has just been made up. What is known about it is put in by the caller.
fn look_at(number: u32) -> Option<Disk> {
    let disk = ask(&format!(r"\\.\PhysicalDrive{number}")).ok()?;
    let mut answer = [0u64; 128];
    let got = property(&disk, StorageDeviceProperty, &[], &mut answer)?;
    // Only the numbers are taken: a yes or no in it could be something else.
    let part = |at: usize| as_a::<u32>(&answer, at);
    let maker = text_at(&answer, part(offset_of!(STORAGE_DEVICE_DESCRIPTOR, VendorIdOffset)), got);
    let model = text_at(&answer, part(offset_of!(STORAGE_DEVICE_DESCRIPTOR, ProductIdOffset)), got);
    // "NVMe" is written where the maker should be, and many put the maker into the model as well.
    let name = if maker.is_empty() || maker == "NVMe" || maker == "ATA" || model.starts_with(&maker) {
        model
    } else {
        format!("{maker} {model}")
    };
    let bus = match as_a::<i32>(&answer, offset_of!(STORAGE_DEVICE_DESCRIPTOR, BusType)) {
        BusTypeNvme => "NVMe",
        BusTypeSata | BusTypeAta => "SATA",
        BusTypeUsb => "USB",
        _ => "",
    };
    let mut one = Disk {
        number,
        name,
        bus,
        size: 0,
        spins: None,
        health: Health::Unknown,
        why: Vec::new(),
        celsius: None,
        used: None,
        hours: None,
        written: None,
        sudden: None,
        errors: None,
    };
    if device(&disk, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[], &mut answer).is_some() {
        one.size = as_a::<i64>(&answer, offset_of!(DISK_GEOMETRY_EX, DiskSize)).max(0) as u64;
    }
    if property(&disk, StorageDeviceSeekPenaltyProperty, &[], &mut answer).is_some() {
        one.spins = Some(as_a::<u8>(&answer, offset_of!(DEVICE_SEEK_PENALTY_DESCRIPTOR, IncursSeekPenalty)) != 0);
    }
    if property(&disk, StorageDeviceTemperatureProperty, &[], &mut answer).is_some()
        && as_a::<u16>(&answer, offset_of!(STORAGE_TEMPERATURE_DATA_DESCRIPTOR, InfoCount)) > 0
    {
        let first = offset_of!(STORAGE_TEMPERATURE_DATA_DESCRIPTOR, TemperatureInfo);
        let warm: i16 = as_a(&answer, first + offset_of!(STORAGE_TEMPERATURE_INFO, Temperature));
        one.celsius = Some(warm).filter(|t| (-40..150).contains(t));
    }
    // A disk that is asked whether it will fail, and says no, has said something. Windows' own "healthy" is no such answer: it
    // says so of every disk that it cannot ask, too.
    let predicts = device(&disk, IOCTL_STORAGE_PREDICT_FAILURE, &[], &mut answer).map(|_| as_a::<u32>(&answer, 0));
    if let Some(fails) = predicts {
        one.finds(Health::Healthy, "");
        if fails != 0 {
            one.finds(Health::Failing, "It says itself that it will fail soon.");
        }
    }
    if property(&disk, StorageDeviceManagementStatus, &[], &mut answer).is_some() {
        let said: STORAGE_DEVICE_MANAGEMENT_STATUS = as_a(&answer, 0);
        let most = said.OperationalStatus.len().min(said.NumberOfOperationalStatus as usize);
        one.windows_says(said.Health, &said.OperationalStatus[..most]);
    }
    if let Some(page) = page(&disk) {
        one.reads(&page);
    }
    Some(one)
}

impl Disk {
    fn finds(&mut self, how: Health, why: &str) {
        self.health = self.health.max(how);
        if !why.is_empty() {
            self.why.push(why.into());
        }
    }

    fn windows_says(&mut self, health: STORAGE_DISK_HEALTH_STATUS, now: &[STORAGE_DISK_OPERATIONAL_STATUS]) {
        if now.contains(&DiskOpStatusPredictingFailure) && self.health != Health::Failing {
            self.finds(Health::Failing, "Windows expects that it will fail soon.");
        } else if now.contains(&DiskOpStatusHardwareError) || health == DiskHealthUnhealthy {
            self.finds(Health::Failing, "Windows says that it is broken.");
        } else if health == DiskHealthWarning {
            self.finds(Health::Warning, "Windows warns of it.");
        }
    }

    fn reads(&mut self, page: &NVME_HEALTH_INFO_LOG) {
        self.finds(Health::Healthy, "");
        // SAFETY: both ways to look at it are the same byte.
        let warns = unsafe { page.CriticalWarning.AsUchar };
        for (bit, how, why) in [
            (0, Health::Failing, "It has hardly any spare room left for places that are worn out."),
            (1, Health::Warning, "It is too hot or too cold."),
            (2, Health::Failing, "It says that it can no longer be relied on."),
            (3, Health::Failing, "It can only be read any more."),
            (4, Health::Warning, "Its memory is not safe any more when the power fails."),
        ] {
            if warns & (1 << bit) != 0 {
                self.finds(how, why);
            }
        }
        if page.PercentageUsed >= 100 {
            self.finds(Health::Warning, "More was written to it than its maker promises that it can take.");
        }
        let damaged = large(page.MediaErrors);
        if damaged > 0 {
            let why = format!("{damaged} times it could not read back what was written to it.");
            self.finds(Health::Warning, &why);
        }
        self.used = Some(page.PercentageUsed);
        self.hours = Some(large(page.PowerOnHours));
        self.sudden = Some(large(page.UnsafeShutdowns));
        // It counts thousands of 512 bytes.
        self.written = Some(large(page.DataUnitWritten).saturating_mul(512_000));
        let kelvin = i16::from_le_bytes(page.Temperature);
        self.celsius = self.celsius.or(Some(kelvin.saturating_sub(273)).filter(|t| (-40..150).contains(t)));
    }

    /// Something that Windows noted about it.
    fn noted(&mut self, id: u32, at: i64) {
        let (how, what) = match id {
            7 => (Health::Warning, "a place on it could not be read"),
            11 => (Health::Warning, "there was an error on the way to it"),
            51 => (Health::Warning, "something of the memory could not be written to it"),
            52 => (Health::Failing, "it said that it will fail soon"),
            154 => (Health::Warning, "something could not be read or written"),
            // Often it only had to wake up.
            _ => (Health::Unknown, "it did not answer in time and was asked again"),
        };
        self.health = self.health.max(how);
        match &mut self.errors {
            Some(all) => all.count += 1,
            // The newest comes first.
            None => self.errors = Some(Errors { count: 1, last: at, what: what.into() }),
        }
    }
}

/// The number of the disk, what happened, and when.
fn note(xml: &str) -> Option<(u32, u32, i64)> {
    let after = |mark: &str| xml.find(mark).map(|i| &xml[i + mark.len()..]);
    let digits = |text: &str| text.split(|c: char| !c.is_ascii_digit()).next().and_then(|d| d.parse::<u32>().ok());
    let disk = digits(after(r"\Device\Harddisk")?)?;
    let id = after("<EventID")?;
    let id = digits(&id[id.find('>')? + 1..])?;
    let when = after("SystemTime=")?;
    Some((disk, id, moment(when.get(1..20)?)?))
}

/// `2026-12-31T00:15:42` in world time, as milliseconds since 1970.
fn moment(text: &str) -> Option<i64> {
    let mut parts = text.split(['-', 'T', ':']).map(|p| p.parse::<i64>().ok());
    let mut next = || parts.next()?;
    let (year, month, day, h, m, s) = (next()?, next()?, next()?, next()?, next()?, next()?);
    // Years that begin in March have their odd day at the end.
    let (y, m2) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m2 + 2) / 5 + day - 719_469;
    Some((days * 86_400 + h * 3600 + m * 60 + s) * 1000)
}

/// All disks of this computer, by their numbers.
pub fn disks() -> Vec<Disk> {
    let mut all: Vec<Disk> = (0..MOST).filter_map(look_at).collect();
    let what = format!(
        "*[System[Provider[@Name='disk'] and (EventID=7 or EventID=11 or EventID=51 or EventID=52 or EventID=153 or \
         EventID=154) and TimeCreated[timediff(@SystemTime) <= {}]]]",
        DAYS * 86_400_000
    );
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    // SAFETY: it takes nothing and gives a number.
    let started = now.saturating_sub(Duration::from_millis(unsafe { GetTickCount64() })).as_millis() as i64;
    let mut heard = 0;
    notes(&what, |xml| {
        heard += 1;
        if let Some((disk, id, at)) = note(xml)
            && let Some(one) = all.iter_mut().find(|d| d.number == disk)
            // Numbers of disks on USB are given anew. What was before the start can have been another one.
            && (one.bus != "USB" || at >= started)
        {
            one.noted(id, at);
        }
        heard < 2000
    });
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disk() -> Disk {
        Disk {
            number: 1,
            name: "A".into(),
            bus: "NVMe",
            size: 1,
            spins: None,
            health: Health::Unknown,
            why: Vec::new(),
            celsius: None,
            used: None,
            hours: None,
            written: None,
            sudden: None,
            errors: None,
        }
    }

    #[test]
    fn unknown_is_not_healthy() {
        let mut one = disk();
        // Windows says this of every disk that it knows nothing about.
        one.windows_says(DiskHealthHealthy, &[DiskOpStatusOk]);
        assert_eq!(one.health, Health::Unknown);
        one.noted(153, 5);
        assert_eq!((one.health, one.errors.as_ref().unwrap().count), (Health::Unknown, 1));
        one.reads(&NVME_HEALTH_INFO_LOG { Temperature: (273 + 48u16).to_le_bytes(), ..Default::default() });
        assert_eq!((one.health, one.celsius, one.why.len()), (Health::Healthy, Some(48), 0));
        one.noted(7, 4);
        assert_eq!((one.health, one.errors.clone().unwrap().last), (Health::Warning, 5));
        one.windows_says(DiskHealthWarning, &[DiskOpStatusPredictingFailure]);
        assert_eq!((one.health, one.why.len()), (Health::Failing, 1));
    }

    #[test]
    fn a_page_that_warns() {
        let mut page = NVME_HEALTH_INFO_LOG { PercentageUsed: 104, ..Default::default() };
        page.CriticalWarning.AsUchar = 0b1000;
        page.MediaErrors[0] = 3;
        page.DataUnitWritten[0] = 2;
        let mut one = disk();
        one.reads(&page);
        assert_eq!((one.health, one.why.len(), one.written), (Health::Failing, 3, Some(1_024_000)));
    }

    #[test]
    fn a_note_of_windows() {
        let xml = r"<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><Provider Name='disk'/><EventID Qualifiers='49156'>7</EventID><Level>2</Level><TimeCreated SystemTime='2026-12-31T00:15:42.1234567Z'/></System><EventData><Data>\Device\Harddisk12\DR3</Data><Binary>0300</Binary></EventData></Event>";
        assert_eq!(note(xml), Some((12, 7, 1_798_676_142_000)));
        assert_eq!(moment("1970-01-01T00:00:00"), Some(0));
        assert_eq!(moment("2024-02-29T12:00:00"), Some(1_709_208_000_000));
        assert_eq!((note("<Event/>"), moment("soon")), (None, None));
    }

    #[test]
    fn the_disks_of_this_computer() {
        let all = disks();
        // Seen with --nocapture.
        all.iter().for_each(|d| println!("{d:?}"));
        assert!(all.iter().all(|d| !d.name.is_empty() && d.size > 0), "{all:?}");
    }
}

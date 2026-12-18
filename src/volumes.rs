//! What kind of drive a mounted volume is: built in, plugged in, a disk image or on the network.
//! Asked of the mount table (without waiting for a server that does not answer) and, for
//! volumes of this Mac, of Disk Arbitration.

use core_foundation::base::{CFType, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::string::CFString;
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr, CString};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Built into the Mac.
    Internal,
    /// USB, Thunderbolt, a memory card.
    External,
    /// A disk image macOS has mounted (DMG).
    Image,
    /// On another computer (NAS).
    Network,
}

#[link(name = "DiskArbitration", kind = "framework")]
extern "C" {
    fn DASessionCreate(allocator: *const c_void) -> CFTypeRef;
    fn DADiskCreateFromBSDName(allocator: *const c_void, session: CFTypeRef, name: *const c_char) -> CFTypeRef;
    fn DADiskCopyDescription(disk: CFTypeRef) -> CFDictionaryRef;
}

/// What Disk Arbitration knows about a disk.
#[derive(Default, Debug)]
struct Device {
    protocol: String,
    internal: bool,
    /// The medium can be taken out (memory cards in a built-in reader).
    removable: bool,
}

/// Every mounted volume by the folder it is mounted on.
pub fn kinds() -> HashMap<PathBuf, Kind> {
    let mounts = mounts();
    let session = unsafe { DASessionCreate(std::ptr::null()) };
    let session = (!session.is_null()).then(|| unsafe { CFType::wrap_under_create_rule(session) });
    let ask = |node: &str| session.as_ref().and_then(|s| device(s, node)).unwrap_or_default();
    mounts.into_iter().map(|(on, from, local)| (on, classify(&from, local, ask))).collect()
}

fn classify(from: &str, local: bool, ask: impl FnOnce(&str) -> Device) -> Kind {
    if !local {
        return Kind::Network;
    }
    let Some(node) = from.strip_prefix("/dev/") else { return Kind::External };
    let d = ask(node);
    match d.protocol.as_str() {
        "Disk Image" | "Virtual Interface" => Kind::Image,
        _ if d.internal && !d.removable => Kind::Internal,
        _ => Kind::External,
    }
}

/// (mounted on, what, on this computer)
fn mounts() -> Vec<(PathBuf, String, bool)> {
    let count = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
    if count <= 0 {
        return vec![];
    }
    // Room for some mounted in the meantime.
    let mut all: Vec<libc::statfs> = Vec::with_capacity(count as usize + 8);
    let bytes = all.capacity() * std::mem::size_of::<libc::statfs>();
    let count = unsafe { libc::getfsstat(all.as_mut_ptr(), bytes as i32, libc::MNT_NOWAIT) };
    unsafe { all.set_len(count.max(0) as usize) };
    let text = |c: &[c_char]| unsafe { CStr::from_ptr(c.as_ptr()) }.to_string_lossy().into_owned();
    all.iter().map(|m| (PathBuf::from(text(&m.f_mntonname)), text(&m.f_mntfromname), m.f_flags & libc::MNT_LOCAL as u32 != 0)).collect()
}

fn device(session: &CFType, node: &str) -> Option<Device> {
    let node = CString::new(node).ok()?;
    let about: CFDictionary<CFString, CFType> = unsafe {
        let disk = DADiskCreateFromBSDName(std::ptr::null(), session.as_CFTypeRef(), node.as_ptr());
        if disk.is_null() {
            return None;
        }
        let disk = CFType::wrap_under_create_rule(disk);
        let about = DADiskCopyDescription(disk.as_CFTypeRef());
        if about.is_null() {
            return None;
        }
        CFDictionary::wrap_under_create_rule(about)
    };
    let get = |key: &'static str| about.find(CFString::from_static_string(key)).map(|v| v.clone());
    let yes = |key| get(key).and_then(|v| v.downcast::<CFBoolean>()).is_some_and(bool::from);
    Some(Device {
        protocol: get("DADeviceProtocol").and_then(|v| v.downcast::<CFString>()).map(|s| s.to_string()).unwrap_or_default(),
        internal: yes("DADeviceInternal"),
        removable: yes("DAMediaRemovable"),
    })
}

/// The kind of the volume mounted on `path`; a plain folder in /Volumes belongs to the Mac.
pub fn kind_of(kinds: &HashMap<PathBuf, Kind>, path: &Path) -> Kind {
    kinds.get(path).copied().unwrap_or(Kind::Internal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_drives() {
        let disk = |protocol: &'static str, internal, removable| move |_: &str| Device { protocol: protocol.into(), internal, removable };
        let never = |_: &str| -> Device { panic!("a server is not asked") };
        assert_eq!(classify("//me@nas._smb._tcp.local/films", false, never), Kind::Network);
        assert_eq!(classify("/dev/disk3s5", true, disk("Apple Fabric", true, false)), Kind::Internal);
        assert_eq!(classify("/dev/disk4s1", true, disk("USB", false, false)), Kind::External);
        assert_eq!(classify("/dev/disk4s1", true, disk("USB", false, true)), Kind::External);
        assert_eq!(classify("/dev/disk5s1", true, disk("Secure Digital", true, true)), Kind::External);
        assert_eq!(classify("/dev/disk6s1", true, disk("Disk Image", false, true)), Kind::Image);
        assert_eq!(classify("/dev/disk6s1", true, disk("Virtual Interface", false, true)), Kind::Image);
    }

    #[test]
    fn the_start_volume_is_built_in() {
        let all = kinds();
        assert_eq!(kind_of(&all, Path::new("/")), Kind::Internal, "{all:?}");
        assert_eq!(kind_of(&all, Path::new("/Volumes/not there")), Kind::Internal);
    }

    /// What the Mac has now: `cargo test -- --ignored list_drives --nocapture`.
    #[test]
    #[ignore]
    fn list_drives() {
        let start = std::time::Instant::now();
        let all = kinds();
        println!("{:?}", start.elapsed());
        let session = unsafe { CFType::wrap_under_create_rule(DASessionCreate(std::ptr::null())) };
        for (on, from, local) in mounts() {
            println!("{:?} {} {} local {local} {:?}", all[&on], on.display(), from, from.strip_prefix("/dev/").and_then(|n| device(&session, n)));
        }
    }
}

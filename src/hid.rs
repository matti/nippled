use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

use crate::state::ZoneMode;

pub const DEFAULT_ZONE_REPORT_ID: u8 = 3;

const fn hidiocsfeature(len: usize) -> libc::Ioctl {
    (0xC000_4806_u32 | ((len as u32) << 16)) as libc::Ioctl
}

const fn hidiocgfeature(len: usize) -> libc::Ioctl {
    (0xC000_4807_u32 | ((len as u32) << 16)) as libc::Ioctl
}

#[derive(Debug, Clone)]
pub struct HidrawInfo {
    pub path: PathBuf,
    pub hid_id: String,
    pub hid_name: String,
}

/// Find the Sensel haptic touchpad hidraw node (Vendor ID 0x2C2F).
pub fn find_sensel_hidraw() -> io::Result<HidrawInfo> {
    let mut entries: Vec<PathBuf> = fs::read_dir("/sys/class/hidraw")?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    entries.sort();

    for entry in entries {
        let uevent_path = entry.join("device/uevent");
        let Ok(content) = fs::read_to_string(&uevent_path) else {
            continue;
        };
        let mut hid_id = String::new();
        let mut hid_name = String::new();
        for line in content.lines() {
            if let Some(v) = line.strip_prefix("HID_ID=") {
                hid_id = v.to_string();
            } else if let Some(v) = line.strip_prefix("HID_NAME=") {
                hid_name = v.to_string();
            }
        }
        let id_upper = hid_id.to_ascii_uppercase();
        let name_upper = hid_name.to_ascii_uppercase();
        if id_upper.contains(":00002C2F:") || name_upper.contains("SNSL") {
            let Some(dev_name) = entry.file_name() else {
                continue;
            };
            return Ok(HidrawInfo {
                path: Path::new("/dev").join(dev_name),
                hid_id,
                hid_name,
            });
        }
    }

    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "Sensel hidraw device (vendor 2C2F) not found in /sys/class/hidraw",
    ))
}

pub struct SenselHid {
    path: PathBuf,
    file: File,
}

impl SenselHid {
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref().to_path_buf();
        let file = OpenOptions::new().read(true).write(true).open(&path)?;
        Ok(Self { path, file })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn get_feature(&self, report_id: u8, total_len: usize) -> io::Result<Vec<u8>> {
        let mut buf = vec![0u8; total_len];
        buf[0] = report_id;
        let ret = unsafe {
            libc::ioctl(
                self.file.as_raw_fd(),
                hidiocgfeature(total_len),
                buf.as_mut_ptr(),
            )
        };
        if ret < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(buf)
    }

    pub fn set_feature(&self, report_id: u8, value: u8) -> io::Result<()> {
        let mut buf = [report_id, value];
        let ret = unsafe {
            libc::ioctl(
                self.file.as_raw_fd(),
                hidiocsfeature(buf.len()),
                buf.as_mut_ptr(),
            )
        };
        if ret < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn get_zone_mode(&self, report_id: u8) -> io::Result<ZoneMode> {
        let buf = self.get_feature(report_id, 2)?;
        Ok(if buf[1] == 0 {
            ZoneMode::Touchpad
        } else {
            ZoneMode::TrackPoint
        })
    }

    pub fn set_zone_mode(&self, report_id: u8, mode: ZoneMode) -> io::Result<()> {
        self.set_feature(report_id, mode.feature_value())
    }

    pub fn dump_features(&self) {
        const FEATURES: &[(u8, usize, &str)] = &[
            (3, 2, "TrackPoint button zone (vendor 0xFF00)"),
            (4, 2, "InputMode"),
            (6, 2, "SurfaceSwitch+ButtonSwitch"),
            (8, 2, "ContactCountMax+PadType"),
            (10, 2, "LatencyMode"),
            (11, 2, "Haptics intensity (0-100)"),
            (12, 2, "Vendor 0xFF00 (ID 12)"),
            (13, 3, "Click force (1-3)"),
        ];

        for &(rid, len, label) in FEATURES {
            match self.get_feature(rid, len) {
                Ok(buf) => println!("  ID {rid:2} ({label:<38}): {buf:?}"),
                Err(e) => println!("  ID {rid:2} ({label:<38}): ERR {e}"),
            }
        }
    }
}

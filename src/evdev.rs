use std::fs::{self, File, OpenOptions};
use std::io;
use std::mem::size_of;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

pub const EV_KEY: u16 = 0x01;
pub const EV_REL: u16 = 0x02;
pub const EV_ABS: u16 = 0x03;
pub const BTN_TOUCH: u16 = 0x14a;

#[derive(Debug, Clone)]
pub struct InputDeviceInfo {
    pub path: PathBuf,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct DiscoveredInputs {
    pub trackpoint: InputDeviceInfo,
    pub touchpad: InputDeviceInfo,
}

pub fn discover_inputs() -> io::Result<DiscoveredInputs> {
    let mut entries: Vec<PathBuf> = fs::read_dir("/sys/class/input")?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("event"))
        })
        .collect();
    entries.sort();

    let mut trackpoint: Option<InputDeviceInfo> = None;
    let mut sensel_touchpad: Option<InputDeviceInfo> = None;
    let mut fallback_touchpad: Option<InputDeviceInfo> = None;

    for entry in entries {
        let Ok(raw_name) = fs::read_to_string(entry.join("device/name")) else {
            continue;
        };
        let name = raw_name.trim().to_string();
        let upper = name.to_ascii_uppercase();
        let Some(dev_name) = entry.file_name() else {
            continue;
        };
        let path = Path::new("/dev/input").join(dev_name);

        if trackpoint.is_none() && upper.contains("TRACKPOINT") {
            trackpoint = Some(InputDeviceInfo { path, name });
        } else if upper.contains("TOUCHPAD") {
            if upper.contains("SNSL") || upper.contains("2C2F") {
                sensel_touchpad = Some(InputDeviceInfo { path, name });
            } else if fallback_touchpad.is_none() {
                fallback_touchpad = Some(InputDeviceInfo { path, name });
            }
        }
    }

    let trackpoint = trackpoint.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "TrackPoint evdev device not found in /sys/class/input",
        )
    })?;
    let touchpad = sensel_touchpad.or(fallback_touchpad).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "Touchpad evdev device not found in /sys/class/input",
        )
    })?;

    Ok(DiscoveredInputs {
        trackpoint,
        touchpad,
    })
}

pub struct EvdevReader {
    file: File,
}

impl EvdevReader {
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(path)?;
        Ok(Self { file })
    }

    pub fn raw_fd(&self) -> RawFd {
        self.file.as_raw_fd()
    }

    /// Drain all currently queued `input_event` structs without blocking.
    pub fn drain_events(&self, out: &mut Vec<libc::input_event>) -> io::Result<()> {
        out.clear();
        let mut raw = [0u8; size_of::<libc::input_event>() * 32];
        loop {
            let n = unsafe {
                libc::read(
                    self.file.as_raw_fd(),
                    raw.as_mut_ptr().cast::<libc::c_void>(),
                    raw.len(),
                )
            };
            if n < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::WouldBlock {
                    break;
                }
                if err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(err);
            }
            if n == 0 {
                break;
            }
            let count = (n as usize) / size_of::<libc::input_event>();
            for i in 0..count {
                let offset = i * size_of::<libc::input_event>();
                let ev = unsafe {
                    std::ptr::read_unaligned(raw.as_ptr().add(offset).cast::<libc::input_event>())
                };
                out.push(ev);
            }
        }
        Ok(())
    }
}

pub fn poll_two(fd0: RawFd, fd1: RawFd, timeout_ms: i32) -> io::Result<(bool, bool)> {
    let mut pfds = [
        libc::pollfd {
            fd: fd0,
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: fd1,
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    let ret = unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as libc::nfds_t, timeout_ms) };
    if ret < 0 {
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::Interrupted {
            return Ok((false, false));
        }
        return Err(err);
    }
    Ok((
        (pfds[0].revents & libc::POLLIN) != 0,
        (pfds[1].revents & libc::POLLIN) != 0,
    ))
}

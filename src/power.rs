//! Linux evdev power-button handling. All reads are nonblocking so a missing
//! device or a quiet input queue cannot stall the service supervisor.
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
    time::{Duration, Instant},
};

const O_NONBLOCK: i32 = 0x800;
// The supported guest ABI is Linux x86_64: timeval, u16 type/code, i32 value.
const EVENT_SIZE: usize = 24;

fn is_power_press(event: &[u8; EVENT_SIZE]) -> bool {
    u16::from_ne_bytes([event[16], event[17]]) == 1 // EV_KEY
        && u16::from_ne_bytes([event[18], event[19]]) == 116 // KEY_POWER
        && i32::from_ne_bytes(event[20..24].try_into().unwrap()) == 1
}

pub struct PowerButton {
    devices: Vec<(PathBuf, File)>,
    next_scan: Instant,
}

impl PowerButton {
    pub fn new() -> Self {
        Self {
            devices: Vec::new(),
            next_scan: Instant::now(),
        }
    }

    pub fn pressed(&mut self) -> bool {
        if Instant::now() >= self.next_scan {
            self.next_scan = Instant::now() + Duration::from_secs(1);
            if let Ok(entries) = fs::read_dir("/dev/input") {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if entry.file_name().to_string_lossy().starts_with("event")
                        && !self.devices.iter().any(|(known, _)| known == &path)
                        && let Ok(file) = OpenOptions::new()
                            .read(true)
                            .custom_flags(O_NONBLOCK)
                            .open(&path)
                    {
                        self.devices.push((path, file));
                    }
                }
            }
        }
        let mut pressed = false;
        self.devices.retain_mut(|(_, file)| {
            // Bound work even if another input device floods its queue.
            for _ in 0..64 {
                let mut event = [0; EVENT_SIZE];
                match file.read(&mut event) {
                    Ok(EVENT_SIZE) => pressed |= is_power_press(&event),
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => return true,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    _ => return false,
                }
            }
            true
        });
        pressed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_power_key_press_requests_shutdown() {
        let mut event = [0; EVENT_SIZE];
        event[16..18].copy_from_slice(&1u16.to_ne_bytes());
        event[18..20].copy_from_slice(&116u16.to_ne_bytes());
        for value in [0i32, 1, 2] {
            event[20..24].copy_from_slice(&value.to_ne_bytes());
            assert_eq!(is_power_press(&event), value == 1);
        }
        event[20..24].copy_from_slice(&1i32.to_ne_bytes());
        event[18..20].copy_from_slice(&30u16.to_ne_bytes());
        assert!(!is_power_press(&event));
        event[18..20].copy_from_slice(&116u16.to_ne_bytes());
        event[16..18].copy_from_slice(&0u16.to_ne_bytes());
        event[20..24].copy_from_slice(&1i32.to_ne_bytes());
        assert!(!is_power_press(&event));
    }
}

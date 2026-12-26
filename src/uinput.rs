//! The virtual keyboard every physical keyboard is proxied through.
//!
//! Written against the raw uinput ioctls because the evdev crate's builder
//! cannot declare LEDs: without them the compositor never tells us the Caps or
//! Num Lock state, and the physical keyboards' LEDs would stop following it.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;

use evdev::{BusType, EventType, MiscCode};
use tokio::io::unix::AsyncFd;

use crate::access::with_input_group;

pub const NAME: &str = "black_cat virtual keyboard";

const UI_DEV_CREATE: libc::c_ulong = 0x5501;
const UI_DEV_SETUP: libc::c_ulong = 0x405c_5503;
const UI_SET_EVBIT: libc::c_ulong = 0x4004_5564;
const UI_SET_KEYBIT: libc::c_ulong = 0x4004_5565;
const UI_SET_MSCBIT: libc::c_ulong = 0x4004_5568;
const UI_SET_LEDBIT: libc::c_ulong = 0x4004_5569;

const EVENT_SIZE: usize = std::mem::size_of::<libc::input_event>();

pub struct VirtualKeyboard {
    fd: AsyncFd<File>,
}

fn ioctl(file: &File, request: libc::c_ulong, arg: libc::c_ulong) -> io::Result<()> {
    // SAFETY: every request used here takes an integer or a pointer to a live struct.
    match unsafe { libc::ioctl(file.as_raw_fd(), request, arg) } {
        -1 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

impl VirtualKeyboard {
    pub fn create() -> io::Result<Self> {
        let file = with_input_group(|| {
            OpenOptions::new().read(true).write(true).custom_flags(libc::O_NONBLOCK).open("/dev/uinput")
        })?;
        ioctl(&file, UI_SET_EVBIT, EventType::KEY.0.into())?;
        // Keyboard keys only: declaring BTN_* codes would make libinput treat
        // the device as a mouse or touchscreen.
        for code in (1..=0xff).chain(0x160..=0x2bf) {
            ioctl(&file, UI_SET_KEYBIT, code)?;
        }
        ioctl(&file, UI_SET_EVBIT, EventType::MISC.0.into())?;
        ioctl(&file, UI_SET_MSCBIT, MiscCode::MSC_SCAN.0.into())?;
        ioctl(&file, UI_SET_EVBIT, EventType::LED.0.into())?;
        for led in 0..=4 {
            ioctl(&file, UI_SET_LEDBIT, led)?;
        }

        let mut setup = libc::uinput_setup {
            id: libc::input_id { bustype: BusType::BUS_VIRTUAL.0, vendor: 0x1209, product: 0xb1ca, version: 1 },
            name: [0; libc::UINPUT_MAX_NAME_SIZE],
            ff_effects_max: 0,
        };
        for (to, from) in setup.name.iter_mut().zip(NAME.bytes()) {
            *to = from as libc::c_char;
        }
        ioctl(&file, UI_DEV_SETUP, &setup as *const _ as libc::c_ulong)?;
        ioctl(&file, UI_DEV_CREATE, 0)?;
        // SAFETY: the File owns its descriptor and lives inside the AsyncFd.
        let fd = unsafe { AsyncFd::register(file) }.map_err(|e| io::Error::other(format!("{e:?}")))?;
        Ok(Self { fd })
    }

    /// Writes one report: the given (type, code, value) events and a SYN_REPORT.
    pub fn emit(&self, events: &[(u16, u16, i32)]) -> io::Result<()> {
        let zero = libc::timeval { tv_sec: 0, tv_usec: 0 };
        let mut buf = Vec::with_capacity((events.len() + 1) * EVENT_SIZE);
        for &(kind, code, value) in events.iter().chain([&(EventType::SYNCHRONIZATION.0, 0, 0)]) {
            let ev = libc::input_event { time: zero, type_: kind, code, value };
            // SAFETY: input_event is plain old data.
            buf.extend_from_slice(unsafe {
                std::slice::from_raw_parts(&ev as *const libc::input_event as *const u8, EVENT_SIZE)
            });
        }
        self.fd.get_ref().write_all(&buf)
    }

    /// Waits for LED changes the compositor writes to the virtual keyboard.
    pub async fn read_leds(&self) -> io::Result<Vec<(u16, i32)>> {
        loop {
            let mut guard = self.fd.readable().await?;
            let mut buf = [0u8; EVENT_SIZE * 16];
            match guard.try_io(|fd| fd.get_ref().read(&mut buf)) {
                Ok(Ok(n)) => {
                    return Ok(buf[..n]
                        .as_chunks::<EVENT_SIZE>()
                        .0
                        .iter()
                        .map(|chunk| {
                            // SAFETY: the kernel writes whole input_event structs.
                            unsafe { std::ptr::read_unaligned(chunk.as_ptr() as *const libc::input_event) }
                        })
                        .filter(|ev| ev.type_ == EventType::LED.0)
                        .map(|ev| (ev.code, ev.value))
                        .collect());
                }
                Ok(Err(e)) => return Err(e),
                Err(_would_block) => continue,
            }
        }
    }
}

//! Access to input devices through the group the installed program is setgid to.
//!
//! The packages install black_cat setgid `input`, so it can open the keyboards while its user, and
//! every other program of that user, cannot. The group is put aside at start and used for one open
//! at a time, so files, D-Bus and child processes only ever see the user's own rights. Without the
//! setgid bit both groups are equal and nothing here has an effect.

use std::sync::OnceLock;
use std::time::Duration;

use zbus::zvariant::OwnedObjectPath;

/// The user's own group and the one the program is setgid to.
static GROUPS: OnceLock<(libc::gid_t, libc::gid_t)> = OnceLock::new();

/// Puts the setgid group aside. Call before anything else.
pub fn init() -> std::io::Result<()> {
    // SAFETY: neither call takes a pointer or can fail.
    let (user, input) = unsafe { (libc::getgid(), libc::getegid()) };
    // SAFETY: takes no pointer.
    if unsafe { libc::setresgid(user, user, input) } == -1 {
        return Err(std::io::Error::last_os_error());
    }
    let _ = GROUPS.set((user, input));
    Ok(())
}

/// Runs `open` with the setgid group, on this thread only.
pub fn with_input_group<T>(open: impl FnOnce() -> T) -> T {
    let Some(&(user, input)) = GROUPS.get() else { return open() };
    // SAFETY: takes no pointer; both groups belong to this process, so neither call can be refused.
    unsafe { libc::setfsgid(input) };
    let result = open();
    // SAFETY: as above.
    unsafe { libc::setfsgid(user) };
    result
}

/// Whether the program is setgid. Any account can then start it, so its user must be at the desk:
/// someone logged in over SSH could otherwise take the keyboards of whoever sits there.
pub fn is_setgid() -> bool {
    GROUPS.get().is_some_and(|(user, input)| user != input)
}

const LOGIN: &str = "org.freedesktop.login1";

/// The computer's own screen and keyboards, which users can switch between.
pub struct Seat(zbus::Proxy<'static>);

impl Seat {
    pub async fn connect() -> zbus::Result<Self> {
        // A fixed address: the one in the environment is the caller's to set. The engine waits for
        // the answers while it holds the keyboards, so a silent login service must not stop it for long.
        let bus = zbus::connection::Builder::address("unix:path=/run/dbus/system_bus_socket")?
            .method_timeout(Duration::from_secs(2))
            .build()
            .await?;
        let path = "/org/freedesktop/login1/seat/seat0";
        Ok(Self(zbus::Proxy::new(&bus, LOGIN, path, "org.freedesktop.login1.Seat").await?))
    }

    /// Whether the session in front belongs to the user running this program.
    pub async fn is_ours(&self) -> zbus::Result<bool> {
        let (id, session): (String, OwnedObjectPath) = self.0.get_property("ActiveSession").await?;
        if id.is_empty() {
            return Ok(false);
        }
        let session = zbus::Proxy::new(self.0.connection(), LOGIN, session, "org.freedesktop.login1.Session").await?;
        let (user, _): (u32, OwnedObjectPath) = session.get_property("User").await?;
        // SAFETY: getuid takes no pointer and cannot fail.
        Ok(user == unsafe { libc::getuid() })
    }

    /// Yields once at the start and then each time another session comes to the front.
    pub async fn switches(&self) -> zbus::proxy::PropertyStream<'static, (String, OwnedObjectPath)> {
        self.0.receive_property_changed("ActiveSession").await
    }
}

//! Wake-from-suspend timer.
//!
//! The daemon arms one absolute `timerfd` for the next due alarm. With `CAP_WAKE_ALARM`
//! it uses `CLOCK_REALTIME_ALARM`, so the kernel programs the RTC and the PC resumes from
//! suspend when the alarm is due. systemd 254+ gives local users' `systemd --user`
//! managers that capability (pam_systemd's default ambient set), and
//! `ultima-alarmd.service` asks for it with `AmbientCapabilities=CAP_WAKE_ALARM`: no root
//! and no helper. Without the capability it falls back to `CLOCK_REALTIME`, which still
//! rings on time while the PC is awake, and right after it resumes.

use chrono::{DateTime, Utc};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use tokio::io::unix::AsyncFd;
use tokio::io::Interest;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WakeEvent {
    /// The armed time was reached.
    Expired,
    /// The wall clock was set (`TFD_TIMER_CANCEL_ON_SET`); recompute and re-arm.
    ClockChanged,
}

/// One absolute timerfd.
struct Timer {
    fd: AsyncFd<OwnedFd>,
}

impl Timer {
    fn create(clock: libc::clockid_t) -> io::Result<Self> {
        let flags = libc::TFD_NONBLOCK | libc::TFD_CLOEXEC;
        // SAFETY: plain syscall; the result is checked before use.
        let raw = unsafe { libc::timerfd_create(clock, flags) };
        if raw < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `raw` is a fresh descriptor owned by nobody else.
        let owned = unsafe { OwnedFd::from_raw_fd(raw) };
        Ok(Self {
            fd: AsyncFd::with_interest(owned, Interest::READABLE)?,
        })
    }

    fn arm(&self, at: Option<DateTime<Utc>>) -> io::Result<()> {
        // SAFETY: itimerspec is plain old data; all-zero means "disarmed".
        let mut spec: libc::itimerspec = unsafe { std::mem::zeroed() };
        if let Some(at) = at {
            // A zero it_value would disarm, so never go below one second after the epoch.
            spec.it_value.tv_sec = at.timestamp().max(1) as libc::time_t;
            // Leap seconds report up to 1_999_999_999 ns; the kernel rejects >= 1e9.
            spec.it_value.tv_nsec = at.timestamp_subsec_nanos().min(999_999_999) as libc::c_long;
        }
        let flags = libc::TFD_TIMER_ABSTIME | libc::TFD_TIMER_CANCEL_ON_SET;
        // SAFETY: valid descriptor and pointer to an initialised itimerspec.
        let result = unsafe {
            libc::timerfd_settime(self.fd.as_raw_fd(), flags, &spec, std::ptr::null_mut())
        };
        if result < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    async fn wait(&self) -> io::Result<WakeEvent> {
        loop {
            let mut guard = self.fd.readable().await?;
            let outcome = guard.try_io(|inner| {
                let mut expirations = [0u8; 8];
                // SAFETY: reads at most 8 bytes into a local 8-byte buffer.
                let read = unsafe {
                    libc::read(
                        inner.as_raw_fd(),
                        expirations.as_mut_ptr().cast(),
                        expirations.len(),
                    )
                };
                if read < 0 {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(())
                }
            });
            match outcome {
                Ok(Ok(())) => return Ok(WakeEvent::Expired),
                Ok(Err(error)) if error.raw_os_error() == Some(libc::ECANCELED) => {
                    return Ok(WakeEvent::ClockChanged)
                }
                Ok(Err(error)) => return Err(error),
                Err(_would_block) => continue,
            }
        }
    }
}

/// A `CLOCK_REALTIME_ALARM` timer for items that wake the PC (when permitted) and a
/// `CLOCK_REALTIME` timer for the rest.
pub struct WakeTimer {
    alarm: Option<Timer>,
    plain: Timer,
}

impl WakeTimer {
    pub fn new() -> io::Result<Self> {
        let alarm = match Timer::create(libc::CLOCK_REALTIME_ALARM) {
            Ok(timer) => Some(timer),
            Err(error) => {
                tracing::warn!(
                    %error,
                    "CLOCK_REALTIME_ALARM unavailable (no CAP_WAKE_ALARM): alarms cannot wake the PC from suspend"
                );
                None
            }
        };
        Ok(Self {
            alarm,
            plain: Timer::create(libc::CLOCK_REALTIME)?,
        })
    }

    /// Whether items armed as waking resume the PC from suspend.
    #[must_use]
    pub const fn wakes_system(&self) -> bool {
        self.alarm.is_some()
    }

    /// Arms `waking` (resumes the PC) and `quiet` (does not). A past time fires at once;
    /// `None` disarms.
    pub fn arm(&self, waking: Option<DateTime<Utc>>, quiet: Option<DateTime<Utc>>) -> io::Result<()> {
        match &self.alarm {
            Some(alarm) => {
                alarm.arm(waking)?;
                self.plain.arm(quiet)
            }
            None => self.plain.arm(match (waking, quiet) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            }),
        }
    }

    /// Waits until an armed time passes or the wall clock is changed.
    pub async fn wait(&self) -> io::Result<WakeEvent> {
        match &self.alarm {
            Some(alarm) => tokio::select! {
                event = alarm.wait() => event,
                event = self.plain.wait() => event,
            },
            None => self.plain.wait().await,
        }
    }
}

//! Scheduling requests a thread makes for itself on Android and Linux.
//!
//! Each is asked for by its own option and is off without it. None was
//! measured: they were written for a phone and only an emulator was there,
//! which shows that the calls are accepted and nothing about their effect.
//!
//! - A nice value (`setpriority`). An Android program may lower its own
//!   threads' values as far as −20.
//! - The cores a thread may run on (`sched_setaffinity`), chosen by each
//!   core's highest frequency: `prime` is the fastest kind, `big` every kind
//!   but the slowest. The system still keeps a program that is not in front
//!   to the cores it allows such programs.
//! - A performance hint session (Android 13's `APerformanceHint`): the board
//!   thread says how long a field's work may take and how long each took,
//!   and the system chooses the cores and their frequency from that. It is
//!   the nearest thing to the deadline class the desktop player asks macOS
//!   for.
use std::{
    str::FromStr,
    sync::{Arc, Mutex},
    time::Duration,
};

/// The cores a thread may run on.
#[derive(Clone, Debug, PartialEq)]
pub enum Cores {
    /// Those with the highest frequency.
    Prime,
    /// All but those with the lowest.
    Big,
    List(Vec<usize>),
}

impl FromStr for Cores {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        match text {
            "prime" => Ok(Self::Prime),
            "big" => Ok(Self::Big),
            list => list
                .split(',')
                .map(|cpu| cpu.parse().ok().filter(|cpu| *cpu < 1024))
                .collect::<Option<Vec<usize>>>()
                .filter(|cores| !cores.is_empty())
                .map(Self::List)
                .ok_or_else(|| format!("Cores are prime, big or numbers with commas, not {list}")),
        }
    }
}

impl std::fmt::Display for Cores {
    fn fmt(&self, text: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Prime => text.write_str("prime"),
            Self::Big => text.write_str("big"),
            Self::List(cores) => {
                let cores: Vec<String> = cores.iter().map(usize::to_string).collect();
                text.write_str(&cores.join(","))
            }
        }
    }
}

/// What the options asked for. Nothing is changed without them.
#[derive(Clone, Debug, Default)]
pub struct Scheduling {
    /// The board thread's nice value.
    pub nice: Option<i32>,
    /// The sound owner's and the video thread's.
    pub nice_helpers: Option<i32>,
    /// The cores of the board thread.
    pub pin: Option<Cores>,
    /// The cores of the sound owner and the video thread.
    pub pin_helpers: Option<Cores>,
    /// The target of the board thread's performance hint session.
    pub hint: Option<Duration>,
}

pub use system::Hint;

/// What became of each request, for the report and the log.
pub type Notes = Arc<Mutex<Vec<String>>>;

fn note(notes: &Notes, text: String) {
    eprintln!("saturn: {text}");
    notes.lock().unwrap().push(text);
}

fn apply(thread: &str, nice: Option<i32>, cores: Option<&Cores>, notes: &Notes) {
    if let Some(nice) = nice {
        let outcome = system::nice(nice).map_or_else(|error| error, |()| "set".to_string());
        note(notes, format!("{thread}: nice {nice}: {outcome}"));
    }
    if let Some(cores) = cores {
        let outcome = system::pin(cores).unwrap_or_else(|error| error);
        note(notes, format!("{thread}: cores {cores}: {outcome}"));
    }
}

impl Scheduling {
    /// Apply the requests for the board thread, which is the calling one.
    /// Returns its performance hint session, if one was asked for and the
    /// system gave it; only paced playback has a target to give.
    pub fn board(&self, paced: bool, notes: &Notes) -> Option<Hint> {
        apply("board", self.nice, self.pin.as_ref(), notes);
        let target = self.hint.filter(|_| paced)?;
        let milliseconds = target.as_secs_f64() * 1e3;
        match Hint::open(target) {
            Ok(hint) => {
                let text = format!("board: hint {milliseconds} ms: session open");
                note(notes, text);
                Some(hint)
            }
            Err(error) => {
                note(notes, format!("board: hint {milliseconds} ms: {error}"));
                None
            }
        }
    }

    /// Apply the requests for the sound owner or the video thread, which is
    /// the calling one.
    pub fn helper(&self, thread: &str, notes: &Notes) {
        apply(thread, self.nice_helpers, self.pin_helpers.as_ref(), notes);
    }
}

#[cfg(any(target_os = "android", target_os = "linux"))]
mod system {
    use super::Cores;
    use std::{fs, io, time::Duration};

    unsafe extern "C" {
        fn setpriority(which: i32, who: u32, priority: i32) -> i32;
        fn sched_setaffinity(thread: i32, bytes: usize, mask: *const u64) -> i32;
        fn sched_getaffinity(thread: i32, bytes: usize, mask: *mut u64) -> i32;
    }

    /// A `cpu_set_t`: 1,024 cores.
    type Mask = [u64; 16];

    pub fn nice(value: i32) -> Result<(), String> {
        const PRIO_PROCESS: i32 = 0;
        // SAFETY: no pointers. On Linux the calling "process" of this call
        // is the calling thread.
        if unsafe { setpriority(PRIO_PROCESS, 0, value) } != 0 {
            return Err(io::Error::last_os_error().to_string());
        }
        Ok(())
    }

    /// One figure a core, the same kind for all: the highest frequency, or
    /// the capacity where the frequencies are not told.
    fn speeds() -> Option<Vec<u64>> {
        let read = |name: &str| -> Option<Vec<u64>> {
            let mut speeds = Vec::new();
            loop {
                let core = format!("/sys/devices/system/cpu/cpu{}", speeds.len());
                if fs::metadata(&core).is_err() {
                    break;
                }
                let text = fs::read_to_string(format!("{core}/{name}")).ok()?;
                speeds.push(text.trim().parse().ok()?);
            }
            (!speeds.is_empty()).then_some(speeds)
        };
        read("cpufreq/cpuinfo_max_freq").or_else(|| read("cpu_capacity"))
    }

    fn list(mask: &Mask) -> String {
        let cores: Vec<String> = (0..1024)
            .filter(|cpu| mask[cpu / 64] >> (cpu % 64) & 1 != 0)
            .map(|cpu| cpu.to_string())
            .collect();
        cores.join(",")
    }

    /// The cores the thread may run on afterwards, as the system tells them.
    pub fn pin(cores: &Cores) -> Result<String, String> {
        let chosen: Vec<usize> = match cores {
            Cores::List(cores) => cores.clone(),
            kind => {
                let speeds = speeds().ok_or("the system does not tell its cores' speeds")?;
                let (slowest, fastest) = (
                    speeds.iter().copied().min().unwrap_or(0),
                    speeds.iter().copied().max().unwrap_or(0),
                );
                if slowest == fastest {
                    return Err("no core is faster than another".into());
                }
                let fast = |speed: u64| match kind {
                    Cores::Prime => speed == fastest,
                    _ => speed > slowest,
                };
                (0..speeds.len().min(1024))
                    .filter(|cpu| fast(speeds[*cpu]))
                    .collect()
            }
        };
        let mut mask: Mask = [0; 16];
        for cpu in chosen {
            mask[cpu / 64] |= 1 << (cpu % 64);
        }
        // SAFETY: `mask` is the bytes of a `cpu_set_t`; thread 0 is the
        // calling thread.
        unsafe {
            if sched_setaffinity(0, size_of::<Mask>(), mask.as_ptr()) != 0 {
                return Err(io::Error::last_os_error().to_string());
            }
            let mut now: Mask = [0; 16];
            if sched_getaffinity(0, size_of::<Mask>(), now.as_mut_ptr()) != 0 {
                return Err(io::Error::last_os_error().to_string());
            }
            Ok(format!("runs on {}", list(&now)))
        }
    }

    /// A performance hint session for the calling thread.
    #[cfg(target_os = "android")]
    pub struct Hint {
        session: *mut core::ffi::c_void,
        report: unsafe extern "C" fn(*mut core::ffi::c_void, i64) -> i32,
        close: unsafe extern "C" fn(*mut core::ffi::c_void),
        /// The first error a report returned.
        failed: Option<i32>,
    }

    #[cfg(target_os = "android")]
    impl Hint {
        pub fn open(target: Duration) -> Result<Self, String> {
            use core::ffi::{CStr, c_char, c_void};
            unsafe extern "C" {
                fn dlopen(name: *const c_char, flags: i32) -> *mut c_void;
                fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
                fn gettid() -> i32;
            }
            const RTLD_NOW: i32 = 2;
            // The functions came with Android 13 (API 33); the library is
            // built for older systems too, so they are looked up by name.
            // SAFETY: the names are those of `android/performance_hint.h`,
            // and each pointer is given the signature declared there. The
            // library is already in the process and stays.
            unsafe {
                let library = dlopen(c"libandroid.so".as_ptr(), RTLD_NOW);
                let find = |name: &CStr| {
                    let symbol = dlsym(library, name.as_ptr());
                    (!symbol.is_null()).then_some(symbol)
                };
                let missing = "this Android has no performance hints (they came with 13)";
                let (Some(manager), Some(create), Some(report), Some(close)) = (
                    find(c"APerformanceHint_getManager"),
                    find(c"APerformanceHint_createSession"),
                    find(c"APerformanceHint_reportActualWorkDuration"),
                    find(c"APerformanceHint_closeSession"),
                ) else {
                    return Err(missing.into());
                };
                let manager: unsafe extern "C" fn() -> *mut c_void = core::mem::transmute(manager);
                let create: unsafe extern "C" fn(
                    *mut c_void,
                    *const i32,
                    usize,
                    i64,
                ) -> *mut c_void = core::mem::transmute(create);
                let manager = manager();
                if manager.is_null() {
                    return Err("the system has no performance hint manager".into());
                }
                let thread = gettid();
                let session = create(manager, &thread, 1, target.as_nanos() as i64);
                if session.is_null() {
                    return Err("the device does not support hint sessions".into());
                }
                Ok(Self {
                    session,
                    report: core::mem::transmute::<
                        *mut c_void,
                        unsafe extern "C" fn(*mut c_void, i64) -> i32,
                    >(report),
                    close: core::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut c_void)>(
                        close,
                    ),
                    failed: None,
                })
            }
        }

        /// Tell how long the work the target is for took this time.
        pub fn report(&mut self, actual: Duration) {
            // SAFETY: the session is open until this is dropped.
            let result = unsafe { (self.report)(self.session, actual.as_nanos().max(1) as i64) };
            if result != 0 {
                self.failed.get_or_insert(result);
            }
        }

        /// The first error a report returned, as an `errno`.
        pub fn failed(&self) -> Option<i32> {
            self.failed
        }
    }

    #[cfg(target_os = "android")]
    impl Drop for Hint {
        fn drop(&mut self) {
            // SAFETY: closed once.
            unsafe { (self.close)(self.session) }
        }
    }

    #[cfg(not(target_os = "android"))]
    pub use super::NoHint as Hint;
}

#[cfg(not(any(target_os = "android", target_os = "linux")))]
mod system {
    use super::Cores;

    const ABSENT: &str = "not on this system";

    pub fn nice(_: i32) -> Result<(), String> {
        Err(ABSENT.into())
    }

    pub fn pin(_: &Cores) -> Result<String, String> {
        Err(ABSENT.into())
    }

    pub use super::NoHint as Hint;
}

/// Where there are no performance hints.
#[cfg(not(target_os = "android"))]
pub struct NoHint;

#[cfg(not(target_os = "android"))]
impl NoHint {
    pub fn open(_: Duration) -> Result<Self, String> {
        Err("not on this system".into())
    }

    pub fn report(&mut self, _: Duration) {}

    pub fn failed(&self) -> Option<i32> {
        None
    }
}

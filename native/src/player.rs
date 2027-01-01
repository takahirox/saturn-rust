//! The player's threads, laid out as the browser player's Workers are:
//!
//! - the board thread owns the `Machine` and paces its fields;
//! - the Sound owner follows the board's records, runs ahead between them
//!   and answers the reads that need canonical Sound;
//! - the video thread replays the board's video commands into a capturing
//!   renderer, composes each field on the graphics adapter and shows it.
use crate::{
    audio,
    scheduling::{Notes, Scheduling},
};
use saturn_rust::{
    FieldProgress, Machine,
    bus::video_queue::Renderer,
    gpu::{self, wgpu},
    media::Media,
    sound::remote::RemoteOwner,
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed},
        mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

/// Emulated clocks in a second, as the browser player paces them.
const REFERENCE_HZ: f64 = 26_874_100.0;
const MAX_PACING_LAG_FIELDS: f64 = 16.0;
const RESET_PACING_GAP_FIELDS: f64 = 16.0;
/// Slices the idle owner computes before it looks for a record again.
const AHEAD_CHUNK: u32 = 16;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Owner {
    /// On its own thread.
    Thread,
    /// On the board thread, between the board's yields.
    Inline,
    /// No owner: Sound stays inside the board.
    Local,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Video {
    /// Composed on the adapter and shown in the window.
    Window,
    /// Composed on the adapter, not shown.
    Offscreen,
    /// The video commands are dropped.
    None,
}

#[derive(Clone)]
pub struct Options {
    pub owner: Owner,
    pub video: Video,
    pub paced: bool,
    /// Stop after this many fields.
    pub fields: Option<u64>,
    /// The first field of the measured window.
    pub measure_from: u64,
    /// Field and button mask, in order: replaces the keyboard.
    pub route: Vec<(u64, u16)>,
    /// Digest the video commands and the sound of every field.
    pub digest: bool,
    /// How long before a deadline the board stops sleeping and spins.
    pub spin: Duration,
    /// How long the board spins for the owner's answer before it sleeps.
    pub hold_spin: Duration,
    pub immediate: bool,
    /// Ask the scheduler for deadline timing on the board thread.
    pub deadlines: bool,
    /// Where the console's backup memory and clock are kept, and when the
    /// file that was restored had been written.
    pub save: Option<(std::path::PathBuf, u64)>,
    /// Keep every field's times for the report.
    pub report: bool,
    /// Scheduling requests for Android and Linux; none unless asked for.
    pub scheduling: Scheduling,
}

const SAVE_MAGIC: &[u8; 8] = b"SATSAVE2";
const FNV_START: u64 = 0xCBF2_9CE4_8422_2325;

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as u64)
}

/// Install a save file's backup memory and clock in a machine that has not
/// been reset yet, as the browser player does with its stored console.
/// Returns the time the file was written, which a later one is not before.
pub fn restore(machine: &mut Machine, path: &std::path::Path) -> Result<u64, String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            // A new console takes a cartridge that is there all the same:
            // left unread, its file would be written over with nothing.
            restore_cartridge(machine, path)?;
            return Ok(0);
        }
        Err(error) => return Err(error.to_string()),
    };
    let battery = saturn_rust::smpc::BATTERY_SNAPSHOT_SIZE;
    let refuse = || format!("{} is not a save file of this player", path.display());
    if bytes.len() < 24 + battery || &bytes[..8] != SAVE_MAGIC {
        return Err(refuse());
    }
    let (bytes, sum) = bytes.split_at(bytes.len() - 8);
    let mut hash = FNV_START;
    fnv(&mut hash, bytes);
    if sum != hash.to_le_bytes() {
        return Err(refuse());
    }
    let anchor = u64::from_le_bytes(bytes[8..16].try_into().unwrap());
    machine
        .import_backup_ram(&bytes[16 + battery..])
        .map_err(|error| format!("{error:?}"))?;
    machine.restore_smpc_battery(&bytes[16..16 + battery], now_ms().saturating_sub(anchor))?;
    restore_cartridge(machine, path)?;
    Ok(anchor)
}

const CARTRIDGE_MAGIC: &[u8; 8] = b"SATCART1";

/// The file of a memory cartridge beside the save file `path`: the
/// cartridge is a thing of its own, taken out and put in again without
/// the console's memory changing.
pub fn cartridge_file(path: &std::path::Path) -> std::path::PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".cartridge");
    name.into()
}

/// Install the memory cartridge's file in a machine that has that
/// cartridge in its slot. With another cartridge or none the file stays as
/// it is.
fn restore_cartridge(machine: &mut Machine, path: &std::path::Path) -> Result<(), String> {
    if machine.cartridge() != saturn_rust::cartridge::Cartridge::Backup {
        return Ok(());
    }
    let path = cartridge_file(path);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.to_string()),
    };
    let refuse = || format!("{} is not a cartridge file of this player", path.display());
    if bytes.len() < 16 || &bytes[..8] != CARTRIDGE_MAGIC {
        return Err(refuse());
    }
    let (bytes, sum) = bytes.split_at(bytes.len() - 8);
    let mut hash = FNV_START;
    fnv(&mut hash, bytes);
    if sum != hash.to_le_bytes() {
        return Err(refuse());
    }
    machine
        .import_cartridge_backup_ram(&bytes[8..])
        .map_err(|_| refuse())
}

/// The whole file is written beside the old one and then takes its name.
fn replace(path: &std::path::Path, mut bytes: Vec<u8>) -> Result<(), String> {
    use std::io::Write as _;
    let mut hash = FNV_START;
    fnv(&mut hash, &bytes);
    bytes.extend_from_slice(&hash.to_le_bytes());
    let mut partial = path.as_os_str().to_owned();
    partial.push(".partial");
    std::fs::File::create(&partial)
        .and_then(|mut file| file.write_all(&bytes).and_then(|()| file.sync_all()))
        .and_then(|()| std::fs::rename(&partial, path))
        .map_err(|error| format!("{}: {error}", path.display()))
}

/// Write the save files of a machine now.
#[cfg(test)]
pub(crate) fn save(machine: &Machine, path: &std::path::Path) -> Result<(), String> {
    store(machine, path, &mut 0)
}

/// What a game can change of what the save files keep.
fn revisions(machine: &Machine) -> (u32, u32, u32) {
    (
        machine.backup_revision(),
        machine.smpc_battery_revision(),
        machine.cartridge_backup_revision(),
    )
}

/// Write the save file, and the file of a memory cartridge in the slot.
/// The host clock stepping back does not take the console's back.
fn store(machine: &Machine, path: &std::path::Path, anchor: &mut u64) -> Result<(), String> {
    *anchor = now_ms().max(*anchor);
    let mut bytes = SAVE_MAGIC.to_vec();
    bytes.extend_from_slice(&anchor.to_le_bytes());
    bytes.extend_from_slice(&machine.export_smpc_battery());
    bytes.extend_from_slice(machine.backup_ram());
    replace(path, bytes)?;
    if machine.cartridge() == saturn_rust::cartridge::Cartridge::Backup
        && let Some(memory) = machine.cartridge_backup_ram()
    {
        let mut bytes = CARTRIDGE_MAGIC.to_vec();
        bytes.extend_from_slice(memory);
        replace(&cartridge_file(path), bytes)?;
    }
    Ok(())
}

/// A change to the running machine that someone asks for from outside it.
pub enum Live {
    /// The CD cover, opened or closed.
    Cover(bool),
    /// With the cover open: the disc put in, or the drive emptied. The
    /// board says whether the drive took the change; with the cover closed
    /// it does not.
    Disc(Option<Media>, Box<dyn FnOnce(bool) + Send>),
}

/// What the window's thread tells the others.
#[derive(Default)]
pub struct Controls {
    /// Applied by the board before its next field, also while paused.
    pub live: Mutex<Vec<Live>>,
    pub buttons: AtomicU32,
    pub paused: AtomicBool,
    pub fast: AtomicBool,
    pub quit: AtomicBool,
    /// The program is not in front (Android): no fields until it is again.
    pub hidden: AtomicBool,
}

/// Time a thread spent working, kept current by that thread.
#[derive(Default)]
pub struct Meter {
    busy: AtomicU64,
    cpu: AtomicU64,
}

impl Meter {
    fn add(&self, busy: Duration) {
        self.busy.fetch_add(busy.as_nanos() as u64, Relaxed);
        self.cpu.store(thread_cpu(), Relaxed);
    }
    fn read(&self) -> (u64, u64) {
        (self.busy.load(Relaxed), self.cpu.load(Relaxed))
    }
}

/// CPU time of the calling thread, in nanoseconds.
pub fn thread_cpu() -> u64 {
    #[cfg(all(
        any(target_os = "macos", target_os = "android", target_os = "linux"),
        target_pointer_width = "64"
    ))]
    {
        unsafe extern "C" {
            fn clock_gettime(id: i32, time: *mut [i64; 2]) -> i32;
        }
        // `time.h` of each system.
        const CLOCK_THREAD_CPUTIME_ID: i32 = if cfg!(target_os = "macos") { 16 } else { 3 };
        let mut time = [0i64; 2];
        // SAFETY: `time` is a `timespec` on the 64-bit targets of these
        // systems: two 64-bit integers, seconds and nanoseconds.
        if unsafe { clock_gettime(CLOCK_THREAD_CPUTIME_ID, &mut time) } == 0 {
            return time[0] as u64 * 1_000_000_000 + time[1] as u64;
        }
    }
    0
}

/// Ask the scheduler to treat this thread as the user's foreground work.
fn foreground() {
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn pthread_set_qos_class_self_np(class: u32, priority: i32) -> i32;
        }
        const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;
        // SAFETY: changes only the calling thread's scheduling class.
        unsafe { pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0) };
    }
}

/// Ask for timers and wake-ups that are not coalesced with others': the
/// scheduler's class for work with deadlines. `computation` of every
/// `period` is what the thread says it needs.
/// `None` returns the thread to ordinary time sharing: a thread that
/// computes without pause, as unpaced playback does, has no deadlines.
fn deadlines(timing: Option<(Duration, Duration)>) {
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            static mach_task_self_: u32;
            fn mach_thread_self() -> u32;
            fn mach_port_deallocate(task: u32, name: u32) -> i32;
            fn mach_timebase_info(info: *mut [u32; 2]) -> i32;
            fn thread_policy_set(thread: u32, flavor: u32, policy: *const u32, count: u32) -> i32;
        }
        const THREAD_STANDARD_POLICY: u32 = 1;
        const THREAD_TIME_CONSTRAINT_POLICY: u32 = 2;
        let mut base = [0u32; 2];
        // SAFETY: `base` is a `mach_timebase_info_data_t`; the policy is the
        // four words of a `thread_time_constraint_policy_data_t`, or none
        // for the standard policy. `mach_thread_self` adds a reference to
        // the thread's port, which is given back.
        unsafe {
            if mach_timebase_info(&mut base) != 0 || base[0] == 0 {
                return;
            }
            let ticks = |time: Duration| {
                (time.as_nanos() as u64 * u64::from(base[1]) / u64::from(base[0])) as u32
            };
            let thread = mach_thread_self();
            match timing {
                Some((period, computation)) => {
                    let policy = [ticks(period), ticks(computation), ticks(period), 1];
                    thread_policy_set(thread, THREAD_TIME_CONSTRAINT_POLICY, policy.as_ptr(), 4);
                }
                None => {
                    thread_policy_set(thread, THREAD_STANDARD_POLICY, [0u32; 1].as_ptr(), 0);
                }
            }
            mach_port_deallocate(mach_task_self_, thread);
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = timing;
}

/// A field's period, and the half of it the scheduler grants at the least
/// (`mach/thread_policy.h`: a smaller computation is raised to that).
const DEADLINES: Option<(Duration, Duration)> =
    Some((Duration::from_micros(16_700), Duration::from_micros(8_350)));

enum ToOwner {
    Records(Vec<u8>),
    Finish(u64),
}

enum FromOwner {
    Pcm(u64, Vec<i16>),
    State(Vec<i16>, Vec<u8>),
    Failed(String),
}

fn owner_thread(records: Receiver<ToOwner>, answers: Sender<FromOwner>, meter: Arc<Meter>) {
    foreground();
    let mut owner = RemoteOwner::default();
    let mut ahead = false;
    loop {
        let message = if ahead {
            match records.try_recv() {
                Ok(message) => Some(message),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return,
            }
        } else {
            match records.recv() {
                Ok(message) => Some(message),
                Err(_) => return,
            }
        };
        let start = Instant::now();
        let result = match message {
            None => {
                ahead = owner.run_ahead(AHEAD_CHUNK);
                Ok(())
            }
            Some(ToOwner::Records(bytes)) => owner.receive(&bytes).map(|()| {
                ahead = true;
                let pcm = owner.take_pcm();
                if !pcm.is_empty() {
                    let _ = answers.send(FromOwner::Pcm(owner.interval(), pcm));
                }
            }),
            Some(ToOwner::Finish(at)) => owner.finish(at).map(|packet| {
                let _ = answers.send(FromOwner::State(owner.take_pcm(), packet));
            }),
        };
        meter.add(start.elapsed());
        if let Err(error) = result {
            let _ = answers.send(FromOwner::Failed(error));
            return;
        }
    }
}

/// One field's video commands on their way to the video thread.
pub struct VideoField {
    chunks: Vec<Vec<u8>>,
    produced: Instant,
}

/// Fields the video thread may have before it: the board waits beyond.
const MAX_PENDING_FIELDS: usize = 2;

/// Bands the program composes in a field; the lines past them are composed
/// in software. Every band is a render pass, and wgpu records each pass in
/// command buffers of its own, which it keeps with their encoder and never
/// trims. A field that changes memory before most of its lines asks for
/// hundreds at once, and a Pixel 7a's driver holds 0.4 MB for each from
/// then on. Four bands stay inside the sixteen command buffers an encoder
/// allocates at once; see `docs/native-player.md`.
const FIELD_BANDS: u32 = 4;

/// The surface the pictures are shown on. The window's thread can take it
/// away and put another in its place: Android destroys the window of a
/// program that is not in front and makes a new one when it returns.
#[derive(Default)]
pub struct Target {
    surface: Mutex<Option<wgpu::Surface<'static>>>,
    /// Counts the changes, so that the video thread configures anew.
    changes: AtomicU64,
    /// The window's width (upper half) and height where the picture is to
    /// keep its shape in a window of another; 0 where the window has it.
    window: AtomicU64,
    /// Where in the window the picture is to lie: left, top, width and
    /// height in the window's pixels, sixteen bits each; 0 for its middle.
    view: AtomicU64,
}

impl Target {
    pub fn new(surface: wgpu::Surface<'static>) -> Arc<Self> {
        let target = Arc::new(Self::default());
        target.replace(Some(surface), None);
        target
    }

    /// Put `surface` in the place of the one before, which is dropped here.
    /// Returns when the video thread is not drawing on the old one.
    ///
    /// The system stretches a surface over its window. With `window`, the
    /// window's size, the picture is shown at 4:3 in the middle of it and
    /// the rest is black; the surface must then accept copies
    /// (`TextureUsages::COPY_DST`).
    pub fn replace(&self, surface: Option<wgpu::Surface<'static>>, window: Option<(u32, u32)>) {
        let mut shown = self.surface.lock().unwrap();
        *shown = surface;
        let (width, height) = window.unwrap_or((0, 0));
        self.window
            .store(u64::from(width) << 32 | u64::from(height), Relaxed);
        self.changes.fetch_add(1, Relaxed);
    }

    fn window(&self) -> Option<(u32, u32)> {
        let window = self.window.load(Relaxed);
        let size = ((window >> 32) as u32, window as u32);
        (size.0 > 0 && size.1 > 0).then_some(size)
    }

    /// Show the picture in this part of the window, given as left, top,
    /// width and height in the window's pixels, where the window's size is
    /// known (`replace`); `None` puts it back in the middle at 4:3. What
    /// else is drawn over the window says where it has left room.
    pub fn place(&self, view: Option<[u32; 4]>) {
        let packed = view.map_or(0, |view| {
            view.iter()
                .fold(0u64, |all, &part| all << 16 | u64::from(part.min(0xffff)))
        });
        // Read by the video thread for each picture: the surface is the same.
        self.view.store(packed, Relaxed);
    }

    fn view(&self) -> Option<[u32; 4]> {
        let view = self.view.load(Relaxed);
        let part = |shift: u32| (view >> shift) as u32 & 0xffff;
        let view = [part(48), part(32), part(16), part(0)];
        (view[2] > 0 && view[3] > 0).then_some(view)
    }
}

/// What the video thread shows its frames on.
pub struct Display {
    pub instance: wgpu::Instance,
    pub target: Option<Arc<Target>>,
}

/// The size of the surface for a frame, and where the frame lies in it.
/// Without a window's size the surface is the frame. With one, the surface
/// has the window's shape in the frame's own pixels and the frame is in its
/// middle, so that the system's stretch shows the frame at 4:3. With a
/// `view` as well, the surface is the window measured in the pixels the
/// frame has when it fills that part of the window, and the frame lies
/// there.
fn layout(
    frame: (u32, u32),
    window: Option<(u32, u32)>,
    view: Option<[u32; 4]>,
) -> ((u32, u32), (u32, u32)) {
    let Some((width, height)) = window else {
        return (frame, (0, 0));
    };
    if let Some([left, top, wide, high]) = view {
        // No surface is more than eight frames across or down.
        let all = |pixels: u32, whole: u32, part: u32| {
            ((u64::from(pixels) * u64::from(whole) + u64::from(part) / 2) / u64::from(part))
                .clamp(u64::from(pixels), u64::from(pixels) * 8) as u32
        };
        let (across, down) = (all(frame.0, width, wide), all(frame.1, height, high));
        // To the nearest of the surface's pixels, each of which is several
        // of the window's.
        let at = |offset: u32, whole: u32, extent: u32, pixels: u32| {
            let nearest =
                (u64::from(offset) * u64::from(extent) + u64::from(whole) / 2) / u64::from(whole);
            (nearest as u32).min(extent - pixels)
        };
        return (
            (across, down),
            (
                at(left, width, across, frame.0),
                at(top, height, down, frame.1),
            ),
        );
    }
    let (wide, high) = (u64::from(width) * 3, u64::from(height) * 4);
    // No surface is more than four frames across or down.
    let scale = |pixels: u32, more: u64, less: u64| {
        ((u64::from(pixels) * more + less / 2) / less)
            .clamp(u64::from(pixels), u64::from(pixels) * 4) as u32
    };
    if wide >= high {
        let across = scale(frame.0, wide, high);
        ((across, frame.1), ((across - frame.0) / 2, 0))
    } else {
        let down = scale(frame.1, high, wide);
        ((frame.0, down), (0, (down - frame.1) / 2))
    }
}

#[derive(Default)]
struct VideoLog {
    /// Nanoseconds from a field's production to its presentation.
    latency: Vec<u64>,
    shown: Vec<Instant>,
    show: u64,
    adapter: String,
    error: Option<String>,
    composed: u64,
    software: u64,
}

fn video_thread(
    fields: Receiver<VideoField>,
    display: Display,
    options: Options,
    meter: Arc<Meter>,
    log: Arc<Mutex<VideoLog>>,
    measuring: Arc<AtomicBool>,
    pending: Arc<AtomicUsize>,
) {
    foreground();
    let fail = |message: String| log.lock().unwrap().error = Some(message);
    let made = {
        let shown = display
            .target
            .as_ref()
            .map(|target| target.surface.lock().unwrap());
        pollster::block_on(gpu::Compositor::new(
            &display.instance,
            shown.as_ref().and_then(|shown| shown.as_ref()),
        ))
    };
    let mut compositor = match made {
        Ok(compositor) => compositor,
        Err(error) => return fail(error),
    };
    // The browser player verifies its adapter the same way before use.
    if let Err(error) = pollster::block_on(gpu::probe::verify(&mut compositor, 0..8)) {
        // With what the device said, if it said anything.
        return fail(match compositor.error() {
            Some(first) => format!("{error}: {first}"),
            None => error,
        });
    }
    log.lock().unwrap().adapter = compositor.description();
    let mut screen = gpu::Screen::new(&compositor);
    let mut renderer = Renderer::default();
    renderer.capture_fields_in_bands(FIELD_BANDS);
    // The surface these were made for, by the target's count of changes.
    let (mut seen, mut format, mut configured) = (0, None, (0, 0));
    // The frame on its way to the middle of a surface of another shape.
    let mut framed: Option<(wgpu::Texture, wgpu::TextureFormat)> = None;
    // The frame shown last, and what it was shown on: the count of the
    // target's changes, the window's size and the picture's place in it.
    let mut last = None;
    let mut placed = None;
    loop {
        // Fields that arrived together: all are composed, the last is shown.
        let batch = match fields.recv_timeout(Duration::from_millis(100)) {
            Ok(first) => {
                let mut batch = vec![first];
                batch.extend(fields.try_iter());
                batch
            }
            // No field comes from a paused machine. Its last picture is
            // shown again when the surface is a new one or the place has
            // moved: nothing else would put it there.
            Err(RecvTimeoutError::Timeout) => {
                let moved = display.target.as_ref().is_some_and(|target| {
                    placed != Some((target.changes.load(Relaxed), target.window(), target.view()))
                });
                if !moved || last.is_none() {
                    continue;
                }
                Vec::new()
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };
        let start = Instant::now();
        pending.fetch_sub(batch.len(), Relaxed);
        let mut undeveloped = None;
        for field in &batch {
            for chunk in &field.chunks {
                if let Err(error) = renderer.replay_bytes(chunk) {
                    return fail(error);
                }
            }
            while let Some(captured) = renderer.take_captured_field() {
                let composed = compositor.compose(&captured);
                undeveloped = composed.then_some(captured.fresh);
                if !measuring.load(Relaxed) {
                    continue;
                }
                let mut log = log.lock().unwrap();
                for row in &captured.rows {
                    match row & 3 {
                        1 => log.composed += 1,
                        2 => log.software += 1,
                        _ => (),
                    }
                }
            }
        }
        let slot = if batch.is_empty() {
            last.filter(|&slot| screen.holds(slot))
        } else {
            undeveloped.and_then(|fresh| screen.develop(&compositor, fresh, renderer.frames()))
        };
        last = slot.or(last);
        let mut waited = Duration::ZERO;
        let shown = display
            .target
            .as_ref()
            .map(|target| (target, target.surface.lock().unwrap()));
        if let Some((target, shown)) = &shown
            && let Some(surface) = shown.as_ref()
        {
            let changes = target.changes.load(Relaxed);
            if seen != changes {
                (seen, configured) = (changes, (0, 0));
                format = compositor.surface_format(surface);
            }
        }
        if let (Some(slot), Some((target, shown)), Some(format), Some(frame)) =
            (slot, &shown, format, screen.size())
            && let Some(surface) = shown.as_ref()
        {
            let size = (frame.0 as u32, frame.1 as u32);
            let place = (seen, target.window(), target.view());
            let (extent, origin) = layout(size, place.1, place.2);
            let direct = extent == size;
            if configured != extent {
                surface.configure(
                    compositor.device(),
                    &wgpu::SurfaceConfiguration {
                        usage: if direct {
                            wgpu::TextureUsages::RENDER_ATTACHMENT
                        } else {
                            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_DST
                        },
                        format,
                        width: extent.0,
                        height: extent.1,
                        present_mode: if options.immediate {
                            wgpu::PresentMode::AutoNoVsync
                        } else {
                            wgpu::PresentMode::Fifo
                        },
                        desired_maximum_frame_latency: 2,
                        // Android's surfaces take the window's own mode.
                        alpha_mode: if cfg!(target_os = "android") {
                            wgpu::CompositeAlphaMode::Auto
                        } else {
                            wgpu::CompositeAlphaMode::Opaque
                        },
                        view_formats: Vec::new(),
                        color_space: Default::default(),
                    },
                );
                configured = extent;
            }
            // Taking the next texture is where the display's refresh is
            // waited for, which is not work; drawing on it is.
            let taking = Instant::now();
            let texture = surface.get_current_texture();
            waited = taking.elapsed();
            if let wgpu::CurrentSurfaceTexture::Success(texture)
            | wgpu::CurrentSurfaceTexture::Suboptimal(texture) = texture
            {
                let view = texture.texture.create_view(&Default::default());
                if direct {
                    screen.show(&compositor, slot, &view, format, size, gpu::Filter::Clean);
                } else {
                    let device = compositor.device();
                    let stale = framed.as_ref().is_none_or(|(middle, made)| {
                        (middle.width(), middle.height(), *made) != (size.0, size.1, format)
                    });
                    if stale {
                        let middle = device.create_texture(&wgpu::TextureDescriptor {
                            label: Some("framed"),
                            size: wgpu::Extent3d {
                                width: size.0,
                                height: size.1,
                                depth_or_array_layers: 1,
                            },
                            mip_level_count: 1,
                            sample_count: 1,
                            dimension: wgpu::TextureDimension::D2,
                            format,
                            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                                | wgpu::TextureUsages::COPY_SRC,
                            view_formats: &[],
                            texture_binding_view_dimension: None,
                        });
                        framed = Some((middle, format));
                    }
                    let middle = &framed.as_ref().unwrap().0;
                    let inner = middle.create_view(&Default::default());
                    screen.show(&compositor, slot, &inner, format, size, gpu::Filter::Clean);
                    let mut encoder = device.create_command_encoder(&Default::default());
                    // Black around the frame.
                    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("surround"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        ..Default::default()
                    });
                    encoder.copy_texture_to_texture(
                        middle.as_image_copy(),
                        wgpu::TexelCopyTextureInfo {
                            texture: &texture.texture,
                            mip_level: 0,
                            origin: wgpu::Origin3d {
                                x: origin.0,
                                y: origin.1,
                                z: 0,
                            },
                            aspect: wgpu::TextureAspect::All,
                        },
                        middle.size(),
                    );
                    compositor.queue().submit([encoder.finish()]);
                }
                compositor.queue().present(texture);
                placed = Some(place);
            } else {
                configured = (0, 0);
            }
        }
        // The window's thread may take the surface from here on.
        drop(shown);
        let end = Instant::now();
        if let Some(error) = compositor.error() {
            return fail(error);
        }
        meter.add((end - start).saturating_sub(waited));
        if measuring.load(Relaxed) {
            let mut log = log.lock().unwrap();
            log.show += waited.as_nanos() as u64;
            if options.report
                && let Some(field) = batch.last()
            {
                log.shown.push(end);
                log.latency.push((end - field.produced).as_nanos() as u64);
            }
        }
    }
}

/// Why the owner's thread ended: its own words if it left any.
fn owner_failure(answers: &Receiver<FromOwner>) -> String {
    answers
        .try_iter()
        .find_map(|answer| match answer {
            FromOwner::Failed(error) => Some(error),
            _ => None,
        })
        .unwrap_or_else(|| "The sound owner stopped".to_string())
}

fn fnv(hash: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *hash = (*hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01B3);
    }
}

fn percentile(sorted: &[u64], part: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    sorted[((sorted.len() - 1) as f64 * part).round() as usize] as f64 / 1e6
}

/// A finished run, in the words of the report.
pub struct Report(pub String);

/// Run the machine until the window asks to quit or the fields are done.
pub fn run(
    mut machine: Machine,
    options: Options,
    controls: Arc<Controls>,
    display: Option<Display>,
    sound: Option<Arc<audio::Queue>>,
) -> Result<Report, String> {
    foreground();
    let notes = Notes::default();
    let scheduling = &options.scheduling;
    let mut timed = false;
    let owner_meter = Arc::new(Meter::default());
    let video_meter = Arc::new(Meter::default());
    let video_log = Arc::new(Mutex::new(VideoLog::default()));
    let measuring = Arc::new(AtomicBool::new(false));
    let pending = Arc::new(AtomicUsize::new(0));
    let mut inline = RemoteOwner::default();
    let link = (options.owner == Owner::Thread).then(|| {
        let (to_owner, records) = mpsc::channel();
        let (answers, from_owner) = mpsc::channel();
        let (meter, scheduling, notes) = (owner_meter.clone(), scheduling.clone(), notes.clone());
        let thread = thread::Builder::new()
            .name("sound owner".into())
            .spawn(move || {
                scheduling.helper("sound owner", &notes);
                owner_thread(records, answers, meter)
            })
            .unwrap();
        (to_owner, from_owner, thread)
    });
    if options.owner != Owner::Local {
        machine.set_remote_sound(true);
        // The library's own settings, which the browser player uses too.
        machine.configure_remote_sound(16384, 32768);
    }
    let video = display
        .filter(|_| options.video != Video::None)
        .map(|display| {
            let (to_video, fields) = mpsc::channel();
            let (options, meter, log, measuring, pending, notes) = (
                options.clone(),
                video_meter.clone(),
                video_log.clone(),
                measuring.clone(),
                pending.clone(),
                notes.clone(),
            );
            let thread = thread::Builder::new()
                .name("video".into())
                .spawn(move || {
                    options.scheduling.helper("video", &notes);
                    video_thread(fields, display, options, meter, log, measuring, pending)
                })
                .unwrap();
            (to_video, thread)
        });
    // After the other threads exist: a thread begins with the cores and
    // the nice value of the one that made it, and these are the board's.
    let mut hint = scheduling.board(options.paced, &notes);

    // The digest is of the pictures a software renderer makes of the video
    // commands: how they are cut into chunks depends on the owner.
    let mut reference = options.digest.then(Renderer::default);
    let mut route = options.route.iter().copied().peekable();
    let mut routed = None;
    let (mut video_digest, mut sound_digest, mut sound_frames) = (FNV_START, FNV_START, 0u64);
    let mut due = Instant::now();
    let mut was_paced = options.paced;
    let mut was_hidden = false;
    let mut previous_completion = due;
    // The measured window.
    let (mut work, mut hold, mut holds, mut cpu, mut spun) = (0u64, 0u64, 0u64, 0u64, 0u64);
    let mut starts = Vec::new();
    let mut window = None;
    let mut instructions = Vec::new();
    let (mut measured, mut total) = (0u64, (0u64, 0u64));
    let mut field = 0u64;
    let mut failure = None;
    let mut saved = revisions(&machine);
    let mut anchor = options.save.as_ref().map_or(0, |(_, written)| *written);
    'fields: loop {
        if controls.quit.load(Relaxed) || options.fields == Some(field) {
            break;
        }
        for change in controls.live.lock().unwrap().drain(..) {
            match change {
                Live::Cover(open) => machine.set_cd_cover_open(open),
                Live::Disc(media, answer) => answer(machine.replace_open_media(media)),
            }
        }
        if video_log.lock().is_ok_and(|log| log.error.is_some()) {
            break;
        }
        if video
            .as_ref()
            .is_some_and(|(_, thread)| thread.is_finished())
        {
            failure = Some("The video thread stopped".to_string());
            break;
        }
        let hidden = controls.hidden.load(Relaxed);
        if hidden && !was_hidden {
            // The system may end a process that is out of sight without
            // a word: what the game has saved goes to the file now.
            if let Some((path, _)) = &options.save {
                match store(&machine, path, &mut anchor) {
                    Ok(()) => saved = revisions(&machine),
                    Err(error) => eprintln!("save: {error}"),
                }
            }
        }
        was_hidden = hidden;
        if controls.paused.load(Relaxed) || hidden {
            // Out of sight nothing is owed a quick answer.
            thread::sleep(Duration::from_millis(if hidden { 50 } else { 5 }));
            due = Instant::now();
            continue;
        }
        let paced = options.paced && !controls.fast.load(Relaxed);
        if paced != was_paced {
            // A change of pace starts a new phase, as the browser player's
            // loop does: unpaced fields are not owed any waiting.
            was_paced = paced;
            due = Instant::now();
        }
        if options.deadlines && paced != timed {
            timed = paced;
            deadlines(DEADLINES.filter(|_| paced));
        }
        // The picture is not produced faster than it is taken: the browser
        // player waits the same way at two fields.
        while pending.load(Relaxed) > MAX_PENDING_FIELDS && !controls.quit.load(Relaxed) {
            if video_log.lock().is_ok_and(|log| log.error.is_some()) {
                break;
            }
            thread::sleep(Duration::from_micros(250));
        }
        if paced {
            let spin_from = due.checked_sub(options.spin).unwrap_or(due);
            let now = Instant::now();
            if spin_from > now {
                thread::sleep(spin_from - now);
            }
            let spinning = Instant::now();
            while Instant::now() < due {
                std::hint::spin_loop();
            }
            if window.is_some() {
                spun += spinning.elapsed().as_nanos() as u64;
            }
        }
        if field == options.measure_from {
            measuring.store(true, Relaxed);
            window = Some((
                Instant::now(),
                owner_meter.read(),
                video_meter.read(),
                machine.remote_sound_stats(),
                sound
                    .as_ref()
                    .map(|queue| queue.underruns.load(Relaxed))
                    .unwrap_or(0),
            ));
        }
        let (start, cpu_start) = (Instant::now(), thread_cpu());
        while route.peek().is_some_and(|(at, _)| *at <= field) {
            routed = route.next().map(|(_, mask)| mask);
        }
        machine.set_buttons(routed.unwrap_or(controls.buttons.load(Relaxed) as u16));
        let clocks = machine.clocks();
        let before = (
            machine.cpu_state().instructions,
            machine.slave_state().instructions,
        );
        let mut held = Duration::ZERO;
        let result = match (&link, options.owner) {
            (_, Owner::Local) => machine.advance_video_field().map_err(|e| format!("{e:?}")),
            (None, _) => machine
                .advance_field_with_owner(&mut inline)
                .map_err(|e| format!("{e:?}")),
            (Some((to_owner, from_owner, _)), _) => loop {
                let progress = match machine.advance_remote_sound_field() {
                    Ok(progress) => progress,
                    Err(error) => break Err(format!("{error:?}")),
                };
                let records = machine.take_remote_sound_messages();
                if !records.is_empty() && to_owner.send(ToOwner::Records(records)).is_err() {
                    break Err(owner_failure(from_owner));
                }
                let mut failed = None;
                for answer in from_owner.try_iter() {
                    match answer {
                        FromOwner::Pcm(interval, pcm) => {
                            machine.push_remote_sound_pcm(interval, &pcm)
                        }
                        FromOwner::Failed(error) => failed = Some(error),
                        FromOwner::State(..) => failed = Some("Unasked Sound state".into()),
                    }
                }
                if let Some(error) = failed {
                    break Err(error);
                }
                match progress {
                    FieldProgress::Done => break Ok(()),
                    FieldProgress::Yield => (),
                    FieldProgress::Hold => {
                        let Some(at) = machine.remote_sound_time() else {
                            break Err("A held read without remote Sound".into());
                        };
                        if to_owner.send(ToOwner::Finish(at)).is_err() {
                            break Err(owner_failure(from_owner));
                        }
                        let waiting = Instant::now();
                        let state = loop {
                            let answer = match from_owner.try_recv() {
                                Ok(answer) => answer,
                                Err(TryRecvError::Empty)
                                    if waiting.elapsed() < options.hold_spin =>
                                {
                                    std::hint::spin_loop();
                                    continue;
                                }
                                Err(TryRecvError::Empty) => match from_owner.recv() {
                                    Ok(answer) => answer,
                                    Err(_) => break Err("The sound owner stopped".to_string()),
                                },
                                Err(TryRecvError::Disconnected) => {
                                    break Err("The sound owner stopped".to_string());
                                }
                            };
                            match answer {
                                FromOwner::Pcm(interval, pcm) => {
                                    machine.push_remote_sound_pcm(interval, &pcm)
                                }
                                FromOwner::State(pcm, packet) => break Ok((pcm, packet)),
                                FromOwner::Failed(error) => break Err(error),
                            }
                        };
                        held += waiting.elapsed();
                        holds += u64::from(window.is_some());
                        match state
                            .and_then(|(pcm, packet)| machine.restore_remote_sound(&pcm, &packet))
                        {
                            Ok(()) => (),
                            Err(error) => break Err(error),
                        }
                    }
                }
            },
        };
        if let Err(error) = result {
            failure = Some(error);
            break 'fields;
        }
        let chunks = machine.take_video_chunks();
        let pcm = machine.drain_audio(1 << 20);
        if let Some(reference) = &mut reference {
            for chunk in &chunks {
                if let Err(error) = reference.replay_bytes(chunk) {
                    failure = Some(error);
                    break 'fields;
                }
            }
            if let Ok(pixels) = reference.framebuffer() {
                fnv(&mut video_digest, &pixels);
            }
            for sample in &pcm {
                fnv(&mut sound_digest, &sample.to_le_bytes());
            }
            sound_frames += pcm.len() as u64 / 2;
        }
        if let Some((to_video, _)) = &video {
            pending.fetch_add(1, Relaxed);
            let sent = to_video.send(VideoField {
                chunks,
                produced: Instant::now(),
            });
            if sent.is_err() {
                // Its own message, if it left one, is reported below.
                failure = Some("The video thread stopped".to_string());
                break 'fields;
            }
        }
        if let (Some(queue), true) = (&sound, paced) {
            queue.push(&pcm);
        }
        let period = Duration::from_secs_f64((machine.clocks() - clocks) as f64 / REFERENCE_HZ);
        let now = Instant::now();
        if let (Some(hint), true) = (&mut hint, paced) {
            hint.report(now - start);
        }
        if window.is_some() {
            work += (now - start).as_nanos() as u64;
            hold += held.as_nanos() as u64;
            cpu += thread_cpu() - cpu_start;
            measured += 1;
            let retired = (
                machine.cpu_state().instructions - before.0,
                machine.slave_state().instructions - before.1,
            );
            total = (total.0 + retired.0, total.1 + retired.1);
            if options.report {
                starts.push(start);
                instructions.push(retired);
            }
        }
        // The browser player's rule (web/playback-worker.js): bounded
        // catch-up after expensive fields, a new phase after a long gap.
        due += period;
        if now > due && now - previous_completion >= period.mul_f64(RESET_PACING_GAP_FIELDS) {
            due = now;
        } else if now > due && now - due >= period.mul_f64(MAX_PACING_LAG_FIELDS) {
            due = now - period.mul_f64(MAX_PACING_LAG_FIELDS);
        }
        previous_completion = now;
        field += 1;
        // About once a second, outside the measured work.
        if let (Some((path, _)), 0) = (&options.save, field % 60) {
            let now = revisions(&machine);
            if now != saved {
                match store(&machine, path, &mut anchor) {
                    Ok(()) => saved = now,
                    Err(error) => eprintln!("save: {error}"),
                }
            }
        }
    }
    if let Some((path, _)) = &options.save {
        // Also records how far the console's clock has come.
        if let Err(error) = store(&machine, path, &mut anchor) {
            eprintln!("save: {error}");
        }
    }
    let end = Instant::now();
    let stats = machine.remote_sound_stats();
    if options.digest {
        // Sound still with the owner: the board computes it itself.
        machine.settle_remote_sound();
        let pcm = machine.drain_audio(1 << 20);
        for sample in &pcm {
            fnv(&mut sound_digest, &sample.to_le_bytes());
        }
        sound_frames += pcm.len() as u64 / 2;
    }
    let (owner_end, video_end) = (owner_meter.read(), video_meter.read());
    measuring.store(false, Relaxed);
    if let Some((to_owner, _, thread)) = link {
        drop(to_owner);
        let _ = thread.join();
    }
    if let Some((to_video, thread)) = video {
        drop(to_video);
        let _ = thread.join();
    }
    let log = video_log.lock().unwrap();
    // The video thread's own words before the board's about it.
    if let Some(error) = log.error.clone().or(failure) {
        return Err(error);
    }
    let mut report = format!(
        "{{\"fields\":{field},\"owner\":\"{:?}\",\"video\":\"{:?}\",\"paced\":{},\"adapter\":{:?}",
        options.owner, options.video, options.paced, log.adapter
    );
    if let Some(error) = hint.as_ref().and_then(|hint| hint.failed()) {
        notes
            .lock()
            .unwrap()
            .push(format!("board: hint: a report was refused (errno {error})"));
    }
    // Only with a scheduling request: what became of each.
    let notes = notes.lock().unwrap();
    if !notes.is_empty() {
        report += &format!(",\"scheduling\":{:?}", *notes);
    }
    if options.digest {
        report += &format!(
            ",\"digest\":{{\"video\":\"{video_digest:016x}\",\"sound\":\"{sound_digest:016x}\",\"soundFrames\":{sound_frames},\"master\":{},\"slave\":{}}}",
            machine.cpu_state().instructions,
            machine.slave_state().instructions
        );
    }
    if let Some((began, owner_start, video_start, stats_start, underruns)) = window {
        let n = measured.max(1) as f64;
        let each = |nanoseconds: u64| nanoseconds as f64 / 1e6 / n;
        let mut gaps: Vec<u64> = starts
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).as_nanos() as u64)
            .collect();
        gaps.sort_unstable();
        let mut shown: Vec<u64> = log
            .shown
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).as_nanos() as u64)
            .collect();
        shown.sort_unstable();
        let mut latency = log.latency.clone();
        latency.sort_unstable();
        let tail: Vec<String> = instructions
            .iter()
            .rev()
            .take(8)
            .rev()
            .map(|(master, slave)| format!("[{master},{slave}]"))
            .collect();
        let (master, slave) = total;
        report += &format!(
            ",\"window\":{{\"fields\":{},\"seconds\":{:.3},\"fps\":{:.2},\
             \"board\":{{\"work\":{:.3},\"hold\":{:.3},\"cpu\":{:.3},\"spin\":{:.3},\"holds\":{:.2}}},\
             \"owner\":{{\"busy\":{:.3},\"cpu\":{:.3}}},\
             \"video\":{{\"busy\":{:.3},\"cpu\":{:.3},\"show\":{:.3},\"shown\":{}}},\
             \"fieldGap\":{{\"p50\":{:.3},\"p95\":{:.3},\"p99\":{:.3},\"max\":{:.3}}},\
             \"shownGap\":{{\"p50\":{:.3},\"p95\":{:.3},\"p99\":{:.3},\"max\":{:.3}}},\
             \"latency\":{{\"p50\":{:.3},\"p95\":{:.3},\"max\":{:.3}}},\
             \"instructions\":{{\"master\":{:.0},\"slave\":{:.0},\"last\":[{}]}},\
             \"remote\":{{\"handoffs\":{},\"returns\":{},\"replays\":{}}},\
             \"lines\":{{\"adapter\":{},\"software\":{}}},\"underruns\":{},\
             \"trimmed\":{},\"refused\":{}}}",
            measured,
            (end - began).as_secs_f64(),
            measured as f64 / (end - began).as_secs_f64(),
            each(work),
            each(hold),
            each(cpu),
            each(spun),
            holds as f64 / n,
            each(owner_end.0 - owner_start.0),
            each(owner_end.1.saturating_sub(owner_start.1)),
            each(video_end.0 - video_start.0),
            each(video_end.1.saturating_sub(video_start.1)),
            each(log.show),
            log.shown.len(),
            percentile(&gaps, 0.5),
            percentile(&gaps, 0.95),
            percentile(&gaps, 0.99),
            percentile(&gaps, 1.0),
            percentile(&shown, 0.5),
            percentile(&shown, 0.95),
            percentile(&shown, 0.99),
            percentile(&shown, 1.0),
            percentile(&latency, 0.5),
            percentile(&latency, 0.95),
            percentile(&latency, 1.0),
            master as f64 / n,
            slave as f64 / n,
            tail.join(","),
            stats.handoffs - stats_start.handoffs,
            stats.returns - stats_start.returns,
            stats.replays - stats_start.replays,
            log.composed,
            log.software,
            sound
                .as_ref()
                .map(|queue| queue.underruns.load(Relaxed))
                .unwrap_or(0)
                - underruns,
            sound
                .as_ref()
                .map(|queue| queue.trimmed.load(Relaxed))
                .unwrap_or(0),
            sound
                .as_ref()
                .map(|queue| queue.dropped.load(Relaxed))
                .unwrap_or(0),
        );
    }
    report.push('}');
    Ok(Report(report))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_without_a_window_size_is_the_surface() {
        assert_eq!(layout((352, 240), None, None), ((352, 240), (0, 0)));
        // A place in a window of unknown size says nothing.
        assert_eq!(
            layout((352, 240), None, Some([0, 118, 1080, 810])),
            ((352, 240), (0, 0))
        );
    }

    #[test]
    fn a_frame_lies_at_its_place_in_the_window() {
        // A phone held upright: the picture across the window under the
        // camera's cutout.
        assert_eq!(
            layout((352, 240), Some((1080, 2400)), Some([0, 118, 1080, 810])),
            ((352, 711), (0, 35))
        );
        // Whatever the frame, the window and the place: stretched to the
        // window, the frame is within one of the surface's pixels of the
        // place asked for, on every side.
        for frame in [(320, 224), (352, 240), (704, 480), (640, 448), (352, 512)] {
            for (window, view) in [
                ((1080, 2400), [0, 118, 1080, 810]),
                ((2400, 1080), [581, 0, 1356, 1017]),
                ((2400, 1080), [118, 0, 2219, 1017]),
                ((1600, 2560), [40, 60, 1520, 1140]),
                ((720, 1280), [300, 900, 400, 300]),
            ] {
                let (extent, origin) = layout(frame, Some(window), Some(view));
                assert!(origin.0 + frame.0 <= extent.0 && origin.1 + frame.1 <= extent.1);
                let across = f64::from(window.0) / f64::from(extent.0);
                let down = f64::from(window.1) / f64::from(extent.1);
                let near = |shown: f64, asked: u32, pixel: f64| {
                    assert!(
                        (shown - f64::from(asked)).abs() <= pixel,
                        "{frame:?} in {view:?} of {window:?}: {shown} for {asked}"
                    );
                };
                near(f64::from(origin.0) * across, view[0], across);
                near(f64::from(origin.1) * down, view[1], down);
                near(
                    f64::from(origin.0 + frame.0) * across,
                    view[0] + view[2],
                    across,
                );
                near(
                    f64::from(origin.1 + frame.1) * down,
                    view[1] + view[3],
                    down,
                );
            }
        }
    }

    #[test]
    fn a_surface_is_neither_smaller_than_the_frame_nor_eight_times_it() {
        // A place wider than the window: the frame is the whole surface.
        assert_eq!(
            layout((352, 240), Some((1080, 2400)), Some([0, 0, 4000, 9000])),
            ((352, 240), (0, 0))
        );
        // A place of a few pixels in a far corner: the surface stops at
        // eight frames and the frame stays inside it.
        assert_eq!(
            layout((352, 240), Some((1080, 2400)), Some([1079, 2399, 1, 1])),
            ((2816, 1920), (2464, 1680))
        );
        // A place that begins beyond the window's edge.
        let (extent, origin) = layout((352, 240), Some((1080, 2400)), Some([5000, 5000, 540, 405]));
        assert_eq!(extent, (704, 1422));
        assert_eq!(origin, (352, 1182));
    }

    #[test]
    fn a_place_is_kept_until_it_is_taken_back() {
        let target = Target::default();
        assert_eq!(target.view(), None);
        target.place(Some([581, 0, 1356, 1017]));
        assert_eq!(target.view(), Some([581, 0, 1356, 1017]));
        // Nothing can be shown in no room.
        target.place(Some([10, 10, 0, 300]));
        assert_eq!(target.view(), None);
        target.place(Some([10, 10, 300, 300]));
        target.place(None);
        assert_eq!(target.view(), None);
    }
}

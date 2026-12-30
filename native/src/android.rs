//! The Android entry. The package's `NativeActivity` loads this library and
//! runs [`android_main`] on a thread of its own, which takes the desktop's
//! main thread's part: the window, the input and the sound device.
//!
//! There is no command line. The options are in the desktop's syntax; a
//! word with spaces is put in double quotes. The activity's Java part
//! (`native/android/java`) leaves them in the environment variable
//! `SATURN_ARGUMENTS` when it was started with files a person chose, which
//! it hands over open (`fd:<n>`, see `setup.rs`). Otherwise, as for a
//! measurement started over `adb`, they are read from `args.txt` in the
//! program's external files directory
//! (`/sdcard/Android/data/<package>/files`). File names are taken from that
//! directory. The report is written to `report.json` there, or where
//! `--report` says; a run that fails writes `{"error": ...}` to the same
//! file instead (to `report.json` if the arguments could not be read).
//! Progress and errors go to the system log with the tag `RustStdoutStderr`.
//!
//! Input, beyond `--route`:
//!
//! - Keys of a keyboard as on the desktop: arrows, Z X C (A B C), A S D
//!   (X Y Z), Q W (L R), Enter (Start), Space pauses, Tab held runs unpaced.
//! - A pad's keys: the direction keys, A B C X Y Z, L1 R1, Start. A pad's
//!   axes are not read; a direction axis reaches the player only where the
//!   system turns it into direction keys.
//! - Touch, without anything drawn: see [`touch`].
//! - Back ends the run and writes the report.
use crate::{
    audio,
    player::{self, Controls, Display, Report, Target, Video},
    setup::{self, Failure},
};
use android_activity::{
    AndroidApp, AndroidAppWaker, InputStatus, MainEvent, PollEvent, WindowManagerFlags,
    input::{InputEvent, KeyAction, Keycode, MotionAction, Source},
    ndk::native_window::NativeWindow,
};
use saturn_rust::gpu::wgpu;
use std::{
    collections::HashMap,
    fs,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread,
};

const ARGUMENTS: &str = "args.txt";
/// Set by `PlayerActivity` before this library is loaded.
const ENVIRONMENT: &str = "SATURN_ARGUMENTS";
const REPORT: &str = "report.json";

/// The pad's bits, as `Machine::set_buttons` takes them.
mod pad {
    pub const UP: u32 = 1;
    pub const DOWN: u32 = 2;
    pub const LEFT: u32 = 4;
    pub const RIGHT: u32 = 8;
    pub const B: u32 = 16;
    pub const C: u32 = 32;
    pub const A: u32 = 64;
    pub const START: u32 = 128;
    pub const Z: u32 = 256;
    pub const Y: u32 = 512;
    pub const X: u32 = 1024;
    pub const L: u32 = 2048;
    pub const R: u32 = 4096;
}

/// The words of `args.txt`: separated by white space, a word in double
/// quotes kept whole.
fn words(text: &str) -> Vec<String> {
    let (mut words, mut word, mut quoted, mut open) = (Vec::new(), String::new(), false, false);
    for character in text.chars() {
        match character {
            '"' => (quoted, open) = (!quoted, true),
            space if space.is_whitespace() && !quoted => {
                if open {
                    words.push(std::mem::take(&mut word));
                }
                open = false;
            }
            other => {
                word.push(other);
                open = true;
            }
        }
    }
    if open {
        words.push(word);
    }
    words
}

fn button(key: Keycode) -> u32 {
    match key {
        Keycode::DpadUp => pad::UP,
        Keycode::DpadDown => pad::DOWN,
        Keycode::DpadLeft => pad::LEFT,
        Keycode::DpadRight => pad::RIGHT,
        Keycode::Z | Keycode::ButtonA => pad::A,
        Keycode::X | Keycode::ButtonB => pad::B,
        Keycode::C | Keycode::ButtonC => pad::C,
        Keycode::A | Keycode::ButtonX => pad::X,
        Keycode::S | Keycode::ButtonY => pad::Y,
        Keycode::D | Keycode::ButtonZ => pad::Z,
        Keycode::Q | Keycode::ButtonL1 => pad::L,
        Keycode::W | Keycode::ButtonR1 => pad::R,
        Keycode::Enter | Keycode::ButtonStart => pad::START,
        _ => 0,
    }
}

/// The buttons under a finger at `x`, `y` of a window `width` by `height`.
///
/// The window is cut in three across:
///
/// - the left third is the direction pad: a finger presses the directions
///   it lies in from the third's centre, beyond a sixth of the third's
///   width, so that corners press two;
/// - the middle third is Start in its upper half, L and R in the left and
///   right of its lower half;
/// - the right third is a grid, X Y Z above A B C.
fn touch(x: f32, y: f32, width: f32, height: f32) -> u32 {
    let third = width / 3.0;
    if x < third {
        let (across, down, slack) = (x - third / 2.0, y - height / 2.0, third / 6.0);
        let mut buttons = 0;
        if across < -slack {
            buttons |= pad::LEFT;
        }
        if across > slack {
            buttons |= pad::RIGHT;
        }
        if down < -slack {
            buttons |= pad::UP;
        }
        if down > slack {
            buttons |= pad::DOWN;
        }
        buttons
    } else if x < third * 2.0 {
        if y < height / 2.0 {
            pad::START
        } else if x < width / 2.0 {
            pad::L
        } else {
            pad::R
        }
    } else {
        let column = (((x - third * 2.0) / (third / 3.0)) as usize).min(2);
        if y < height / 2.0 {
            [pad::X, pad::Y, pad::Z][column]
        } else {
            [pad::A, pad::B, pad::C][column]
        }
    }
}

/// A surface on the activity's window, and the window's size if the surface
/// can show the picture at its shape inside it (`Target::replace`).
fn surface(
    instance: &wgpu::Instance,
    window: &NativeWindow,
) -> Result<(wgpu::Surface<'static>, Option<(u32, u32)>), String> {
    use wgpu::rwh::{
        AndroidDisplayHandle, AndroidNdkWindowHandle, RawDisplayHandle, RawWindowHandle,
    };
    let handle = AndroidNdkWindowHandle::new(window.ptr().cast());
    // SAFETY: the caller keeps `window`, which holds the system's window,
    // until the surface has been dropped.
    let surface = unsafe {
        instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: Some(RawDisplayHandle::Android(AndroidDisplayHandle::new())),
            raw_window_handle: RawWindowHandle::AndroidNdk(handle),
        })
    }
    .map_err(|error| error.to_string())?;
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        compatible_surface: Some(&surface),
        ..Default::default()
    }));
    let copies = adapter.is_ok_and(|adapter| {
        let usages = surface.get_capabilities(&adapter).usages;
        usages.contains(wgpu::TextureUsages::COPY_DST)
    });
    let size = (window.width().max(0) as u32, window.height().max(0) as u32);
    if !copies {
        eprintln!("saturn: the surface takes no copies: the picture fills the window");
    }
    Ok((surface, copies.then_some(size)))
}

/// Run what the arguments ask for until its fields are done, Back is pressed
/// or the activity is destroyed. Returns the report and where it goes.
fn play(app: &AndroidApp, directory: &Path, report: &mut String) -> Result<String, Failure> {
    // File names in the arguments are this directory's.
    std::env::set_current_dir(directory)?;
    let text = match std::env::var(ENVIRONMENT) {
        Ok(text) => text,
        Err(_) => fs::read_to_string(ARGUMENTS)
            .map_err(|error| format!("{}: {error}", directory.join(ARGUMENTS).display()))?,
    };
    let mut command = setup::parse(words(&text).into_iter())?;
    let options = command.options.clone();
    if let Some(name) = command.report.take() {
        // A report of that name that is there afterwards is this run's,
        // also if the run fails.
        let _ = fs::remove_file(&name);
        *report = name;
    }
    eprintln!(
        "saturn: owner {:?}, video {:?}, paced {}, fields {:?}",
        options.owner, options.video, options.paced, options.fields
    );
    // A measurement is not to end with the screen's time-out.
    app.set_window_flags(
        WindowManagerFlags::KEEP_SCREEN_ON,
        WindowManagerFlags::empty(),
    );
    let controls = Arc::new(Controls::default());
    // The device's stream stays on this thread.
    let output = if command.mute || !options.paced {
        None
    } else {
        audio::Output::open(command.volume)
            .inspect_err(|error| eprintln!("saturn: no sound: {error}"))
            .ok()
    };
    let sound = output.as_ref().map(|output| output.queue.clone());
    let instance = (options.video != Video::None)
        .then(|| wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle()));
    let target = Arc::new(Target::default());
    let (done, waker) = (Arc::new(AtomicBool::new(false)), app.create_waker());
    // The board reads the BIOS and the disc itself: this thread has the
    // activity's events to answer meanwhile.
    let mut start = Some({
        let (controls, done) = (controls.clone(), done.clone());
        let display = instance.clone().map(|instance| Display {
            instance,
            target: (options.video == Video::Window).then(|| target.clone()),
        });
        move || {
            // Also when this thread panics: the activity is not left
            // showing a still picture that Back cannot end.
            struct Finished(Arc<AtomicBool>, AndroidAppWaker);
            impl Drop for Finished {
                fn drop(&mut self) {
                    self.0.store(true, Relaxed);
                    self.1.wake();
                }
            }
            let _finished = Finished(done, waker);
            command
                .machine()
                .map_err(|error| error.to_string())
                .and_then(|machine| {
                    eprintln!("saturn: the machine is running");
                    player::run(machine, command.options.clone(), controls, display, sound)
                })
        }
    });
    let mut board = None;
    // The system's window, kept while a surface is on it.
    let mut window: Option<NativeWindow> = None;
    let (mut keys, mut fingers) = (0u32, HashMap::<i32, u32>::new());
    let (mut hidden, mut destroyed) = (false, false);
    let mut failure = None;
    while !done.load(Relaxed) && !destroyed && failure.is_none() {
        // With a window to show, the board waits for the first one, as the
        // desktop's waits for its window.
        if (options.video != Video::Window || window.is_some())
            && let Some(start) = start.take()
        {
            board = Some(thread::Builder::new().name("board".into()).spawn(start)?);
        }
        app.poll_events(None, |event| {
            let PollEvent::Main(event) = event else {
                return;
            };
            match event {
                MainEvent::InitWindow { .. } => {
                    let (Some(instance), Some(native)) = (&instance, app.native_window()) else {
                        return;
                    };
                    if options.video != Video::Window {
                        return;
                    }
                    match surface(instance, &native) {
                        Ok((surface, size)) => {
                            eprintln!(
                                "saturn: a window of {} by {}",
                                native.width(),
                                native.height()
                            );
                            target.replace(Some(surface), size);
                            window = Some(native);
                        }
                        Err(error) => failure = Some(error),
                    }
                }
                MainEvent::TerminateWindow { .. } => {
                    // The surface goes before its window does.
                    target.replace(None, None);
                    window = None;
                    eprintln!("saturn: the window is gone");
                }
                MainEvent::WindowResized { .. } => {
                    // A new surface on the same window: the old one is
                    // dropped first, and its size is read again.
                    if let (Some(instance), Some(native)) = (&instance, &window) {
                        target.replace(None, None);
                        match surface(instance, native) {
                            Ok((surface, size)) => target.replace(Some(surface), size),
                            Err(error) => failure = Some(error),
                        }
                    }
                }
                MainEvent::Pause => {
                    eprintln!("saturn: paused");
                    hidden = true;
                    controls.hidden.store(true, Relaxed);
                    // Fingers and keys that were down are not seen coming up.
                    fingers.clear();
                    keys = 0;
                    controls.buttons.store(0, Relaxed);
                    controls.fast.store(false, Relaxed);
                    if let Some(Err(error)) = output.as_ref().map(|output| output.play(false)) {
                        eprintln!("saturn: sound: {error}");
                    }
                }
                // Also the first event of an activity, with nothing to undo.
                MainEvent::Resume { .. } if hidden => {
                    eprintln!("saturn: resumed");
                    if let Some(Err(error)) = output.as_ref().map(|output| output.play(true)) {
                        eprintln!("saturn: sound: {error}");
                    }
                    hidden = false;
                    controls.hidden.store(false, Relaxed);
                }
                MainEvent::Destroy => destroyed = true,
                _ => (),
            }
        });
        let size = window
            .as_ref()
            .map(|window| (window.width() as f32, window.height() as f32));
        let Ok(mut events) = app.input_events_iter() else {
            continue;
        };
        while events.next(|event| match event {
            InputEvent::KeyEvent(event) => {
                let pressed = event.action() == KeyAction::Down;
                match event.key_code() {
                    Keycode::Back => controls.quit.store(true, Relaxed),
                    Keycode::Space if pressed && event.repeat_count() == 0 => {
                        controls.paused.fetch_xor(true, Relaxed);
                    }
                    Keycode::Space => (),
                    Keycode::Tab => controls.fast.store(pressed, Relaxed),
                    key if button(key) == 0 => return InputStatus::Unhandled,
                    key if pressed => keys |= button(key),
                    key => keys &= !button(key),
                }
                InputStatus::Handled
            }
            InputEvent::MotionEvent(event) => {
                // A pad's stick or direction axis is a motion too, with
                // axis values for a position and no end: it is left to the
                // system, which turns a direction axis into direction keys.
                if !matches!(
                    event.source(),
                    Source::Touchscreen | Source::Stylus | Source::BluetoothStylus
                ) {
                    return InputStatus::Unhandled;
                }
                let Some((width, height)) = size else {
                    return InputStatus::Unhandled;
                };
                match event.action() {
                    MotionAction::Down | MotionAction::PointerDown | MotionAction::Move => {
                        for pointer in event.pointers() {
                            let buttons = touch(pointer.x(), pointer.y(), width, height);
                            fingers.insert(pointer.pointer_id(), buttons);
                        }
                    }
                    MotionAction::PointerUp => {
                        let lifted = event.pointer_at_index(event.pointer_index());
                        fingers.remove(&lifted.pointer_id());
                    }
                    MotionAction::Up | MotionAction::Cancel => fingers.clear(),
                    _ => return InputStatus::Unhandled,
                }
                InputStatus::Handled
            }
            _ => InputStatus::Unhandled,
        }) {}
        let buttons = fingers.values().fold(keys, |all, finger| all | finger);
        if controls.buttons.swap(buttons, Relaxed) != buttons {
            eprintln!("saturn: buttons {buttons:04x}");
        }
    }
    controls.quit.store(true, Relaxed);
    // The surface goes before its window does; the video thread shows no
    // more on it.
    target.replace(None, None);
    drop(window);
    let result = match board {
        Some(board) => board.join().map_err(|_| "The board thread panicked")?,
        None => Err("The window never opened".to_string()),
    };
    if let Some(error) = failure {
        return Err(error.into());
    }
    let Report(text) = result?;
    Ok(text)
}

/// Text as a JSON string.
fn quoted(text: &str) -> String {
    let mut quoted = String::from('"');
    for character in text.chars() {
        match character {
            '"' => quoted += "\\\"",
            '\\' => quoted += "\\\\",
            control if u32::from(control) < 32 => quoted += &format!("\\u{:04x}", control as u32),
            other => quoted.push(other),
        }
    }
    quoted + "\""
}

/// Warnings and errors of the libraries under the player (wgpu, the
/// activity's glue), which would otherwise go nowhere.
struct Warnings;

impl log::Log for Warnings {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Warn
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            eprintln!(
                "saturn: {} from {}: {}",
                record.level(),
                record.target(),
                record.args()
            );
        }
    }

    fn flush(&self) {}
}

/// Called by the activity's glue on a thread of its own, once for every
/// time the activity is created. Returning finishes the activity.
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    // Refused where an earlier activity of this process has set it.
    if log::set_logger(&Warnings).is_ok() {
        log::set_max_level(log::LevelFilter::Warn);
    }
    let Some(directory) = app.external_data_path() else {
        eprintln!("saturn: the program has no external files directory");
        return;
    };
    eprintln!("saturn: files in {}", directory.display());
    // A report that is there afterwards is this run's.
    let _ = fs::remove_file(directory.join(REPORT));
    let mut report = REPORT.to_string();
    let text = play(&app, &directory, &mut report).unwrap_or_else(|error| {
        eprintln!("saturn: failed: {error}");
        format!("{{\"error\":{}}}", quoted(&error.to_string()))
    });
    // Whole or not at all, for whoever waits for the file. A name that
    // cannot be written leaves the report under the usual one.
    for name in [report.as_str(), REPORT] {
        let report = directory.join(name);
        let partial = report.with_extension("partial");
        match fs::write(&partial, &text).and_then(|()| fs::rename(&partial, &report)) {
            Ok(()) => {
                eprintln!("saturn: the report is in {}", report.display());
                break;
            }
            Err(error) => eprintln!("saturn: {}: {error}", report.display()),
        }
    }
}

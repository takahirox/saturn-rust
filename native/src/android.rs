//! The Android entry. The package's `NativeActivity` loads this library and
//! runs [`android_main`] on a thread of its own, which takes the desktop's
//! main thread's part: the window, the input and the sound device.
//!
//! There is no command line. Started by a person, the activity's Java part
//! (`native/android/java`) draws the player's controls over the window and
//! tells this library what they ask for, line by line through a pipe
//! ([`session`]); the files a person chose are named by the descriptors the
//! activity holds open (`fd:<n>`, see `setup.rs`).
//!
//! Started for a measurement over `adb`, the options are read from
//! `args.txt` in the program's external files directory
//! (`/sdcard/Android/data/<package>/files`), in the desktop's syntax; a word
//! with spaces is put in double quotes. File names are taken from that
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
    player::{self, Controls, Display, Live, Report, Target, Video},
    setup::{self, Failure},
};
use android_activity::{
    AndroidApp, AndroidAppWaker, InputStatus, MainEvent, PollEvent, WindowManagerFlags,
    input::{InputEvent, KeyAction, Keycode, MotionAction, Source},
    ndk::native_window::NativeWindow,
};
use saturn_rust::{cartridge::Cartridge, gpu::wgpu};
use std::{
    collections::HashMap,
    fs,
    path::Path,
    sync::{
        Arc,
        atomic::{
            AtomicBool,
            Ordering::{Relaxed, SeqCst},
        },
    },
    thread,
};

const ARGUMENTS: &str = "args.txt";
/// Set by `PlayerActivity` before this library is loaded, when a person
/// started it: the two descriptors of [`session`].
const CONTROL: &str = "SATURN_CONTROL";
/// A person's save file, in the external files directory.
const SAVE: &str = "console.sav";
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

/// What lasts from one run to the next: the activity's window with the
/// surface on it, and the keys and fingers that are down.
struct Front<'a> {
    app: &'a AndroidApp,
    instance: Option<wgpu::Instance>,
    /// Whether the pictures go to the window.
    windowed: bool,
    target: Arc<Target>,
    /// The system's window, kept while a surface is on it.
    window: Option<NativeWindow>,
    keys: u32,
    fingers: HashMap<i32, u32>,
    /// Buttons held on what the activity draws over the window.
    held: u32,
    hidden: bool,
    destroyed: bool,
    /// Back was pressed and nobody has acted on it yet.
    back: bool,
    /// The same for Space, which pauses.
    space: bool,
    failure: Option<String>,
}

impl<'a> Front<'a> {
    fn new(app: &'a AndroidApp, instance: Option<wgpu::Instance>, windowed: bool) -> Self {
        Self {
            app,
            instance,
            windowed,
            target: Arc::new(Target::default()),
            window: None,
            keys: 0,
            fingers: HashMap::new(),
            held: 0,
            hidden: false,
            destroyed: false,
            back: false,
            space: false,
            failure: None,
        }
    }

    /// Wait for the activity's next events, or for a wake, and answer them.
    /// `controls` are the running machine's, or nobody's; `output` is its
    /// sound device.
    fn pump(&mut self, controls: &Controls, output: Option<&audio::Output>) {
        let app = self.app;
        app.poll_events(None, |event| {
            let PollEvent::Main(event) = event else {
                return;
            };
            match event {
                MainEvent::InitWindow { .. } => {
                    let (Some(instance), Some(native)) = (&self.instance, app.native_window())
                    else {
                        return;
                    };
                    if !self.windowed {
                        return;
                    }
                    match surface(instance, &native) {
                        Ok((surface, size)) => {
                            eprintln!(
                                "saturn: a window of {} by {}",
                                native.width(),
                                native.height()
                            );
                            self.target.replace(Some(surface), size);
                            self.window = Some(native);
                        }
                        Err(error) => self.failure = Some(error),
                    }
                }
                MainEvent::TerminateWindow { .. } => {
                    // The surface goes before its window does.
                    self.target.replace(None, None);
                    self.window = None;
                    eprintln!("saturn: the window is gone");
                }
                MainEvent::WindowResized { .. } => {
                    // A new surface on the same window: the old one is
                    // dropped first, and its size is read again.
                    if let (Some(instance), Some(native)) = (&self.instance, &self.window) {
                        self.target.replace(None, None);
                        match surface(instance, native) {
                            Ok((surface, size)) => self.target.replace(Some(surface), size),
                            Err(error) => self.failure = Some(error),
                        }
                    }
                }
                MainEvent::Pause => {
                    eprintln!("saturn: paused");
                    self.hidden = true;
                    controls.hidden.store(true, Relaxed);
                    // Fingers and keys that were down are not seen coming up.
                    self.fingers.clear();
                    (self.keys, self.held) = (0, 0);
                    controls.buttons.store(0, Relaxed);
                    controls.fast.store(false, Relaxed);
                    if let Some(Err(error)) = output.map(|output| output.play(false)) {
                        eprintln!("saturn: sound: {error}");
                    }
                }
                // Also the first event of an activity, with nothing to undo.
                MainEvent::Resume { .. } if self.hidden => {
                    eprintln!("saturn: resumed");
                    if let Some(Err(error)) = output.map(|output| output.play(true)) {
                        eprintln!("saturn: sound: {error}");
                    }
                    self.hidden = false;
                    controls.hidden.store(false, Relaxed);
                }
                MainEvent::Destroy => self.destroyed = true,
                _ => (),
            }
        });
        let size = self
            .window
            .as_ref()
            .map(|window| (window.width() as f32, window.height() as f32));
        if let Ok(mut events) = app.input_events_iter() {
            while events.next(|event| match event {
                InputEvent::KeyEvent(event) => {
                    let pressed = event.action() == KeyAction::Down;
                    match event.key_code() {
                        Keycode::Back if pressed && event.repeat_count() == 0 => self.back = true,
                        Keycode::Back => (),
                        Keycode::Space if pressed && event.repeat_count() == 0 => {
                            self.space = true;
                        }
                        Keycode::Space => (),
                        Keycode::Tab => controls.fast.store(pressed, Relaxed),
                        key if button(key) == 0 => return InputStatus::Unhandled,
                        key if pressed => self.keys |= button(key),
                        key => self.keys &= !button(key),
                    }
                    InputStatus::Handled
                }
                InputEvent::MotionEvent(event) => {
                    // A pad's stick or direction axis is a motion too, with
                    // axis values for a position and no end: it is left to
                    // the system, which turns a direction axis into
                    // direction keys.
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
                                self.fingers.insert(pointer.pointer_id(), buttons);
                            }
                        }
                        MotionAction::PointerUp => {
                            let lifted = event.pointer_at_index(event.pointer_index());
                            self.fingers.remove(&lifted.pointer_id());
                        }
                        MotionAction::Up | MotionAction::Cancel => self.fingers.clear(),
                        _ => return InputStatus::Unhandled,
                    }
                    InputStatus::Handled
                }
                _ => InputStatus::Unhandled,
            }) {}
        }
        self.press(controls);
    }

    /// Give the machine the buttons that are down now.
    fn press(&self, controls: &Controls) {
        let buttons = self
            .fingers
            .values()
            .fold(self.keys | self.held, |all, finger| all | finger);
        if controls.buttons.swap(buttons, Relaxed) != buttons {
            eprintln!("saturn: buttons {buttons:04x}");
        }
    }

    /// Before the window goes: the surface goes first, and the video thread
    /// shows no more on it.
    fn close(&mut self) {
        self.target.replace(None, None);
        self.window = None;
    }
}

/// Sets the flag and wakes the activity's thread when the board's thread
/// ends, also when it panics: the activity is not left showing a still
/// picture that nothing can end.
struct Finished(Arc<AtomicBool>, AndroidAppWaker);

impl Drop for Finished {
    fn drop(&mut self) {
        self.0.store(true, Relaxed);
        self.1.wake();
    }
}

/// Run what `args.txt` asks for until its fields are done, Back is pressed
/// or the activity is destroyed. Returns the report and where it goes.
fn play(app: &AndroidApp, directory: &Path, report: &mut String) -> Result<String, Failure> {
    // File names in the arguments are this directory's.
    std::env::set_current_dir(directory)?;
    let text = fs::read_to_string(ARGUMENTS)
        .map_err(|error| format!("{}: {error}", directory.join(ARGUMENTS).display()))?;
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
    let mut front = Front::new(app, instance.clone(), options.video == Video::Window);
    let (done, waker) = (Arc::new(AtomicBool::new(false)), app.create_waker());
    // The board reads the BIOS and the disc itself: this thread has the
    // activity's events to answer meanwhile.
    let mut start = Some({
        let (controls, done) = (controls.clone(), done.clone());
        let display = instance.map(|instance| Display {
            instance,
            target: (options.video == Video::Window).then(|| front.target.clone()),
        });
        move || {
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
    while !done.load(Relaxed) && !front.destroyed && front.failure.is_none() {
        // With a window to show, the board waits for the first one, as the
        // desktop's waits for its window.
        if (options.video != Video::Window || front.window.is_some())
            && let Some(start) = start.take()
        {
            board = Some(thread::Builder::new().name("board".into()).spawn(start)?);
        }
        front.pump(&controls, output.as_ref());
        if front.back {
            controls.quit.store(true, Relaxed);
        }
        if std::mem::take(&mut front.space) {
            controls.paused.fetch_xor(true, Relaxed);
        }
    }
    controls.quit.store(true, Relaxed);
    front.close();
    let result = match board {
        Some(board) => board.join().map_err(|_| "The board thread panicked")?,
        None => Err("The window never opened".to_string()),
    };
    if let Some(error) = front.failure.take() {
        return Err(error.into());
    }
    let Report(text) = result?;
    Ok(text)
}

/// A machine a person started from the activity's own controls.
struct Run {
    /// The page's name for this start, given back with what becomes of it.
    name: String,
    controls: Arc<Controls>,
    /// The board's thread has ended.
    done: Arc<AtomicBool>,
    /// The machine has its BIOS and disc and makes fields.
    running: Arc<AtomicBool>,
    /// The activity has been told so.
    told: bool,
    board: thread::JoinHandle<Result<(), String>>,
    /// The device's stream stays on the activity's thread.
    output: Option<audio::Output>,
}

impl Run {
    fn start(
        front: &Front,
        name: &str,
        (bios, disc, slot): (&str, Option<&str>, Cartridge),
        clock: Option<[u32; 8]>,
        volume: f32,
        paused: bool,
    ) -> Result<Self, Failure> {
        let words = [Some(bios), disc, Some("--save"), Some(SAVE)];
        let mut command = setup::parse(words.into_iter().flatten().map(String::from))?;
        command.clock = clock;
        command.cartridge = slot;
        let controls = Arc::new(Controls::default());
        controls.hidden.store(front.hidden, Relaxed);
        controls.paused.store(paused, Relaxed);
        let output = audio::Output::open(volume)
            .inspect_err(|error| eprintln!("saturn: no sound: {error}"))
            .ok();
        if front.hidden
            && let Some(Err(error)) = output.as_ref().map(|output| output.play(false))
        {
            eprintln!("saturn: sound: {error}");
        }
        let sound = output.as_ref().map(|output| output.queue.clone());
        let display = front.instance.clone().map(|instance| Display {
            instance,
            target: Some(front.target.clone()),
        });
        let (done, running) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
        );
        let board = thread::Builder::new().name("board".into()).spawn({
            let (controls, running) = (controls.clone(), running.clone());
            let (finished, waker) = (
                Finished(done.clone(), front.app.create_waker()),
                front.app.create_waker(),
            );
            move || {
                let _finished = finished;
                command
                    .machine()
                    .map_err(|error| error.to_string())
                    .and_then(|machine| {
                        // `stop` either sees this or has set `quit` before.
                        running.store(true, SeqCst);
                        if controls.quit.load(SeqCst) {
                            // Given up while it read: nothing is shown,
                            // played or saved, and a newer run's save file
                            // is not this one's to write.
                            return Ok(());
                        }
                        eprintln!("saturn: the machine is running");
                        waker.wake();
                        player::run(machine, command.options.clone(), controls, display, sound)
                            .map(|_| ())
                    })
            }
        })?;
        Ok(Self {
            name: name.to_string(),
            controls,
            done,
            running,
            told: false,
            board,
            output,
        })
    }

    /// End the machine, which writes its save file, and say how it went.
    fn stop(self) -> Result<(), String> {
        self.controls.quit.store(true, SeqCst);
        if !self.running.load(SeqCst) && !self.done.load(Relaxed) {
            // Still reading its disc, which may take long and cannot be
            // interrupted: the thread is left to find `quit` when it is
            // through, and ends there without running its machine.
            return Ok(());
        }
        match self.board.join() {
            Ok(result) => result,
            Err(_) => Err("The board thread panicked".to_string()),
        }
    }
}

/// The one answer to a `disc` line.
struct Answer(Option<(std::sync::mpsc::Sender<String>, AndroidAppWaker)>);

impl Answer {
    fn say(mut self, outcome: &str) {
        self.send(outcome);
    }

    fn send(&mut self, outcome: &str) {
        if let Some((lines, waker)) = self.0.take() {
            let _ = lines.send(format!("told disc {outcome}"));
            waker.wake();
        }
    }
}

impl Drop for Answer {
    /// Unsaid: no console was on, or the one that was has ended before its
    /// drive took the disc. The choice is what the next start uses.
    fn drop(&mut self) {
        self.send("kept");
    }
}

/// Serve the activity's own controls until it asks to quit or is destroyed.
///
/// `pipes` names two descriptors the activity made: lines of commands are
/// read from the first and lines of events written to the second. Both
/// become this function's.
///
/// Commands: `bios <file>` and `disc <file>` (nothing after the word for
/// none) name what the next `start` uses, and `disc` also changes the disc
/// of a running machine whose cover is open; `cartridge <none|memory|ram1|
/// ram4>` is what the next `start` has in its slot; `start <name>`, or `start
/// <name> <year> <month> <day> <weekday> <hour> <minute> <second>
/// <millisecond>` to set the console's clock to that local time, as the
/// browser player does when it starts a console (the name is the page's
/// and comes back with the events of that start); `stop`; `cover
/// open|closed`; `pause on|off`; `buttons <hex>`; `volume <0..1>`; `view
/// <left> <top> <width> <height>` in the window's pixels, or `view` alone;
/// `quit`.
///
/// Events: `ready`; `running <name>`; `stopped <name>`, with the error
/// after it if there was one; for every `disc` one of `disc kept` where no
/// console is on or the one that was has ended meanwhile, `disc ready`
/// when the drive took the change, `disc refused` when its cover was
/// closed, and `disc failed <error>` when the file could not be read;
/// `problem <text>`; `back` and `space` for those
/// keys, which the page acts on.
fn session(app: &AndroidApp, directory: &Path, pipes: &str) -> Result<(), Failure> {
    use std::{
        io::{BufRead, BufReader, Write},
        os::fd::FromRawFd,
        sync::mpsc,
    };
    // The save file's name is this directory's.
    std::env::set_current_dir(directory)?;
    let (commands, events) = pipes
        .split_once(',')
        .and_then(|(commands, events)| {
            Some((commands.parse::<u16>().ok()?, events.parse::<u16>().ok()?))
        })
        .ok_or_else(|| format!("{CONTROL} is not two descriptors: {pipes}"))?;
    // SAFETY: the activity made these two for this library and has let go
    // of them (`PlayerActivity`): nothing else closes or uses them.
    let (commands, mut events) = unsafe {
        (
            fs::File::from_raw_fd(commands.into()),
            fs::File::from_raw_fd(events.into()),
        )
    };
    let mut tell = move |text: &str| {
        // One line an event.
        let line = text.replace(['\n', '\r'], " ") + "\n";
        if let Err(error) = events.write_all(line.as_bytes()) {
            eprintln!("saturn: the activity is not listening: {error}");
        }
    };
    let (lines, received) = mpsc::channel::<String>();
    thread::Builder::new().name("commands".into()).spawn({
        let (lines, waker) = (lines.clone(), app.create_waker());
        move || {
            for line in BufReader::new(commands).lines().map_while(Result::ok) {
                if lines.send(line).is_err() {
                    return;
                }
                waker.wake();
            }
            // The activity has closed its end.
            let _ = lines.send("quit".to_string());
            waker.wake();
        }
    })?;
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let mut front = Front::new(app, Some(instance), true);
    let nobody = Controls::default();
    let (mut bios, mut disc) = (None::<String>, None::<String>);
    let (mut volume, mut paused) = (1.0f32, false);
    // The thread that reads the disc last put into a running console.
    let mut reading: Option<thread::JoinHandle<()>> = None;
    let mut slot = Cartridge::None;
    let mut run: Option<Run> = None;
    let keep_on = |on: bool| {
        let (set, clear) = if on {
            (
                WindowManagerFlags::KEEP_SCREEN_ON,
                WindowManagerFlags::empty(),
            )
        } else {
            (
                WindowManagerFlags::empty(),
                WindowManagerFlags::KEEP_SCREEN_ON,
            )
        };
        app.set_window_flags(set, clear);
    };
    tell("ready");
    let mut quit = false;
    while !quit {
        {
            let controls = run.as_ref().map_or(&nobody, |run| &*run.controls);
            front.pump(controls, run.as_ref().and_then(|run| run.output.as_ref()));
        }
        if front.destroyed {
            break;
        }
        if let Some(error) = front.failure.take() {
            tell(&format!("problem {error}"));
        }
        if std::mem::take(&mut front.back) {
            tell("back");
        }
        if std::mem::take(&mut front.space) {
            tell("space");
        }
        for line in received.try_iter() {
            let (word, rest) = line.split_once(' ').unwrap_or((&line, ""));
            let rest = rest.trim();
            match word {
                "bios" => bios = (!rest.is_empty()).then(|| rest.to_string()),
                "disc" => {
                    disc = (!rest.is_empty()).then(|| rest.to_string());
                    // Every `disc` gets one answer, which the page waits
                    // for: dropped unsaid, as here where no console is
                    // on, it says `kept`.
                    let answer = Answer(Some((lines.clone(), app.create_waker())));
                    if let Some(run) = &run {
                        // Read beside the machine, which goes on meanwhile,
                        // and after the disc chosen before this one: the
                        // drive gets them in the order they were chosen.
                        let (name, controls) = (disc.clone(), run.controls.clone());
                        let before = reading.take();
                        let read = move || {
                            if let Some(before) = before {
                                let _ = before.join();
                            }
                            if controls.quit.load(Relaxed) {
                                // Its console has ended while it waited:
                                // nothing is read for it.
                                return;
                            }
                            match name.as_deref().map(setup::media).transpose() {
                                // The board answers, also while paused. A
                                // board that has ended drops the answer.
                                Ok(media) => {
                                    let taken = Box::new(move |taken: bool| {
                                        answer.say(if taken { "ready" } else { "refused" })
                                    });
                                    controls.live.lock().unwrap().push(Live::Disc(media, taken));
                                }
                                // A console that has ended meanwhile has no
                                // drive to tell of, and the file may no
                                // longer be the one chosen.
                                Err(_) if controls.quit.load(Relaxed) => (),
                                Err(error) => answer.say(&format!("failed {error}")),
                            }
                        };
                        reading = Some(thread::Builder::new().name("disc".into()).spawn(read)?);
                    }
                }
                // What a helper thread has to say to the activity.
                "told" => tell(rest),
                "cartridge" => match setup::cartridge(rest) {
                    Some(kind) => slot = kind,
                    None => eprintln!("saturn: unknown cartridge: {rest}"),
                },
                "cover" => {
                    if let Some(run) = &run {
                        let open = rest == "open";
                        run.controls.live.lock().unwrap().push(Live::Cover(open));
                    }
                }
                "start" => {
                    if let Some(run) = run.take()
                        && let Err(error) = run.stop()
                    {
                        eprintln!("saturn: the run before ended with: {error}");
                    }
                    let (name, rest) = rest.split_once(' ').unwrap_or((rest, ""));
                    let Some(bios) = &bios else {
                        keep_on(false);
                        tell(&format!("stopped {name} No BIOS was chosen"));
                        continue;
                    };
                    // The local date and time, as `Machine::smpc_rtc_snapshot`
                    // takes them.
                    let clock: Vec<u32> = rest
                        .split_whitespace()
                        .filter_map(|part| part.parse().ok())
                        .collect();
                    let clock = <[u32; 8]>::try_from(clock).ok();
                    let media = (bios.as_str(), disc.as_deref(), slot);
                    match Run::start(&front, name, media, clock, volume, paused) {
                        Ok(started) => {
                            run = Some(started);
                            keep_on(true);
                        }
                        Err(error) => {
                            keep_on(false);
                            tell(&format!("stopped {name} {error}"));
                        }
                    }
                }
                "stop" => {
                    if let Some(run) = run.take() {
                        keep_on(false);
                        let name = run.name.clone();
                        match run.stop() {
                            Ok(()) => tell(&format!("stopped {name}")),
                            Err(error) => tell(&format!("stopped {name} {error}")),
                        }
                    }
                }
                "pause" => {
                    paused = rest == "on";
                    if let Some(run) = &run {
                        run.controls.paused.store(paused, Relaxed);
                    }
                }
                "buttons" => {
                    front.held = u32::from_str_radix(rest, 16).unwrap_or(0) & 0x1fff;
                    if let Some(run) = &run {
                        front.press(&run.controls);
                    }
                }
                "volume" => {
                    volume = rest.parse().unwrap_or(volume).clamp(0.0, 1.0);
                    if let Some(output) = run.as_ref().and_then(|run| run.output.as_ref()) {
                        output.set_volume(volume);
                    }
                }
                "view" => {
                    let parts: Vec<u32> = rest
                        .split_whitespace()
                        .filter_map(|part| part.parse().ok())
                        .collect();
                    front.target.place(<[u32; 4]>::try_from(parts).ok());
                }
                "quit" => quit = true,
                _ => eprintln!("saturn: unknown command: {line}"),
            }
        }
        if let Some(current) = &mut run {
            if current.running.load(Relaxed) && !current.told {
                current.told = true;
                tell(&format!("running {}", current.name));
            }
            // It ended by itself: the machine or a thread of it failed.
            if current.done.load(Relaxed)
                && let Some(ended) = run.take()
            {
                keep_on(false);
                let name = ended.name.clone();
                match ended.stop() {
                    Ok(()) => tell(&format!("stopped {name}")),
                    Err(error) => tell(&format!("stopped {name} {error}")),
                }
            }
        }
    }
    if let Some(run) = run.take()
        && let Err(error) = run.stop()
    {
        eprintln!("saturn: {error}");
    }
    front.close();
    Ok(())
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
    if let Ok(pipes) = std::env::var(CONTROL) {
        if let Err(error) = session(&app, &directory, &pipes) {
            eprintln!("saturn: failed: {error}");
        }
        return;
    }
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

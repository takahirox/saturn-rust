//! A desktop player with the browser player's thread layout.
//!
//! ```text
//! saturn-native <bios> <disc.cue|disc.chd|disc.iso> [options]
//! ```
//!
//! Keys, as in the browser player: arrows, Z X C (A B C), A S D (X Y Z),
//! Q W (L R), Enter (Start). Space pauses, Tab held runs unpaced.
//!
//! `--save <file>` keeps the console's backup memory and clock in that file;
//! without it nothing is stored and the console starts new every time.
//!
//! Options for measurements:
//!
//! ```text
//! --route <file>        lines of "<field> <hex button mask>", replacing the keyboard
//! --fields <n>          stop after n fields and print a report
//! --measure-from <n>    the report's window starts at field n
//! --unpaced             as fast as the board runs
//! --owner thread|inline|local
//! --video window|offscreen|none
//! --digest              digest every field's video commands and sound
//! --spin <microseconds> spin this long before each field's deadline (default 0)
//! --no-deadlines        leave the board thread in the ordinary scheduling class
//! --hold-spin <microseconds> spin this long for the owner's answer (default 50)
//! --timed               the timed SH-2 tier instead of the lean one
//! --immediate           present without waiting for the display's refresh
//! --mute                no sound device
//! --volume <0..1>       scale the sound; 0 keeps the device open and silent
//! --report <file>       write the report there instead of standard output
//! ```
mod audio;
mod player;

use player::{Controls, Display, Options, Owner, Report, Video};
use saturn_rust::{Boot, Machine, gpu::wgpu, media::Media};
use std::{
    env, fs,
    path::Path,
    sync::{Arc, atomic::Ordering::Relaxed},
    thread::{self, JoinHandle},
    time::Duration,
};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{ElementState, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy},
    keyboard::{KeyCode, PhysicalKey},
    window::{Window, WindowId},
};

type Failure = Box<dyn std::error::Error>;

fn media(path: &str) -> Result<Media, Failure> {
    let kind = Path::new(path)
        .extension()
        .map(|kind| kind.to_string_lossy().to_ascii_lowercase());
    if kind.as_deref() == Some("chd") {
        return Ok(Media::chd_owned(fs::read(path)?)?);
    }
    if kind.as_deref() != Some("cue") {
        return Ok(Media::iso_owned(fs::read(path)?)?);
    }
    let cue = fs::read_to_string(path)?;
    let names: Vec<&str> = cue
        .lines()
        .filter_map(|line| line.trim().strip_prefix("FILE \""))
        .filter_map(|rest| rest.split('"').next())
        .collect();
    let directory = Path::new(path).parent().unwrap_or(Path::new("."));
    let (mut bytes, mut ranges) = (Vec::new(), Vec::new());
    for name in names {
        let file = fs::read(directory.join(name))?;
        ranges.push((name, bytes.len()..bytes.len() + file.len()));
        bytes.extend_from_slice(&file);
    }
    Ok(Media::cue_owned(&cue, &ranges, bytes)?)
}

fn route(path: &str) -> Result<Vec<(u64, u16)>, Failure> {
    let mut route = Vec::new();
    for line in fs::read_to_string(path)?.lines() {
        let mut words = line.split_whitespace();
        if let (Some(field), Some(mask)) = (words.next(), words.next()) {
            route.push((field.parse()?, u16::from_str_radix(mask, 16)?));
        }
    }
    Ok(route)
}

fn button(key: KeyCode) -> u32 {
    match key {
        KeyCode::ArrowUp => 1,
        KeyCode::ArrowDown => 2,
        KeyCode::ArrowLeft => 4,
        KeyCode::ArrowRight => 8,
        KeyCode::KeyX => 16,
        KeyCode::KeyC => 32,
        KeyCode::KeyZ => 64,
        KeyCode::Enter => 128,
        KeyCode::KeyD => 256,
        KeyCode::KeyS => 512,
        KeyCode::KeyA => 1024,
        KeyCode::KeyQ => 2048,
        KeyCode::KeyW => 4096,
        _ => 0,
    }
}

struct App {
    /// Until the window exists.
    pending: Option<(Machine, Options, Option<Arc<audio::Queue>>)>,
    controls: Arc<Controls>,
    proxy: EventLoopProxy<()>,
    window: Option<Arc<Window>>,
    board: Option<JoinHandle<Result<Report, String>>>,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let Some((machine, options, sound)) = self.pending.take() else {
            return;
        };
        let attributes = Window::default_attributes()
            .with_title("Saturn")
            .with_inner_size(LogicalSize::new(704.0, 528.0));
        let window = Arc::new(event_loop.create_window(attributes).expect("a window"));
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let surface = instance.create_surface(window.clone()).expect("a surface");
        self.window = Some(window);
        let display = Display {
            instance,
            surface: Some(surface),
        };
        let (controls, proxy) = (self.controls.clone(), self.proxy.clone());
        self.board = Some(
            thread::Builder::new()
                .name("board".into())
                .spawn(move || {
                    let report = player::run(machine, options, controls, Some(display), sound);
                    let _ = proxy.send_event(());
                    report
                })
                .unwrap(),
        );
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, _: ()) {
        event_loop.exit();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                self.controls.quit.store(true, Relaxed);
                event_loop.exit();
            }
            WindowEvent::Focused(false) => {
                // Key releases do not arrive while another window has them.
                self.controls.buttons.store(0, Relaxed);
                self.controls.fast.store(false, Relaxed);
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(key) = event.physical_key else {
                    return;
                };
                let pressed = event.state == ElementState::Pressed;
                match key {
                    KeyCode::Space if pressed && !event.repeat => {
                        self.controls.paused.fetch_xor(true, Relaxed);
                    }
                    KeyCode::Tab => self.controls.fast.store(pressed, Relaxed),
                    _ if pressed => {
                        self.controls.buttons.fetch_or(button(key), Relaxed);
                    }
                    _ => {
                        self.controls.buttons.fetch_and(!button(key), Relaxed);
                    }
                }
            }
            _ => (),
        }
    }
}

fn main() -> Result<(), Failure> {
    let mut arguments = env::args().skip(1);
    let mut paths = Vec::new();
    let mut options = Options {
        owner: Owner::Thread,
        video: Video::Window,
        paced: true,
        fields: None,
        measure_from: 0,
        route: Vec::new(),
        digest: false,
        spin: Duration::ZERO,
        hold_spin: Duration::from_micros(50),
        immediate: false,
        deadlines: true,
        save: None,
        report: false,
    };
    let (mut lean, mut mute, mut report, mut volume) = (true, false, None, 1.0f32);
    while let Some(argument) = arguments.next() {
        let mut value = || arguments.next().ok_or(format!("{argument} needs a value"));
        match argument.as_str() {
            "--route" => options.route = route(&value()?)?,
            "--fields" => options.fields = Some(value()?.parse()?),
            "--measure-from" => options.measure_from = value()?.parse()?,
            "--unpaced" => options.paced = false,
            "--digest" => options.digest = true,
            "--timed" => lean = false,
            "--immediate" => options.immediate = true,
            "--no-deadlines" => options.deadlines = false,
            "--mute" => mute = true,
            "--volume" => {
                volume = value()?.parse()?;
                if !(0.0..=1.0).contains(&volume) {
                    return Err("--volume takes 0 to 1".into());
                }
            }
            "--spin" => options.spin = Duration::from_micros(value()?.parse()?),
            "--hold-spin" => options.hold_spin = Duration::from_micros(value()?.parse()?),
            "--report" => report = Some(value()?),
            "--save" => options.save = Some((value()?.into(), 0)),
            "--owner" => {
                options.owner = match value()?.as_str() {
                    "thread" => Owner::Thread,
                    "inline" => Owner::Inline,
                    "local" => Owner::Local,
                    other => return Err(format!("Unknown owner {other}").into()),
                }
            }
            "--video" => {
                options.video = match value()?.as_str() {
                    "window" => Video::Window,
                    "offscreen" => Video::Offscreen,
                    "none" => Video::None,
                    other => return Err(format!("Unknown video {other}").into()),
                }
            }
            _ if argument.starts_with("--") => {
                return Err(format!("Unknown option {argument}").into());
            }
            _ => paths.push(argument),
        }
    }
    let [bios, disc] = &paths[..] else {
        return Err("Usage: saturn-native <bios> <disc.cue|disc.chd|disc.iso> [options]".into());
    };
    let mut machine = Machine::new();
    if !machine.enable_video_transport(true) {
        return Err("The video transport needs a new machine".into());
    }
    if let Some((path, written)) = &mut options.save {
        *written = player::restore(&mut machine, path)?;
    }
    // Per-field times are kept for a run of a set length only.
    options.report = options.fields.is_some();
    machine.mount_media(media(disc)?);
    machine
        .reset(Boot::ExternalBios(&fs::read(bios)?))
        .map_err(|error| format!("{error:?}"))?;
    // The browser player's defaults: relaxed timing, the lean SH-2 tier.
    machine.set_fast_mode(true);
    machine.set_lean_cpu(lean);
    let controls = Arc::new(Controls::default());
    // The device's stream stays on this thread.
    let output = if mute || !options.paced {
        None
    } else {
        audio::Output::open(volume)
            .inspect_err(|error| eprintln!("No sound: {error}"))
            .ok()
    };
    let sound = output.as_ref().map(|output| output.queue.clone());
    let result = if options.video == Video::Window {
        let event_loop = EventLoop::new()?;
        let mut app = App {
            pending: Some((machine, options, sound)),
            controls,
            proxy: event_loop.create_proxy(),
            window: None,
            board: None,
        };
        event_loop.run_app(&mut app)?;
        app.controls.quit.store(true, Relaxed);
        app.board
            .take()
            .ok_or("The window never opened")?
            .join()
            .map_err(|_| "The board thread panicked")?
    } else {
        let display = (options.video == Video::Offscreen).then(|| Display {
            instance: wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle()),
            surface: None,
        });
        player::run(machine, options, controls, display, sound)
    };
    let Report(text) = result?;
    match report {
        Some(path) => fs::write(path, text)?,
        None => println!("{text}"),
    }
    Ok(())
}

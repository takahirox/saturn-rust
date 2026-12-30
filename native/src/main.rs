//! A desktop player with the browser player's thread layout.
//!
//! ```text
//! saturn-native <bios> [<disc.cue|disc.chd|disc.iso>] [options]
//! ```
//!
//! Keys, as in the browser player: arrows, Z X C (A B C), A S D (X Y Z),
//! Q W (L R), Enter (Start). Space pauses, Tab held runs unpaced.
//!
//! The options are those of `setup.rs`.
use saturn_native::{
    audio,
    player::{self, Controls, Display, Options, Report, Target, Video},
    setup::{self, Failure},
};
use saturn_rust::{Machine, gpu::wgpu};
use std::{
    env, fs,
    sync::{Arc, atomic::Ordering::Relaxed},
    thread::{self, JoinHandle},
};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{ElementState, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy},
    keyboard::{KeyCode, PhysicalKey},
    window::{Window, WindowId},
};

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
            target: Some(Target::new(surface)),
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
    let mut command = setup::parse(env::args().skip(1))?;
    let machine = command.machine()?;
    let setup::Command {
        options,
        mute,
        volume,
        report,
        ..
    } = command;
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
            target: None,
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

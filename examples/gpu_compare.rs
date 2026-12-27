//! Compose a guest's fields on this machine's graphics adapter and compare
//! each with the software renderer's, dot for dot.
//!
//! ```text
//! cargo run --release --features gpu --example gpu_compare
//! cargo run --release --features gpu --example gpu_compare -- <bios> <disc.iso|disc.chd> <fields>
//! ```
//!
//! Without arguments the guest is the generated scenes a browser player
//! verifies its adapter with. With local media it is that game: the video
//! commands of each field go to two renderers, one composing in software
//! and one leaving its lines to the adapter.
use saturn_rust::{
    Boot, Machine,
    bus::video_queue::Renderer,
    gpu::{self, wgpu},
    media::Media,
};
use std::{env, fs, time::Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arguments: Vec<_> = env::args().skip(1).collect();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let mut compositor = pollster::block_on(gpu::Compositor::new(&instance, None))?;
    println!("adapter: {}", compositor.description());
    let [bios, disc, fields] = &arguments[..] else {
        let coverage = pollster::block_on(gpu::probe::verify(&mut compositor, 0..200))?;
        println!("generated scenes agree: {coverage:?}");
        return Ok(());
    };
    let bytes = fs::read(disc)?;
    let media = if disc.ends_with(".chd") {
        Media::chd_owned(bytes)?
    } else {
        Media::iso_owned(bytes)?
    };
    let mut machine = Machine::new();
    assert!(machine.enable_video_transport(true));
    machine.mount_media(media);
    machine.reset(Boot::ExternalBios(&fs::read(bios)?))?;
    let mut software = Renderer::default();
    let mut captured = Renderer::default();
    captured.capture_fields(true);
    let (mut composed, mut kept, mut different) = (0u64, 0u64, 0u64);
    let (mut software_time, mut capture_time, mut submit_time) = (0.0, 0.0, 0.0);
    let fields: u64 = fields.parse()?;
    for _ in 0..fields {
        machine.advance_video_field()?;
        machine.drain_audio(1 << 20);
        let chunks = machine.take_video_chunks();
        let start = Instant::now();
        for chunk in &chunks {
            software.replay_bytes(chunk)?;
        }
        software_time += start.elapsed().as_secs_f64();
        let start = Instant::now();
        for chunk in &chunks {
            captured.replay_bytes(chunk)?;
        }
        capture_time += start.elapsed().as_secs_f64();
        let start = Instant::now();
        let mut any = false;
        while let Some(field) = captured.take_captured_field() {
            compositor.compose(&field);
            for row in &field.rows {
                match row & 3 {
                    1 => composed += 1,
                    2 => kept += 1,
                    _ => (),
                }
            }
            any = true;
        }
        submit_time += start.elapsed().as_secs_f64();
        if any && let Ok(expected) = software.framebuffer() {
            different += u64::from(pollster::block_on(compositor.read())? != expected);
        }
    }
    if let Some(error) = compositor.error() {
        return Err(error.into());
    }
    let each = |seconds: f64| seconds * 1e3 / fields as f64;
    println!(
        "{fields} fields, {different} differ; lines on the adapter {composed}, in software {kept}; \
         per field: software renderer {:.3} ms, capture {:.3} ms, submission {:.3} ms",
        each(software_time),
        each(capture_time),
        each(submit_time)
    );
    if different != 0 {
        return Err("the adapter's frames differ from the software renderer's".into());
    }
    Ok(())
}

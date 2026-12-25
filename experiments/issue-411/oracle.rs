// Independent native execution without either remote owner.
use saturn_rust::{Boot, Machine};
use std::{fs, time::Instant};

fn main() {
    for name in [
        "cpu",
        "av",
        "poll",
        "sh7604",
        "slave-raster",
        "dual-sh2",
        "scsp-dma",
        "video-writes",
    ] {
        let rom = fs::read(format!("target/411/{name}.bin")).unwrap();
        for (lean, fast) in [(true, true), (false, true), (false, false)] {
            let mut m = Machine::new();
            m.set_fast_mode(fast);
            m.set_lean_cpu(lean);
            m.reset(Boot::ExternalBios(&rom)).unwrap();
            let mut output = Vec::new();
            let start = Instant::now();
            for _ in 0..6 {
                m.advance_video_field().unwrap();
                output.extend(m.clocks().to_le_bytes());
                for state in [m.cpu_state(), m.slave_state()] {
                    output.extend(state.r.into_iter().flat_map(u32::to_le_bytes));
                    output.extend(state.pc.to_le_bytes());
                }
                output.extend(m.framebuffer().unwrap());
                output.extend(m.drain_audio(8192).into_iter().flat_map(i16::to_le_bytes));
            }
            println!("{name} {lean} {fast} {:?}", start.elapsed());
            fs::write(format!("target/411/{name}-{lean}-{fast}.ref"), output).unwrap();
        }
    }
}

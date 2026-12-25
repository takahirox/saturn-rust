use saturn_rust::{Boot, Machine};
use sha2::{Digest, Sha256};
use std::time::Instant;
fn main() {
    let mut args = std::env::args().skip(1);
    let warm: usize = args.next().unwrap().parse().unwrap();
    let count: usize = args.next().unwrap().parse().unwrap();
    for path in args {
        let rom = std::fs::read(&path).unwrap();
        let mut m = Machine::new();
        m.reset(Boot::ExternalBios(&rom)).unwrap();
        m.set_fast_mode(true);
        let mut times = Vec::new();
        let mut hash = Sha256::new();
        for i in 0..warm + count {
            if i == warm {
                // reset counters
            }
            let start = Instant::now();
            m.advance_frame().unwrap();
            let pcm = m.drain_audio(4096);
            let pixels = m.framebuffer().unwrap();
            if i >= warm {
                times.push(start.elapsed().as_secs_f64() * 1000.);
            }
            for v in pcm {
                hash.update(v.to_le_bytes());
            }
            hash.update(pixels);
        }
        // print counters
        hash.update(m.save_state().unwrap());
        times.sort_by(f64::total_cmp);
        println!(
            "{} {:.2} {:.3} {:.3} {:.3} {} {} {} {:x}",
            path,
            count as f64 * 1000. / times.iter().sum::<f64>(),
            times[count / 2],
            times[count * 95 / 100],
            times[count * 99 / 100],
            m.clocks(),
            m.cpu_state().instructions,
            m.slave_state().instructions,
            hash.finalize()
        );
    }
}

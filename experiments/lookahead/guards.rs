// Included only by the experimental native test build.
#[test]
fn window_boundaries() {
    use crate::Boot;
    use crate::bus::Memory;
    let rom = include_bytes!("../../lookahead.bin");
    let [mut reference, mut parallel] = [0, 2].map(|mode| {
        let mut m = Machine::new();
        m.reset(Boot::ExternalBios(rom)).unwrap();
        m.set_fast_mode(true);
        m.look_mode(mode);
        m.advance_frame().unwrap();
        m
    });
    let equal = |a: &Machine, b: &Machine| {
        assert!(a.cpu == b.cpu && a.slave == b.slave);
        assert_eq!(a.fast.time, b.fast.time);
        assert!(a.save_state().unwrap() == b.save_state().unwrap());
    };
    equal(&reference, &parallel);
    let stats = parallel.look_counts();
    assert!(stats[2] > 0 && stats[10] == 0);
    assert!(stats[13..19].iter().filter(|&&n| n > 0).count() >= 2);
    // A pending unmaskable input invalidates admission even for mask 15.
    for m in [&mut reference, &mut parallel] {
        m.request_nmi();
        assert!(m.plan().is_none());
        m.advance_frame().unwrap();
    }
    equal(&reference, &parallel);
    for m in [&mut reference, &mut parallel] {
        m.reset(Boot::ExternalBios(rom)).unwrap();
        assert!(m.plan().is_none());
        m.advance_frame().unwrap();
        // A cold instruction cache must be refilled by the serial scheduler.
        m.bus
            .for_cpu(Processor::Slave)
            .write8(crate::cache::CCR, 17)
            .unwrap();
        m.fast.time = [m.bus.main_clocks; 2];
        assert!(m.plan().is_none());
        m.advance_frame().unwrap();
    }
    equal(&reference, &parallel);
}

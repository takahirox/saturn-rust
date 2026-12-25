// Include inside fast::optimistic::tests in disposable native copies only.
#[test]
fn transport_cost() {
    use bincode::Options;
    use std::hint::black_box;
    use std::time::{Duration, Instant};

    fn average(mut f: impl FnMut()) -> u128 {
        for _ in 0..100 {
            f();
        }
        let start = Instant::now();
        for _ in 0..2000 {
            f();
        }
        start.elapsed().as_nanos() / 2000
    }

    for (store, lean) in [(false, true), (true, true), (false, false)] {
        let m = warm(store, lean);
        let (requests, replies) = port::hold_worker();
        optimistic(true);
        let mut w = Window::new();
        w.start(&m, 768);
        let request = requests.recv().unwrap();
        let reply = crate::bus::optimistic::speculate(&request);
        let compact = counters().len() == 40;
        let decode = || -> Vec<Delta> {
            if compact {
                bincode::options().deserialize(&reply[32..]).unwrap()
            } else {
                bincode::deserialize(&reply).unwrap()
            }
        };
        let records = decode();
        assert_eq!(records.len(), BATCH);
        let encode = || {
            if compact {
                let mut buf = reply[..32].to_vec();
                bincode::options()
                    .serialize_into(&mut buf, &records)
                    .unwrap();
                buf
            } else {
                bincode::serialize(&records).unwrap()
            }
        };
        assert_eq!(reply, encode());
        let checkpoint = average(|| {
            black_box(m.bus.checkpoint(&m.slave, m.fast.time[1], 768, lean));
        });
        let copy = average(|| {
            black_box(black_box(&reply).clone());
        });
        let encode_ns = average(|| {
            black_box(encode());
        });
        let decode_ns = average(|| {
            black_box(decode());
        });
        let bytes = reply.len();
        // Withhold an actual reply until 10 ms after the owner's signal.
        let (tx, rx) = std::sync::mpsc::sync_channel(0);
        let worker = std::thread::spawn(move || {
            rx.recv().unwrap();
            std::thread::sleep(Duration::from_millis(10));
            replies.send(reply).unwrap();
        });
        tx.send(()).unwrap();
        let start = Instant::now();
        w.discard();
        let discard_ns = start.elapsed().as_nanos();
        worker.join().unwrap();
        // Drain the isolated test receipt before replacing the test pipe.
        flush_test_receipt(&mut w);
        println!(
            "COST compact={compact} store={store} lean={lean} request={} reply={bytes} checkpoint={checkpoint} copy={copy} encode={encode_ns} decode={decode_ns} discard={discard_ns}",
            request.len()
        );
    }
}

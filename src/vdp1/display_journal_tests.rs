use super::*;

#[test]
fn display_journal_coalesces_front_erase_and_snapshots_new_front_after_swap() {
    let mut v = Vdp1::default();
    v.enable_display_journal(true);
    for (offset, value) in [(6, 0xABCD), (8, 0), (10, 0x200)] {
        v.write16(REGISTERS + offset, value).unwrap();
    }
    v.vblank_out();
    v.erase_display_line(0, 320);
    let patches = v.take_display_journal();
    assert_eq!(
        patches.len(),
        1,
        "contiguous erase uses one owned byte span"
    );
    assert_eq!(patches[0].offset, 0);
    assert_eq!(patches[0].bytes, [0xAB, 0xCD].repeat(8));
    assert_eq!(&v.display_surface().bytes[..16], patches[0].bytes);
    // CPU writes address the current draw buffer. The consumer needs these
    // bytes when it becomes the front, not at the time of this CPU write.
    v.draw_buffer_mut()[..2].copy_from_slice(&0x1234u16.to_be_bytes());
    assert!(v.take_display_journal().is_empty());
    v.vblank_out();
    assert_eq!(&v.display_surface().bytes[..2], &[0x12, 0x34]);
    assert!(v.take_display_journal().is_empty());
}

#[test]
fn display_journal_retains_pixel_completion_time_and_captured_buffer_across_swap() {
    let mut v = Vdp1 {
        pending_pixel: Some(PendingPixel {
            buffer: 0,
            address: 0,
            color: Some(0x801F),
            clocks: 5,
        }),
        running: true,
        ..Vdp1::default()
    };
    v.vblank_out(); // The accepted pixel's buffer is now displayed.
    v.enable_display_journal(true);
    v.advance(4).unwrap();
    assert_eq!(v.display_pixel(0, 0), 0);
    assert!(v.take_display_journal().is_empty());
    v.advance(1).unwrap();
    let patches = v.take_display_journal();
    assert_eq!(v.display_pixel(0, 0), 0x801F);
    assert_eq!(patches.len(), 1);
    assert_eq!(patches[0].offset, 0);
    assert_eq!(patches[0].bytes, [0x80, 0x1F]);
    // A subsequent write captured on the other buffer is not a front change.
    v.pending_pixel = Some(PendingPixel {
        buffer: v.draw,
        address: 0,
        color: Some(0x83E0),
        clocks: 1,
    });
    v.advance(1).unwrap();
    assert!(v.take_display_journal().is_empty());
    assert_eq!(v.display_pixel(0, 0), 0x801F);
    v.vblank_out();
    assert_eq!(v.display_pixel(0, 0), 0x83E0);
}

#[test]
fn display_journal_reads_each_marked_byte_once_from_the_front_in_offset_order() {
    // Random overlapping front writes of every recorded width. Applying the
    // drained runs to the consumer's copy must reproduce the front, and the
    // runs must cover exactly the marked bytes.
    let mut seed = 0x2545_F491u32;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize
    };
    let mut v = Vdp1::default();
    v.enable_display_journal(true);
    let mut copy = v.display_surface().bytes;
    for round in 0..200 {
        let mut marked = vec![false; BUFFER_SIZE];
        for _ in 0..next() % 300 {
            let width = [1, 2, 2, 64, 70, 700][next() % 6];
            // Include the last byte and the final bitmap word.
            let offset = next() % (BUFFER_SIZE - width + 1);
            let front = v.draw ^ 1;
            for byte in &mut v.buffers[front][offset..offset + width] {
                *byte = next() as u8;
            }
            v.record_display_write(front, offset, width);
            marked[offset..offset + width].fill(true);
            // Writes to the drawing buffer are not front changes.
            let back = v.draw;
            v.buffers[back][offset] ^= 0xFF;
            v.record_display_write(back, offset, 1);
        }

        let patches = v.take_display_journal();
        let mut end = 0;
        for (i, patch) in patches.iter().enumerate() {
            assert!(
                i == 0 || patch.offset > end,
                "round {round}: maximal ascending runs"
            );
            end = patch.offset + patch.bytes.len();
            assert!(
                marked[patch.offset..end].iter().all(|m| *m),
                "round {round}"
            );
            copy[patch.offset..end].copy_from_slice(&patch.bytes);
        }
        let covered: usize = patches.iter().map(|p| p.bytes.len()).sum();
        assert_eq!(
            covered,
            marked.iter().filter(|m| **m).count(),
            "round {round}"
        );
        assert!(copy == v.display_surface().bytes, "round {round}");
    }
    assert!(v.take_display_journal().is_empty());
}

#[test]
fn display_journal_reads_pending_front_changes_before_a_swap_replaces_the_front() {
    let mut v = Vdp1::default();
    v.enable_display_journal(true);
    let front = v.draw ^ 1;
    v.buffers[front][10..12].copy_from_slice(&[0x12, 0x34]);
    v.record_display_write(front, 10, 2);
    // The other buffer becomes the front while the change is still marked.
    v.buffers[front ^ 1][10..12].copy_from_slice(&[0x56, 0x78]);
    v.vblank_out();
    assert_eq!(v.display_pixel(5, 0), 0x5678);
    // A later change to the new front follows the replaced front's bytes.
    v.write_front(10, &[0x9A, 0xBC]);
    let patches = v.take_display_journal();
    assert_eq!(patches.len(), 2);
    assert_eq!(patches[0].offset, 10);
    assert_eq!(
        patches[0].bytes,
        [0x12, 0x34],
        "bytes of the replaced front"
    );
    assert_eq!(patches[1].offset, 10);
    assert_eq!(patches[1].bytes, [0x9A, 0xBC]);
    assert!(v.take_display_journal().is_empty());
}

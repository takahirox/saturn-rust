//! Which rows of a double-density frame the completed field wrote.
use super::*;

fn field(v: &mut Vdp2, odd: bool, colour: u16) {
    v.vram[0..2].copy_from_slice(&colour.to_be_bytes());
    v.scan_field(odd, odd);
    let sprites = Vdp1::default();
    for line in 0..224 {
        v.begin_scanline(line);
        v.scanline(&sprites, line);
    }
    v.finish_field();
}
fn rows(v: &Vdp2) -> Vec<[u8; 3]> {
    let (width, height) = v.output_dimensions();
    let frame = v.scanout(&Vdp1::default()).unwrap();
    (0..height)
        .map(|y| frame[y * width * 4..y * width * 4 + 3].try_into().unwrap())
        .collect()
}

#[test]
fn a_double_density_field_reports_the_rows_it_wrote_and_other_modes_none() {
    const RED: [u8; 3] = [255, 0, 0];
    const BLUE: [u8; 3] = [0, 0, 255];
    let mut v = Vdp2::default();
    assert_eq!(v.completed_field_rows(), None);
    // Display on, double-density interlace: the back screen alone.
    v.write16(VDP2, 0x80C0).unwrap();
    field(&mut v, true, 0x801F);
    assert_eq!(v.output_dimensions(), (320, 448));
    assert_eq!(v.completed_field_rows(), Some(0));
    field(&mut v, false, 0xFC00);
    assert_eq!(v.completed_field_rows(), Some(1));
    // The frame holds both fields: the rows reported are the later one's.
    for (y, row) in rows(&v).into_iter().enumerate() {
        assert_eq!(row, if y & 1 == 1 { BLUE } else { RED }, "row {y}");
    }
    field(&mut v, true, 0xFC00);
    assert_eq!(v.completed_field_rows(), Some(0));
    assert!(rows(&v).into_iter().all(|row| row == BLUE));
    // Single-density interlace and progressive frames have no older rows.
    for mode in [0x8080, 0x8000] {
        v.write16(VDP2, mode).unwrap();
        field(&mut v, false, 0x801F);
        assert_eq!(v.output_dimensions(), (320, 224));
        assert_eq!(v.completed_field_rows(), None, "mode {mode:04x}");
    }
}

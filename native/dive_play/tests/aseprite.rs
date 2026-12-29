//! A real Aseprite file (tests/data/test.aseprite, made by Aseprite from a script: 3 frames, a
//! layer at half opacity, a hidden layer, a see-through frame, two tags) read by our reader gives
//! the same pixels as Aseprite's own export of it (tests/data/sheet.png).

use dive_play::aseprite;

fn png(path: &std::path::Path) -> ([usize; 2], Vec<u8>) {
    let mut dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()));
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut r = dec.read_info().unwrap();
    let mut buf = vec![0; r.output_buffer_size().unwrap()];
    let info = r.next_frame(&mut buf).unwrap();
    let px = &buf[..info.buffer_size()];
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => px.to_vec(),
        png::ColorType::Rgb => px.chunks(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        other => panic!("{other:?}"),
    };
    ([info.width as usize, info.height as usize], rgba)
}

#[test]
fn our_reading_matches_aseprites_own_export() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    let a = aseprite::load(&dir.join("test.aseprite")).unwrap();
    assert_eq!((a.size, a.frames.len(), a.durations.clone()), ([8, 8], 3, vec![100, 50, 50]));
    let (size, ours) = a.sheet();
    let (want_size, want) = png(&dir.join("sheet.png"));
    assert_eq!(size, want_size);
    for (i, (o, w)) in ours.chunks(4).zip(want.chunks(4)).enumerate() {
        // clear pixels may carry any colour; others within 1 (rounding)
        let same = (o[3] == 0 && w[3] == 0) || o.iter().zip(w).all(|(a, b)| a.abs_diff(*b) <= 1);
        assert!(same, "pixel {} of frame {}: ours {o:?}, Aseprite's {w:?}", i % 24 % 8 + (i / 24) * 8, i % 24 / 8);
    }
    assert_eq!(a.tags["all"].frames, vec![0, 1, 2]);
    assert_eq!(a.tags["tail"].frames, vec![1, 2]);
    assert_eq!(a.tags["all"].fps, 15.0);
}

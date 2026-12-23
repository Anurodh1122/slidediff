// With a shared FFmpeg, put its DLLs next to the built exe. A static build has none.
use std::{env, fs, path::PathBuf};

#[path = "src/icon.rs"]
mod icon;

/// One resource of a `.res` file: type and name are numbers.
fn entry(out: &mut Vec<u8>, kind: u16, name: u16, data: &[u8]) {
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes());
    for v in [0xffff, kind, 0xffff, name] {
        out.extend(v.to_le_bytes());
    }
    out.extend([0; 4]); // data version
    out.extend(0x1010u16.to_le_bytes());
    out.extend(0x0409u16.to_le_bytes());
    out.extend([0; 8]); // version, characteristics
    out.extend(data);
    out.resize(out.len().next_multiple_of(4), 0);
}

/// An icon image: bitmap header of twice the height, BGRA rows from the
/// bottom, then the (unused) one-bit mask.
fn image(side: usize) -> Vec<u8> {
    let mut b = Vec::new();
    for v in [40, side as u32, 2 * side as u32] {
        b.extend(v.to_le_bytes());
    }
    b.extend([1, 0, 32, 0]);
    b.extend([0; 24]);
    for row in icon::pixels(side).chunks_exact(side * 4).rev() {
        for px in row.chunks_exact(4) {
            b.extend([px[2], px[1], px[0], px[3]]);
        }
    }
    b.resize(b.len() + side.div_ceil(32) * 4 * side, 0);
    b
}

/// Puts the icon into the exe (Explorer, Start menu, "Installed apps") as a
/// hand-written compiled resource file for the MSVC linker.
fn embed_icon() {
    println!("cargo:rerun-if-changed=src/icon.rs");
    let sides = [16usize, 24, 32, 48, 256];
    let mut res = Vec::new();
    entry(&mut res, 0, 0, &[]); // every .res file starts with an empty entry
    res[14..16].fill(0);
    let mut group = vec![0, 0, 1, 0, sides.len() as u8, 0];
    for (id, side) in (1u16..).zip(sides) {
        let data = image(side);
        entry(&mut res, 3, id, &data);
        group.extend([side as u8, side as u8, 0, 0, 1, 0, 32, 0]);
        group.extend((data.len() as u32).to_le_bytes());
        group.extend(id.to_le_bytes());
    }
    entry(&mut res, 14, 1, &group);
    let file = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("icon.res");
    fs::write(&file, res).unwrap();
    println!("cargo:rustc-link-arg-bins={}", file.display());
}

fn main() {
    embed_icon();
    let ffmpeg = PathBuf::from(env::var("FFMPEG_DIR").unwrap());
    // The FFmpeg crate does not know about the libraries FFmpeg itself was built with.
    if ffmpeg.join("lib").join("dav1d.lib").exists() {
        println!("cargo::rustc-link-search=native={}", ffmpeg.join("lib").display());
        println!("cargo::rustc-link-lib=static=dav1d");
    }
    let bin = ffmpeg.join("bin");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let target = out.ancestors().nth(3).unwrap();
    let Ok(entries) = fs::read_dir(bin) else { return };
    for e in entries.flatten() {
        if e.path().extension().is_some_and(|x| x == "dll") {
            let dst = target.join(e.file_name());
            if !dst.exists() {
                fs::copy(e.path(), dst).unwrap();
            }
        }
    }
}

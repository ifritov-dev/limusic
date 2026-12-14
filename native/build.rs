//! Embed the app icon in the Windows .exe: Explorer, the taskbar and Alt-Tab read it from the
//! executable's resources, and a raw .exe (what the Windows CI artifact ships) has no installer
//! to add one. GPUI's Windows platform also loads its window-class icon from resource 1 of the
//! module at startup, so this one resource covers both.
//!
//! Hand-writes the .res the resource compiler would produce from src-tauri/icons/icon.ico
//! (one RT_ICON per image in the .ico, one RT_GROUP_ICON named 1 over them) instead of shelling
//! out to rc.exe, which is not on PATH in every shell a maintainer builds from. Pure std, so it
//! also runs when cross-checking the Windows target from another OS.

use std::path::Path;

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const MEMFLAGS: u16 = 0x0030; // MOVEABLE | PURE, as rc emits for icons

fn main() {
    println!("cargo:rerun-if-changed=../src-tauri/icons/icon.ico");
    let target = std::env::var("TARGET").unwrap_or_default();
    if !target.contains("windows-msvc") {
        return;
    }
    let exe_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    let ico_path = Path::new(&exe_dir).join("../src-tauri/icons/icon.ico");
    let ico = match std::fs::read(&ico_path) {
        Ok(b) => b,
        Err(e) => {
            println!("cargo:warning=app icon: could not read {}: {e}", ico_path.display());
            return;
        }
    };
    let Some(res) = icon_resource(&ico) else {
        println!(
            "cargo:warning=app icon: {} is not a well-formed .ico; .exe has no icon",
            ico_path.display()
        );
        return;
    };
    let out = Path::new(&std::env::var("OUT_DIR").unwrap_or_default()).join("limusic.res");
    if std::fs::write(&out, &res).is_err() {
        println!("cargo:warning=app icon: could not write {}", out.display());
        return;
    }
    println!("cargo:rustc-link-arg={}", out.display());
}

/// The .ico as a .res: entries DWORD-aligned, each a 24-byte RESOURCEHEADER
/// (data size, offset from the header to its data, type, name, flags, language 0, and two
/// zero reserved words) followed by the resource data.
fn icon_resource(ico: &[u8]) -> Option<Vec<u8>> {
    if ico.len() < 6 || u16le(ico, 2)? != 1 {
        return None;
    }
    let count = u16le(ico, 4)? as usize;
    let mut entries = Vec::with_capacity(count);
    for i in 0..count {
        let at = 6 + i * 16;
        let size = u32le(ico, at + 8)? as usize;
        let offset = u32le(ico, at + 12)? as usize;
        let image = ico.get(offset..offset.checked_add(size)?)?;
        // bWidth, bHeight, bColorCount, bReserved, wPlanes, wBitCount. In the group the
        // .ico's dwBytesInRes is followed by the image's nID instead of its file offset;
        // the length is appended afresh below, so only these 8 bytes carry over.
        entries.push((ico.get(at..at + 8)?.to_vec(), image.to_vec()));
    }
    let mut group = Vec::with_capacity(6 + count * 14);
    group.extend_from_slice(&ico[0..6]); // reserved, type = icon, count
    for (i, (header, image)) in entries.iter().enumerate() {
        group.extend_from_slice(header);
        group.extend_from_slice(&image.len().to_le_bytes()[..4]);
        group.extend_from_slice(&(i as u16 + 1).to_le_bytes()); // nID: the RT_ICON name below
    }
    let mut resources: Vec<(u16, u16, Vec<u8>)> = entries
        .iter()
        .enumerate()
        .map(|(i, (_, image))| (RT_ICON, i as u16 + 1, image.clone()))
        .collect();
    resources.push((RT_GROUP_ICON, 1, group));
    let mut res = Vec::new();
    for (ty, name, data) in &resources {
        while res.len() % 4 != 0 {
            res.push(0);
        }
        res.extend_from_slice(&(data.len() as u32).to_le_bytes());
        res.extend_from_slice(&24u32.to_le_bytes()); // OffsetToData: right after this header
        res.extend_from_slice(&ty.to_le_bytes());
        res.extend_from_slice(&name.to_le_bytes());
        res.extend_from_slice(&MEMFLAGS.to_le_bytes());
        res.extend_from_slice(&0u16.to_le_bytes()); // language: neutral
        res.extend_from_slice(&0u32.to_le_bytes()); // version hint
        res.extend_from_slice(&0u32.to_le_bytes()); // characteristics
        res.extend_from_slice(data);
    }
    Some(res)
}

fn u16le(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32le(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

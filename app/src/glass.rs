// The program's icon, from icons/Finder.ico: PNG pictures at 16 to 256 px. Used for the window and, by build.rs, for
// the program file.

pub const ICO: &[u8] = include_bytes!("../icons/Finder.ico");

/// Each picture's 16-byte entry in the ICO directory, and its PNG bytes.
pub fn images() -> impl Iterator<Item = (&'static [u8], &'static [u8])> {
    let count = usize::from(u16::from_le_bytes([ICO[4], ICO[5]]));
    ICO[6..]
        .as_chunks::<16>()
        .0
        .iter()
        .take(count)
        .filter_map(|h| {
            let size = u32::from_le_bytes([h[8], h[9], h[10], h[11]]) as usize;
            let start = u32::from_le_bytes([h[12], h[13], h[14], h[15]]) as usize;
            Some((&h[..], ICO.get(start..start.checked_add(size)?)?))
        })
}

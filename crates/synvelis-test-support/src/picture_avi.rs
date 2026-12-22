//! Tiny authored video inputs shared by parser and product rendering tests.
/// Encode one RIFF chunk with its header and even alignment.
/// # Panics
/// Panics for a payload longer than the classic 32-bit RIFF size.
#[must_use]
pub fn riff(tag: [u8; 4], v: &[u8]) -> Vec<u8> {
    let mut b = Vec::from(tag);
    b.extend(u32::try_from(v.len()).unwrap().to_le_bytes());
    b.extend(v);
    if !v.len().is_multiple_of(2) {
        b.push(0);
    }
    b
}
fn list(kind: [u8; 4], chunks: Vec<Vec<u8>>) -> Vec<u8> {
    let mut body = Vec::from(kind);
    body.extend(chunks.into_iter().flatten());
    riff(*b"LIST", &body)
}
fn words(fields: &[(usize, u32)]) -> [u8; 56] {
    let mut b = [0; 56];
    for &(i, value) in fields {
        b[i..i + 4].copy_from_slice(&value.to_le_bytes());
    }
    b
}
/// Generate a real 2×2 classic AVI; frame n is solid RGB (21+n, 7, 3).
/// # Panics
/// Panics if count exceeds 235, outside this small test fixture's color ramp.
#[must_use]
pub fn video_avi(scale: u32, rate: u32, count: u8, micros: u32, encoding: [u8; 4]) -> Vec<u8> {
    // Uncompressed 2x2 DIBs unless explicitly asking for an unsupported codec. Both raster rows have identical pixels;
    // blue and green are independent markers, red increments every frame.
    let head = words(&[
        (0, micros),
        (16, u32::from(count)),
        (24, 1),
        (32, 2),
        (36, 2),
    ]);
    let mut stream = words(&[(20, scale), (24, rate), (32, u32::from(count))]);
    stream[0..4].copy_from_slice(b"vids");
    let mut dib = words(&[(0, 40), (4, 2), (8, 2), (12, (24 << 16) | 1), (20, 16)]);
    dib[16..20].copy_from_slice(&encoding);
    let hdrl = list(
        *b"hdrl",
        vec![
            riff(*b"avih", &head),
            list(
                *b"strl",
                vec![riff(*b"strh", &stream), riff(*b"strf", &dib[..40])],
            ),
        ],
    );
    let frames = (0..count)
        .map(|n| {
            let red = 21_u8.checked_add(n).expect("fixture red fits");
            riff(*b"00db", &[3, 7, red, 3, 7, red, 0, 0].repeat(2))
        })
        .collect();
    riff(
        *b"RIFF",
        &[b"AVI ".to_vec(), hdrl, list(*b"movi", frames)].concat(),
    )
}

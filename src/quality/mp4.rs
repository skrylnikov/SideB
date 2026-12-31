// Half-second chunks of fixed 20 ms Opus packets. A complete sample table
// before mdat lets AVFoundation request byte ranges while the encoder runs.
const HZ: u32 = 48000;
const FRAME: u32 = 960;
const PRE_SKIP: u32 = 312; // libopus, application=audio, 48 kHz

fn atom(out: &mut Vec<u8>, kind: &[u8; 4], body: impl FnOnce(&mut Vec<u8>)) {
    let at = out.len();
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(kind);
    body(out);
    let len = (out.len() - at) as u32;
    out[at..at + 4].copy_from_slice(&len.to_be_bytes());
}

fn words(out: &mut Vec<u8>, values: &[u32]) {
    for v in values {
        out.extend_from_slice(&v.to_be_bytes());
    }
}

pub struct Layout {
    pub header: Vec<u8>,
    pub samples: u32,
    pub total: u64,
}

pub fn layout(seconds: f64, kbps: u16) -> Layout {
    let samples = (seconds * HZ as f64).round() as u32;
    let frames = (samples + PRE_SKIP).div_ceil(FRAME);
    let size = u32::from(kbps) * 1000 / 8 / 50;
    let payload = frames * size;
    const PER_CHUNK: u32 = 25;
    let chunks = frames.div_ceil(PER_CHUNK);
    let tail = frames % PER_CHUNK;
    let matrix = [65536, 0, 0, 0, 65536, 0, 0, 0, 1 << 30];
    let mut out = Vec::new();
    atom(&mut out, b"ftyp", |b| {
        b.extend_from_slice(b"isom\0\0\x02\0isomiso2mp41")
    });
    let mut offset = 0;
    atom(&mut out, b"moov", |b| {
        atom(b, b"mvhd", |b| {
            words(b, &[0, 0, 0, HZ, samples, 65536, 1 << 24, 0, 0]);
            words(b, &matrix);
            words(b, &[0, 0, 0, 0, 0, 0, 2]);
        });
        atom(b, b"trak", |b| {
            atom(b, b"tkhd", |b| {
                words(b, &[3, 0, 0, 1, 0, samples, 0, 0, 0, 1 << 24]);
                words(b, &matrix);
                words(b, &[0, 0]);
            });
            atom(b, b"edts", |b| {
                atom(b, b"elst", |b| words(b, &[0, 1, samples, PRE_SKIP, 65536]))
            });
            atom(b, b"mdia", |b| {
                atom(b, b"mdhd", |b| {
                    words(b, &[0, 0, 0, HZ, frames * FRAME, 0x55c40000])
                });
                atom(b, b"hdlr", |b| {
                    words(b, &[0, 0]);
                    b.extend_from_slice(b"soun");
                    words(b, &[0, 0, 0]);
                    b.extend_from_slice(b"SoundHandler\0");
                });
                atom(b, b"minf", |b| {
                    atom(b, b"smhd", |b| words(b, &[0, 0]));
                    atom(b, b"dinf", |b| {
                        atom(b, b"dref", |b| {
                            words(b, &[0, 1]);
                            atom(b, b"url ", |b| words(b, &[1]));
                        })
                    });
                    atom(b, b"stbl", |b| {
                        atom(b, b"stsd", |b| {
                            words(b, &[0, 1]);
                            atom(b, b"Opus", |b| {
                                words(b, &[0, 1, 0, 0, 0x20010, 0, HZ << 16]);
                                atom(b, b"dOps", |b| {
                                    b.extend_from_slice(&[0, 2]);
                                    b.extend_from_slice(&(PRE_SKIP as u16).to_be_bytes());
                                    words(b, &[HZ]);
                                    b.extend_from_slice(&[0, 0, 0]);
                                });
                            });
                        });
                        atom(b, b"stts", |b| words(b, &[0, 1, frames, FRAME]));
                        atom(b, b"stsc", |b| {
                            words(b, &[0, if tail == 0 { 1 } else { 2 }, 1, PER_CHUNK, 1]);
                            if tail != 0 {
                                words(b, &[chunks, tail, 1]);
                            }
                        });
                        atom(b, b"stsz", |b| words(b, &[0, size, frames]));
                        atom(b, b"stco", |b| {
                            words(b, &[0, chunks]);
                            offset = b.len();
                            b.resize(offset + chunks as usize * 4, 0);
                        });
                        // Four packets of decoder preroll after a seek (80 ms).
                        atom(b, b"sgpd", |b| {
                            words(b, &[1 << 24]);
                            b.extend_from_slice(b"roll");
                            words(b, &[2, 1]);
                            b.extend_from_slice(&(-4i16).to_be_bytes());
                        });
                        atom(b, b"sbgp", |b| {
                            words(b, &[0]);
                            b.extend_from_slice(b"roll");
                            words(b, &[2, 4, 0, frames - 4, 1]);
                        });
                    });
                });
            });
        });
    });
    words(&mut out, &[payload + 8]);
    out.extend_from_slice(b"mdat");
    let start = out.len() as u32;
    for i in 0..chunks {
        let byte = start + i * PER_CHUNK * size;
        out[offset..offset + 4].copy_from_slice(&byte.to_be_bytes());
        offset += 4;
    }
    Layout {
        header: out,
        samples,
        total: u64::from(start + payload),
    }
}

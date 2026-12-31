use super::*;
use std::ffi::{CString, c_char};

#[derive(Deserialize)]
struct Update {
    #[serde(default)]
    model: Model,
    context: Vector,
    reward: Option<f64>,
    kind: Option<String>,
    value: Option<bool>,
}
fn run(op: u32, input: &[u8]) -> serde_json::Result<Vec<u8>> {
    match op {
        0 => serde_json::to_vec(&serde_json::from_slice::<Request>(input)?.rank()),
        1 => serde_json::to_vec(&Model::default()),
        4 => serde_json::to_vec(&thresholds(serde_json::from_slice(input)?)),
        _ => {
            let mut u: Update = serde_json::from_slice(input)?;
            if op == 2 {
                return serde_json::to_vec(&u.model.score(u.context));
            }
            let signal = match u.kind {
                Some(kind) => reward(&kind, u.value),
                None => u.reward,
            };
            if let Some(r) = signal
                && (-1.0..=1.0).contains(&r)
                && u.context.iter().all(|v| (0.0..=1.0).contains(v))
                && u.context[6] == 1.
            {
                u.model.observe(u.context, r)
            }
            serde_json::to_vec(&u.model)
        }
    }
}

// Input is borrowed for this call. The caller releases the result with sb_rank_free.
#[unsafe(no_mangle)]
unsafe extern "C" fn sb_rank(op: u32, bytes: *const u8, len: usize) -> *mut c_char {
    if bytes.is_null() || len > isize::MAX as usize {
        return std::ptr::null_mut();
    }
    let input = unsafe { std::slice::from_raw_parts(bytes, len) };
    run(op, input)
        .ok()
        .and_then(|v| CString::new(v).ok())
        .map_or(std::ptr::null_mut(), CString::into_raw)
}
#[unsafe(no_mangle)]
unsafe extern "C" fn sb_rank_free(p: *mut c_char) {
    if !p.is_null() {
        drop(unsafe { CString::from_raw(p) })
    }
}
#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
extern "C" fn sb_input(len: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; len].into_boxed_slice()).cast()
}
#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
unsafe extern "C" fn sb_release(p: *mut u8, len: usize) {
    drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(p, len)) })
}

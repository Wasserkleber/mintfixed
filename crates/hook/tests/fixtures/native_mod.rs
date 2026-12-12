//! A native mod for the loader tests (`src/native_mods.rs`), built there with
//! `rustc --crate-type cdylib`; each `--cfg` makes one way a mod can be wrong.
#[no_mangle]
pub extern "C" fn mint_mod_api_version() -> u32 {
    if cfg!(bad_version) { 99 } else { 1 }
}

#[cfg(not(no_load))]
#[no_mangle]
pub extern "C" fn mint_mod_load(_api: *const u8, _mod: *const u8) -> i32 {
    if cfg!(fail_init) { 7 } else { 0 }
}

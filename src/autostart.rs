//! "Start with Windows": a value under HKCU\...\CurrentVersion\Run pointing at this exe.

use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::core::w;

const RUN_KEY: windows::core::PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const VALUE: windows::core::PCWSTR = w!("Lyrics");

/// Whether the app is set to start with Windows.
pub fn is_enabled() -> bool {
    // SAFETY: only asks whether the value exists; no buffers are passed.
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE, RRF_RT_REG_SZ, None, None, None).is_ok() }
}

/// Turn starting with Windows on (for the exe that is running now) or off.
pub fn set(enabled: bool) -> Result<(), String> {
    if enabled {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let command: Vec<u16> = format!("\"{}\"", exe.display()).encode_utf16().chain([0]).collect();
        let bytes = (command.len() * 2) as u32; // includes the terminating NUL
        // SAFETY: `command` is a NUL-terminated UTF-16 string that outlives the call.
        unsafe {
            RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE, REG_SZ.0, Some(command.as_ptr().cast()), bytes)
        }
        .ok()
        .map_err(|e| e.to_string())
    } else {
        // SAFETY: deletes one value under the current user's Run key.
        let result = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE) };
        if result.is_ok() || !is_enabled() { Ok(()) } else { result.ok().map_err(|e| e.to_string()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Touches the real HKCU Run key, so it only runs on request:
    /// `cargo test -- --ignored autostart`. Leaves the registry as it found it.
    #[test]
    #[ignore]
    fn autostart_round_trip() {
        if is_enabled() {
            return; // don't disturb a real setting
        }
        set(true).unwrap();
        assert!(is_enabled());
        set(false).unwrap();
        assert!(!is_enabled());
        set(false).unwrap(); // turning off twice is fine
    }
}

//! Windows' own sounds, played by name from the user's sound scheme (Control Panel > Sound > Sounds): what the user hears for the
//! same event in every other program, and nothing when the scheme has no sound for it.

/// The notification sound (the scheme's "Notification" event), asynchronously.
pub fn notify() {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT};
    let name = crate::wide::wide("Notification.Default");
    unsafe {
        let _ = PlaySoundW(windows::core::PCWSTR(name.as_ptr()), None, SND_ALIAS | SND_ASYNC | SND_NODEFAULT);
    }
}

/// The error sound (the scheme's "Critical Stop"), asynchronously.
pub fn error() {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT};
    let name = crate::wide::wide("SystemHand");
    unsafe {
        let _ = PlaySoundW(windows::core::PCWSTR(name.as_ptr()), None, SND_ALIAS | SND_ASYNC | SND_NODEFAULT);
    }
}

/// Windows' "Default Beep" sound (`.Default` in the user's sound scheme), routed through the System Sounds session (`SND_SYSTEM`),
/// asynchronously. This is the preview chime Windows' own volume slider plays; it stays silent when Default Beep is mapped to none
/// or when `RUSTYFILES_MUTE` is set.
pub fn default_beep() {
    if std::env::var_os("NITRO_EXPLORER_MUTE").is_some() {
        return;
    }
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT, SND_SYSTEM};
    let name = crate::wide::wide(".Default");
    unsafe {
        let _ = PlaySoundW(windows::core::PCWSTR(name.as_ptr()), None, SND_ALIAS | SND_ASYNC | SND_NODEFAULT | SND_SYSTEM);
    }
}

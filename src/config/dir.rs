use std::path::{Path, PathBuf};

/// Platform-default config directory (OS-conformant).
pub fn platform_default() -> PathBuf {
    #[cfg(target_os = "linux")]
    {
        let xdg = std::env::var("XDG_CONFIG_HOME")
            .unwrap_or_else(|_| {
                std::env::var("HOME").unwrap_or_else(|_| "/home".to_string())
                    + "/.config"
            });
        PathBuf::from(format!("{}/RustySDR", xdg))
    }
    #[cfg(target_os = "windows")]
    {
        let appdata = std::env::var("APPDATA")
            .unwrap_or_else(|_| {
                std::env::var("USERPROFILE")
                    .unwrap_or_else(|_| "C:\\Users\\user".to_string())
                    + "\\AppData\\Roaming"
            });
        PathBuf::from(format!("{}\\RustySDR", appdata))
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var("HOME")
            .unwrap_or_else(|_| "/Users/user".to_string());
        PathBuf::from(format!("{}/Library/Application Support/RustySDR", home))
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        PathBuf::from(".").join("RustySDR")
    }
}

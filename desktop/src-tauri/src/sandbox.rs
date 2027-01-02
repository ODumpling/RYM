//! Takes away what a helper does not need, before it reads a model file. Both helpers compile this file.

use std::ffi::{CString, c_char, c_int};
use std::io::ErrorKind;
use std::net::{Ipv4Addr, TcpStream};
use std::ptr;

use anyhow::{Context, Result, ensure};

/// Metal keeps the compiled GPU code in the cache folder. Without that, each start takes seconds.
const PROFILE: &str = r#"(version 1)
(allow default)
(deny network*)
(deny process-exec*)
(deny process-fork)
(deny device-microphone)
(deny device-camera)
(deny file-write*)
(allow file-write* (subpath (param "CACHE")))
(allow file-write* (literal "/dev/null"))
"#;

// Part of libSystem. Apple marks `sandbox_init` as deprecated, but offers nothing else for a
// program that is not an app. Browsers use these for their own helpers.
unsafe extern "C" {
    fn sandbox_init_with_parameters(
        profile: *const c_char,
        flags: u64,
        parameters: *const *const c_char,
        error: *mut *mut c_char,
    ) -> c_int;
    fn confstr(name: c_int, buffer: *mut c_char, length: usize) -> usize;
}

const DARWIN_USER_CACHE_DIR: c_int = 65538;

/// Fails unless the network is out of reach afterwards.
pub fn enter() -> Result<()> {
    let mut cache = vec![0u8; 1024];
    let length = unsafe {
        confstr(
            DARWIN_USER_CACHE_DIR,
            cache.as_mut_ptr().cast(),
            cache.len(),
        )
    };
    ensure!((1..=cache.len()).contains(&length), "no cache folder");
    cache.truncate(length - 1);
    // The sandbox compares real paths, and /var is a link.
    let cache = std::fs::canonicalize(String::from_utf8(cache)?)?;
    let cache = CString::new(cache.to_str().context("no cache folder")?)?;
    let profile = CString::new(PROFILE)?;
    let parameters = [c"CACHE".as_ptr(), cache.as_ptr(), ptr::null()];
    // It fails in a process that is in a sandbox already, such as a test without a network.
    unsafe {
        sandbox_init_with_parameters(
            profile.as_ptr(),
            0,
            parameters.as_ptr(),
            &mut ptr::null_mut(),
        )
    };
    let connected = TcpStream::connect((Ipv4Addr::LOCALHOST, 9));
    ensure!(
        connected.is_err_and(|error| error.kind() == ErrorKind::PermissionDenied),
        "the network is not denied"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::process::Command;

    /// The sandbox stays for all tests of this program. No other one needs what it denies.
    #[test]
    fn denies_the_network_files_and_other_programs() {
        super::enter().unwrap();
        let file = std::env::temp_dir().join("rym-sandbox-test");
        assert!(fs::write(file, "text").is_err());
        assert!(Command::new("/usr/bin/true").status().is_err());
    }
}

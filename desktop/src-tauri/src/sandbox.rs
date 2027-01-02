//! Takes away what a helper does not need, before it reads a model file. Both helpers compile this file.

use std::io::ErrorKind;
use std::net::{Ipv4Addr, TcpStream};

use anyhow::{Result, ensure};

#[cfg_attr(target_os = "linux", path = "sandbox/linux.rs")]
#[cfg_attr(target_os = "macos", path = "sandbox/macos.rs")]
#[cfg_attr(windows, path = "sandbox/windows.rs")]
mod system;

/// Denies the network, other programs, and writing files. Call it before there are other threads. Fails
/// unless the network is out of reach afterwards.
pub fn enter() -> Result<()> {
    system::enter()?;
    let connected = TcpStream::connect((Ipv4Addr::LOCALHOST, 9));
    ensure!(
        connected.is_err_and(|error| error.kind() == ErrorKind::PermissionDenied),
        "the network is not denied"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::process::Command;
    use std::time::SystemTime;

    /// The sandbox stays for all tests of this program. No other one needs what it denies.
    #[test]
    fn denies_the_network_files_and_other_programs() {
        let file = std::env::temp_dir().join(format!("rym-sandbox-{}", std::process::id()));
        fs::write(&file, "before").unwrap();
        // Nothing can remove it later, and it stays readable until it is closed.
        let open = File::open(&file).unwrap();
        fs::remove_file(&file).unwrap();
        super::enter().unwrap();

        assert!(fs::write(&file, "after").is_err());
        assert!(File::options().append(true).open("Cargo.toml").is_err());
        let permissions = open.metadata().unwrap().permissions();
        assert!(open.set_permissions(permissions).is_err());
        assert!(open.set_modified(SystemTime::now()).is_err());
        assert!(Command::new("/usr/bin/true").status().is_err());
        assert!(fs::read("Cargo.toml").is_ok());
        assert!(std::thread::spawn(|| true).join().unwrap());
    }
}

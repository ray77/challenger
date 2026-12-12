//! Server passwords in the macOS keychain, as "internet passwords" (server,
//! account, port, protocol) – the same kind Finder uses, visible in the
//! Keychain Access app. The passphrase of an SSH key is a second item of the
//! same server with the account "user [ssh-key]" (accounts are compared
//! exactly, an empty path would match any path), so the two never mix.

use super::config::{Proto, Server};
use security_framework::passwords::{delete_internet_password, get_internet_password, set_internet_password};
use security_framework_sys::keychain::{SecAuthenticationType, SecProtocolType};

fn protocol(p: Proto) -> SecProtocolType {
    match p {
        Proto::Sftp => SecProtocolType::SSH,
        Proto::Ftp => SecProtocolType::FTP,
        Proto::Ftps => SecProtocolType::FTPS,
    }
}

fn account(s: &Server, key: bool) -> String {
    if key {
        format!("{} [ssh-key]", s.user)
    } else {
        s.user.clone()
    }
}

pub fn get(s: &Server) -> Option<String> {
    let pw = get_internet_password(s.host.trim(), None, &account(s, s.uses_key()), "", Some(s.port), protocol(s.proto), SecAuthenticationType::Default).ok()?;
    String::from_utf8(pw).ok()
}

pub fn set(s: &Server, password: &str) -> Result<(), String> {
    set_internet_password(s.host.trim(), None, &account(s, s.uses_key()), "", Some(s.port), protocol(s.proto), SecAuthenticationType::Default, password.as_bytes())
        .map_err(|e| e.to_string())
}

/// Removes the password and the key passphrase of the server.
pub fn delete(s: &Server) {
    for key in [false, true] {
        let _ = delete_internet_password(s.host.trim(), None, &account(s, key), "", Some(s.port), protocol(s.proto), SecAuthenticationType::Default);
    }
}

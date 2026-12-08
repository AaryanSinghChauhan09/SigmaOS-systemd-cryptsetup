#![forbid(unsafe_code)]
// SPDX-License-Identifier: GPL-3.0-or-later
//! SigmaOS-systemd-cryptsetup: systemd-cryptsetup component.
//!
//! `/etc/crypttab` is parsed by [`crypttab`]; [`backend`] wraps the
//! `cryptsetup` binary and models systemd-cryptsetup-generator output
//! (crypttab entry → `systemd-cryptsetup@<name>.service` +
//! `dev-<mapper>.device` units and their dependencies).

pub mod backend;
pub mod crypttab;

pub use crypttab::{parse, CrypttabEntry, CrypttabError, FsType};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crypttab_module_reexported() {
        let v = parse("data /dev/sda2 none luks,discard\n").unwrap();
        assert_eq!(v[0].name, "data");
        assert_eq!(v[0].fs_type(), Some(FsType::Luks));
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
#![forbid(unsafe_code)]

use systemd_cryptsetup::crypttab;

#[test]
fn crypttab_parses_luks_entry_and_validates() {
    // Arrange
    let text = "cryptroot UUID=11111111-2222-3333-4444-555555555555 none luks,discard\n";

    // Act
    let entries = crypttab::parse(text).expect("parse crypttab");

    // Assert
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "cryptroot");
}

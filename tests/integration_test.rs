// SPDX-License-Identifier: GPL-3.0-or-later
#![forbid(unsafe_code)]

use sigmaos_cinnamon_menus::AssetRegistry;

#[test]
fn asset_registry_rejects_empty_name() {
    // Arrange
    let mut reg = AssetRegistry::new();

    // Act
    let err = reg.register("", "path");

    // Assert
    assert!(err.is_err());
}

# Encrypted Vault

Encrypted Vault opens a password-protected vault as a drive in Windows File Explorer. Create a vault or select an existing vault folder, then unlock it with its password. Locking disconnects the drive and leaves the files encrypted in the backing folder.

![Vault list showing two locked vaults](docs/screenshots/vaults.png)

## Settings

Settings include the language, Dark or Light appearance, reduced motion, preferred drive letter, and optional locking after inactivity. Dark is the default when no theme has been chosen. Choose independently whether to show the animated vault on launch or when reopening from the notification area: a steel vault door spins its dial, retracts its bolts and swings open onto your vaults. Select the tray icon or choose Open from its menu to bring the window back. Click the animation or press Esc to open the door at once. Reduced motion opens the workspace directly. Launch `EncryptedVault.exe --tray` to start in the notification area without opening a window. Drag the window by its header. Encrypted Vault remembers its size and position and fits it to the available work area when the display arrangement changes. The Updates section shows the installed version and controls automatic and manual update checks.

![Settings showing appearance, drive options, and updates](docs/screenshots/settings.png)

## Build on Windows

Use the x64 MSVC Rust toolchain with the Windows SDK installed.

```powershell
cargo build --locked --release
```

The executable is `target/release/EncryptedVault.exe`. Mounting requires the separately installed Dokany 2.3.1 or later runtime. Keep a backup of the complete locked vault folder and its password. The app cannot reset a vault password.

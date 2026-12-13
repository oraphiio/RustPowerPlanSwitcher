# RustPowerSwitch

A lightweight Windows GUI that applies a selected power plan while the app is
open, then restores the plan that was active when it launched after you close
it. It uses native Windows controls and does not run a background watcher.

## Build

### On Windows

```powershell
cargo build --release
```

Install Rust for the MSVC Windows target and the Visual Studio C++ build tools
(including a Windows SDK). The executable is `target\release\RustPowerSwitch.exe`.

### From Linux x86_64

Install Rust, the `x86_64-pc-windows-gnu` Rust target, and MinGW-w64. Then run:

```sh
rustup target add x86_64-pc-windows-gnu
CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc \
  cargo build --release --target x86_64-pc-windows-gnu
```

The executable is `target/x86_64-pc-windows-gnu/release/RustPowerSwitch.exe`.

The `.ico` is embedded into the executable and also appears in the app window.

## Use

On the first launch, choose a plan and click **Apply and remember**. The app
switches to it immediately and remembers it for future launches. Later, opening
the app automatically applies the remembered plan. Closing the window restores
the power plan that was active before that launch.

Enable **Keep in system tray when minimized or closed** to hide the window in the
notification area when you minimize or close it. Right-click the tray icon to
open the app, switch power plans, or exit completely. The selected plan remains
active while hidden; choosing **Exit completely** restores the plan that was
active when the app launched. Double-click the tray icon to reopen the window.

The selected plan and tray preference are saved in
`%APPDATA%\RustPowerSwitch\settings.txt`.
Previous settings in `%APPDATA%\PowerPlanSwitch` are not migrated.
Release builds use size optimization, link-time optimization, and strip symbols.

To use a different icon, replace `assets\rust-power-switch.ico` and rebuild. The
matching SVG source is `assets\rust-power-switch.svg`.

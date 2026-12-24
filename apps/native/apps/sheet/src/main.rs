#![forbid(unsafe_code)]
// Without this, opening Sheet.exe also opens a terminal, and closing that quits Sheet. Commands
// that print belong to `sheet-mcp.exe` on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() {
    #[cfg(not(target_arch = "wasm32"))]
    sheet::main();
}

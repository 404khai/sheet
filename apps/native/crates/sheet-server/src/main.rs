//! `sheet-mcp`: the server on its own, for agents when the window is closed.
//! `sheet-mcp --stdio` speaks MCP on stdin and stdout instead, for clients that start it.
//! `SHEET_MCP_ADDR` picks the address (default 127.0.0.1:4100); the database is the one the
//! app uses (`SHEET_DATA_DIR`, `SHEET_SQLITE_PATH`, or the OS app-data folder).
//! Packaged macOS and Linux builds run the same server as `sheet mcp` from the app binary.

fn main() {
    std::process::exit(sheet_server::cli_main(std::env::args().skip(1)));
}

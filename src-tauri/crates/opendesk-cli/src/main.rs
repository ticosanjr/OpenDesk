//! Headless CLI. It reuses the shell argument parser and never initializes the
//! desktop UI.

fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    opendesk_lib::run_cli(args);
}

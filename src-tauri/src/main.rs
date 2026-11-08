#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments.iter().any(|argument| argument == "--headless") {
        if let Err(error) = h_studio_lib::service::run_headless(arguments) {
            eprintln!("hStudio: {error}");
            std::process::exit(1);
        }
        return;
    }
    if h_studio_lib::prepare_desktop_launch(&arguments) {
        h_studio_lib::run();
    }
}

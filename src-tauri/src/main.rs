#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments.iter().any(|argument| argument == "--headless") {
        if let Err(error) = llama_deck_lib::service::run_headless(arguments) {
            eprintln!("Llama Deck: {error}");
            std::process::exit(1);
        }
        return;
    }
    llama_deck_lib::run();
}

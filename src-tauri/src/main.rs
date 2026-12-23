#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let args: Vec<String> = std::env::args().collect();

    // Fast CLI path for Windows Right-Click "Send To -> FolioMind 智能整理" (<20ms, no GUI window!)
    if args.iter().any(|a| a == "--send-to") {
        let cfg = foliomind_lib::config::load_config();
        let files: Vec<String> = args
            .into_iter()
            .skip(1)
            .filter(|a| a != "--send-to" && a != "--minimized")
            .collect();
        let _ = foliomind_lib::organizer::dispatch_into_inbox(&cfg, &files);
        return;
    }

    let start_minimized = args.iter().any(|a| a == "--minimized");
    foliomind_lib::run(start_minimized);
}

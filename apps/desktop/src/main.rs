fn main() {
    match eevee_desktop::text_turn::run_remote_delivery_report_from_args(std::env::args_os()) {
        Ok(true) => return,
        Ok(false) => {}
        Err(error) => {
            eprintln!("Eevee remote delivery receipt failed: {error}");
            std::process::exit(1);
        }
    }
    // The text-turn flag first: like `--scheduler-tick` it must resolve before
    // Tauri exists, and unlike it the answer is her words rather than a
    // report. stdout carries ONLY the reply — the iMessage recv loop forwards
    // stdout to the owner verbatim, so a log line here would be sent as her.
    match eevee_desktop::text_turn::run_text_turn_from_args(std::env::args_os()) {
        Ok(Some(reply)) => {
            println!("{reply}");
            return;
        }
        Ok(None) => {}
        Err(error) => {
            eprintln!("Eevee text turn failed: {error}");
            std::process::exit(1);
        }
    }
    match eevee_desktop::scheduler_process::run_scheduler_process_from_args(std::env::args_os()) {
        Ok(Some(report)) => match serde_json::to_string(&report) {
            Ok(encoded) => println!("{encoded}"),
            Err(error) => {
                eprintln!("Eevee scheduler could not encode its report: {error}");
                std::process::exit(1);
            }
        },
        Ok(None) => eevee_desktop::run(),
        Err(error) => {
            eprintln!("Eevee scheduler failed: {error}");
            std::process::exit(1);
        }
    }
}

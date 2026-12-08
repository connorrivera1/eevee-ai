fn main() {
    match eevee_desktop::scheduler_process::run_scheduler_process_from_args(std::env::args_os()) {
        Ok(Some(report)) => match serde_json::to_string(&report) {
            Ok(encoded) => println!("{encoded}"),
            Err(error) => {
                eprintln!("Eevee scheduler could not encode its report: {error}");
                std::process::exit(1);
            }
        },
        Ok(None) => {
            eprintln!("eevee-scheduler only accepts --scheduler-tick [--preflight]");
            std::process::exit(2);
        }
        Err(error) => {
            eprintln!("Eevee scheduler failed: {error}");
            std::process::exit(1);
        }
    }
}

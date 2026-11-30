//! ```text
//! cargo run -p host -- --tcp 127.0.0.1:5005 run examples/happy_path.json
//! ```

use std::path::Path;
use std::process::ExitCode;

use host::client::EnclaveClient;
use host::run::{run, Ending};
use host::scenario::Scenario;

const USAGE: &str = "usage: host [--tcp ADDR] run FILE.json   (default ADDR 127.0.0.1:5005)";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (address, file) = match args.as_slice() {
        [flag, address, command, file] if flag == "--tcp" && command == "run" => {
            (address.clone(), file.clone())
        }
        [command, file] if command == "run" => ("127.0.0.1:5005".to_string(), file.clone()),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match play(&address, &file) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn play(address: &str, file: &str) -> Result<ExitCode, String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    let scenario: Scenario = serde_json::from_str(&text).map_err(|e| format!("{file}: {e}"))?;
    let name = Path::new(file)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(file);
    let mut client = EnclaveClient::connect(address)?;
    println!("== {name} ==");
    let ending = run(&scenario, &mut client)?;
    println!();
    Ok(match ending {
        Ending::Completed { blocks, root } => {
            println!(
                "{name}: {blocks} block(s) signed by the enclave and accepted · final root {root}"
            );
            ExitCode::SUCCESS
        }
        Ending::Blocked { by, reason } => {
            println!("{name}: BLOCKED by {by} ({reason})");
            ExitCode::SUCCESS
        }
        Ending::NotBlocked => {
            println!("{name}: NOT BLOCKED — the evil try got through. This is a bug.");
            ExitCode::FAILURE
        }
    })
}

//! The enclave process: make a key, print its address, serve connections one at a time.
//!
//! ```text
//! cargo run -p enclave -- --tcp 127.0.0.1:5005
//! ```

use std::net::TcpListener;
use std::process::ExitCode;

use enclave::{Enclave, EnclaveKey};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let address = match args.as_slice() {
        [flag, address] if flag == "--tcp" => address.clone(),
        [] => "127.0.0.1:5005".to_string(),
        _ => {
            eprintln!("usage: enclave [--tcp ADDR]   (default 127.0.0.1:5005)");
            return ExitCode::from(2);
        }
    };

    // The key is born here, in this process's memory. The world only ever sees the
    // address printed below.
    let mut enclave = Enclave::new(EnclaveKey::generate());
    println!("[enclave] key generated, address {}", enclave.address());

    let listener = match TcpListener::bind(&address) {
        Ok(listener) => listener,
        Err(e) => {
            eprintln!("[enclave] bind {address}: {e}");
            return ExitCode::FAILURE;
        }
    };
    println!("[enclave] listening on tcp {address} (holds no chain state)");

    // One connection at a time: blocks apply in order, so concurrency is something the
    // enclave must not have, not something it lacks.
    loop {
        match listener.accept() {
            Ok((mut stream, _)) => {
                println!("[enclave] host connected");
                match enclave.serve_connection(&mut stream) {
                    Ok(()) => println!("[enclave] host disconnected"),
                    Err(e) => eprintln!("[enclave] connection dropped: {e}"),
                }
            }
            Err(e) => eprintln!("[enclave] accept failed: {e}"),
        }
    }
}

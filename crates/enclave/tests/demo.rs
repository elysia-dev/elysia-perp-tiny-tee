//! Every example file, played against a real enclave on a real TCP socket.

use std::net::TcpListener;
use std::path::PathBuf;

use enclave::{Enclave, EnclaveKey};
use host::client::EnclaveClient;
use host::run::{run, Ending};
use host::scenario::Scenario;

fn play(file: &str) -> Ending {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        let mut enclave = Enclave::new(EnclaveKey::generate());
        let (mut stream, _) = listener.accept().unwrap();
        enclave.serve_connection(&mut stream).unwrap();
    });
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(file);
    let scenario: Scenario = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut client = EnclaveClient::connect(&address).unwrap();
    run(&scenario, &mut client).unwrap()
}

#[test]
fn happy_path_is_signed_and_accepted_block_by_block() {
    match play("happy_path.json") {
        Ending::Completed { blocks, .. } => assert_eq!(blocks, 6),
        _ => panic!("the honest scenario did not complete"),
    }
}

fn assert_blocked(file: &str, expected_by: &str, expected_reason: &str) {
    match play(file) {
        Ending::Blocked { by, reason } => {
            assert_eq!(by, expected_by, "{reason}");
            assert!(reason.contains(expected_reason), "{reason}");
        }
        Ending::Completed { .. } => panic!("{file}: the evil try never ran"),
        Ending::NotBlocked => panic!("{file}: the evil try got through"),
    }
}

#[test]
fn evil_try_1_a_forged_witness_leaf_is_refused_by_the_enclave() {
    assert_blocked("evil_try_1.json", "enclave", "witness rejected");
}

#[test]
fn evil_try_2_a_flipped_verdict_is_refused_by_the_enclave() {
    assert_blocked(
        "evil_try_2.json",
        "enclave",
        "the sequencer accepted it, the chain refused it",
    );
}

#[test]
fn evil_try_3_a_root_changed_after_signing_is_refused_by_the_verifier() {
    assert_blocked("evil_try_3.json", "verifier", "not the registered enclave");
}

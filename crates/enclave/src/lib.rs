//! The enclave: a key, a domain, and a handler. No chain state.
//!
//! What it does with a block, and nothing else:
//!
//! ```text
//! 1. verify the witness against prev.state_root       ← a forged leaf stops here
//! 2. build a partial tree from the proven leaves
//! 3. run the STF on it                                 ← a lie about what a tx does stops here
//! 4. compare the root it reached with claimed_root     ← a lie about the result stops here
//! 5. sign the journal of the root IT computed
//! ```
//!
//! In production this runs inside an AWS Nitro Enclave: an isolated VM with no network
//! and no disk whose only door is a vsock to the parent instance. Its image hash (PCR0)
//! is what an attestation document binds the key to. Here it runs as a plain process on
//! TCP -- the protocol, the STF and the signing are the same; the hardware isolation and
//! the attestation are what this demo does not have.

use std::io::{self, Read, Write};

use k256::ecdsa::SigningKey;
use protocol::{
    address_of, read_frame, write_frame, BlockFrame, Reply, Request, Response, SealedReply,
    Signature,
};
use stf::{block_journal, execute_block, Address, Domain, PartialTree, H256};

/// The enclave's key. Born in [`EnclaveKey::generate`], never leaves the process.
pub struct EnclaveKey {
    secret: SigningKey,
}

impl EnclaveKey {
    pub fn generate() -> Self {
        Self {
            secret: SigningKey::random(&mut rand::rngs::OsRng),
        }
    }

    /// A fixed key, for tests.
    pub fn from_secret(secret: &[u8; 32]) -> Result<Self, String> {
        SigningKey::from_slice(secret)
            .map(|secret| Self { secret })
            .map_err(|e| format!("invalid secret: {e}"))
    }

    pub fn address(&self) -> Address {
        address_of(self.secret.verifying_key())
    }

    pub fn sign_digest(&self, digest: &H256) -> Signature {
        let (signature, recovery_id) = self
            .secret
            .sign_prehash_recoverable(&digest.0)
            .expect("signing a 32-byte digest with a valid key cannot fail");
        let mut packed = [0u8; 65];
        packed[..64].copy_from_slice(&signature.to_bytes());
        packed[64] = recovery_id.to_byte() + 27;
        Signature(packed)
    }
}

pub struct Enclave {
    key: EnclaveKey,
    domain: Option<Domain>,
}

impl Enclave {
    pub fn new(key: EnclaveKey) -> Self {
        Self { key, domain: None }
    }

    pub fn address(&self) -> Address {
        self.key.address()
    }

    pub fn handle(&mut self, request: Request) -> Response {
        let reply = match request {
            Request::Ping(text) => Ok(Reply::Pong(text)),
            Request::Address => Ok(Reply::Address(self.address())),
            Request::Genesis(domain) => self.set_genesis(domain).map(|()| Reply::GenesisSet),
            Request::Block(frame) => self.produce_block(&frame).map(Reply::Sealed),
        };
        match reply {
            Ok(reply) => Response::Ok(reply),
            Err(message) => Response::Err(message),
        }
    }

    /// Once. If the host could change it, it could get the same block signed for another
    /// contract.
    fn set_genesis(&mut self, domain: Domain) -> Result<(), String> {
        if self.domain.is_some() {
            return Err("genesis already set; the domain is fixed for this enclave's life".into());
        }
        self.domain = Some(domain);
        Ok(())
    }

    fn produce_block(&self, frame: &BlockFrame) -> Result<SealedReply, String> {
        let domain = self
            .domain
            .ok_or("no genesis yet: send Genesis(domain) first")?;
        let mut tree = PartialTree::from_witness(&frame.witness, frame.prev.state_root)
            .map_err(|e| format!("witness rejected: {e}"))?;
        let outcome = execute_block(&mut tree, &frame.prev, &frame.header, &frame.txs)
            .map_err(|e| format!("STF rejected the block: {e}"))?;
        if outcome.new_state_root != frame.claimed_root {
            return Err(format!(
                "host claimed root {} but re-execution derived {}",
                frame.claimed_root, outcome.new_state_root
            ));
        }
        let journal = block_journal(
            &domain,
            &frame.header,
            outcome.new_state_root,
            outcome.txs_commitment,
        );
        Ok(SealedReply {
            block_number: frame.header.block_number,
            new_state_root: outcome.new_state_root,
            txs_commitment: outcome.txs_commitment,
            journal,
            signature: self.key.sign_digest(&journal),
            signer: self.address(),
        })
    }

    /// Serve frames on one connection until the peer closes it.
    pub fn serve_connection(&mut self, stream: &mut (impl Read + Write)) -> io::Result<()> {
        loop {
            let request: Request = match read_frame(stream) {
                Ok(request) => request,
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
                Err(e) => return Err(e),
            };
            let response = self.handle(request);
            if let Response::Err(message) = &response {
                eprintln!("[enclave] refused: {message}");
            }
            write_frame(stream, &response)?;
        }
    }
}

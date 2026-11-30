//! The L1 contract's part, played in-process.
//!
//! It trusts neither the host nor the enclave's reply. It knows the domain, the enclave
//! address it registered (`setEnclave` on L1), and the head it last accepted. From the
//! public values alone it rebuilds the journal and recovers who signed it.

use protocol::{recover, SealedReply};
use stf::{block_journal, txs_commitment, Address, BlockHeader, ChainHead, Domain, L2Tx};

pub struct Verifier {
    domain: Domain,
    enclave: Address,
    head: ChainHead,
}

impl Verifier {
    pub fn new(domain: Domain, enclave: Address, genesis: ChainHead) -> Self {
        Self {
            domain,
            enclave,
            head: genesis,
        }
    }

    pub fn head(&self) -> ChainHead {
        self.head
    }

    /// Accept a signed block, or say why not.
    pub fn submit(
        &mut self,
        header: &BlockHeader,
        txs: &[L2Tx],
        reply: &SealedReply,
    ) -> Result<(), String> {
        verify_links(&self.head, header)?;
        if txs_commitment(txs) != reply.txs_commitment {
            return Err("txs_commitment does not match the published txs".into());
        }
        let journal = block_journal(
            &self.domain,
            header,
            reply.new_state_root,
            reply.txs_commitment,
        );
        let signer = recover(&journal, &reply.signature)?;
        if signer != self.enclave {
            return Err(format!(
                "signature recovers to {signer}, not the registered enclave {}",
                self.enclave
            ));
        }
        self.head = ChainHead {
            block_number: header.block_number,
            state_root: reply.new_state_root,
        };
        Ok(())
    }
}

fn verify_links(head: &ChainHead, header: &BlockHeader) -> Result<(), String> {
    if header.block_number != head.block_number + 1 {
        return Err(format!(
            "block {} does not follow block {}",
            header.block_number, head.block_number
        ));
    }
    if header.prev_state_root != head.state_root {
        return Err(format!(
            "prev root {} is not the accepted root {}",
            header.prev_state_root, head.state_root
        ));
    }
    Ok(())
}

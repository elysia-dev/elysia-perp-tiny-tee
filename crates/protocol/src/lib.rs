//! Everything that crosses the host ↔ enclave boundary, and the public half of the
//! signature scheme.
//!
//! ```text
//! frame    = be32 length ‖ JSON          (length ≤ MAX_FRAME_LEN, checked before allocating)
//! request  = Ping | Address | Genesis(domain) | Block(frame)
//! response = Ok(reply) | Err(text)
//! ```
//!
//! Production speaks a fixed binary layout over vsock; this demo speaks JSON over TCP so
//! you can read it. The shape is the same, and so is the rule that matters: there is no
//! request that asks the enclave to sign bytes it did not compute itself.
//!
//! Both sides depend on this crate. The host does not depend on the enclave crate: all
//! it knows about the enclave is what goes over the wire.

use std::io::{self, Read, Write};

use k256::ecdsa::{RecoveryId, Signature as EcdsaSignature, VerifyingKey};
use serde::de::DeserializeOwned;
use serde::{de, Deserialize, Deserializer, Serialize, Serializer};
use stf::{keccak, Address, BlockHeader, ChainHead, Domain, L2Tx, Witness, H256};

/// An enclave has a few hundred MiB and no way to recover from running out, so a frame's
/// length is checked before any buffer for it exists.
pub const MAX_FRAME_LEN: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Request {
    /// Echo, to check the connection.
    Ping(String),
    /// The enclave key's address.
    Address,
    /// Fix the domain this enclave signs for. Once.
    Genesis(Domain),
    /// Re-execute a block on its witness and sign the journal.
    Block(BlockFrame),
}

/// A block as the host sends it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BlockFrame {
    pub prev: ChainHead,
    pub header: BlockHeader,
    pub txs: Vec<L2Tx>,
    pub witness: Witness,
    /// The root the host reached. The enclave compares, never signs this value.
    pub claimed_root: H256,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Response {
    Ok(Reply),
    Err(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Reply {
    Pong(String),
    Address(Address),
    GenesisSet,
    Sealed(SealedReply),
}

/// What the enclave signs a block with, and what the verifier needs to check it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SealedReply {
    pub block_number: u64,
    pub new_state_root: H256,
    pub txs_commitment: H256,
    pub journal: H256,
    pub signature: Signature,
    pub signer: Address,
}

/// `r ‖ s ‖ v`, Ethereum style (`v ∈ {27, 28}`), as `ecrecover` takes it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Signature(pub [u8; 65]);

impl std::fmt::Debug for Signature {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "0x{}", hex::encode(self.0))
    }
}

impl Serialize for Signature {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&format!("0x{}", hex::encode(self.0)))
    }
}

impl<'de> Deserialize<'de> for Signature {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        let bytes = hex::decode(text.trim_start_matches("0x")).map_err(de::Error::custom)?;
        let array: [u8; 65] = bytes
            .try_into()
            .map_err(|_| de::Error::custom("a signature is 65 bytes"))?;
        Ok(Self(array))
    }
}

pub fn address_of(key: &VerifyingKey) -> Address {
    let point = key.to_encoded_point(false);
    let hash = keccak(&[&point.as_bytes()[1..]]);
    let mut address = [0u8; 20];
    address.copy_from_slice(&hash.0[12..]);
    Address(address)
}

/// Who signed `digest`. Needs nothing secret: this is what the L1 contract's `ecrecover`
/// does.
pub fn recover(digest: &H256, signature: &Signature) -> Result<Address, String> {
    let v = signature.0[64];
    let recovery_byte = v
        .checked_sub(27)
        .filter(|byte| *byte <= 1)
        .ok_or_else(|| format!("v must be 27 or 28, got {v}"))?;
    let recovery_id = RecoveryId::from_byte(recovery_byte).ok_or("invalid recovery id")?;
    let ecdsa =
        EcdsaSignature::from_slice(&signature.0[..64]).map_err(|e| format!("bad r‖s: {e}"))?;
    let key = VerifyingKey::recover_from_prehash(&digest.0, &ecdsa, recovery_id)
        .map_err(|e| format!("recovery failed: {e}"))?;
    Ok(address_of(&key))
}

pub fn write_frame<T: Serialize>(stream: &mut impl Write, message: &T) -> io::Result<()> {
    let payload = serde_json::to_vec(message).map_err(io::Error::other)?;
    if payload.len() > MAX_FRAME_LEN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("frame of {} bytes exceeds {MAX_FRAME_LEN}", payload.len()),
        ));
    }
    let length = u32::try_from(payload.len()).map_err(io::Error::other)?;
    stream.write_all(&length.to_be_bytes())?;
    stream.write_all(&payload)?;
    stream.flush()
}

pub fn read_frame<T: DeserializeOwned>(stream: &mut impl Read) -> io::Result<T> {
    let mut length = [0u8; 4];
    stream.read_exact(&mut length)?;
    let length = usize::try_from(u32::from_be_bytes(length)).map_err(io::Error::other)?;
    if length > MAX_FRAME_LEN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("peer announced a {length}-byte frame; cap is {MAX_FRAME_LEN}"),
        ));
    }
    let mut payload = vec![0u8; length];
    stream.read_exact(&mut payload)?;
    serde_json::from_slice(&payload).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

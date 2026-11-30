//! One connection to the enclave.

use std::net::TcpStream;

use protocol::{read_frame, write_frame, Reply, Request, Response};

pub struct EnclaveClient {
    stream: TcpStream,
}

impl EnclaveClient {
    pub fn connect(address: &str) -> Result<Self, String> {
        TcpStream::connect(address)
            .map(|stream| Self { stream })
            .map_err(|e| format!("cannot reach the enclave at {address}: {e} (is it running?)"))
    }

    /// `Ok(Err(..))` is the enclave refusing; `Err(..)` is the connection failing.
    pub fn call(&mut self, request: &Request) -> Result<Result<Reply, String>, String> {
        write_frame(&mut self.stream, request).map_err(|e| format!("send: {e}"))?;
        let response: Response =
            read_frame(&mut self.stream).map_err(|e| format!("receive: {e}"))?;
        Ok(match response {
            Response::Ok(reply) => Ok(reply),
            Response::Err(message) => Err(message),
        })
    }
}

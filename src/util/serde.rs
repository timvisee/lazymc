use std::net::{SocketAddr, ToSocketAddrs};

use serde::de::{Error, Unexpected};
use serde::{Deserialize, Deserializer};

/// Deserialize a `Vec` into a `HashMap` by key.
pub fn to_socket_addrs<'de, D>(d: D) -> Result<SocketAddr, D::Error>
where
    D: Deserializer<'de>,
{
    // Deserialize string
    let addr = String::deserialize(d)?;

    // Try to socket address to resolve
    match addr.to_socket_addrs() {
        Ok(mut addr) => {
            if let Some(addr) = addr.next() {
                return Ok(addr);
            }
        }
        Err(err) => {
            dbg!(err);
        }
    }

    // Parse raw IP address
    addr.parse().map_err(|_| {
        Error::invalid_value(Unexpected::Str(&addr), &"IP or resolvable host and port")
    })
}

/// Deserialize a `host:port` string, checking its format without resolving the host.
pub fn host_port<'de, D>(d: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    let addr = String::deserialize(d)?;

    // IP and port, including bracketed IPv6
    if addr.parse::<SocketAddr>().is_ok() {
        return Ok(addr);
    }

    // Host and port, split the same way as `ToSocketAddrs` does
    match addr.rsplit_once(':') {
        Some((host, port)) if !host.is_empty() && port.parse::<u16>().is_ok() => Ok(addr),
        _ => Err(Error::invalid_value(
            Unexpected::Str(&addr),
            &"IP or host with port, such as 127.0.0.1:25566",
        )),
    }
}

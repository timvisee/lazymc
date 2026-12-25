use std::fmt::Debug;
use std::io::prelude::*;

use bytes::BytesMut;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use minecraft_protocol::encoder::Encoder;
use minecraft_protocol::version::PacketId;
use tokio::io;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{ReadHalf, WriteHalf};

use crate::proto::client::Client;
use crate::proto::BUF_SIZE;
use crate::types;

/// Maximum packet length, excluding the length header.
///
/// Minecraft encodes this length in at most 3 var-int bytes.
const MAX_PACKET_LEN: i32 = (1 << 21) - 1;

/// Maximum length of the packet ID and data after decompression, as enforced by Minecraft.
const MAX_DATA_LEN: i32 = 8 * 1024 * 1024;

/// Raw Minecraft packet.
///
/// Having a packet ID and a raw data byte array.
pub struct RawPacket {
    /// Packet ID.
    pub id: u8,

    /// Packet data.
    pub data: Vec<u8>,
}

impl RawPacket {
    /// Construct new raw packet.
    pub fn new(id: u8, data: Vec<u8>) -> Self {
        Self { id, data }
    }

    /// Read packet ID from buffer, use remaining buffer as data.
    fn read_packet_id_data(mut buf: &[u8]) -> Result<Self, ()> {
        // Read packet ID, select buf
        let (read, packet_id) = types::read_var_int(buf)?;
        buf = &buf[read..];

        Ok(Self::new(packet_id as u8, buf.to_vec()))
    }

    /// Decode packet from raw buffer.
    ///
    /// This decodes both compressed and uncompressed packets based on the client threshold
    /// preference.
    pub fn decode_with_len(client: &Client, mut buf: &[u8]) -> Result<Self, ()> {
        // Read length
        let (read, len) = types::read_var_int(buf)?;
        buf = &buf[read..][..len as usize];

        // TODO: assert buffer length!

        Self::decode_without_len(client, buf)
    }

    /// Decode packet from raw buffer without packet length.
    ///
    /// This decodes both compressed and uncompressed packets based on the client threshold
    /// preference.
    /// The length is given, and not included in the buffer itself.
    pub fn decode_without_len(client: &Client, mut buf: &[u8]) -> Result<Self, ()> {
        // If no compression is used, read remaining packet ID and data
        if !client.is_compressed() {
            // Read packet ID and data
            return Self::read_packet_id_data(buf);
        }

        // Read data length
        let (read, data_len) = types::read_var_int(buf)?;
        buf = &buf[read..];

        // If data length is zero, the rest is not compressed
        if data_len == 0 {
            return Self::read_packet_id_data(buf);
        }

        // Do not trust the length, it is used to allocate memory
        if !(0..=MAX_DATA_LEN).contains(&data_len) {
            error!(target: "lazymc", "Malformed packet, invalid decompressed length ({}b)", data_len);
            return Err(());
        }

        // Decompress packet ID and data section, never read much more than the given length
        let mut decompressed = Vec::with_capacity(data_len as usize);
        ZlibDecoder::new(buf)
            .take(data_len as u64 + 1)
            .read_to_end(&mut decompressed)
            .map_err(|err| {
                error!(target: "lazymc", "Packet decompression error: {}", err);
            })?;

        // Decompressed data must match length
        if decompressed.len() != data_len as usize {
            error!(target: "lazymc", "Decompressed packet has different length than expected ({}b != {}b)", decompressed.len(), data_len);
            return Err(());
        }

        // Read decompressed packet ID
        Self::read_packet_id_data(&decompressed)
    }

    /// Encode packet to raw buffer.
    ///
    /// This compresses packets based on the client threshold preference.
    pub fn encode_with_len(&self, client: &Client) -> Result<Vec<u8>, ()> {
        // Encode packet without length
        let mut payload = self.encode_without_len(client)?;

        // Add length header
        let mut packet = types::encode_var_int(payload.len() as i32)?;
        packet.append(&mut payload);
        Ok(packet)
    }

    /// Encode packet to raw buffer without length header.
    ///
    /// This compresses packets based on the client threshold preference.
    pub fn encode_without_len(&self, client: &Client) -> Result<Vec<u8>, ()> {
        let threshold = client.compressed();
        if threshold >= 0 {
            self.encode_compressed(threshold)
        } else {
            self.encode_uncompressed()
        }
    }

    /// Encode compressed packet to raw buffer.
    fn encode_compressed(&self, threshold: i32) -> Result<Vec<u8>, ()> {
        // Packet payload: packet ID and data buffer
        let mut payload = types::encode_var_int(self.id as i32)?;
        payload.extend_from_slice(&self.data);

        // Determine whether to compress, encode data length bytes
        let data_len = payload.len() as i32;
        let compress = data_len > threshold;
        let data_len_header = if compress { data_len } else { 0 };

        // Compress payload
        if compress {
            let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
            encoder.write_all(&payload).map_err(|err| {
                error!(target: "lazymc", "Failed to compress packet: {}", err);
            })?;
            payload = encoder.finish().map_err(|err| {
                error!(target: "lazymc", "Failed to compress packet: {}", err);
            })?;
        }

        // Add data length header
        let mut packet = types::encode_var_int(data_len_header).unwrap();
        packet.append(&mut payload);

        Ok(packet)
    }

    /// Encode uncompressed packet to raw buffer.
    fn encode_uncompressed(&self) -> Result<Vec<u8>, ()> {
        let mut packet = types::encode_var_int(self.id as i32)?;
        packet.extend_from_slice(&self.data);

        Ok(packet)
    }
}

/// Read raw packet from stream.
pub async fn read_packet(
    client: &Client,
    buf: &mut BytesMut,
    stream: &mut ReadHalf<'_>,
) -> Result<Option<(RawPacket, Vec<u8>)>, ()> {
    // Keep reading until we have at least 2 bytes
    while buf.len() < 2 {
        // Read packet from socket
        let mut tmp = Vec::with_capacity(BUF_SIZE);
        match stream.read_buf(&mut tmp).await {
            Ok(_) => {}
            Err(err) if err.kind() == io::ErrorKind::ConnectionReset => return Ok(None),
            Err(err) => {
                dbg!(err);
                return Err(());
            }
        }

        if tmp.is_empty() {
            return Ok(None);
        }
        buf.extend(tmp);
    }

    // Attempt to read packet length
    let (consumed, len) = match types::read_var_int(buf) {
        Ok(result) => result,
        Err(err) => {
            error!(target: "lazymc", "Malformed packet, could not read packet length");
            return Err(err);
        }
    };

    // Do not trust the length, we'd keep buffering until we've received this much
    if !(0..=MAX_PACKET_LEN).contains(&len) {
        error!(target: "lazymc", "Malformed packet, invalid packet length ({}b)", len);
        return Err(());
    }

    // Keep reading until we have all packet bytes
    while buf.len() < consumed + len as usize {
        // Read packet from socket
        let mut tmp = Vec::with_capacity(BUF_SIZE);
        match stream.read_buf(&mut tmp).await {
            Ok(_) => {}
            Err(err) if err.kind() == io::ErrorKind::ConnectionReset => return Ok(None),
            Err(err) => {
                dbg!(err);
                return Err(());
            }
        }

        if tmp.is_empty() {
            return Ok(None);
        }

        buf.extend(tmp);
    }

    // Parse packet, use full buffer since we'll read the packet length again
    // TODO: use decode_without_len, strip len from buffer
    let raw = buf.split_to(consumed + len as usize);
    let packet = RawPacket::decode_with_len(client, &raw)?;

    Ok(Some((packet, raw.to_vec())))
}

/// Write packet to stream writer.
pub async fn write_packet(
    packet: impl PacketId + Encoder + Debug,
    client: &Client,
    writer: &mut WriteHalf<'_>,
) -> Result<(), ()> {
    let mut data = Vec::new();
    packet.encode(&mut data).map_err(|_| ())?;

    let response = RawPacket::new(packet.packet_id(), data).encode_with_len(client)?;
    writer.write_all(&response).await.map_err(|_| ())?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::net::{TcpListener, TcpStream};
    use tokio::time;

    /// Lengths of -1 and -2147483648 as var-int, these can't be encoded with `encode_var_int`.
    const NEGATIVE_LENS: [&[u8]; 2] = [
        &[0xff, 0xff, 0xff, 0xff, 0x0f],
        &[0x80, 0x80, 0x80, 0x80, 0x08],
    ];

    /// Encode the invalid lengths, both too large and negative.
    fn invalid_lens(max: i32) -> impl Iterator<Item = Vec<u8>> {
        [max + 1, i32::MAX]
            .into_iter()
            .map(|len| types::encode_var_int(len).unwrap())
            .chain(NEGATIVE_LENS.into_iter().map(Vec::from))
    }

    /// Read a single packet from a client that sent the given bytes and keeps its connection open.
    async fn read_sent(sent: Vec<u8>) -> Result<Option<(RawPacket, Vec<u8>)>, ()> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let (mut inbound, _) = listener.accept().await.unwrap();
        let write = tokio::spawn(async move {
            client.write_all(&sent).await.unwrap();
            client
        });

        let mut buf = BytesMut::new();
        let result = time::timeout(
            Duration::from_secs(5),
            read_packet(&Client::dummy(), &mut buf, &mut inbound.split().0),
        )
        .await
        .expect("still waiting for more data");
        drop(write.await);
        result
    }

    #[tokio::test]
    async fn read_packet_rejects_invalid_length() {
        for len in invalid_lens(MAX_PACKET_LEN) {
            assert!(read_sent(len.clone()).await.is_err(), "accepted {len:?}");
        }
    }

    #[tokio::test]
    async fn read_packet_accepts_maximum_length() {
        let mut sent = types::encode_var_int(MAX_PACKET_LEN).unwrap();
        sent.resize(sent.len() + MAX_PACKET_LEN as usize, 0);

        let (packet, raw) = read_sent(sent.clone()).await.unwrap().unwrap();
        assert_eq!(packet.data.len(), MAX_PACKET_LEN as usize - 1);
        assert_eq!(raw, sent);
    }

    #[test]
    fn decode_rejects_wrong_decompressed_length() {
        let client = Client::dummy();
        client.set_compression(0);
        let packet = RawPacket::new(1, vec![0; 1000]);
        let encoded = packet.encode_without_len(&client).unwrap();
        let decoded = RawPacket::decode_without_len(&client, &encoded).unwrap();
        assert_eq!(decoded.data, packet.data);

        // Replace the real length (1001), the compressed data stays the same
        let (header, _) = types::read_var_int(&encoded).unwrap();
        let wrong_lens = [1000, 1002].map(|len| types::encode_var_int(len).unwrap());
        for len in invalid_lens(MAX_DATA_LEN).chain(wrong_lens) {
            let bad = [&len, &encoded[header..]].concat();
            assert!(
                RawPacket::decode_without_len(&client, &bad).is_err(),
                "accepted {len:?}"
            );
        }
    }
}

//! Encrypted transport: Noise XX over TCP with logical-message framing.
//!
//! One TCP connection carries many logical messages (bincode-encoded
//! [`crate::protocol::WireMessage`]s). A logical message larger than a Noise
//! packet is split into chunks; every chunk is authenticated/encrypted on its
//! own so a 300 KB JPEG frame travels without trouble.

use crate::identity::{noise_params, Identity};
use crate::protocol::{WireMessage, MAX_LOGICAL_MESSAGE};
use anyhow::{anyhow, bail, Context, Result};
use snow::TransportState;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Noise hard limit for one transport message.
pub const MAX_NOISE_PACKET: usize = 65_535;
/// Plaintext bytes per encrypted packet (leaves room for the 4-byte total
/// length prefix and the 16-byte Poly1305 tag).
pub const TRANSPORT_CHUNK: usize = 60_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Initiator,
    Responder,
}

/// Post-handshake secure channel. Cheap to clone (shared cipher state).
///
/// Snow's transport state keeps independent send/receive nonces, so reading
/// and writing may happen concurrently; the mutex only guards the short
/// encrypt/decrypt section, never socket I/O.
#[derive(Clone)]
pub struct SecureChannel {
    state: Arc<Mutex<TransportState>>,
    /// X25519 static public key authenticated during the XX handshake.
    pub remote_static: [u8; 32],
}

async fn write_handshake_message<W: AsyncWrite + Unpin>(wr: &mut W, msg: &[u8]) -> Result<()> {
    if msg.is_empty() || msg.len() > MAX_NOISE_PACKET {
        bail!("握手消息长度无效");
    }
    wr.write_all(&(msg.len() as u32).to_be_bytes())
        .await
        .context("发送握手消息失败")?;
    wr.write_all(msg).await.context("发送握手消息失败")?;
    wr.flush().await.context("发送握手消息失败")?;
    Ok(())
}

async fn read_handshake_message<R: AsyncRead + Unpin>(rd: &mut R) -> Result<Vec<u8>> {
    let mut len = [0u8; 4];
    rd.read_exact(&mut len)
        .await
        .context("读取握手消息失败：连接已关闭")?;
    let len = u32::from_be_bytes(len) as usize;
    if len == 0 || len > MAX_NOISE_PACKET {
        bail!("对端握手消息长度无效（{len} 字节）");
    }
    let mut msg = vec![0u8; len];
    rd.read_exact(&mut msg)
        .await
        .context("读取握手消息失败：连接已关闭")?;
    Ok(msg)
}

/// Run the Noise XX handshake (3 messages). Both sides must call this with
/// opposite roles. Returns once the transport is ready; the caller can keep
/// using the same read/write halves afterwards.
pub async fn handshake<R, W>(
    identity: &Identity,
    role: Role,
    rd: &mut R,
    wr: &mut W,
) -> Result<SecureChannel>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let private = identity.private_bytes()?;
    let builder = snow::Builder::new(noise_params())
        .local_private_key(&private)
        .context("设备私钥无效")?;
    let mut hs = match role {
        Role::Initiator => builder.build_initiator(),
        Role::Responder => builder.build_responder(),
    }
    .context("初始化 Noise 握手失败")?;

    let mut buf = vec![0u8; MAX_NOISE_PACKET];

    let write_next = |hs: &mut snow::HandshakeState,
                      buf: &mut Vec<u8>|
     -> Result<Vec<u8>> {
        // The closure is only used sequentially below; this helper exists so
        // both roles share the same buffer handling.
        let n = hs.write_message(&[], buf).context("生成握手消息失败")?;
        Ok(buf[..n].to_vec())
    };

    match role {
        Role::Initiator => {
            // -> e
            let m = write_next(&mut hs, &mut buf)?;
            write_handshake_message(wr, &m).await?;
            // <- e, ee, s, es
            let m = read_handshake_message(rd).await?;
            hs.read_message(&m, &mut buf).context("验证对端握手消息失败")?;
            // -> s, se
            let m = write_next(&mut hs, &mut buf)?;
            write_handshake_message(wr, &m).await?;
        }
        Role::Responder => {
            // <- e
            let m = read_handshake_message(rd).await?;
            hs.read_message(&m, &mut buf).context("验证发起方握手消息失败")?;
            // -> e, ee, s, es
            let m = write_next(&mut hs, &mut buf)?;
            write_handshake_message(wr, &m).await?;
            // <- s, se
            let m = read_handshake_message(rd).await?;
            hs.read_message(&m, &mut buf).context("验证发起方握手消息失败")?;
        }
    }

    let remote = hs
        .get_remote_static()
        .context("握手未得到对端静态公钥")?;
    if remote.len() != 32 {
        bail!("对端静态公钥长度无效");
    }
    let mut remote_static = [0u8; 32];
    remote_static.copy_from_slice(remote);

    let transport = hs.into_transport_mode().context("进入加密传输模式失败")?;
    Ok(SecureChannel {
        state: Arc::new(Mutex::new(transport)),
        remote_static,
    })
}

impl SecureChannel {
    /// Encrypt and write one logical message, framing and fragmenting as
    /// needed. Not cancellation-safe: let it finish or tear the connection down.
    pub async fn write_logical<W: AsyncWrite + Unpin>(&self, wr: &mut W, data: &[u8]) -> Result<()> {
        if data.is_empty() {
            bail!("拒绝发送空消息");
        }
        if data.len() > MAX_LOGICAL_MESSAGE {
            bail!("消息过大（{} 字节）", data.len());
        }
        let total = data.len() as u32;
        for chunk in data.chunks(TRANSPORT_CHUNK) {
            let mut plain = Vec::with_capacity(4 + chunk.len());
            plain.extend_from_slice(&total.to_be_bytes());
            plain.extend_from_slice(chunk);

            let mut cipher = vec![0u8; plain.len() + 32];
            let written = {
                let mut state = self
                    .state
                    .lock()
                    .map_err(|_| anyhow!("加密状态不可用"))?;
                state
                    .write_message(&plain, &mut cipher)
                    .context("加密数据失败")?
            };
            cipher.truncate(written);

            wr.write_all(&(written as u32).to_be_bytes())
                .await
                .context("发送数据失败：连接已断开")?;
            wr.write_all(&cipher)
                .await
                .context("发送数据失败：连接已断开")?;
        }
        wr.flush().await.context("发送数据失败：连接已断开")?;
        Ok(())
    }

    /// Read exactly one logical message. Not cancellation-safe: do not use it
    /// inside a `select!` branch that can be cancelled halfway and then reused.
    pub async fn read_logical<R: AsyncRead + Unpin>(&self, rd: &mut R) -> Result<Vec<u8>> {
        let mut assembled: Vec<u8> = Vec::new();
        let mut expected_total: Option<usize> = None;

        loop {
            let mut lenbuf = [0u8; 4];
            rd.read_exact(&mut lenbuf)
                .await
                .context("读取数据失败：连接已断开")?;
            let cipher_len = u32::from_be_bytes(lenbuf) as usize;
            if cipher_len == 0 || cipher_len > MAX_NOISE_PACKET {
                bail!("收到长度无效的数据包（{cipher_len} 字节）");
            }
            let mut cipher = vec![0u8; cipher_len];
            rd.read_exact(&mut cipher)
                .await
                .context("读取数据失败：连接已断开")?;

            let mut plain = vec![0u8; cipher_len];
            let n = {
                let mut state = self
                    .state
                    .lock()
                    .map_err(|_| anyhow!("加密状态不可用"))?;
                state
                    .read_message(&cipher, &mut plain)
                    .context("解密或校验数据失败")?
            };
            plain.truncate(n);

            if plain.len() < 4 {
                bail!("收到过短的数据分片");
            }
            let total = u32::from_be_bytes([plain[0], plain[1], plain[2], plain[3]]) as usize;
            if total == 0 || total > MAX_LOGICAL_MESSAGE {
                bail!("收到长度无效的消息（{total} 字节）");
            }
            if let Some(previous) = expected_total {
                if previous != total {
                    bail!("分片总长度不一致");
                }
            } else {
                expected_total = Some(total);
                assembled.reserve(total);
            }
            assembled.extend_from_slice(&plain[4..]);
            if assembled.len() > total {
                bail!("收到超出声明长度的数据");
            }
            if assembled.len() == total {
                return Ok(assembled);
            }
        }
    }
}

pub fn encode_message(message: &WireMessage) -> Result<Vec<u8>> {
    bincode::serialize(message).context("编码消息失败")
}

pub fn decode_message(bytes: &[u8]) -> Result<WireMessage> {
    bincode::deserialize(bytes).context("解码消息失败")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn noise_handshake_then_bidirectional_large_messages() {
        let a_id = Identity::generate().unwrap();
        let b_id = Identity::generate().unwrap();
        let (a_io, b_io) = tokio::io::duplex(8 * 1024);
        let (mut ar, mut aw) = tokio::io::split(a_io);
        let (mut br, mut bw) = tokio::io::split(b_io);

        // Each side's read half is used by its reader and its write half by its
        // writer, mirroring the two tasks used by node.rs.
        let (a_res, b_res) = tokio::join!(
            handshake(&a_id, Role::Initiator, &mut ar, &mut aw),
            handshake(&b_id, Role::Responder, &mut br, &mut bw)
        );
        let a_chan = a_res.unwrap();
        let b_chan = b_res.unwrap();

        let out_a = vec![0xA5u8; 250_000];
        let out_b = vec![0x5Au8; 180_000];
        let ((wa, ra), (wb, rb)) = tokio::join!(
            async {
                tokio::join!(
                    a_chan.write_logical(&mut aw, &out_a),
                    a_chan.read_logical(&mut ar)
                )
            },
            async {
                tokio::join!(
                    b_chan.write_logical(&mut bw, &out_b),
                    b_chan.read_logical(&mut br)
                )
            }
        );
        wa.unwrap();
        wb.unwrap();
        let a_got = ra.unwrap();
        let b_got = rb.unwrap();
        assert_eq!(a_got, vec![0x5Au8; 180_000]);
        assert_eq!(b_got, vec![0xA5u8; 250_000]);

        let a_remote = crate::identity::device_id_from_public(&b_id.public_bytes().unwrap());
        assert_eq!(
            crate::identity::device_id_from_public(&a_chan.remote_static),
            a_remote
        );
        assert_eq!(
            crate::identity::device_id_from_public(&b_chan.remote_static),
            a_id.device_id()
        );

        // Small messages still work after the large ones.
        let text = encode_message(&WireMessage::Ping { nonce: 7 }).unwrap();
        let (w, r) = tokio::join!(
            a_chan.write_logical(&mut aw, &text),
            b_chan.read_logical(&mut br)
        );
        w.unwrap();
        assert_eq!(r.unwrap(), text);

        // Touching a closed socket is an error, not a panic.
        let _ = aw.shutdown().await;
    }
}

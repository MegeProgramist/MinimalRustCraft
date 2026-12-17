//! Primitive Java Edition wire types and length-prefixed packet framing.

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::error::{ProtocolError, Result, MAX_FRAME_LEN};

/// Encode a signed 32-bit VarInt into up to five bytes.
pub fn encode_varint(value: i32, out: &mut Vec<u8>) {
    let mut v = value as u32;
    loop {
        if v & !0x7F == 0 {
            out.push(v as u8);
            return;
        }
        out.push(((v & 0x7F) | 0x80) as u8);
        v >>= 7;
    }
}

/// Cursor over an already-read packet frame (including the packet id).
#[derive(Debug, Clone)]
pub struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub fn position(&self) -> usize {
        self.pos
    }

    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    pub fn is_empty(&self) -> bool {
        self.remaining() == 0
    }

    pub fn finish(self) -> Result<()> {
        if self.remaining() == 0 {
            Ok(())
        } else {
            Err(ProtocolError::TrailingData(self.remaining()))
        }
    }

    pub fn read_u8(&mut self) -> Result<u8> {
        let byte = *self
            .data
            .get(self.pos)
            .ok_or(ProtocolError::UnexpectedEof)?;
        self.pos += 1;
        Ok(byte)
    }

    pub fn read_bool(&mut self) -> Result<bool> {
        match self.read_u8()? {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(ProtocolError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("boolean byte was {other}, expected 0 or 1"),
            ))),
        }
    }

    pub fn read_i8(&mut self) -> Result<i8> {
        Ok(self.read_u8()? as i8)
    }

    pub fn read_u16(&mut self) -> Result<u16> {
        let mut buf = [0u8; 2];
        self.read_exact(&mut buf)?;
        Ok(u16::from_be_bytes(buf))
    }

    pub fn read_i16(&mut self) -> Result<i16> {
        Ok(self.read_u16()? as i16)
    }

    pub fn read_i32(&mut self) -> Result<i32> {
        let mut buf = [0u8; 4];
        self.read_exact(&mut buf)?;
        Ok(i32::from_be_bytes(buf))
    }

    pub fn read_i64(&mut self) -> Result<i64> {
        let mut buf = [0u8; 8];
        self.read_exact(&mut buf)?;
        Ok(i64::from_be_bytes(buf))
    }

    pub fn read_f32(&mut self) -> Result<f32> {
        let mut buf = [0u8; 4];
        self.read_exact(&mut buf)?;
        Ok(f32::from_be_bytes(buf))
    }

    pub fn read_f64(&mut self) -> Result<f64> {
        let mut buf = [0u8; 8];
        self.read_exact(&mut buf)?;
        Ok(f64::from_be_bytes(buf))
    }

    pub fn read_uuid(&mut self) -> Result<[u8; 16]> {
        let mut buf = [0u8; 16];
        self.read_exact(&mut buf)?;
        Ok(buf)
    }

    pub fn read_varlong(&mut self) -> Result<i64> {
        let mut result: u64 = 0;
        for shift in (0..70).step_by(7) {
            let byte = self.read_u8()?;
            if shift == 63 && byte & 0x80 != 0 {
                return Err(ProtocolError::VarLongTooLong);
            }
            result |= u64::from(byte & 0x7F) << shift;
            if byte & 0x80 == 0 {
                return Ok(result as i64);
            }
        }
        Err(ProtocolError::VarLongTooLong)
    }

    /// Read a non-negative VarInt count and validate an upper bound before
    /// the caller uses it for allocation.
    pub fn read_count(&mut self, max: usize) -> Result<usize> {
        let count = self.read_varint()?;
        if count < 0 {
            return Err(ProtocolError::NegativeArrayLen(count));
        }
        let count = count as usize;
        if count > max {
            return Err(ProtocolError::ArrayTooLong { got: count, max });
        }
        Ok(count)
    }

    /// Read a byte array prefixed with a VarInt byte length.
    pub fn read_byte_array(&mut self, max_bytes: usize) -> Result<Vec<u8>> {
        let len = self.read_varint()?;
        if len < 0 {
            return Err(ProtocolError::NegativeArrayLen(len));
        }
        let len = len as usize;
        if len > max_bytes {
            return Err(ProtocolError::ArrayTooLong {
                got: len,
                max: max_bytes,
            });
        }
        let mut buf = vec![0u8; len];
        self.read_exact(&mut buf)?;
        Ok(buf)
    }

    pub fn read_exact(&mut self, dest: &mut [u8]) -> Result<()> {
        let end = self
            .pos
            .checked_add(dest.len())
            .ok_or(ProtocolError::UnexpectedEof)?;
        let src = self
            .data
            .get(self.pos..end)
            .ok_or(ProtocolError::UnexpectedEof)?;
        dest.copy_from_slice(src);
        self.pos = end;
        Ok(())
    }

    pub fn read_varint(&mut self) -> Result<i32> {
        let mut result: u32 = 0;
        for shift in (0..35).step_by(7) {
            let byte = self.read_u8()?;
            if shift == 28 && byte & 0x80 != 0 {
                return Err(ProtocolError::VarIntTooLong);
            }
            if shift == 28 && byte & 0xF0 != 0 {
                return Err(ProtocolError::VarIntOverflow);
            }
            result |= u32::from(byte & 0x7F) << shift;
            if byte & 0x80 == 0 {
                return Ok(result as i32);
            }
        }
        Err(ProtocolError::VarIntTooLong)
    }

    /// Read a VarInt-length-prefixed UTF-8 string with a character limit.
    ///
    /// The byte limit is enforced before slicing/allocating so an oversized
    /// prefix cannot be used to force large allocations. A UTF-8 character is
    /// at most four bytes, matching the vanilla protocol limit.
    pub fn read_string(&mut self, max_chars: usize) -> Result<String> {
        let byte_len = self.read_varint()?;
        if byte_len < 0 {
            return Err(ProtocolError::NegativeStringLen(byte_len));
        }
        let byte_len = byte_len as usize;
        let max_bytes = max_chars.saturating_mul(4);
        if byte_len > max_bytes {
            return Err(ProtocolError::StringTooLong { max_bytes });
        }
        let end = self
            .pos
            .checked_add(byte_len)
            .ok_or(ProtocolError::UnexpectedEof)?;
        let bytes = self
            .data
            .get(self.pos..end)
            .ok_or(ProtocolError::UnexpectedEof)?;
        let text = std::str::from_utf8(bytes)?;
        if text.chars().count() > max_chars {
            return Err(ProtocolError::StringTooLong { max_bytes });
        }
        self.pos = end;
        Ok(text.to_owned())
    }
}

/// Build a packet frame body. Packet id is a VarInt followed by the payload.
#[derive(Debug, Default, Clone)]
pub struct Writer {
    buf: Vec<u8>,
}

impl Writer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            buf: Vec::with_capacity(capacity),
        }
    }

    pub fn write_u8(&mut self, value: u8) {
        self.buf.push(value);
    }

    pub fn write_bool(&mut self, value: bool) {
        self.write_u8(u8::from(value));
    }

    pub fn write_u16(&mut self, value: u16) {
        self.buf.extend_from_slice(&value.to_be_bytes());
    }

    pub fn write_i64(&mut self, value: i64) {
        self.buf.extend_from_slice(&value.to_be_bytes());
    }

    pub fn write_i16(&mut self, value: i16) {
        self.buf.extend_from_slice(&value.to_be_bytes());
    }

    pub fn write_i32(&mut self, value: i32) {
        self.buf.extend_from_slice(&value.to_be_bytes());
    }

    pub fn write_f32(&mut self, value: f32) {
        self.buf.extend_from_slice(&value.to_be_bytes());
    }

    pub fn write_f64(&mut self, value: f64) {
        self.buf.extend_from_slice(&value.to_be_bytes());
    }

    pub fn write_uuid(&mut self, value: &[u8; 16]) {
        self.buf.extend_from_slice(value);
    }

    pub fn write_varlong(&mut self, value: i64) {
        let mut v = value as u64;
        loop {
            if v & !0x7F == 0 {
                self.buf.push(v as u8);
                return;
            }
            self.buf.push(((v & 0x7F) | 0x80) as u8);
            v >>= 7;
        }
    }

    /// Write a VarInt-prefixed byte array.
    pub fn write_byte_array(&mut self, value: &[u8]) {
        self.write_varint(value.len() as i32);
        self.buf.extend_from_slice(value);
    }

    /// Write a plain text component as an anonymous network NBT String Tag
    /// (26.3 Text Component encoding for unstyled text): tag type 8 followed
    /// by a big-endian u16 byte length and Modified UTF-8 bytes (Java
    /// `DataOutput.writeUTF`, which NBT strings use on the wire). Network NBT
    /// omits the root tag name.
    pub fn write_nbt_text_component(&mut self, text: &str) {
        let mut encoded = Vec::with_capacity(text.len() + 4);
        for ch in text.chars() {
            let mut buf = [0u8; 6];
            let n = encode_modified_utf8_char(ch, &mut buf);
            if encoded.len() + n > u16::MAX as usize {
                break;
            }
            encoded.extend_from_slice(&buf[..n]);
        }
        self.write_u8(8); // TAG_String
        self.write_u16(encoded.len() as u16);
        self.buf.extend_from_slice(&encoded);
    }

    /// Write a packed block position as (x, z, y) bit fields.
    pub fn write_block_position(&mut self, x: i32, y: i32, z: i32) {
        let packed =
            ((x as i64 & 0x3FF_FFFF) << 38) | ((z as i64 & 0x3FF_FFFF) << 12) | (y as i64 & 0xFFF);
        self.write_i64(packed);
    }

    pub fn write_varint(&mut self, value: i32) {
        encode_varint(value, &mut self.buf);
    }

    pub fn write_string(&mut self, value: &str) {
        self.write_varint(value.len() as i32);
        self.buf.extend_from_slice(value.as_bytes());
    }

    pub fn write_bytes(&mut self, value: &[u8]) {
        self.buf.extend_from_slice(value);
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.buf
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub fn into_inner(self) -> Vec<u8> {
        self.buf
    }
}

/// Split a frame body into its packet id and payload slice.
pub fn split_packet(body: &[u8]) -> Result<(i32, &[u8])> {
    let mut reader = Reader::new(body);
    let id = reader.read_varint()?;
    Ok((id, &body[reader.position()..]))
}

/// Encode one Unicode scalar value as Java Modified UTF-8 (as used by NBT
/// strings / `DataOutput.writeUTF`). Returns the number of bytes written.
fn encode_modified_utf8_char(ch: char, out: &mut [u8; 6]) -> usize {
    let cp = ch as u32;
    if cp == 0 {
        out[0] = 0xC0;
        out[1] = 0x80;
        2
    } else if cp <= 0x7F {
        out[0] = cp as u8;
        1
    } else if cp <= 0x7FF {
        out[0] = (0xC0 | (cp >> 6)) as u8;
        out[1] = (0x80 | (cp & 0x3F)) as u8;
        2
    } else if cp <= 0xFFFF {
        out[0] = (0xE0 | (cp >> 12)) as u8;
        out[1] = (0x80 | ((cp >> 6) & 0x3F)) as u8;
        out[2] = (0x80 | (cp & 0x3F)) as u8;
        3
    } else {
        let v = cp - 0x1_0000;
        let units = [0xD800 + (v >> 10), 0xDC00 + (v & 0x3FF)];
        for (i, unit) in units.iter().enumerate() {
            out[i * 3] = (0xE0 | (unit >> 12)) as u8;
            out[i * 3 + 1] = (0x80 | ((unit >> 6) & 0x3F)) as u8;
            out[i * 3 + 2] = (0x80 | (unit & 0x3F)) as u8;
        }
        6
    }
}

async fn read_varint_async<R: AsyncRead + Unpin>(reader: &mut R) -> Result<i32> {
    let mut result: u32 = 0;
    for shift in (0..35).step_by(7) {
        let mut byte = [0u8; 1];
        reader.read_exact(&mut byte).await?;
        let byte = byte[0];
        if shift == 28 && byte & 0x80 != 0 {
            return Err(ProtocolError::VarIntTooLong);
        }
        if shift == 28 && byte & 0xF0 != 0 {
            return Err(ProtocolError::VarIntOverflow);
        }
        result |= u32::from(byte & 0x7F) << shift;
        if byte & 0x80 == 0 {
            return Ok(result as i32);
        }
    }
    Err(ProtocolError::VarIntTooLong)
}

/// Read one uncompressed length-prefixed frame from an async stream.
pub async fn read_frame<R: AsyncRead + Unpin>(reader: &mut R) -> Result<Vec<u8>> {
    let len = read_varint_async(reader).await?;
    if len <= 0 {
        if len == 0 {
            return Err(ProtocolError::EmptyFrame);
        }
        return Err(ProtocolError::InvalidFrameLen(len));
    }
    let len = len as usize;
    if len > MAX_FRAME_LEN {
        return Err(ProtocolError::FrameTooLarge {
            len,
            max: MAX_FRAME_LEN,
        });
    }
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body).await?;
    Ok(body)
}

/// Write one uncompressed packet frame (VarInt length followed by body).
pub async fn write_frame<W: AsyncWrite + Unpin>(writer: &mut W, body: &[u8]) -> Result<()> {
    if body.is_empty() {
        return Err(ProtocolError::EmptyFrame);
    }
    if body.len() > MAX_FRAME_LEN {
        return Err(ProtocolError::FrameTooLarge {
            len: body.len(),
            max: MAX_FRAME_LEN,
        });
    }
    let mut prefix = Vec::with_capacity(5);
    encode_varint(body.len() as i32, &mut prefix);
    writer.write_all(&prefix).await?;
    writer.write_all(body).await?;
    writer.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::duplex;

    fn varint_bytes(value: i32) -> Vec<u8> {
        let mut out = Vec::new();
        encode_varint(value, &mut out);
        out
    }

    #[test]
    fn varint_known_vectors() {
        assert_eq!(varint_bytes(0), [0x00]);
        assert_eq!(varint_bytes(1), [0x01]);
        assert_eq!(varint_bytes(127), [0x7f]);
        assert_eq!(varint_bytes(128), [0x80, 0x01]);
        assert_eq!(varint_bytes(255), [0xff, 0x01]);
        assert_eq!(varint_bytes(2_147_483_647), [0xff, 0xff, 0xff, 0xff, 0x07]);
        assert_eq!(varint_bytes(-1), [0xff, 0xff, 0xff, 0xff, 0x0f]);
        assert_eq!(varint_bytes(i32::MIN), [0x80, 0x80, 0x80, 0x80, 0x08]);
    }

    #[test]
    fn varint_roundtrip() {
        for value in [
            0,
            1,
            -1,
            127,
            128,
            255,
            2_147_483_647,
            i32::MIN,
            -123_456_789,
        ] {
            let encoded = varint_bytes(value);
            let mut reader = Reader::new(&encoded);
            assert_eq!(reader.read_varint().unwrap(), value);
            assert!(reader.is_empty());
        }
    }

    #[test]
    fn varint_rejects_truncated_and_overflow() {
        let mut reader = Reader::new(&[0x80]);
        assert!(matches!(
            reader.read_varint(),
            Err(ProtocolError::UnexpectedEof)
        ));

        let mut reader = Reader::new(&[0x80, 0x80, 0x80, 0x80, 0x80, 0x01]);
        assert!(matches!(
            reader.read_varint(),
            Err(ProtocolError::VarIntTooLong)
        ));

        let mut reader = Reader::new(&[0xff, 0xff, 0xff, 0xff, 0x1f]);
        assert!(matches!(
            reader.read_varint(),
            Err(ProtocolError::VarIntOverflow)
        ));
    }

    #[test]
    fn string_roundtrip_and_limits() {
        let mut writer = Writer::new();
        writer.write_string("Привет, мир");
        writer.write_varint(-42);
        let bytes = writer.into_inner();

        let mut reader = Reader::new(&bytes);
        assert_eq!(reader.read_string(32).unwrap(), "Привет, мир");
        assert_eq!(reader.read_varint().unwrap(), -42);
        reader.finish().unwrap();

        let mut too_long = Writer::new();
        too_long.write_varint(9);
        too_long.write_bytes(b"123456789");
        let bytes = too_long.into_inner();
        let mut reader = Reader::new(&bytes);
        assert!(matches!(
            reader.read_string(2),
            Err(ProtocolError::StringTooLong { .. })
        ));
    }

    #[test]
    fn rejects_negative_string_length_and_trailing_data() {
        let mut reader = Reader::new(&[0xff, 0xff, 0xff, 0xff, 0x0f]);
        assert!(matches!(
            reader.read_string(10),
            Err(ProtocolError::NegativeStringLen(-1))
        ));

        let bytes = [0x01, 0x02];
        let mut reader = Reader::new(&bytes);
        reader.read_u8().unwrap();
        assert!(matches!(
            reader.finish(),
            Err(ProtocolError::TrailingData(1))
        ));
    }

    #[tokio::test]
    async fn frame_roundtrip_over_duplex() {
        let (mut client, mut server) = duplex(1024);
        let mut body = Writer::new();
        body.write_varint(0);
        body.write_string("hello");
        let expected = body.into_inner();

        let send = write_frame(&mut client, &expected);
        let receive = read_frame(&mut server);
        let (sent, received) = tokio::join!(send, receive);
        sent.unwrap();
        assert_eq!(received.unwrap(), expected);
    }

    #[tokio::test]
    async fn oversized_frame_is_rejected_before_body_read() {
        let (mut client, mut server) = duplex(64);
        let mut prefix = Vec::new();
        encode_varint((MAX_FRAME_LEN + 1) as i32, &mut prefix);
        tokio::io::AsyncWriteExt::write_all(&mut client, &prefix)
            .await
            .unwrap();
        let err = read_frame(&mut server).await.unwrap_err();
        assert!(matches!(err, ProtocolError::FrameTooLarge { .. }));
    }

    #[tokio::test]
    async fn empty_frame_is_rejected() {
        let (mut client, mut server) = duplex(16);
        tokio::io::AsyncWriteExt::write_all(&mut client, &[0x00])
            .await
            .unwrap();
        let err = read_frame(&mut server).await.unwrap_err();
        assert!(matches!(err, ProtocolError::EmptyFrame));
    }
}

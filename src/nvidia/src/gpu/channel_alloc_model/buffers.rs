use super::status::ChannelAllocError;

// ---------------------------------------------------------------------------
// Bounds-Checked Little-Endian Serialization Primitives
// ---------------------------------------------------------------------------
pub(super) struct BufWriter<'a> {
    buf: &'a mut [u8],
    pos: usize,
}

impl<'a> BufWriter<'a> {
    pub(super) fn new(buf: &'a mut [u8], exact_len: usize) -> Result<Self, ChannelAllocError> {
        let slice = buf
            .get_mut(..exact_len)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        slice.fill(0);
        Ok(Self { buf: slice, pos: 0 })
    }

    pub(super) fn write_at_u8(&mut self, offset: usize, val: u8) -> Result<(), ChannelAllocError> {
        let slot = self
            .buf
            .get_mut(offset)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        *slot = val;
        Ok(())
    }

    pub(super) fn write_at_u16(
        &mut self,
        offset: usize,
        val: u16,
    ) -> Result<(), ChannelAllocError> {
        let end = offset
            .checked_add(2)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        let dst = self
            .buf
            .get_mut(offset..end)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        dst.copy_from_slice(&val.to_le_bytes());
        Ok(())
    }

    pub(super) fn write_at_u32(
        &mut self,
        offset: usize,
        val: u32,
    ) -> Result<(), ChannelAllocError> {
        let end = offset
            .checked_add(4)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        let dst = self
            .buf
            .get_mut(offset..end)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        dst.copy_from_slice(&val.to_le_bytes());
        Ok(())
    }

    pub(super) fn write_at_i32(
        &mut self,
        offset: usize,
        val: i32,
    ) -> Result<(), ChannelAllocError> {
        self.write_at_u32(offset, val as u32)
    }

    pub(super) fn write_at_u64(
        &mut self,
        offset: usize,
        val: u64,
    ) -> Result<(), ChannelAllocError> {
        let end = offset
            .checked_add(8)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        let dst = self
            .buf
            .get_mut(offset..end)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        dst.copy_from_slice(&val.to_le_bytes());
        Ok(())
    }

    pub(super) fn write_at_bytes(
        &mut self,
        offset: usize,
        src: &[u8],
    ) -> Result<(), ChannelAllocError> {
        let end = offset
            .checked_add(src.len())
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        let dst = self
            .buf
            .get_mut(offset..end)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        for (d, s) in dst.iter_mut().zip(src.iter()) {
            *d = *s;
        }
        Ok(())
    }

    pub(super) fn push_u8(&mut self, val: u8) -> Result<(), ChannelAllocError> {
        self.write_at_u8(self.pos, val)?;
        self.pos += 1;
        Ok(())
    }

    pub(super) fn push_u32(&mut self, val: u32) -> Result<(), ChannelAllocError> {
        self.write_at_u32(self.pos, val)?;
        self.pos += 4;
        Ok(())
    }

    pub(super) fn push_u64(&mut self, val: u64) -> Result<(), ChannelAllocError> {
        self.write_at_u64(self.pos, val)?;
        self.pos += 8;
        Ok(())
    }

    pub(super) fn skip(&mut self, bytes: usize) -> Result<(), ChannelAllocError> {
        let next = self
            .pos
            .checked_add(bytes)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        if next > self.buf.len() {
            return Err(ChannelAllocError::BufferTooSmall);
        }
        self.pos = next;
        Ok(())
    }

    pub(super) fn finish(self) -> usize {
        self.buf.len()
    }
}

pub(super) struct BufReader<'a> {
    buf: &'a [u8],
}

impl<'a> BufReader<'a> {
    pub(super) fn new(buf: &'a [u8], min_len: usize) -> Result<Self, ChannelAllocError> {
        if buf.len() < min_len {
            return Err(ChannelAllocError::BufferTooSmall);
        }
        Ok(Self { buf })
    }

    pub(super) fn read_u32(&self, offset: usize) -> Result<u32, ChannelAllocError> {
        let end = offset
            .checked_add(4)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        let src = self
            .buf
            .get(offset..end)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        let bytes: [u8; 4] = src
            .try_into()
            .map_err(|_| ChannelAllocError::BufferTooSmall)?;
        Ok(u32::from_le_bytes(bytes))
    }

    pub(super) fn read_u64(&self, offset: usize) -> Result<u64, ChannelAllocError> {
        let end = offset
            .checked_add(8)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        let src = self
            .buf
            .get(offset..end)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        let bytes: [u8; 8] = src
            .try_into()
            .map_err(|_| ChannelAllocError::BufferTooSmall)?;
        Ok(u64::from_le_bytes(bytes))
    }

    pub(super) fn read_bytes<const N: usize>(
        &self,
        offset: usize,
    ) -> Result<[u8; N], ChannelAllocError> {
        let end = offset
            .checked_add(N)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        let src = self
            .buf
            .get(offset..end)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        src.try_into()
            .map_err(|_| ChannelAllocError::BufferTooSmall)
    }
}

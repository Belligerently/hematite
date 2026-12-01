// SPDX-License-Identifier: GPL-3.0-or-later
//! Bounds-checked little-endian reads.

use crate::{Error, Result};

#[derive(Clone, Copy)]
pub(crate) struct Bytes<'a>(pub &'a [u8]);

impl<'a> Bytes<'a> {
    pub fn slice(&self, offset: usize, len: usize, what: &'static str) -> Result<&'a [u8]> {
        offset
            .checked_add(len)
            .and_then(|end| self.0.get(offset..end))
            .ok_or(Error::Truncated { what, offset })
    }

    fn array<const N: usize>(&self, offset: usize, what: &'static str) -> Result<[u8; N]> {
        Ok(self.slice(offset, N, what)?.try_into().unwrap())
    }

    pub fn u16(&self, offset: usize, what: &'static str) -> Result<u16> {
        Ok(u16::from_le_bytes(self.array(offset, what)?))
    }

    pub fn u32(&self, offset: usize, what: &'static str) -> Result<u32> {
        Ok(u32::from_le_bytes(self.array(offset, what)?))
    }

    pub fn u64(&self, offset: usize, what: &'static str) -> Result<u64> {
        Ok(u64::from_le_bytes(self.array(offset, what)?))
    }

    pub fn cstr(&self, offset: usize, what: &'static str) -> Result<String> {
        let rest = self.0.get(offset..).ok_or(Error::Truncated { what, offset })?;
        let end = rest
            .iter()
            .take(4096)
            .position(|&c| c == 0)
            .ok_or(Error::Truncated { what, offset })?;
        Ok(String::from_utf8_lossy(&rest[..end]).into_owned())
    }
}

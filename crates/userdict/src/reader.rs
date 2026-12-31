//! 從位元組切片讀小端序整數。位移超出範圍或計算溢位時回傳 `None`，不會 panic。

const U16_SIZE: usize = 2;
const U32_SIZE: usize = 4;

pub(crate) fn u16_at(bytes: &[u8], offset: usize) -> Option<u16> {
    let end = offset.checked_add(U16_SIZE)?;
    let raw: [u8; U16_SIZE] = bytes.get(offset..end)?.try_into().ok()?;
    Some(u16::from_le_bytes(raw))
}

pub(crate) fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    let end = offset.checked_add(U32_SIZE)?;
    let raw: [u8; U32_SIZE] = bytes.get(offset..end)?.try_into().ok()?;
    Some(u32::from_le_bytes(raw))
}

/// 把 u32 位移或長度轉成 `usize`。在 16 位元平台放不下時回傳 `None`。
pub(crate) fn usize_at(bytes: &[u8], offset: usize) -> Option<usize> {
    usize::try_from(u32_at(bytes, offset)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_little_endian_values() {
        let bytes = [0x34, 0x12, 0x78, 0x56, 0xBC, 0x9A];
        assert_eq!(u16_at(&bytes, 0), Some(0x1234));
        assert_eq!(u16_at(&bytes, 4), Some(0x9ABC));
        assert_eq!(u32_at(&bytes, 0), Some(0x5678_1234));
        assert_eq!(u32_at(&bytes, 2), Some(0x9ABC_5678));
        assert_eq!(usize_at(&bytes, 2), Some(0x9ABC_5678));
    }

    #[test]
    fn out_of_range_reads_return_none() {
        let bytes = [1u8, 2, 3];
        assert_eq!(u16_at(&bytes, 2), None);
        assert_eq!(u16_at(&bytes, 3), None);
        assert_eq!(u32_at(&bytes, 0), None);
        assert_eq!(u16_at(&bytes, usize::MAX), None);
        assert_eq!(u32_at(&bytes, usize::MAX - 1), None);
        assert_eq!(u16_at(&[], 0), None);
    }
}

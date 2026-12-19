//! A vendor_boot image of header version 4, as MediaTek phones whose recovery
//! ramdisk is a fragment of vendor_boot carry it: its header, its vendor
//! ramdisk fragments, its device tree, the table that locates the fragments
//! and its bootconfig. The recovery fragment (`type` 2) is the one Skyward
//! replaces, as it replaces a stock recovery's ramdisk on phones that have a
//! recovery partition.

use anyhow::{ensure, Context, Result};

/// The vendor ramdisk's fragment type that the bootloader loads in recovery.
const TYPE_RECOVERY: u32 = 2;
/// The length of the name in one table entry, and of its board ids.
const NAME_LEN: usize = 32;
const BOARD_IDS: usize = 16;
/// The fields before the name in one table entry: size, offset and type.
const ENTRY_FIELDS: usize = 12;
/// The table entry laid out by the version 4 header.
const ENTRY_LEN: usize = ENTRY_FIELDS + NAME_LEN + BOARD_IDS * 4;

/// One vendor ramdisk fragment: what the table says of it and its bytes.
pub struct Fragment {
    pub kind: u32,
    pub name: String,
    pub board_id: [u32; BOARD_IDS],
    pub data: Vec<u8>,
}

/// A vendor_boot image split into the parts it is laid out in.
pub struct VendorBoot {
    /// The header bytes exactly as the stock image has them, with the vendor
    /// ramdisk's size updated when the image is written out again.
    header: Vec<u8>,
    page: usize,
    pub dtb: Vec<u8>,
    pub fragments: Vec<Fragment>,
    pub bootconfig: Vec<u8>,
}

fn u32_at(bytes: &[u8], at: usize, what: &str) -> Result<u32> {
    let end = at.checked_add(4).context("offset overflow")?;
    let slice = bytes.get(at..end).with_context(|| format!("{what} runs past the end of the image"))?;
    Ok(u32::from_le_bytes(slice.try_into().expect("four bytes")))
}

fn align(n: usize, page: usize) -> usize {
    n.div_ceil(page) * page
}

impl VendorBoot {
    /// Read the parts of `bytes`, which must start with a version 4
    /// vendor_boot header carrying a ramdisk table.
    pub fn read(bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.starts_with(b"VNDRBOOT"), "not a vendor_boot image: it does not start with VNDRBOOT");
        let version = u32_at(bytes, 8, "the header version")?;
        ensure!(version >= 4, "vendor_boot header version {version} has no ramdisk table; only version 4 and later is supported");
        let page = u32_at(bytes, 12, "the page size")? as usize;
        ensure!(page.is_power_of_two() && page >= 2048, "the vendor_boot page size {page} is not a power of two");
        let ramdisk_size = u32_at(bytes, 24, "the vendor ramdisk size")? as usize;
        let header_size = u32_at(bytes, 2096, "the header size")? as usize;
        let dtb_size = u32_at(bytes, 2100, "the dtb size")? as usize;
        let table_size = u32_at(bytes, 2112, "the ramdisk table size")? as usize;
        let entry_num = u32_at(bytes, 2116, "the ramdisk table entry count")? as usize;
        let entry_size = u32_at(bytes, 2120, "the ramdisk table entry size")? as usize;
        let bootconfig_size = u32_at(bytes, 2124, "the bootconfig size")? as usize;
        ensure!(header_size >= 2128 && header_size <= page, "the vendor_boot header size {header_size} does not fit its {page}-byte page");
        ensure!(entry_size >= ENTRY_LEN, "the ramdisk table entry size {entry_size} is too small for its fields");
        ensure!(table_size >= entry_num * entry_size, "the ramdisk table of {table_size} bytes holds no {entry_num} entries of {entry_size} bytes");

        let ramdisk_at = align(header_size, page);
        let dtb_at = align(ramdisk_at + ramdisk_size, page);
        let table_at = align(dtb_at + dtb_size, page);
        let bootconfig_at = align(table_at + table_size, page);
        let end = bootconfig_at + bootconfig_size;
        ensure!(end <= bytes.len(), "the vendor_boot layout runs past the {}-byte image", bytes.len());

        let ramdisk = &bytes[ramdisk_at..ramdisk_at + ramdisk_size];
        let table = &bytes[table_at..table_at + entry_num * entry_size];
        let mut fragments = Vec::with_capacity(entry_num);
        for k in 0..entry_num {
            let entry = &table[k * entry_size..(k + 1) * entry_size];
            let size = u32_at(entry, 0, "a fragment size")? as usize;
            let offset = u32_at(entry, 4, "a fragment offset")? as usize;
            let kind = u32_at(entry, 8, "a fragment type")?;
            let name_bytes = &entry[ENTRY_FIELDS..ENTRY_FIELDS + NAME_LEN];
            let name_len = name_bytes.iter().position(|b| *b == 0).unwrap_or(NAME_LEN);
            let name = std::str::from_utf8(&name_bytes[..name_len]).context("a fragment name that is not text")?.to_string();
            let mut board_id = [0u32; BOARD_IDS];
            for (i, id) in board_id.iter_mut().enumerate() {
                let at = ENTRY_FIELDS + NAME_LEN + i * 4;
                *id = u32_at(entry, at, "a fragment board id")?;
            }
            let frag_end = offset.checked_add(size).context("fragment offset overflow")?;
            ensure!(frag_end <= ramdisk.len(), "fragment {k} ({name}) runs past the {}-byte vendor ramdisk", ramdisk.len());
            fragments.push(Fragment { kind, name, board_id, data: ramdisk[offset..frag_end].to_vec() });
        }

        Ok(VendorBoot {
            header: bytes[..header_size].to_vec(),
            page,
            dtb: bytes[dtb_at..dtb_at + dtb_size].to_vec(),
            fragments,
            bootconfig: bytes[bootconfig_at..bootconfig_at + bootconfig_size].to_vec(),
        })
    }

    /// The index of the fragment the bootloader loads in recovery.
    pub fn recovery_fragment(&self) -> Option<usize> {
        self.fragments.iter().position(|f| f.kind == TYPE_RECOVERY).or_else(|| self.fragments.iter().position(|f| f.name == "recovery"))
    }

    /// The vendor ramdisk's size: all its fragments, one after another.
    pub fn vendor_ramdisk_size(&self) -> usize {
        self.fragments.iter().map(|f| f.data.len()).sum()
    }

    /// The image the parts make, with the fragments laid out one after
    /// another in the order they are in, their offsets and the header's
    /// ramdisk size taken from what they hold. The parts after the ramdisk
    /// (device tree, table and bootconfig) each start on a page boundary.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let page = self.page;
        let ramdisk_size = u32::try_from(self.vendor_ramdisk_size()).context("the vendor ramdisk is larger than 4 GiB")?;
        let mut header = self.header.clone();
        ensure!(header.len() >= 2128, "the header is shorter than its fields");
        header[24..28].copy_from_slice(&ramdisk_size.to_le_bytes());

        let mut entries = Vec::new();
        let mut ramdisk = Vec::with_capacity(ramdisk_size as usize);
        for frag in &self.fragments {
            let offset = u32::try_from(ramdisk.len()).context("a ramdisk fragment starts past 4 GiB")?;
            let size = u32::try_from(frag.data.len()).context("a ramdisk fragment is larger than 4 GiB")?;
            ramdisk.extend_from_slice(&frag.data);
            let name_bytes = frag.name.as_bytes();
            ensure!(name_bytes.len() <= NAME_LEN && !name_bytes.contains(&0), "fragment name {:?} does not fit its 32-byte field", frag.name);
            let mut entry = vec![0u8; ENTRY_LEN];
            entry[0..4].copy_from_slice(&size.to_le_bytes());
            entry[4..8].copy_from_slice(&offset.to_le_bytes());
            entry[8..12].copy_from_slice(&frag.kind.to_le_bytes());
            entry[ENTRY_FIELDS..ENTRY_FIELDS + name_bytes.len()].copy_from_slice(name_bytes);
            for (i, id) in frag.board_id.iter().enumerate() {
                let at = ENTRY_FIELDS + NAME_LEN + i * 4;
                entry[at..at + 4].copy_from_slice(&id.to_le_bytes());
            }
            entries.push(entry);
        }

        let mut out = Vec::new();
        out.extend_from_slice(&header);
        out.resize(align(out.len(), page), 0);
        out.extend_from_slice(&ramdisk);
        out.resize(align(out.len(), page), 0);
        out.extend_from_slice(&self.dtb);
        out.resize(align(out.len(), page), 0);
        for entry in &entries {
            out.extend_from_slice(entry);
        }
        out.resize(align(out.len(), page), 0);
        out.extend_from_slice(&self.bootconfig);
        out.resize(align(out.len(), page), 0);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small version 4 image with two fragments, laid out as the tool that
    /// makes them does.
    fn sample() -> Vec<u8> {
        let page = 4096usize;
        let frags: [(&str, u32, &[u8]); 2] = [("", 1, b"platform-ramdisk"), ("recovery", 2, b"recovery-ramdisk")];
        let mut header = vec![0u8; 2128];
        header[..8].copy_from_slice(b"VNDRBOOT");
        header[8..12].copy_from_slice(&4u32.to_le_bytes());
        header[12..16].copy_from_slice(&(page as u32).to_le_bytes());
        let ramdisk_size: usize = frags.iter().map(|f| f.2.len()).sum();
        header[24..28].copy_from_slice(&(ramdisk_size as u32).to_le_bytes());
        header[2096..2100].copy_from_slice(&2128u32.to_le_bytes());
        header[2100..2104].copy_from_slice(&8u32.to_le_bytes());
        header[2112..2116].copy_from_slice(&((frags.len() * ENTRY_LEN) as u32).to_le_bytes());
        header[2116..2120].copy_from_slice(&(frags.len() as u32).to_le_bytes());
        header[2120..2124].copy_from_slice(&(ENTRY_LEN as u32).to_le_bytes());
        header[2124..2128].copy_from_slice(&5u32.to_le_bytes());

        let mut table = Vec::new();
        let mut offset = 0u32;
        for (name, kind, data) in frags {
            let mut e = [0u8; ENTRY_LEN];
            e[0..4].copy_from_slice(&(data.len() as u32).to_le_bytes());
            e[4..8].copy_from_slice(&offset.to_le_bytes());
            e[8..12].copy_from_slice(&kind.to_le_bytes());
            e[ENTRY_FIELDS..ENTRY_FIELDS + name.len()].copy_from_slice(name.as_bytes());
            table.extend_from_slice(&e);
            offset += data.len() as u32;
        }

        let mut out = header;
        out.resize(page, 0);
        for (_, _, data) in frags {
            out.extend_from_slice(data);
        }
        out.resize(align(out.len(), page), 0);
        out.extend_from_slice(b"DTBDTBDT");
        out.resize(align(out.len(), page), 0);
        out.extend_from_slice(&table);
        out.resize(align(out.len(), page), 0);
        out.extend_from_slice(b"abcde");
        out.resize(align(out.len(), page), 0);
        out
    }

    #[test]
    fn a_vendor_boot_image_keeps_its_parts_when_written_again() {
        let bytes = sample();
        let vb = VendorBoot::read(&bytes).unwrap();
        assert_eq!(vb.recovery_fragment(), Some(1));
        assert_eq!(vb.fragments[0].kind, 1);
        assert_eq!(vb.fragments[1].name, "recovery");
        assert_eq!(vb.fragments[1].data, b"recovery-ramdisk");
        assert_eq!(vb.dtb, b"DTBDTBDT");
        assert_eq!(vb.bootconfig, b"abcde");
        assert_eq!(vb.to_bytes().unwrap(), bytes, "an unchanged image is the same bytes again");
    }

    #[test]
    fn a_longer_fragment_moves_the_parts_after_it_and_the_size_in_the_header() {
        let mut vb = VendorBoot::read(&sample()).unwrap();
        vb.fragments[1].data.extend_from_slice(b"-grown");
        let bytes = vb.to_bytes().unwrap();
        let back = VendorBoot::read(&bytes).unwrap();
        assert_eq!(back.fragments[1].data, b"recovery-ramdisk-grown");
        assert_eq!(back.dtb, b"DTBDTBDT");
        assert_eq!(back.bootconfig, b"abcde");
        assert_eq!(bytes[24..28], (vb.vendor_ramdisk_size() as u32).to_le_bytes());
        assert!(back.to_bytes().unwrap() == bytes);
    }
}

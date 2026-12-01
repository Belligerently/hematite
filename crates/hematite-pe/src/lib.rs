// SPDX-License-Identifier: GPL-3.0-or-later
//! Minimal, dependency-free PE32+ parser.
//!
//! Xbox One titles (retail, dev-mode and homebrew) ship as ordinary x86-64
//! PE32+ images. This crate reads the parts the loader and inspector need:
//! headers, sections, imports, exports, base relocations and the TLS
//! directory. Everything is parsed from an in-memory byte slice and every
//! offset is bounds-checked, since input files are untrusted.

use std::fmt;

mod read;
use read::Bytes;

/// Data directory indices (IMAGE_DIRECTORY_ENTRY_*).
pub mod dir {
    pub const EXPORT: usize = 0;
    pub const IMPORT: usize = 1;
    pub const RESOURCE: usize = 2;
    pub const EXCEPTION: usize = 3;
    pub const BASERELOC: usize = 5;
    pub const TLS: usize = 9;
    pub const LOAD_CONFIG: usize = 10;
    pub const IAT: usize = 12;
    pub const DELAY_IMPORT: usize = 13;
}

pub const MACHINE_AMD64: u16 = 0x8664;
const OPTIONAL_MAGIC_PE32_PLUS: u16 = 0x20b;

/// Section characteristics flags.
pub mod scn {
    pub const CNT_CODE: u32 = 0x0000_0020;
    pub const CNT_UNINITIALIZED_DATA: u32 = 0x0000_0080;
    pub const MEM_EXECUTE: u32 = 0x2000_0000;
    pub const MEM_READ: u32 = 0x4000_0000;
    pub const MEM_WRITE: u32 = 0x8000_0000;
}

#[derive(Debug)]
pub enum Error {
    Truncated { what: &'static str, offset: usize },
    BadMagic(&'static str),
    Unsupported(String),
    BadRva(u32),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Truncated { what, offset } => {
                write!(f, "file truncated while reading {what} at offset {offset:#x}")
            }
            Error::BadMagic(what) => write!(f, "bad {what} signature"),
            Error::Unsupported(why) => write!(f, "unsupported image: {why}"),
            Error::BadRva(rva) => write!(f, "RVA {rva:#x} is not inside any section"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, Copy, Default)]
pub struct DataDirectory {
    pub rva: u32,
    pub size: u32,
}

impl DataDirectory {
    pub fn is_present(&self) -> bool {
        self.rva != 0 && self.size != 0
    }
}

#[derive(Debug, Clone)]
pub struct Section {
    pub name: String,
    pub virtual_size: u32,
    pub virtual_address: u32,
    pub raw_size: u32,
    pub raw_offset: u32,
    pub characteristics: u32,
}

impl Section {
    /// Size this section occupies once mapped.
    pub fn mapped_size(&self) -> u32 {
        self.virtual_size.max(self.raw_size)
    }

    pub fn contains_rva(&self, rva: u32) -> bool {
        rva >= self.virtual_address && rva < self.virtual_address.saturating_add(self.mapped_size())
    }

    pub fn perms_string(&self) -> String {
        let c = self.characteristics;
        format!(
            "{}{}{}",
            if c & scn::MEM_READ != 0 { 'r' } else { '-' },
            if c & scn::MEM_WRITE != 0 { 'w' } else { '-' },
            if c & scn::MEM_EXECUTE != 0 { 'x' } else { '-' },
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportName {
    Name { hint: u16, name: String },
    Ordinal(u16),
}

impl fmt::Display for ImportName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImportName::Name { name, .. } => f.write_str(name),
            ImportName::Ordinal(o) => write!(f, "#{o}"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ImportedSymbol {
    pub name: ImportName,
    /// RVA of the IAT slot the loader must fill with the resolved address.
    pub iat_rva: u32,
}

#[derive(Debug, Clone)]
pub struct ImportedDll {
    pub dll: String,
    pub delay_loaded: bool,
    pub symbols: Vec<ImportedSymbol>,
}

#[derive(Debug, Clone)]
pub struct Export {
    pub ordinal: u32,
    pub name: Option<String>,
    pub rva: u32,
    /// "OTHERDLL.Func" when the export is a forwarder.
    pub forwarder: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelocKind {
    Absolute,
    HighLow,
    Dir64,
    Other(u8),
}

#[derive(Debug, Clone, Copy)]
pub struct Relocation {
    pub rva: u32,
    pub kind: RelocKind,
}

#[derive(Debug, Clone, Copy)]
pub struct TlsDirectory {
    /// These four are virtual addresses (not RVAs) relative to the preferred image base.
    pub raw_data_start: u64,
    pub raw_data_end: u64,
    pub index_address: u64,
    pub callbacks_address: u64,
    pub zero_fill_size: u32,
}

#[derive(Debug, Clone)]
pub struct OptionalHeader {
    pub entry_point: u32,
    pub image_base: u64,
    pub section_alignment: u32,
    pub file_alignment: u32,
    pub size_of_image: u32,
    pub size_of_headers: u32,
    pub subsystem: u16,
    pub dll_characteristics: u16,
    pub stack_reserve: u64,
    pub stack_commit: u64,
    pub heap_reserve: u64,
    pub heap_commit: u64,
    pub data_directories: Vec<DataDirectory>,
}

/// A parsed PE32+ image backed by the original file bytes.
pub struct PeFile<'a> {
    data: &'a [u8],
    pub machine: u16,
    pub timestamp: u32,
    pub characteristics: u16,
    pub optional: OptionalHeader,
    pub sections: Vec<Section>,
}

impl<'a> PeFile<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self> {
        let b = Bytes(data);
        if b.u16(0, "DOS header")? != 0x5a4d {
            return Err(Error::BadMagic("MZ"));
        }
        let pe_off = b.u32(0x3c, "e_lfanew")? as usize;
        if b.u32(pe_off, "PE signature")? != 0x0000_4550 {
            return Err(Error::BadMagic("PE"));
        }
        let coff = pe_off + 4;
        let machine = b.u16(coff, "COFF header")?;
        let nsections = b.u16(coff + 2, "COFF header")? as usize;
        let timestamp = b.u32(coff + 4, "COFF header")?;
        let opt_size = b.u16(coff + 16, "COFF header")? as usize;
        let characteristics = b.u16(coff + 18, "COFF header")?;
        if machine != MACHINE_AMD64 {
            return Err(Error::Unsupported(format!("machine {machine:#06x} (expected AMD64)")));
        }

        let o = coff + 20;
        if b.u16(o, "optional header")? != OPTIONAL_MAGIC_PE32_PLUS {
            return Err(Error::Unsupported("not a PE32+ image".into()));
        }
        let ndirs = (b.u32(o + 108, "optional header")? as usize).min(16);
        let mut data_directories = Vec::with_capacity(16);
        for i in 0..ndirs {
            let d = o + 112 + i * 8;
            data_directories.push(DataDirectory {
                rva: b.u32(d, "data directory")?,
                size: b.u32(d + 4, "data directory")?,
            });
        }
        data_directories.resize(16, DataDirectory::default());

        let optional = OptionalHeader {
            entry_point: b.u32(o + 16, "optional header")?,
            image_base: b.u64(o + 24, "optional header")?,
            section_alignment: b.u32(o + 32, "optional header")?,
            file_alignment: b.u32(o + 36, "optional header")?,
            size_of_image: b.u32(o + 56, "optional header")?,
            size_of_headers: b.u32(o + 60, "optional header")?,
            subsystem: b.u16(o + 68, "optional header")?,
            dll_characteristics: b.u16(o + 70, "optional header")?,
            stack_reserve: b.u64(o + 72, "optional header")?,
            stack_commit: b.u64(o + 80, "optional header")?,
            heap_reserve: b.u64(o + 88, "optional header")?,
            heap_commit: b.u64(o + 96, "optional header")?,
            data_directories,
        };

        let sec_off = o + opt_size;
        let mut sections = Vec::with_capacity(nsections);
        for i in 0..nsections {
            let s = sec_off + i * 40;
            let raw_name = b.slice(s, 8, "section header")?;
            let end = raw_name.iter().position(|&c| c == 0).unwrap_or(8);
            sections.push(Section {
                name: String::from_utf8_lossy(&raw_name[..end]).into_owned(),
                virtual_size: b.u32(s + 8, "section header")?,
                virtual_address: b.u32(s + 12, "section header")?,
                raw_size: b.u32(s + 16, "section header")?,
                raw_offset: b.u32(s + 20, "section header")?,
                characteristics: b.u32(s + 36, "section header")?,
            });
        }

        Ok(PeFile {
            data,
            machine,
            timestamp,
            characteristics,
            optional,
            sections,
        })
    }

    pub fn data(&self) -> &'a [u8] {
        self.data
    }

    pub fn is_dll(&self) -> bool {
        self.characteristics & 0x2000 != 0
    }

    pub fn directory(&self, index: usize) -> DataDirectory {
        self.optional.data_directories[index]
    }

    /// Translate an RVA to an offset in the file.
    pub fn rva_to_offset(&self, rva: u32) -> Result<usize> {
        if rva < self.optional.size_of_headers {
            return Ok(rva as usize);
        }
        for s in &self.sections {
            if rva >= s.virtual_address && rva < s.virtual_address.saturating_add(s.raw_size.max(s.virtual_size)) {
                let delta = rva - s.virtual_address;
                if delta >= s.raw_size {
                    // Inside the zero-filled tail; not backed by file data.
                    return Err(Error::BadRva(rva));
                }
                return Ok(s.raw_offset as usize + delta as usize);
            }
        }
        Err(Error::BadRva(rva))
    }

    fn bytes(&self) -> Bytes<'a> {
        Bytes(self.data)
    }

    fn u16_at_rva(&self, rva: u32) -> Result<u16> {
        self.bytes().u16(self.rva_to_offset(rva)?, "u16 at RVA")
    }
    fn u32_at_rva(&self, rva: u32) -> Result<u32> {
        self.bytes().u32(self.rva_to_offset(rva)?, "u32 at RVA")
    }
    fn u64_at_rva(&self, rva: u32) -> Result<u64> {
        self.bytes().u64(self.rva_to_offset(rva)?, "u64 at RVA")
    }
    fn cstr_at_rva(&self, rva: u32) -> Result<String> {
        self.bytes().cstr(self.rva_to_offset(rva)?, "string")
    }

    /// Regular and delay-load imports, in directory order.
    pub fn imports(&self) -> Result<Vec<ImportedDll>> {
        let mut out = Vec::new();

        let d = self.directory(dir::IMPORT);
        if d.is_present() {
            let mut desc = d.rva;
            loop {
                let ilt = self.u32_at_rva(desc)?;
                let name_rva = self.u32_at_rva(desc + 12)?;
                let iat = self.u32_at_rva(desc + 16)?;
                if name_rva == 0 && iat == 0 {
                    break;
                }
                let dll = self.cstr_at_rva(name_rva)?;
                // Some linkers leave the ILT empty; the IAT then holds the names on disk.
                let lookup = if ilt != 0 { ilt } else { iat };
                let symbols = self.read_thunks(lookup, iat)?;
                out.push(ImportedDll {
                    dll,
                    delay_loaded: false,
                    symbols,
                });
                desc += 20;
            }
        }

        let d = self.directory(dir::DELAY_IMPORT);
        if d.is_present() {
            let mut desc = d.rva;
            loop {
                // IMAGE_DELAYLOAD_DESCRIPTOR: attrs, name, hmod, IAT, INT, ...
                let name_rva = self.u32_at_rva(desc + 4)?;
                let iat = self.u32_at_rva(desc + 12)?;
                let int = self.u32_at_rva(desc + 16)?;
                if name_rva == 0 {
                    break;
                }
                let dll = self.cstr_at_rva(name_rva)?;
                let symbols = self.read_thunks(int, iat)?;
                out.push(ImportedDll {
                    dll,
                    delay_loaded: true,
                    symbols,
                });
                desc += 32;
            }
        }

        Ok(out)
    }

    fn read_thunks(&self, lookup_rva: u32, iat_rva: u32) -> Result<Vec<ImportedSymbol>> {
        let mut symbols = Vec::new();
        let mut i = 0u32;
        loop {
            let thunk = self.u64_at_rva(lookup_rva + i * 8)?;
            if thunk == 0 {
                break;
            }
            let name = if thunk & (1 << 63) != 0 {
                ImportName::Ordinal(thunk as u16)
            } else {
                let hn = (thunk & 0x7fff_ffff) as u32;
                ImportName::Name {
                    hint: self.u16_at_rva(hn)?,
                    name: self.cstr_at_rva(hn + 2)?,
                }
            };
            symbols.push(ImportedSymbol {
                name,
                iat_rva: iat_rva + i * 8,
            });
            i += 1;
            if i > 1 << 16 {
                return Err(Error::Unsupported("unterminated import thunk table".into()));
            }
        }
        Ok(symbols)
    }

    /// Exported symbols (mostly relevant for DLLs).
    pub fn exports(&self) -> Result<Vec<Export>> {
        let d = self.directory(dir::EXPORT);
        if !d.is_present() {
            return Ok(Vec::new());
        }
        let base = self.u32_at_rva(d.rva + 16)?;
        let nfuncs = self.u32_at_rva(d.rva + 20)?;
        let nnames = self.u32_at_rva(d.rva + 24)?;
        let funcs = self.u32_at_rva(d.rva + 28)?;
        let names = self.u32_at_rva(d.rva + 32)?;
        let ords = self.u32_at_rva(d.rva + 36)?;
        if nfuncs > 1 << 16 || nnames > 1 << 16 {
            return Err(Error::Unsupported("export table too large".into()));
        }

        let mut name_of = vec![None; nfuncs as usize];
        for i in 0..nnames {
            let idx = self.u16_at_rva(ords + i * 2)? as usize;
            let n = self.cstr_at_rva(self.u32_at_rva(names + i * 4)?)?;
            if let Some(slot) = name_of.get_mut(idx) {
                *slot = Some(n);
            }
        }

        let mut out = Vec::new();
        for (i, name) in name_of.into_iter().enumerate() {
            let rva = self.u32_at_rva(funcs + i as u32 * 4)?;
            if rva == 0 {
                continue;
            }
            let forwarder = if rva >= d.rva && rva < d.rva + d.size {
                Some(self.cstr_at_rva(rva)?)
            } else {
                None
            };
            out.push(Export {
                ordinal: base + i as u32,
                name,
                rva,
                forwarder,
            });
        }
        Ok(out)
    }

    /// Base relocations, flattened.
    pub fn relocations(&self) -> Result<Vec<Relocation>> {
        let d = self.directory(dir::BASERELOC);
        let mut out = Vec::new();
        if !d.is_present() {
            return Ok(out);
        }
        let mut off = 0u32;
        while off + 8 <= d.size {
            let page = self.u32_at_rva(d.rva + off)?;
            let block = self.u32_at_rva(d.rva + off + 4)?;
            if block < 8 {
                break;
            }
            for e in 0..(block - 8) / 2 {
                let entry = self.u16_at_rva(d.rva + off + 8 + e * 2)?;
                let kind = match (entry >> 12) as u8 {
                    0 => RelocKind::Absolute,
                    3 => RelocKind::HighLow,
                    10 => RelocKind::Dir64,
                    k => RelocKind::Other(k),
                };
                out.push(Relocation {
                    rva: page + (entry & 0xfff) as u32,
                    kind,
                });
            }
            off += block;
        }
        Ok(out)
    }

    pub fn tls(&self) -> Result<Option<TlsDirectory>> {
        let d = self.directory(dir::TLS);
        if !d.is_present() {
            return Ok(None);
        }
        Ok(Some(TlsDirectory {
            raw_data_start: self.u64_at_rva(d.rva)?,
            raw_data_end: self.u64_at_rva(d.rva + 8)?,
            index_address: self.u64_at_rva(d.rva + 16)?,
            callbacks_address: self.u64_at_rva(d.rva + 24)?,
            zero_fill_size: self.u32_at_rva(d.rva + 32)?,
        }))
    }
}

pub fn subsystem_name(subsystem: u16) -> &'static str {
    match subsystem {
        1 => "native",
        2 => "windows-gui",
        3 => "windows-cui",
        10 => "efi-application",
        14 => "xbox",
        _ => "unknown",
    }
}

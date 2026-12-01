// SPDX-License-Identifier: GPL-3.0-or-later
//! Everything the inspector shows about an executable, computed once per title.

use std::path::Path;

use hematite_pe::PeFile;

pub struct SectionInfo {
    pub name: String,
    pub rva: u32,
    pub virtual_size: u32,
    pub raw_size: u32,
    pub perms: String,
}

pub struct ImportInfo {
    pub name: String,
    pub implemented: bool,
}

pub struct DllInfo {
    pub name: String,
    pub delay_loaded: bool,
    pub imports: Vec<ImportInfo>,
}

impl DllInfo {
    pub fn implemented(&self) -> usize {
        self.imports.iter().filter(|i| i.implemented).count()
    }
}

pub struct Inspection {
    pub headers: Vec<(&'static str, String)>,
    pub sections: Vec<SectionInfo>,
    pub dlls: Vec<DllInfo>,
}

impl Inspection {
    pub fn total_imports(&self) -> usize {
        self.dlls.iter().map(|d| d.imports.len()).sum()
    }

    pub fn implemented_imports(&self) -> usize {
        self.dlls.iter().map(DllInfo::implemented).sum()
    }

    pub fn coverage(&self) -> f32 {
        match self.total_imports() {
            0 => 1.0,
            n => self.implemented_imports() as f32 / n as f32,
        }
    }

    pub fn load(exe: &Path) -> Result<Inspection, String> {
        let data = std::fs::read(exe).map_err(|e| format!("{}: {e}", exe.display()))?;
        let pe = PeFile::parse(&data).map_err(|e| e.to_string())?;
        let o = &pe.optional;
        let relocs = pe.relocations().map_err(|e| e.to_string())?.len();
        let tls = pe.tls().map_err(|e| e.to_string())?.is_some();

        let headers = vec![
            ("Kind", if pe.is_dll() { "DLL" } else { "Executable" }.to_string()),
            (
                "Subsystem",
                format!("{} ({})", o.subsystem, hematite_pe::subsystem_name(o.subsystem)),
            ),
            ("Image base", format!("{:#x}", o.image_base)),
            ("Image size", format!("{:#x}", o.size_of_image)),
            ("Entry point", format!("{:#x} (RVA)", o.entry_point)),
            (
                "Stack",
                format!("reserve {:#x}, commit {:#x}", o.stack_reserve, o.stack_commit),
            ),
            ("Relocations", relocs.to_string()),
            ("TLS", if tls { "yes" } else { "no" }.to_string()),
        ];

        let sections = pe
            .sections
            .iter()
            .map(|s| SectionInfo {
                name: s.name.clone(),
                rva: s.virtual_address,
                virtual_size: s.virtual_size,
                raw_size: s.raw_size,
                perms: s.perms_string(),
            })
            .collect();

        let dlls = pe
            .imports()
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|d| DllInfo {
                imports: d
                    .symbols
                    .iter()
                    .map(|s| ImportInfo {
                        name: s.name.to_string(),
                        implemented: hematite_kernel::resolve_import(&d.dll, &s.name).is_some(),
                    })
                    .collect(),
                name: d.dll,
                delay_loaded: d.delay_loaded,
            })
            .collect();

        Ok(Inspection {
            headers,
            sections,
            dlls,
        })
    }
}

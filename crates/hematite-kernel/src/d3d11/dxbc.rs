// SPDX-License-Identifier: GPL-3.0-or-later
//! Reading compiled Direct3D shaders (DXBC containers holding Shader Model
//! 4/5 token streams), as documented in Microsoft's `d3d11TokenizedProgramFormat.hpp`.

/// A DXBC chunk's four-character code.
fn fourcc(s: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*s)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Stage {
    Pixel,
    Vertex,
    Geometry,
    Hull,
    Domain,
    Compute,
}

/// One element of an input or output signature.
#[derive(Clone, Debug)]
#[allow(dead_code)]
pub(crate) struct SigElem {
    pub name: String,
    pub index: u32,
    /// System value (`D3D_NAME`): 0 none, 1 position, 6 vertex id, 8
    /// instance id, 9 is-front-face, 64 target, 65 depth...
    pub sv: u32,
    /// 1 uint, 2 sint, 3 float.
    pub comp: u32,
    pub reg: u32,
    pub mask: u8,
}

#[derive(Clone, Debug)]
pub(crate) enum Index {
    Imm(u32),
    /// `base + operand` (the operand's first selected component).
    Rel(Box<Operand>, u32),
}

#[derive(Clone, Debug)]
pub(crate) struct Operand {
    pub ty: u32,
    /// 0, 1 or 4 components.
    pub comps: u8,
    /// For 4 components: 0 mask, 1 swizzle, 2 select one.
    pub mode: u8,
    pub mask: u8,
    pub swizzle: [u8; 4],
    pub index: Vec<Index>,
    pub imm: [u32; 4],
    /// 0 none, 1 negate, 2 abs, 3 abs then negate.
    pub modifier: u8,
}

impl Operand {
    pub fn imm_index(&self, i: usize) -> u32 {
        match self.index.get(i) {
            Some(Index::Imm(v)) => *v,
            Some(Index::Rel(_, base)) => *base,
            None => 0,
        }
    }
}

#[allow(dead_code)]
pub(crate) mod ty {
    pub const TEMP: u32 = 0;
    pub const INPUT: u32 = 1;
    pub const OUTPUT: u32 = 2;
    pub const INDEXABLE_TEMP: u32 = 3;
    pub const IMMEDIATE32: u32 = 4;
    pub const SAMPLER: u32 = 6;
    pub const RESOURCE: u32 = 7;
    pub const CONSTANT_BUFFER: u32 = 8;
    pub const IMMEDIATE_CONSTANT_BUFFER: u32 = 9;
    pub const OUTPUT_DEPTH: u32 = 12;
    pub const NULL: u32 = 13;
}

#[derive(Clone, Debug)]
pub(crate) struct Inst {
    pub op: u32,
    /// The whole opcode token (declarations keep data in its upper bits).
    pub token: u32,
    pub sat: bool,
    /// For conditional instructions: true tests for non-zero.
    pub nz: bool,
    /// Immediate texel offsets (`aoffimmi`), if any.
    pub offset: Option<[i32; 3]>,
    pub operands: Vec<Operand>,
    /// Declaration data after the operands, or a custom-data block.
    pub extra: Vec<u32>,
}

#[allow(dead_code)]
pub(crate) struct Shader {
    pub stage: Stage,
    pub major: u32,
    pub inputs: Vec<SigElem>,
    pub outputs: Vec<SigElem>,
    pub insts: Vec<Inst>,
}

#[allow(dead_code)]
pub(crate) mod op {
    pub const ADD: u32 = 0;
    pub const AND: u32 = 1;
    pub const BREAK: u32 = 2;
    pub const BREAKC: u32 = 3;
    pub const CASE: u32 = 6;
    pub const CONTINUE: u32 = 7;
    pub const CONTINUEC: u32 = 8;
    pub const DEFAULT: u32 = 10;
    pub const DERIV_RTX: u32 = 11;
    pub const DERIV_RTY: u32 = 12;
    pub const DISCARD: u32 = 13;
    pub const DIV: u32 = 14;
    pub const DP2: u32 = 15;
    pub const DP3: u32 = 16;
    pub const DP4: u32 = 17;
    pub const ELSE: u32 = 18;
    pub const ENDIF: u32 = 21;
    pub const ENDLOOP: u32 = 22;
    pub const ENDSWITCH: u32 = 23;
    pub const EQ: u32 = 24;
    pub const EXP: u32 = 25;
    pub const FRC: u32 = 26;
    pub const FTOI: u32 = 27;
    pub const FTOU: u32 = 28;
    pub const GE: u32 = 29;
    pub const IADD: u32 = 30;
    pub const IF: u32 = 31;
    pub const IEQ: u32 = 32;
    pub const IGE: u32 = 33;
    pub const ILT: u32 = 34;
    pub const IMAD: u32 = 35;
    pub const IMAX: u32 = 36;
    pub const IMIN: u32 = 37;
    pub const IMUL: u32 = 38;
    pub const INE: u32 = 39;
    pub const INEG: u32 = 40;
    pub const ISHL: u32 = 41;
    pub const ISHR: u32 = 42;
    pub const ITOF: u32 = 43;
    pub const LD: u32 = 45;
    pub const LOG: u32 = 47;
    pub const LOOP: u32 = 48;
    pub const LT: u32 = 49;
    pub const MAD: u32 = 50;
    pub const MIN: u32 = 51;
    pub const MAX: u32 = 52;
    pub const CUSTOMDATA: u32 = 53;
    pub const MOV: u32 = 54;
    pub const MOVC: u32 = 55;
    pub const MUL: u32 = 56;
    pub const NE: u32 = 57;
    pub const NOP: u32 = 58;
    pub const NOT: u32 = 59;
    pub const OR: u32 = 60;
    pub const RESINFO: u32 = 61;
    pub const RET: u32 = 62;
    pub const RETC: u32 = 63;
    pub const ROUND_NE: u32 = 64;
    pub const ROUND_NI: u32 = 65;
    pub const ROUND_PI: u32 = 66;
    pub const ROUND_Z: u32 = 67;
    pub const RSQ: u32 = 68;
    pub const SAMPLE: u32 = 69;
    pub const SAMPLE_C: u32 = 70;
    pub const SAMPLE_C_LZ: u32 = 71;
    pub const SAMPLE_L: u32 = 72;
    pub const SAMPLE_D: u32 = 73;
    pub const SAMPLE_B: u32 = 74;
    pub const SQRT: u32 = 75;
    pub const SWITCH: u32 = 76;
    pub const SINCOS: u32 = 77;
    pub const UDIV: u32 = 78;
    pub const ULT: u32 = 79;
    pub const UGE: u32 = 80;
    pub const UMUL: u32 = 81;
    pub const UMAD: u32 = 82;
    pub const UMAX: u32 = 83;
    pub const UMIN: u32 = 84;
    pub const USHR: u32 = 85;
    pub const UTOF: u32 = 86;
    pub const XOR: u32 = 87;
    pub const DCL_RESOURCE: u32 = 88;
    pub const DCL_CONSTANT_BUFFER: u32 = 89;
    pub const DCL_SAMPLER: u32 = 90;
    pub const DCL_INDEX_RANGE: u32 = 91;
    pub const DCL_INPUT: u32 = 95;
    pub const DCL_INPUT_SGV: u32 = 96;
    pub const DCL_INPUT_SIV: u32 = 97;
    pub const DCL_INPUT_PS: u32 = 98;
    pub const DCL_INPUT_PS_SGV: u32 = 99;
    pub const DCL_INPUT_PS_SIV: u32 = 100;
    pub const DCL_OUTPUT: u32 = 101;
    pub const DCL_OUTPUT_SGV: u32 = 102;
    pub const DCL_OUTPUT_SIV: u32 = 103;
    pub const DCL_TEMPS: u32 = 104;
    pub const DCL_INDEXABLE_TEMP: u32 = 105;
    pub const DCL_GLOBAL_FLAGS: u32 = 106;
    pub const LOD: u32 = 107;
    pub const DERIV_RTX_COARSE: u32 = 121;
    pub const DERIV_RTX_FINE: u32 = 122;
    pub const DERIV_RTY_COARSE: u32 = 123;
    pub const DERIV_RTY_FINE: u32 = 124;
    pub const RCP: u32 = 128;
    pub const F32TOF16: u32 = 129;
    pub const F16TOF32: u32 = 130;
    pub const COUNTBITS: u32 = 133;
    pub const FIRSTBIT_HI: u32 = 134;
    pub const FIRSTBIT_LO: u32 = 135;
    pub const FIRSTBIT_SHI: u32 = 136;
    pub const UBFE: u32 = 137;
    pub const IBFE: u32 = 138;
    pub const BFI: u32 = 139;
    pub const BFREV: u32 = 140;
}

/// Declarations whose data is all plain dwords (no operands).
fn no_operands(op: u32) -> bool {
    matches!(op, 92..=94 | 104..=106 | 142..=154 | 158 | 159)
}

/// Declarations with one operand followed by plain dwords.
fn one_operand(op: u32) -> bool {
    matches!(op, 88..=91 | 95..=103 | 155..=157 | 160 | 161)
}

struct Reader<'a> {
    words: &'a [u32],
    pos: usize,
}

impl Reader<'_> {
    fn next(&mut self) -> Result<u32, String> {
        let w = *self.words.get(self.pos).ok_or("shader program ends early")?;
        self.pos += 1;
        Ok(w)
    }

    fn operand(&mut self) -> Result<Operand, String> {
        let t = self.next()?;
        let comps = match t & 3 {
            0 => 0,
            1 => 1,
            2 => 4,
            _ => return Err("operands with N components aren't supported".into()),
        };
        let mode = ((t >> 2) & 3) as u8;
        let mut o = Operand {
            ty: (t >> 12) & 0xff,
            comps,
            mode,
            mask: 0xf,
            swizzle: [0, 1, 2, 3],
            index: Vec::new(),
            imm: [0; 4],
            modifier: 0,
        };
        if comps == 4 {
            match mode {
                0 => o.mask = ((t >> 4) & 0xf) as u8,
                1 => {
                    for (i, s) in o.swizzle.iter_mut().enumerate() {
                        *s = ((t >> (4 + 2 * i)) & 3) as u8;
                    }
                }
                _ => o.swizzle = [((t >> 4) & 3) as u8; 4],
            }
        }
        let mut ext = t & 0x8000_0000 != 0;
        while ext {
            let e = self.next()?;
            if e & 0x3f == 1 {
                o.modifier = ((e >> 6) & 0xff) as u8;
            }
            ext = e & 0x8000_0000 != 0;
        }
        let dims = (t >> 20) & 3;
        for d in 0..dims {
            let rep = (t >> (22 + 3 * d)) & 7;
            o.index.push(match rep {
                0 => Index::Imm(self.next()?),
                1 => {
                    let lo = self.next()?;
                    let _hi = self.next()?;
                    Index::Imm(lo)
                }
                2 => Index::Rel(Box::new(self.operand()?), 0),
                3 => {
                    let base = self.next()?;
                    Index::Rel(Box::new(self.operand()?), base)
                }
                _ => return Err(format!("operand index representation {rep} isn't supported")),
            });
        }
        if o.ty == ty::IMMEDIATE32 {
            for v in o.imm.iter_mut().take(comps as usize) {
                *v = self.next()?;
            }
            if comps == 1 {
                o.imm = [o.imm[0]; 4];
            }
        } else if o.ty == 5 {
            return Err("64-bit immediates aren't supported".into());
        }
        Ok(o)
    }
}

/// Signature element layouts: ISGN/OSGN (6 dwords), ISG1/OSG1 (stream
/// index + 6 + min precision = 8 dwords) and OSG5 (stream index + 6).
#[derive(Clone, Copy)]
enum SigKind {
    Plain,
    One,
    Five,
}

fn signature(chunk: &[u8], kind: SigKind) -> Result<Vec<SigElem>, String> {
    let u = |off: usize| -> Result<u32, String> {
        chunk
            .get(off..off + 4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
            .ok_or_else(|| "signature chunk is truncated".to_string())
    };
    let count = u(0)? as usize;
    let first = u(4)? as usize;
    let (size, skip) = match kind {
        SigKind::Plain => (24, 0),
        SigKind::One => (32, 4), // a stream index first
        SigKind::Five => (28, 4),
    };
    let mut out = Vec::new();
    for i in 0..count {
        let e = first + i * size + skip;
        let name_off = u(e)? as usize;
        let name: String = chunk
            .get(name_off..)
            .unwrap_or(&[])
            .iter()
            .take_while(|&&b| b != 0)
            .map(|&b| b as char)
            .collect();
        out.push(SigElem {
            name,
            index: u(e + 4)?,
            sv: u(e + 8)?,
            comp: u(e + 12)?,
            reg: u(e + 16)?,
            mask: chunk.get(e + 20).copied().unwrap_or(0),
        });
    }
    Ok(out)
}

pub(crate) fn parse(bytes: &[u8]) -> Result<Shader, String> {
    if bytes.len() < 32 || &bytes[..4] != b"DXBC" {
        return Err("not a DXBC shader".into());
    }
    let u = |off: usize| u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
    let count = u(28) as usize;
    let mut inputs = Vec::new();
    let mut outputs = Vec::new();
    let mut program: Option<Vec<u32>> = None;
    for i in 0..count {
        let at = 32 + 4 * i;
        if at + 4 > bytes.len() {
            break;
        }
        let off = u(at) as usize;
        if off + 8 > bytes.len() {
            continue;
        }
        let tag = u(off);
        let size = u(off + 4) as usize;
        let data = bytes.get(off + 8..off + 8 + size).ok_or("DXBC chunk is truncated")?;
        if tag == fourcc(b"ISGN") {
            inputs = signature(data, SigKind::Plain)?;
        } else if tag == fourcc(b"ISG1") {
            inputs = signature(data, SigKind::One)?;
        } else if tag == fourcc(b"OSGN") {
            outputs = signature(data, SigKind::Plain)?;
        } else if tag == fourcc(b"OSG1") {
            outputs = signature(data, SigKind::One)?;
        } else if tag == fourcc(b"OSG5") {
            outputs = signature(data, SigKind::Five)?;
        } else if tag == fourcc(b"SHDR") || tag == fourcc(b"SHEX") {
            program = Some(data.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect());
        }
    }
    let words = program.ok_or("the shader has no program chunk")?;
    if words.len() < 2 {
        return Err("empty shader program".into());
    }
    let stage = match words[0] >> 16 {
        0 => Stage::Pixel,
        1 => Stage::Vertex,
        2 => Stage::Geometry,
        3 => Stage::Hull,
        4 => Stage::Domain,
        5 => Stage::Compute,
        t => return Err(format!("unknown shader type {t}")),
    };
    let major = (words[0] >> 4) & 0xf;
    let end = (words[1] as usize).min(words.len());
    let mut insts = Vec::new();
    let mut pos = 2;
    while pos < end {
        let token = words[pos];
        let op = token & 0x7ff;
        if op == op::CUSTOMDATA {
            let len = *words.get(pos + 1).ok_or("custom data is truncated")? as usize;
            let data = words
                .get(pos + 2..pos + len)
                .ok_or("custom data is truncated")?
                .to_vec();
            insts.push(Inst {
                op,
                token,
                sat: false,
                nz: false,
                offset: None,
                operands: Vec::new(),
                extra: data,
            });
            pos += len.max(2);
            continue;
        }
        let len = ((token >> 24) & 0x7f) as usize;
        if len == 0 {
            return Err(format!("instruction {op} has no length"));
        }
        let inst_end = (pos + len).min(end);
        let mut r = Reader {
            words: &words[..inst_end],
            pos: pos + 1,
        };
        let mut offset = None;
        let mut ext = token & 0x8000_0000 != 0;
        while ext {
            let e = r.next()?;
            if e & 0x3f == 1 {
                let s = |shift: u32| (((e >> shift) & 0xf) as i32) << 28 >> 28;
                offset = Some([s(9), s(13), s(17)]);
            }
            ext = e & 0x8000_0000 != 0;
        }
        let mut operands = Vec::new();
        if !no_operands(op) {
            if one_operand(op) {
                operands.push(r.operand()?);
            } else {
                while r.pos < inst_end {
                    operands.push(r.operand()?);
                }
            }
        }
        let extra = words[r.pos.min(inst_end)..inst_end].to_vec();
        insts.push(Inst {
            op,
            token,
            sat: token & (1 << 13) != 0,
            nz: token & (1 << 18) != 0,
            offset,
            operands,
            extra,
        });
        pos = inst_end;
    }
    Ok(Shader {
        stage,
        major,
        inputs,
        outputs,
        insts,
    })
}

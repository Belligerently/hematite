// SPDX-License-Identifier: GPL-3.0-or-later
//! Translating Shader Model 4/5 vertex and pixel shaders into SPIR-V for
//! Vulkan.
//!
//! The model follows the hardware the bytecode was written for: every
//! register is four 32-bit lanes, stored as floats and bitcast when an
//! instruction works on integers. Temporaries, inputs and outputs are
//! private `vec4` variables; inputs are copied in at the start and outputs
//! copied out at each return. Control flow (`if`, `loop`, `break`...) maps
//! onto SPIR-V's structured constructs.
//!
//! Resources get fixed descriptor bindings (one push-descriptor set):
//! `stage base + slot` for constant buffers, `+ 16 + slot` for textures and
//! `+ 112 + slot` for samplers, with the vertex stage at 0 and the pixel
//! stage at 128.

use std::collections::HashMap;

use super::dxbc::{op, ty, Index, Inst, Operand, Shader, SigElem, Stage};

pub(crate) const TEXTURE_BASE: u32 = 16;
pub(crate) const SAMPLER_BASE: u32 = 112;

pub(crate) fn stage_base(stage: Stage) -> u32 {
    match stage {
        Stage::Pixel => 128,
        Stage::Geometry => 256,
        _ => 0,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BindKind {
    Constants,
    Texture,
    Sampler,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Binding {
    pub binding: u32,
    pub kind: BindKind,
    pub slot: u32,
    /// Textures: the `D3D10_SB_RESOURCE_DIMENSION` (3 2D, 8 2D array, 6
    /// cube, 10 cube array...).
    pub dim: u32,
}

#[allow(dead_code)]
pub(crate) struct Compiled {
    pub stage: Stage,
    pub spirv: Vec<u32>,
    pub bindings: Vec<Binding>,
    pub inputs: Vec<SigElem>,
    pub outputs: Vec<SigElem>,
}

// ------------------------------------------------------------------ SPIR-V words

mod o {
    pub const EXT_INST_IMPORT: u32 = 11;
    pub const EXT_INST: u32 = 12;
    pub const MEMORY_MODEL: u32 = 14;
    pub const ENTRY_POINT: u32 = 15;
    pub const EXECUTION_MODE: u32 = 16;
    pub const CAPABILITY: u32 = 17;
    pub const TYPE_VOID: u32 = 19;
    pub const TYPE_BOOL: u32 = 20;
    pub const TYPE_INT: u32 = 21;
    pub const TYPE_FLOAT: u32 = 22;
    pub const TYPE_VECTOR: u32 = 23;
    pub const TYPE_IMAGE: u32 = 25;
    pub const TYPE_SAMPLER: u32 = 26;
    pub const TYPE_SAMPLED_IMAGE: u32 = 27;
    pub const TYPE_ARRAY: u32 = 28;
    pub const TYPE_STRUCT: u32 = 30;
    pub const TYPE_POINTER: u32 = 32;
    pub const TYPE_FUNCTION: u32 = 33;
    pub const CONSTANT_TRUE: u32 = 41;
    pub const CONSTANT_FALSE: u32 = 42;
    pub const CONSTANT: u32 = 43;
    pub const CONSTANT_COMPOSITE: u32 = 44;
    pub const FUNCTION: u32 = 54;
    pub const FUNCTION_END: u32 = 56;
    pub const VARIABLE: u32 = 59;
    pub const LOAD: u32 = 61;
    pub const STORE: u32 = 62;
    pub const ACCESS_CHAIN: u32 = 65;
    pub const DECORATE: u32 = 71;
    pub const MEMBER_DECORATE: u32 = 72;
    pub const VECTOR_SHUFFLE: u32 = 79;
    pub const COMPOSITE_CONSTRUCT: u32 = 80;
    pub const COMPOSITE_EXTRACT: u32 = 81;
    pub const SAMPLED_IMAGE: u32 = 86;
    pub const SAMPLE_IMPLICIT: u32 = 87;
    pub const SAMPLE_EXPLICIT: u32 = 88;
    pub const SAMPLE_DREF_IMPLICIT: u32 = 89;
    pub const SAMPLE_DREF_EXPLICIT: u32 = 90;
    pub const IMAGE_FETCH: u32 = 95;
    pub const QUERY_SIZE_LOD: u32 = 103;
    pub const QUERY_LEVELS: u32 = 106;
    pub const F_TO_U: u32 = 109;
    pub const F_TO_S: u32 = 110;
    pub const S_TO_F: u32 = 111;
    pub const U_TO_F: u32 = 112;
    pub const BITCAST: u32 = 124;
    pub const S_NEGATE: u32 = 126;
    pub const F_NEGATE: u32 = 127;
    pub const I_ADD: u32 = 128;
    pub const F_ADD: u32 = 129;
    pub const I_MUL: u32 = 132;
    pub const F_MUL: u32 = 133;
    pub const U_DIV: u32 = 134;
    pub const F_DIV: u32 = 136;
    pub const U_MOD: u32 = 137;
    pub const DOT: u32 = 148;
    pub const SELECT: u32 = 169;
    pub const I_EQUAL: u32 = 170;
    pub const I_NOT_EQUAL: u32 = 171;
    pub const U_GE: u32 = 174;
    pub const S_GE: u32 = 175;
    pub const U_LT: u32 = 176;
    pub const S_LT: u32 = 177;
    pub const F_ORD_EQUAL: u32 = 180;
    pub const F_UNORD_NOT_EQUAL: u32 = 183;
    pub const F_ORD_LT: u32 = 184;
    pub const F_ORD_GE: u32 = 190;
    pub const SHR_LOGICAL: u32 = 194;
    pub const SHR_ARITH: u32 = 195;
    pub const SHL: u32 = 196;
    pub const OR: u32 = 197;
    pub const XOR: u32 = 198;
    pub const AND: u32 = 199;
    pub const NOT: u32 = 200;
    pub const BITFIELD_INSERT: u32 = 201;
    pub const BITFIELD_S_EXTRACT: u32 = 202;
    pub const BITFIELD_U_EXTRACT: u32 = 203;
    pub const BIT_REVERSE: u32 = 204;
    pub const BIT_COUNT: u32 = 205;
    pub const DPDX: u32 = 207;
    pub const DPDY: u32 = 208;
    pub const LOOP_MERGE: u32 = 246;
    pub const SELECTION_MERGE: u32 = 247;
    pub const LABEL: u32 = 248;
    pub const BRANCH: u32 = 249;
    pub const BRANCH_CONDITIONAL: u32 = 250;
    pub const SWITCH: u32 = 251;
    pub const KILL: u32 = 252;
    pub const RETURN: u32 = 253;
}

/// GLSL.std.450 instructions.
mod g {
    pub const ROUND_EVEN: u32 = 2;
    pub const TRUNC: u32 = 3;
    pub const F_ABS: u32 = 4;
    pub const S_ABS: u32 = 5;
    pub const FLOOR: u32 = 8;
    pub const CEIL: u32 = 9;
    pub const FRACT: u32 = 10;
    pub const SIN: u32 = 13;
    pub const COS: u32 = 14;
    pub const EXP2: u32 = 29;
    pub const LOG2: u32 = 30;
    pub const SQRT: u32 = 31;
    pub const INVERSE_SQRT: u32 = 32;
    pub const U_MIN: u32 = 38;
    pub const S_MIN: u32 = 39;
    pub const U_MAX: u32 = 41;
    pub const S_MAX: u32 = 42;
    pub const F_CLAMP: u32 = 43;
    pub const PACK_HALF: u32 = 58;
    pub const UNPACK_HALF: u32 = 62;
    pub const FIND_I_LSB: u32 = 73;
    pub const FIND_S_MSB: u32 = 74;
    pub const FIND_U_MSB: u32 = 75;
    pub const N_MIN: u32 = 79;
    pub const N_MAX: u32 = 80;
}

mod sc {
    pub const UNIFORM_CONSTANT: u32 = 0;
    pub const INPUT: u32 = 1;
    pub const UNIFORM: u32 = 2;
    pub const OUTPUT: u32 = 3;
    pub const PRIVATE: u32 = 6;
}

/// The device has shaderDrawParameters (BaseInstance in shaders); set when
/// the Vulkan device is created.
pub(crate) static DRAW_PARAMETERS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

struct Module {
    bound: u32,
    caps: Vec<u32>,
    /// OpExtension names (SPIR-V 1.0 needs one for draw parameters).
    exts: Vec<&'static str>,
    annotations: Vec<u32>,
    globals: Vec<u32>,
    body: Vec<u32>,
    cache: HashMap<Vec<u32>, u32>,
    interface: Vec<u32>,
}

fn emit(buf: &mut Vec<u32>, opcode: u32, args: &[u32]) {
    buf.push(((args.len() as u32 + 1) << 16) | opcode);
    buf.extend_from_slice(args);
}

impl Module {
    fn id(&mut self) -> u32 {
        self.bound += 1;
        self.bound
    }
    fn cap(&mut self, c: u32) {
        if !self.caps.contains(&c) {
            self.caps.push(c);
        }
    }
    /// A type or constant, declared once.
    fn global(&mut self, opcode: u32, args: &[u32]) -> u32 {
        let mut key = vec![opcode];
        key.extend_from_slice(args);
        if let Some(&id) = self.cache.get(&key) {
            return id;
        }
        let id = self.id();
        let mut words = vec![id];
        words.extend_from_slice(args);
        // OpConstant* take the type first, then the result id.
        if matches!(
            opcode,
            o::CONSTANT | o::CONSTANT_COMPOSITE | o::CONSTANT_TRUE | o::CONSTANT_FALSE
        ) {
            words.swap(0, 1);
        }
        emit(&mut self.globals, opcode, &words);
        self.cache.insert(key, id);
        id
    }
    fn decorate(&mut self, target: u32, args: &[u32]) {
        let mut w = vec![target];
        w.extend_from_slice(args);
        emit(&mut self.annotations, o::DECORATE, &w);
    }
    fn var(&mut self, ptr_type: u32, class: u32) -> u32 {
        let id = self.id();
        emit(&mut self.globals, o::VARIABLE, &[ptr_type, id, class]);
        if class == sc::INPUT || class == sc::OUTPUT {
            self.interface.push(id);
        }
        id
    }
    fn var_init(&mut self, ptr_type: u32, class: u32, init: u32) -> u32 {
        let id = self.id();
        emit(&mut self.globals, o::VARIABLE, &[ptr_type, id, class, init]);
        id
    }
    /// An instruction with a result, in the function body.
    fn op(&mut self, opcode: u32, result_type: u32, args: &[u32]) -> u32 {
        let id = self.id();
        let mut w = vec![result_type, id];
        w.extend_from_slice(args);
        emit(&mut self.body, opcode, &w);
        id
    }
    fn stmt(&mut self, opcode: u32, args: &[u32]) {
        emit(&mut self.body, opcode, args);
    }
}

// Types and constants.
impl Module {
    fn void(&mut self) -> u32 {
        self.global(o::TYPE_VOID, &[])
    }
    fn bool(&mut self) -> u32 {
        self.global(o::TYPE_BOOL, &[])
    }
    fn f32(&mut self) -> u32 {
        self.global(o::TYPE_FLOAT, &[32])
    }
    fn i32(&mut self) -> u32 {
        self.global(o::TYPE_INT, &[32, 1])
    }
    fn u32(&mut self) -> u32 {
        self.global(o::TYPE_INT, &[32, 0])
    }
    fn vec(&mut self, t: u32, n: u32) -> u32 {
        if n == 1 {
            t
        } else {
            self.global(o::TYPE_VECTOR, &[t, n])
        }
    }
    fn ptr(&mut self, class: u32, t: u32) -> u32 {
        self.global(o::TYPE_POINTER, &[class, t])
    }
    fn scalar(&mut self, k: Kind) -> u32 {
        match k {
            Kind::F => self.f32(),
            Kind::I => self.i32(),
            Kind::U => self.u32(),
        }
    }
    fn vec4(&mut self, k: Kind) -> u32 {
        let s = self.scalar(k);
        self.vec(s, 4)
    }
    fn cu(&mut self, v: u32) -> u32 {
        let t = self.u32();
        self.global(o::CONSTANT, &[t, v])
    }
    fn ci(&mut self, v: i32) -> u32 {
        let t = self.i32();
        self.global(o::CONSTANT, &[t, v as u32])
    }
    fn cf(&mut self, v: f32) -> u32 {
        let t = self.f32();
        self.global(o::CONSTANT, &[t, v.to_bits()])
    }
    /// A `vec4` of floats with these bit patterns.
    fn cf4_bits(&mut self, bits: [u32; 4]) -> u32 {
        let t = self.f32();
        let c: Vec<u32> = bits.iter().map(|&b| self.global(o::CONSTANT, &[t, b])).collect();
        let v = self.vec(t, 4);
        self.global(o::CONSTANT_COMPOSITE, &[v, c[0], c[1], c[2], c[3]])
    }
    fn cu4(&mut self, v: u32) -> u32 {
        let c = self.cu(v);
        let t = self.vec4(Kind::U);
        self.global(o::CONSTANT_COMPOSITE, &[t, c, c, c, c])
    }
    fn cf4(&mut self, v: f32) -> u32 {
        let c = self.cf(v);
        let t = self.vec4(Kind::F);
        self.global(o::CONSTANT_COMPOSITE, &[t, c, c, c, c])
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    F,
    I,
    U,
}

fn kind_of_comp(comp: u32) -> Kind {
    match comp {
        1 => Kind::U,
        2 => Kind::I,
        _ => Kind::F,
    }
}

#[derive(Clone, Copy)]
struct Texture {
    var: u32,
    image_type: u32,
    dim: u32,
    kind: Kind,
    depth_compare: bool,
}

enum Cf {
    If {
        merge: u32,
        false_label: u32,
        has_else: bool,
    },
    Loop {
        header: u32,
        merge: u32,
        cont: u32,
    },
    Switch {
        merge: u32,
        labels: Vec<(Option<u32>, u32)>,
        selector: u32,
        header_at: usize,
        seen_default: bool,
    },
}

struct Tx<'a> {
    m: Module,
    sh: &'a Shader,
    glsl: u32,
    temps: HashMap<u32, u32>,
    indexable: HashMap<u32, u32>,
    inputs: HashMap<u32, u32>,
    outputs: HashMap<u32, u32>,
    out_vars: Vec<(u32, u32, Kind, bool)>,
    depth: Option<(u32, u32)>,
    cbs: HashMap<u32, u32>,
    textures: HashMap<u32, Texture>,
    samplers: HashMap<u32, u32>,
    icb: Option<u32>,
    cf: Vec<Cf>,
    open: bool,
    bindings: Vec<Binding>,
    base: u32,
    /// Geometry shaders: per input register, the input array variable,
    /// its element kind; and the vertices per input primitive.
    gs_inputs: HashMap<u32, (u32, Kind)>,
    gs_vertices: u32,
}

pub(crate) fn translate(sh: &Shader) -> Result<Compiled, String> {
    if !matches!(sh.stage, Stage::Vertex | Stage::Pixel | Stage::Geometry) {
        return Err(format!("{:?} shaders aren't supported yet", sh.stage));
    }
    let mut m = Module {
        bound: 0,
        caps: vec![1], // Shader
        exts: Vec::new(),
        annotations: Vec::new(),
        globals: Vec::new(),
        body: Vec::new(),
        cache: HashMap::new(),
        interface: Vec::new(),
    };
    let glsl = m.id();
    let tx = Tx {
        m,
        sh,
        glsl,
        temps: HashMap::new(),
        indexable: HashMap::new(),
        inputs: HashMap::new(),
        outputs: HashMap::new(),
        out_vars: Vec::new(),
        depth: None,
        cbs: HashMap::new(),
        textures: HashMap::new(),
        samplers: HashMap::new(),
        icb: None,
        cf: Vec::new(),
        open: false,
        bindings: Vec::new(),
        base: stage_base(sh.stage),
        gs_inputs: HashMap::new(),
        gs_vertices: 1,
    };
    tx.run()
}

impl Tx<'_> {
    fn run(mut self) -> Result<Compiled, String> {
        let pixel = self.sh.stage == Stage::Pixel;
        // Which textures are used for depth comparisons.
        let mut compared = Vec::new();
        for i in &self.sh.insts {
            if matches!(i.op, op::SAMPLE_C | op::SAMPLE_C_LZ) {
                if let Some(t) = i.operands.get(2) {
                    compared.push(t.imm_index(0));
                }
            }
        }
        self.declare(&compared)?;

        let void = self.m.void();
        let fn_type = self.m.global(o::TYPE_FUNCTION, &[void]);
        let main = self.m.id();
        self.m.stmt(o::FUNCTION, &[void, main, 0, fn_type]);
        let entry = self.m.id();
        self.m.stmt(o::LABEL, &[entry]);
        self.open = true;
        self.copy_inputs()?;
        let insts = self.sh.insts.clone();
        for inst in &insts {
            self.inst(inst).map_err(|e| format!("{e} (opcode {})", inst.op))?;
        }
        if !self.cf.is_empty() {
            return Err("unbalanced control flow".into());
        }
        if self.open {
            if self.sh.stage != Stage::Geometry {
                self.write_outputs()?;
            }
            self.m.stmt(o::RETURN, &[]);
        }
        self.m.stmt(o::FUNCTION_END, &[]);

        // Assemble.
        let mut words = vec![0x0723_0203, 0x0001_0000, 0, 0, 0];
        for &c in &self.m.caps {
            emit(&mut words, o::CAPABILITY, &[c]);
        }
        for e in &self.m.exts {
            emit(&mut words, 10, &str_words(e)); // OpExtension
        }
        let mut import = vec![self.glsl];
        import.extend(str_words("GLSL.std.450"));
        emit(&mut words, o::EXT_INST_IMPORT, &import);
        emit(&mut words, o::MEMORY_MODEL, &[0, 1]); // Logical, GLSL450
        let geometry = self.sh.stage == Stage::Geometry;
        let model = if pixel {
            4
        } else if geometry {
            3
        } else {
            0
        };
        let mut ep = vec![model, main];
        ep.extend(str_words("main"));
        ep.extend_from_slice(&self.m.interface);
        emit(&mut words, o::ENTRY_POINT, &ep);
        if geometry {
            let mut input = 19; // InputPoints
            let mut output = 27; // OutputPoints
            let mut max = 1;
            for i in &self.sh.insts {
                match i.op {
                    93 => {
                        input = match (i.token >> 11) & 0x3f {
                            2 => 20, // InputLines
                            3 => 22, // Triangles
                            6 => 21, // InputLinesAdjacency
                            7 => 23, // InputTrianglesAdjacency
                            _ => 19,
                        }
                    }
                    92 => {
                        output = match (i.token >> 11) & 0x7f {
                            3 => 28, // OutputLineStrip
                            5 => 29, // OutputTriangleStrip
                            _ => 27,
                        }
                    }
                    94 => max = i.extra.first().copied().unwrap_or(1).max(1),
                    _ => {}
                }
            }
            for mode in [vec![input], vec![output], vec![26, max], vec![0, 1]] {
                let mut w = vec![main];
                w.extend(mode);
                emit(&mut words, o::EXECUTION_MODE, &w);
            }
        }
        if pixel {
            emit(&mut words, o::EXECUTION_MODE, &[main, 7]); // OriginUpperLeft
            if self.depth.is_some() {
                emit(&mut words, o::EXECUTION_MODE, &[main, 12]); // DepthReplacing
            }
        }
        words.extend_from_slice(&self.m.annotations);
        words.extend_from_slice(&self.m.globals);
        words.extend_from_slice(&self.m.body);
        words[3] = self.m.bound + 1;
        Ok(Compiled {
            stage: self.sh.stage,
            spirv: words,
            bindings: self.bindings,
            inputs: self.sh.inputs.clone(),
            outputs: self.sh.outputs.clone(),
        })
    }

    // -------------------------------------------------------------- declarations

    fn declare(&mut self, compared: &[u32]) -> Result<(), String> {
        let insts = self.sh.insts.clone();
        for i in &insts {
            match i.op {
                op::DCL_CONSTANT_BUFFER => {
                    let opnd = &i.operands[0];
                    let slot = opnd.imm_index(0);
                    let size = if opnd.index.len() > 1 {
                        opnd.imm_index(1).max(1)
                    } else {
                        4096
                    };
                    let v4 = self.m.vec4(Kind::F);
                    let len = self.m.cu(size);
                    let arr = self.m.global(o::TYPE_ARRAY, &[v4, len]);
                    let st = self.m.global(o::TYPE_STRUCT, &[arr]);
                    if self.m.cache.insert(vec![u32::MAX, arr], 0).is_none() {
                        self.m.decorate(arr, &[6, 16]); // ArrayStride 16
                    }
                    if self.m.cache.insert(vec![u32::MAX - 1, st], 0).is_none() {
                        self.m.decorate(st, &[2]); // Block
                        emit(&mut self.m.annotations, o::MEMBER_DECORATE, &[st, 0, 35, 0]);
                        // Offset 0
                    }
                    let p = self.m.ptr(sc::UNIFORM, st);
                    let var = self.m.var(p, sc::UNIFORM);
                    let binding = self.base + slot;
                    self.m.decorate(var, &[34, 0]);
                    self.m.decorate(var, &[33, binding]);
                    self.cbs.insert(slot, var);
                    self.bindings.push(Binding {
                        binding,
                        kind: BindKind::Constants,
                        slot,
                        dim: 0,
                    });
                }
                op::DCL_SAMPLER => {
                    let slot = i.operands[0].imm_index(0);
                    let t = self.m.global(o::TYPE_SAMPLER, &[]);
                    let p = self.m.ptr(sc::UNIFORM_CONSTANT, t);
                    let var = self.m.var(p, sc::UNIFORM_CONSTANT);
                    let binding = self.base + SAMPLER_BASE + slot;
                    self.m.decorate(var, &[34, 0]);
                    self.m.decorate(var, &[33, binding]);
                    self.samplers.insert(slot, var);
                    self.bindings.push(Binding {
                        binding,
                        kind: BindKind::Sampler,
                        slot,
                        dim: 0,
                    });
                }
                op::DCL_RESOURCE => {
                    let slot = i.operands[0].imm_index(0);
                    let res_dim = (i.token >> 11) & 0x1f;
                    let ret = i.extra.first().copied().unwrap_or(0x5555) & 0xf;
                    let kind = match ret {
                        3 => Kind::I,
                        4 => Kind::U,
                        _ => Kind::F,
                    };
                    let (dim, arrayed) = match res_dim {
                        1 => (5, 0),
                        2 => (0, 0),
                        3 => (1, 0),
                        5 => (2, 0),
                        6 => (3, 0),
                        7 => (0, 1),
                        8 => (1, 1),
                        10 => (3, 1),
                        d => return Err(format!("texture dimension {d} isn't supported")),
                    };
                    match (dim, arrayed) {
                        (0, _) => self.m.cap(43), // Sampled1D
                        (5, _) => self.m.cap(46), // SampledBuffer
                        (3, 1) => self.m.cap(45), // SampledCubeArray
                        _ => {}
                    }
                    let st = self.m.scalar(kind);
                    let depth = u32::from(compared.contains(&slot));
                    let image_type = self.m.global(o::TYPE_IMAGE, &[st, dim, depth, arrayed, 0, 1, 0]);
                    let p = self.m.ptr(sc::UNIFORM_CONSTANT, image_type);
                    let var = self.m.var(p, sc::UNIFORM_CONSTANT);
                    let binding = self.base + TEXTURE_BASE + slot;
                    self.m.decorate(var, &[34, 0]);
                    self.m.decorate(var, &[33, binding]);
                    self.textures.insert(
                        slot,
                        Texture {
                            var,
                            image_type,
                            dim: res_dim,
                            kind,
                            depth_compare: depth == 1,
                        },
                    );
                    self.bindings.push(Binding {
                        binding,
                        kind: BindKind::Texture,
                        slot,
                        dim: res_dim,
                    });
                }
                op::DCL_INDEXABLE_TEMP => {
                    let (reg, len) = (i.extra[0], i.extra[1].max(1));
                    let v4 = self.m.vec4(Kind::F);
                    let n = self.m.cu(len);
                    let arr = self.m.global(o::TYPE_ARRAY, &[v4, n]);
                    let p = self.m.ptr(sc::PRIVATE, arr);
                    let var = self.m.var(p, sc::PRIVATE);
                    self.indexable.insert(reg, var);
                }
                op::CUSTOMDATA if (i.token >> 11) == 3 => {
                    let data = &i.extra;
                    let n = (data.len() / 4).max(1) as u32;
                    let elems: Vec<u32> = (0..n as usize)
                        .map(|k| {
                            let b = |j: usize| data.get(4 * k + j).copied().unwrap_or(0);
                            self.m.cf4_bits([b(0), b(1), b(2), b(3)])
                        })
                        .collect();
                    let v4 = self.m.vec4(Kind::F);
                    let len = self.m.cu(n);
                    let arr = self.m.global(o::TYPE_ARRAY, &[v4, len]);
                    let mut args = vec![arr];
                    args.extend(elems);
                    let init = self.m.global(o::CONSTANT_COMPOSITE, &args);
                    let p = self.m.ptr(sc::PRIVATE, arr);
                    self.icb = Some(self.m.var_init(p, sc::PRIVATE, init));
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// The private `vec4` behind a temp, input or output register.
    fn reg(&mut self, kind: u32, index: u32) -> u32 {
        let map = match kind {
            ty::TEMP => &mut self.temps,
            ty::INPUT => &mut self.inputs,
            _ => &mut self.outputs,
        };
        if let Some(&v) = map.get(&index) {
            return v;
        }
        let v4 = self.m.vec4(Kind::F);
        let p = self.m.ptr(sc::PRIVATE, v4);
        let var = self.m.var(p, sc::PRIVATE);
        match kind {
            ty::TEMP => self.temps.insert(index, var),
            ty::INPUT => self.inputs.insert(index, var),
            _ => self.outputs.insert(index, var),
        };
        var
    }

    /// Interpolation mode of a pixel-shader input register.
    fn interpolation(&self, reg: u32) -> u32 {
        for i in &self.sh.insts {
            if matches!(i.op, op::DCL_INPUT_PS | op::DCL_INPUT_PS_SIV | op::DCL_INPUT_PS_SGV)
                && i.operands.first().map(|o| o.imm_index(0)) == Some(reg)
            {
                return (i.token >> 11) & 0xf;
            }
        }
        2 // linear
    }

    /// Geometry shaders read inputs per vertex (`v[vertex][register]`):
    /// arrays sized for the input primitive.
    fn geometry_inputs(&mut self) -> Result<(), String> {
        self.m.cap(2); // Geometry
        for i in &self.sh.insts {
            if i.op == 93 {
                self.gs_vertices = match (i.token >> 11) & 0x3f {
                    2 => 2,
                    3 => 3,
                    6 => 4,
                    7 => 6,
                    _ => 1,
                };
            }
        }
        let n = self.m.cu(self.gs_vertices);
        let mut seen = Vec::new();
        for e in self.sh.inputs.clone() {
            if seen.contains(&e.reg) {
                continue;
            }
            seen.push(e.reg);
            let k = kind_of_comp(e.comp);
            let v4 = self.m.vec4(k);
            if e.sv == 1 {
                // gl_in[].gl_Position: an array of blocks.
                let st = self.m.global(o::TYPE_STRUCT, &[v4]);
                emit(&mut self.m.annotations, o::MEMBER_DECORATE, &[st, 0, 11, 0]);
                self.m.decorate(st, &[2]);
                let arr = self.m.global(o::TYPE_ARRAY, &[st, n]);
                let p = self.m.ptr(sc::INPUT, arr);
                let var = self.m.var(p, sc::INPUT);
                self.gs_inputs.insert(e.reg, (var, Kind::F));
                self.m.cache.insert(vec![u32::MAX - 2, e.reg], 1); // marks a block
                continue;
            } else if e.sv != 0 {
                return Err(format!("geometry input system value {} isn't supported", e.sv));
            }
            let arr = self.m.global(o::TYPE_ARRAY, &[v4, n]);
            let p = self.m.ptr(sc::INPUT, arr);
            let var = self.m.var(p, sc::INPUT);
            self.m.decorate(var, &[30, e.reg]);
            self.gs_inputs.insert(e.reg, (var, k));
        }
        Ok(())
    }

    fn copy_inputs(&mut self) -> Result<(), String> {
        let pixel = self.sh.stage == Stage::Pixel;
        if self.sh.stage == Stage::Geometry {
            self.geometry_inputs()?;
            return self.declare_outputs();
        }
        let mut seen = Vec::new();
        for e in self.sh.inputs.clone() {
            if seen.contains(&e.reg) {
                continue; // packed with an earlier element
            }
            seen.push(e.reg);
            let dst = self.reg(ty::INPUT, e.reg);
            let builtin = match (pixel, e.sv) {
                (false, 6) => Some((42, Kind::I)), // VertexIndex
                (false, 8) => Some((43, Kind::I)), // InstanceIndex
                (true, 1) => Some((15, Kind::F)),  // FragCoord
                (true, 9) => Some((17, Kind::U)),  // FrontFacing (bool)
                (true, 7) => {
                    self.m.cap(2); // Geometry, for PrimitiveId
                    Some((7, Kind::I))
                }
                (_, 0) => None,
                (_, sv) => return Err(format!("input system value {sv} isn't supported")),
            };
            let v4f = self.m.vec4(Kind::F);
            let value = match builtin {
                Some((17, _)) => {
                    let b = self.m.bool();
                    let p = self.m.ptr(sc::INPUT, b);
                    let var = self.m.var(p, sc::INPUT);
                    self.m.decorate(var, &[11, 17]);
                    let x = self.m.op(o::LOAD, b, &[var]);
                    let u = self.m.u32();
                    let (t, f) = (self.m.cu(u32::MAX), self.m.cu(0));
                    let s = self.m.op(o::SELECT, u, &[x, t, f]);
                    let z = self.m.cu(0);
                    let v4u = self.m.vec4(Kind::U);
                    let v = self.m.op(o::COMPOSITE_CONSTRUCT, v4u, &[s, z, z, z]);
                    self.m.op(o::BITCAST, v4f, &[v])
                }
                Some((b, Kind::F)) => {
                    let p = self.m.ptr(sc::INPUT, v4f);
                    let var = self.m.var(p, sc::INPUT);
                    self.m.decorate(var, &[11, b]);
                    let v = self.m.op(o::LOAD, v4f, &[var]);
                    if b == 15 {
                        // Vulkan's FragCoord.w is 1/w; SV_Position.w is w.
                        let f = self.m.f32();
                        let c: Vec<u32> = (0..4).map(|k| self.m.op(o::COMPOSITE_EXTRACT, f, &[v, k])).collect();
                        let one = self.m.cf(1.0);
                        let w = self.m.op(o::F_DIV, f, &[one, c[3]]);
                        self.m.op(o::COMPOSITE_CONSTRUCT, v4f, &[c[0], c[1], c[2], w])
                    } else {
                        v
                    }
                }
                Some((b, _)) => {
                    let i = self.m.i32();
                    let p = self.m.ptr(sc::INPUT, i);
                    let var = self.m.var(p, sc::INPUT);
                    self.m.decorate(var, &[11, b]);
                    if pixel {
                        self.m.decorate(var, &[14]); // Flat
                    }
                    let mut x = self.m.op(o::LOAD, i, &[var]);
                    if b == 43 && DRAW_PARAMETERS.load(std::sync::atomic::Ordering::Relaxed) {
                        // SV_InstanceID counts from 0; Vulkan's InstanceIndex
                        // includes the draw's first instance (BaseInstance).
                        self.m.cap(4427); // DrawParameters
                        if !self.m.exts.contains(&"SPV_KHR_shader_draw_parameters") {
                            self.m.exts.push("SPV_KHR_shader_draw_parameters");
                        }
                        let bvar = self.m.var(p, sc::INPUT);
                        self.m.decorate(bvar, &[11, 4425]); // BaseInstance
                        let base = self.m.op(o::LOAD, i, &[bvar]);
                        x = self.m.op(130, i, &[x, base]); // OpISub
                    }
                    let z = self.m.ci(0);
                    let v4i = self.m.vec4(Kind::I);
                    let v = self.m.op(o::COMPOSITE_CONSTRUCT, v4i, &[x, z, z, z]);
                    self.m.op(o::BITCAST, v4f, &[v])
                }
                None => {
                    let k = kind_of_comp(e.comp);
                    let t = self.m.vec4(k);
                    let p = self.m.ptr(sc::INPUT, t);
                    let var = self.m.var(p, sc::INPUT);
                    self.m.decorate(var, &[30, e.reg]);
                    if pixel {
                        match (k, self.interpolation(e.reg)) {
                            (Kind::F, 1) | (Kind::I, _) | (Kind::U, _) => self.m.decorate(var, &[14]),
                            (_, 3) => self.m.decorate(var, &[16]),
                            (_, 4) => self.m.decorate(var, &[13]),
                            (_, 5) => {
                                self.m.decorate(var, &[13]);
                                self.m.decorate(var, &[16]);
                            }
                            _ => {}
                        }
                    }
                    let x = self.m.op(o::LOAD, t, &[var]);
                    if k == Kind::F {
                        x
                    } else {
                        self.m.op(o::BITCAST, v4f, &[x])
                    }
                }
            };
            self.m.stmt(o::STORE, &[dst, value]);
        }
        self.declare_outputs()
    }

    fn declare_outputs(&mut self) -> Result<(), String> {
        let pixel = self.sh.stage == Stage::Pixel;
        let mut seen = Vec::new();
        for e in self.sh.outputs.clone() {
            if seen.contains(&e.reg) {
                continue;
            }
            seen.push(e.reg);
            match (pixel, e.sv) {
                (false, 1) => {
                    let v4 = self.m.vec4(Kind::F);
                    let p = self.m.ptr(sc::OUTPUT, v4);
                    let var = self.m.var(p, sc::OUTPUT);
                    self.m.decorate(var, &[11, 0]); // Position
                    self.out_vars.push((e.reg, var, Kind::F, true));
                }
                (true, 65 | 67 | 68) => {
                    let f = self.m.f32();
                    let p = self.m.ptr(sc::OUTPUT, f);
                    let var = self.m.var(p, sc::OUTPUT);
                    self.m.decorate(var, &[11, 22]); // FragDepth
                    let v4 = self.m.vec4(Kind::F);
                    let pp = self.m.ptr(sc::PRIVATE, v4);
                    let private = self.m.var(pp, sc::PRIVATE);
                    self.depth = Some((private, var));
                }
                (_, 0) | (true, 64) => {
                    let k = kind_of_comp(e.comp);
                    let t = self.m.vec4(k);
                    let p = self.m.ptr(sc::OUTPUT, t);
                    let var = self.m.var(p, sc::OUTPUT);
                    self.m.decorate(var, &[30, e.reg]);
                    self.out_vars.push((e.reg, var, k, false));
                }
                (_, sv) => {
                    crate::com::note_once(format!("D3D11 shaders: output system value {sv} is ignored"));
                }
            }
        }
        Ok(())
    }

    fn write_outputs(&mut self) -> Result<(), String> {
        for (reg, var, k, _) in self.out_vars.clone() {
            let src = self.reg(ty::OUTPUT, reg);
            let v4f = self.m.vec4(Kind::F);
            let mut v = self.m.op(o::LOAD, v4f, &[src]);
            if k != Kind::F {
                let t = self.m.vec4(k);
                v = self.m.op(o::BITCAST, t, &[v]);
            }
            self.m.stmt(o::STORE, &[var, v]);
        }
        if let Some((private, var)) = self.depth {
            let v4f = self.m.vec4(Kind::F);
            let f = self.m.f32();
            let v = self.m.op(o::LOAD, v4f, &[private]);
            let x = self.m.op(o::COMPOSITE_EXTRACT, f, &[v, 0]);
            self.m.stmt(o::STORE, &[var, x]);
        }
        Ok(())
    }

    // -------------------------------------------------------------- operands

    fn ext(&mut self, t: u32, inst: u32, args: &[u32]) -> u32 {
        let mut a = vec![self.glsl, inst];
        a.extend_from_slice(args);
        self.m.op(o::EXT_INST, t, &a)
    }

    /// An integer index (immediate plus an optional register component).
    fn index(&mut self, i: &Index) -> Result<u32, String> {
        match i {
            Index::Imm(v) => Ok(self.m.cu(*v)),
            Index::Rel(opnd, base) => {
                let v = self.src(opnd, Kind::U)?;
                let u = self.m.u32();
                let x = self.m.op(o::COMPOSITE_EXTRACT, u, &[v, 0]);
                if *base == 0 {
                    Ok(x)
                } else {
                    let b = self.m.cu(*base);
                    Ok(self.m.op(o::I_ADD, u, &[x, b]))
                }
            }
        }
    }

    /// A register's raw contents (float `vec4`), before swizzles.
    fn fetch(&mut self, opnd: &Operand) -> Result<u32, String> {
        let v4f = self.m.vec4(Kind::F);
        Ok(match opnd.ty {
            ty::INPUT if self.sh.stage == Stage::Geometry && opnd.index.len() == 2 => {
                let reg = opnd.imm_index(1);
                let (var, k) = *self.gs_inputs.get(&reg).ok_or("undeclared geometry input")?;
                let vertex = self.index(&opnd.index[0])?;
                let t = self.m.vec4(k);
                let p = self.m.ptr(sc::INPUT, t);
                let ptr = if self.m.cache.contains_key(&vec![u32::MAX - 2, reg]) {
                    let zero = self.m.cu(0);
                    self.m.op(o::ACCESS_CHAIN, p, &[var, vertex, zero])
                } else {
                    self.m.op(o::ACCESS_CHAIN, p, &[var, vertex])
                };
                let v = self.m.op(o::LOAD, t, &[ptr]);
                if k == Kind::F {
                    v
                } else {
                    self.m.op(o::BITCAST, v4f, &[v])
                }
            }
            ty::TEMP | ty::INPUT | ty::OUTPUT => {
                let var = self.reg(opnd.ty, opnd.imm_index(0));
                self.m.op(o::LOAD, v4f, &[var])
            }
            ty::IMMEDIATE32 => self.m.cf4_bits(opnd.imm),
            ty::INDEXABLE_TEMP => {
                let var = *self
                    .indexable
                    .get(&opnd.imm_index(0))
                    .ok_or("undeclared indexable temp")?;
                let i = self.index(&opnd.index[1])?;
                let p = self.m.ptr(sc::PRIVATE, v4f);
                let ptr = self.m.op(o::ACCESS_CHAIN, p, &[var, i]);
                self.m.op(o::LOAD, v4f, &[ptr])
            }
            ty::CONSTANT_BUFFER => {
                let var = *self.cbs.get(&opnd.imm_index(0)).ok_or("undeclared constant buffer")?;
                let zero = self.m.cu(0);
                let i = self.index(&opnd.index[1])?;
                let p = self.m.ptr(sc::UNIFORM, v4f);
                let ptr = self.m.op(o::ACCESS_CHAIN, p, &[var, zero, i]);
                self.m.op(o::LOAD, v4f, &[ptr])
            }
            ty::IMMEDIATE_CONSTANT_BUFFER => {
                let var = self.icb.ok_or("no immediate constant buffer")?;
                let i = self.index(&opnd.index[0])?;
                let p = self.m.ptr(sc::PRIVATE, v4f);
                let ptr = self.m.op(o::ACCESS_CHAIN, p, &[var, i]);
                self.m.op(o::LOAD, v4f, &[ptr])
            }
            t => return Err(format!("source operand type {t} isn't supported")),
        })
    }

    /// A source operand as a `vec4` of `kind`, swizzled and modified.
    fn src(&mut self, opnd: &Operand, kind: Kind) -> Result<u32, String> {
        let raw = self.fetch(opnd)?;
        let v4f = self.m.vec4(Kind::F);
        let sw = if opnd.comps == 4 && opnd.mode != 0 {
            opnd.swizzle
        } else {
            [0, 1, 2, 3]
        };
        let mut v = if sw == [0, 1, 2, 3] {
            raw
        } else {
            let s = sw.map(|c| c as u32);
            self.m.op(o::VECTOR_SHUFFLE, v4f, &[raw, raw, s[0], s[1], s[2], s[3]])
        };
        let t = self.m.vec4(kind);
        if kind != Kind::F {
            v = self.m.op(o::BITCAST, t, &[v]);
        }
        if opnd.modifier & 2 != 0 {
            v = match kind {
                Kind::F => self.ext(t, g::F_ABS, &[v]),
                _ => self.ext(t, g::S_ABS, &[v]),
            };
        }
        if opnd.modifier & 1 != 0 {
            v = match kind {
                Kind::F => self.m.op(o::F_NEGATE, t, &[v]),
                _ => self.m.op(o::S_NEGATE, t, &[v]),
            };
        }
        Ok(v)
    }

    /// Write `value` (a `vec4` of `kind`) to a destination, through its mask.
    fn dst(&mut self, opnd: &Operand, value: u32, kind: Kind, sat: bool) -> Result<(), String> {
        if opnd.ty == ty::NULL {
            return Ok(());
        }
        let v4f = self.m.vec4(Kind::F);
        let mut v = value;
        if kind != Kind::F {
            v = self.m.op(o::BITCAST, v4f, &[v]);
        } else if sat {
            let (z, one) = (self.m.cf4(0.0), self.m.cf4(1.0));
            v = self.ext(v4f, g::F_CLAMP, &[v, z, one]);
        }
        let ptr = match opnd.ty {
            ty::TEMP | ty::OUTPUT => self.reg(opnd.ty, opnd.imm_index(0)),
            ty::OUTPUT_DEPTH => self.depth.ok_or("depth output isn't declared")?.0,
            ty::INDEXABLE_TEMP => {
                let var = *self
                    .indexable
                    .get(&opnd.imm_index(0))
                    .ok_or("undeclared indexable temp")?;
                let i = self.index(&opnd.index[1])?;
                let p = self.m.ptr(sc::PRIVATE, v4f);
                self.m.op(o::ACCESS_CHAIN, p, &[var, i])
            }
            t => return Err(format!("destination operand type {t} isn't supported")),
        };
        let mask = if opnd.comps == 4 && opnd.mode == 0 {
            opnd.mask
        } else {
            0xf
        };
        if mask != 0xf {
            let old = self.m.op(o::LOAD, v4f, &[ptr]);
            let pick = |c: u32| if mask & (1 << c) != 0 { 4 + c } else { c };
            v = self
                .m
                .op(o::VECTOR_SHUFFLE, v4f, &[old, v, pick(0), pick(1), pick(2), pick(3)]);
        }
        self.m.stmt(o::STORE, &[ptr, v]);
        Ok(())
    }

    /// The first selected component of a source as a boolean (non-zero).
    fn cond(&mut self, opnd: &Operand, nz: bool) -> Result<u32, String> {
        let v = self.src(opnd, Kind::U)?;
        let u = self.m.u32();
        let x = self.m.op(o::COMPOSITE_EXTRACT, u, &[v, 0]);
        let zero = self.m.cu(0);
        let b = self.m.bool();
        Ok(self.m.op(if nz { o::I_NOT_EQUAL } else { o::I_EQUAL }, b, &[x, zero]))
    }

    /// A boolean vector as D3D's all-ones/zero `uvec4`.
    fn mask_of(&mut self, b: u32) -> u32 {
        let t = self.m.vec4(Kind::U);
        let (ones, zero) = (self.m.cu4(u32::MAX), self.m.cu4(0));
        self.m.op(o::SELECT, t, &[b, ones, zero])
    }

    fn bvec4(&mut self) -> u32 {
        let b = self.m.bool();
        self.m.vec(b, 4)
    }

    fn splat(&mut self, scalar: u32, kind: Kind) -> u32 {
        let t = self.m.vec4(kind);
        self.m.op(o::COMPOSITE_CONSTRUCT, t, &[scalar, scalar, scalar, scalar])
    }

    // -------------------------------------------------------------- control flow

    fn ensure_block(&mut self) {
        if !self.open {
            let l = self.m.id();
            self.m.stmt(o::LABEL, &[l]);
            self.open = true;
        }
    }

    fn branch(&mut self, target: u32) {
        if self.open {
            self.m.stmt(o::BRANCH, &[target]);
            self.open = false;
        }
    }

    fn label(&mut self, l: u32) {
        self.m.stmt(o::LABEL, &[l]);
        self.open = true;
    }

    /// `if (cond) { body }` around a terminating `body`.
    fn conditional(&mut self, cond: u32, body: impl FnOnce(&mut Self) -> Result<(), String>) -> Result<(), String> {
        let (t, merge) = (self.m.id(), self.m.id());
        self.m.stmt(o::SELECTION_MERGE, &[merge, 0]);
        self.m.stmt(o::BRANCH_CONDITIONAL, &[cond, t, merge]);
        self.label(t);
        body(self)?;
        self.branch(merge);
        self.label(merge);
        Ok(())
    }

    fn loop_targets(&self) -> Option<(u32, u32)> {
        self.cf.iter().rev().find_map(|c| match c {
            Cf::Loop { merge, cont, .. } => Some((*merge, *cont)),
            _ => None,
        })
    }

    fn break_target(&self) -> Option<u32> {
        self.cf.iter().rev().find_map(|c| match c {
            Cf::Loop { merge, .. } | Cf::Switch { merge, .. } => Some(*merge),
            _ => None,
        })
    }

    // -------------------------------------------------------------- instructions

    fn inst(&mut self, i: &Inst) -> Result<(), String> {
        let ops = &i.operands;
        let v4f = self.m.vec4(Kind::F);
        let v4i = self.m.vec4(Kind::I);
        let v4u = self.m.vec4(Kind::U);
        // Declarations were handled up front.
        if (88..=106).contains(&i.op) || (142..=161).contains(&i.op) || i.op == op::CUSTOMDATA || i.op == op::NOP {
            return Ok(());
        }
        if !matches!(
            i.op,
            op::ELSE | op::ENDIF | op::ENDLOOP | op::CASE | op::DEFAULT | op::ENDSWITCH | op::LOOP
        ) {
            self.ensure_block();
        }
        macro_rules! binary {
            ($opc:expr, $k:expr) => {{
                let a = self.src(&ops[1], $k)?;
                let b = self.src(&ops[2], $k)?;
                let t = self.m.vec4($k);
                let r = self.m.op($opc, t, &[a, b]);
                self.dst(&ops[0], r, $k, i.sat)
            }};
        }
        macro_rules! unary_ext {
            ($inst:expr, $k:expr) => {{
                let a = self.src(&ops[1], $k)?;
                let t = self.m.vec4($k);
                let r = self.ext(t, $inst, &[a]);
                self.dst(&ops[0], r, $k, i.sat)
            }};
        }
        macro_rules! binary_ext {
            ($inst:expr, $k:expr) => {{
                let a = self.src(&ops[1], $k)?;
                let b = self.src(&ops[2], $k)?;
                let t = self.m.vec4($k);
                let r = self.ext(t, $inst, &[a, b]);
                self.dst(&ops[0], r, $k, i.sat)
            }};
        }
        macro_rules! compare {
            ($opc:expr, $k:expr) => {{
                let a = self.src(&ops[1], $k)?;
                let b = self.src(&ops[2], $k)?;
                let bt = self.bvec4();
                let c = self.m.op($opc, bt, &[a, b]);
                let r = self.mask_of(c);
                self.dst(&ops[0], r, Kind::U, false)
            }};
        }
        macro_rules! shift {
            ($opc:expr, $k:expr) => {{
                let a = self.src(&ops[1], $k)?;
                let s = self.src(&ops[2], Kind::U)?;
                let m31 = self.m.cu4(31);
                let s = self.m.op(o::AND, v4u, &[s, m31]);
                let t = self.m.vec4($k);
                let r = self.m.op($opc, t, &[a, s]);
                self.dst(&ops[0], r, $k, false)
            }};
        }
        match i.op {
            op::MOV => {
                let a = self.src(&ops[1], Kind::F)?;
                self.dst(&ops[0], a, Kind::F, i.sat)?;
            }
            op::MOVC => {
                let c = self.src(&ops[1], Kind::U)?;
                let a = self.src(&ops[2], Kind::F)?;
                let b = self.src(&ops[3], Kind::F)?;
                let bt = self.bvec4();
                let z = self.m.cu4(0);
                let c = self.m.op(o::I_NOT_EQUAL, bt, &[c, z]);
                let r = self.m.op(o::SELECT, v4f, &[c, a, b]);
                self.dst(&ops[0], r, Kind::F, i.sat)?;
            }
            op::ADD => binary!(o::F_ADD, Kind::F)?,
            op::MUL => binary!(o::F_MUL, Kind::F)?,
            op::DIV => binary!(o::F_DIV, Kind::F)?,
            op::MIN => binary_ext!(g::N_MIN, Kind::F)?,
            op::MAX => binary_ext!(g::N_MAX, Kind::F)?,
            op::MAD => {
                let a = self.src(&ops[1], Kind::F)?;
                let b = self.src(&ops[2], Kind::F)?;
                let c = self.src(&ops[3], Kind::F)?;
                let p = self.m.op(o::F_MUL, v4f, &[a, b]);
                let r = self.m.op(o::F_ADD, v4f, &[p, c]);
                self.dst(&ops[0], r, Kind::F, i.sat)?;
            }
            op::DP2 | op::DP3 | op::DP4 => {
                let n = match i.op {
                    op::DP2 => 2,
                    op::DP3 => 3,
                    _ => 4,
                };
                let a = self.src(&ops[1], Kind::F)?;
                let b = self.src(&ops[2], Kind::F)?;
                let f = self.m.f32();
                let (a, b) = if n == 4 {
                    (a, b)
                } else {
                    let t = self.m.vec(f, n);
                    let lanes: Vec<u32> = (0..n).collect();
                    let mut aa = vec![a, a];
                    aa.extend(&lanes);
                    let mut bb = vec![b, b];
                    bb.extend(&lanes);
                    (
                        self.m.op(o::VECTOR_SHUFFLE, t, &aa),
                        self.m.op(o::VECTOR_SHUFFLE, t, &bb),
                    )
                };
                let d = self.m.op(o::DOT, f, &[a, b]);
                let r = self.splat(d, Kind::F);
                self.dst(&ops[0], r, Kind::F, i.sat)?;
            }
            op::SQRT => unary_ext!(g::SQRT, Kind::F)?,
            op::RSQ => unary_ext!(g::INVERSE_SQRT, Kind::F)?,
            op::EXP => unary_ext!(g::EXP2, Kind::F)?,
            op::LOG => unary_ext!(g::LOG2, Kind::F)?,
            op::FRC => unary_ext!(g::FRACT, Kind::F)?,
            op::ROUND_NE => unary_ext!(g::ROUND_EVEN, Kind::F)?,
            op::ROUND_NI => unary_ext!(g::FLOOR, Kind::F)?,
            op::ROUND_PI => unary_ext!(g::CEIL, Kind::F)?,
            op::ROUND_Z => unary_ext!(g::TRUNC, Kind::F)?,
            op::RCP => {
                let a = self.src(&ops[1], Kind::F)?;
                let one = self.m.cf4(1.0);
                let r = self.m.op(o::F_DIV, v4f, &[one, a]);
                self.dst(&ops[0], r, Kind::F, i.sat)?;
            }
            op::SINCOS => {
                let a = self.src(&ops[2], Kind::F)?;
                if ops[0].ty != ty::NULL {
                    let s = self.ext(v4f, g::SIN, &[a]);
                    self.dst(&ops[0], s, Kind::F, i.sat)?;
                }
                if ops[1].ty != ty::NULL {
                    let c = self.ext(v4f, g::COS, &[a]);
                    self.dst(&ops[1], c, Kind::F, i.sat)?;
                }
            }
            op::DERIV_RTX | op::DERIV_RTX_COARSE | op::DERIV_RTX_FINE => {
                let a = self.src(&ops[1], Kind::F)?;
                let r = self.m.op(o::DPDX, v4f, &[a]);
                self.dst(&ops[0], r, Kind::F, i.sat)?;
            }
            op::DERIV_RTY | op::DERIV_RTY_COARSE | op::DERIV_RTY_FINE => {
                let a = self.src(&ops[1], Kind::F)?;
                let r = self.m.op(o::DPDY, v4f, &[a]);
                self.dst(&ops[0], r, Kind::F, i.sat)?;
            }
            op::EQ => compare!(o::F_ORD_EQUAL, Kind::F)?,
            op::NE => compare!(o::F_UNORD_NOT_EQUAL, Kind::F)?,
            op::LT => compare!(o::F_ORD_LT, Kind::F)?,
            op::GE => compare!(o::F_ORD_GE, Kind::F)?,
            op::IEQ => compare!(o::I_EQUAL, Kind::I)?,
            op::INE => compare!(o::I_NOT_EQUAL, Kind::I)?,
            op::IGE => compare!(o::S_GE, Kind::I)?,
            op::ILT => compare!(o::S_LT, Kind::I)?,
            op::UGE => compare!(o::U_GE, Kind::U)?,
            op::ULT => compare!(o::U_LT, Kind::U)?,
            op::IADD => binary!(o::I_ADD, Kind::I)?,
            op::AND => binary!(o::AND, Kind::U)?,
            op::OR => binary!(o::OR, Kind::U)?,
            op::XOR => binary!(o::XOR, Kind::U)?,
            op::NOT => {
                let a = self.src(&ops[1], Kind::U)?;
                let r = self.m.op(o::NOT, v4u, &[a]);
                self.dst(&ops[0], r, Kind::U, false)?;
            }
            op::INEG => {
                let a = self.src(&ops[1], Kind::I)?;
                let r = self.m.op(o::S_NEGATE, v4i, &[a]);
                self.dst(&ops[0], r, Kind::I, false)?;
            }
            op::IMAX => binary_ext!(g::S_MAX, Kind::I)?,
            op::IMIN => binary_ext!(g::S_MIN, Kind::I)?,
            op::UMAX => binary_ext!(g::U_MAX, Kind::U)?,
            op::UMIN => binary_ext!(g::U_MIN, Kind::U)?,
            op::ISHL => shift!(o::SHL, Kind::I)?,
            op::ISHR => shift!(o::SHR_ARITH, Kind::I)?,
            op::USHR => shift!(o::SHR_LOGICAL, Kind::U)?,
            op::IMUL | op::UMUL => {
                // dst_hi, dst_lo, a, b: only the low half is supported.
                if ops[0].ty != ty::NULL {
                    return Err("the high half of a 64-bit multiply isn't supported".into());
                }
                let k = if i.op == op::IMUL { Kind::I } else { Kind::U };
                let a = self.src(&ops[2], k)?;
                let b = self.src(&ops[3], k)?;
                let t = self.m.vec4(k);
                let r = self.m.op(o::I_MUL, t, &[a, b]);
                self.dst(&ops[1], r, k, false)?;
            }
            op::IMAD | op::UMAD => {
                let k = if i.op == op::IMAD { Kind::I } else { Kind::U };
                let a = self.src(&ops[1], k)?;
                let b = self.src(&ops[2], k)?;
                let c = self.src(&ops[3], k)?;
                let t = self.m.vec4(k);
                let p = self.m.op(o::I_MUL, t, &[a, b]);
                let r = self.m.op(o::I_ADD, t, &[p, c]);
                self.dst(&ops[0], r, k, false)?;
            }
            op::UDIV => {
                let a = self.src(&ops[2], Kind::U)?;
                let b = self.src(&ops[3], Kind::U)?;
                if ops[0].ty != ty::NULL {
                    let q = self.m.op(o::U_DIV, v4u, &[a, b]);
                    self.dst(&ops[0], q, Kind::U, false)?;
                }
                if ops[1].ty != ty::NULL {
                    let r = self.m.op(o::U_MOD, v4u, &[a, b]);
                    self.dst(&ops[1], r, Kind::U, false)?;
                }
            }
            op::FTOI => {
                let a = self.src(&ops[1], Kind::F)?;
                let r = self.m.op(o::F_TO_S, v4i, &[a]);
                self.dst(&ops[0], r, Kind::I, false)?;
            }
            op::FTOU => {
                let a = self.src(&ops[1], Kind::F)?;
                let r = self.m.op(o::F_TO_U, v4u, &[a]);
                self.dst(&ops[0], r, Kind::U, false)?;
            }
            op::ITOF => {
                let a = self.src(&ops[1], Kind::I)?;
                let r = self.m.op(o::S_TO_F, v4f, &[a]);
                self.dst(&ops[0], r, Kind::F, i.sat)?;
            }
            op::UTOF => {
                let a = self.src(&ops[1], Kind::U)?;
                let r = self.m.op(o::U_TO_F, v4f, &[a]);
                self.dst(&ops[0], r, Kind::F, i.sat)?;
            }
            op::COUNTBITS => {
                let a = self.src(&ops[1], Kind::U)?;
                let r = self.m.op(o::BIT_COUNT, v4u, &[a]);
                self.dst(&ops[0], r, Kind::U, false)?;
            }
            op::BFREV => {
                let a = self.src(&ops[1], Kind::U)?;
                let r = self.m.op(o::BIT_REVERSE, v4u, &[a]);
                self.dst(&ops[0], r, Kind::U, false)?;
            }
            op::FIRSTBIT_LO => unary_ext!(g::FIND_I_LSB, Kind::U)?,
            op::FIRSTBIT_HI | op::FIRSTBIT_SHI => {
                // D3D counts from the most significant bit; -1 when none.
                let k = if i.op == op::FIRSTBIT_HI { Kind::U } else { Kind::I };
                let a = self.src(&ops[1], k)?;
                let msb = self.ext(v4i, if k == Kind::U { g::FIND_U_MSB } else { g::FIND_S_MSB }, &[a]);
                let c31 = self.m.ci(31);
                let v31 = self.splat(c31, Kind::I);
                let neg = self.m.op(o::S_NEGATE, v4i, &[msb]);
                let r = self.m.op(o::I_ADD, v4i, &[v31, neg]);
                let m1 = self.m.ci(-1);
                let vm1 = self.splat(m1, Kind::I);
                let bt = self.bvec4();
                let none = self.m.op(o::I_EQUAL, bt, &[msb, vm1]);
                let r = self.m.op(o::SELECT, v4i, &[none, vm1, r]);
                self.dst(&ops[0], r, Kind::I, false)?;
            }
            op::UBFE | op::IBFE => {
                let k = if i.op == op::UBFE { Kind::U } else { Kind::I };
                let width = self.src(&ops[1], Kind::U)?;
                let offset = self.src(&ops[2], Kind::U)?;
                let value = self.src(&ops[3], k)?;
                let m31 = self.m.cu4(31);
                let width = self.m.op(o::AND, v4u, &[width, m31]);
                let offset = self.m.op(o::AND, v4u, &[offset, m31]);
                let t = self.m.vec4(k);
                let u = self.m.u32();
                let mut lanes = Vec::new();
                let s = self.m.scalar(k);
                for c in 0..4 {
                    let v = self.m.op(o::COMPOSITE_EXTRACT, s, &[value, c]);
                    let o_ = self.m.op(o::COMPOSITE_EXTRACT, u, &[offset, c]);
                    let w = self.m.op(o::COMPOSITE_EXTRACT, u, &[width, c]);
                    lanes.push(self.m.op(
                        if k == Kind::U {
                            o::BITFIELD_U_EXTRACT
                        } else {
                            o::BITFIELD_S_EXTRACT
                        },
                        s,
                        &[v, o_, w],
                    ));
                }
                let r = self.m.op(o::COMPOSITE_CONSTRUCT, t, &lanes);
                self.dst(&ops[0], r, k, false)?;
            }
            op::BFI => {
                let width = self.src(&ops[1], Kind::U)?;
                let offset = self.src(&ops[2], Kind::U)?;
                let insert = self.src(&ops[3], Kind::U)?;
                let base = self.src(&ops[4], Kind::U)?;
                let m31 = self.m.cu4(31);
                let width = self.m.op(o::AND, v4u, &[width, m31]);
                let offset = self.m.op(o::AND, v4u, &[offset, m31]);
                let u = self.m.u32();
                let mut lanes = Vec::new();
                for c in 0..4 {
                    let b = self.m.op(o::COMPOSITE_EXTRACT, u, &[base, c]);
                    let ins = self.m.op(o::COMPOSITE_EXTRACT, u, &[insert, c]);
                    let o_ = self.m.op(o::COMPOSITE_EXTRACT, u, &[offset, c]);
                    let w = self.m.op(o::COMPOSITE_EXTRACT, u, &[width, c]);
                    lanes.push(self.m.op(o::BITFIELD_INSERT, u, &[b, ins, o_, w]));
                }
                let r = self.m.op(o::COMPOSITE_CONSTRUCT, v4u, &lanes);
                self.dst(&ops[0], r, Kind::U, false)?;
            }
            op::F32TOF16 => {
                let a = self.src(&ops[1], Kind::F)?;
                let f = self.m.f32();
                let u = self.m.u32();
                let v2 = self.m.vec(f, 2);
                let zero = self.m.cf(0.0);
                let mut lanes = Vec::new();
                for c in 0..4 {
                    let x = self.m.op(o::COMPOSITE_EXTRACT, f, &[a, c]);
                    let pair = self.m.op(o::COMPOSITE_CONSTRUCT, v2, &[x, zero]);
                    lanes.push(self.ext(u, g::PACK_HALF, &[pair]));
                }
                let r = self.m.op(o::COMPOSITE_CONSTRUCT, v4u, &lanes);
                self.dst(&ops[0], r, Kind::U, false)?;
            }
            op::F16TOF32 => {
                let a = self.src(&ops[1], Kind::U)?;
                let f = self.m.f32();
                let u = self.m.u32();
                let v2 = self.m.vec(f, 2);
                let mut lanes = Vec::new();
                for c in 0..4 {
                    let x = self.m.op(o::COMPOSITE_EXTRACT, u, &[a, c]);
                    let pair = self.ext(v2, g::UNPACK_HALF, &[x]);
                    lanes.push(self.m.op(o::COMPOSITE_EXTRACT, f, &[pair, 0]));
                }
                let r = self.m.op(o::COMPOSITE_CONSTRUCT, v4f, &lanes);
                self.dst(&ops[0], r, Kind::F, i.sat)?;
            }
            op::SAMPLE | op::SAMPLE_L | op::SAMPLE_B | op::SAMPLE_D | op::SAMPLE_C | op::SAMPLE_C_LZ => {
                self.sample(i)?;
            }
            op::LD => self.load_texel(i)?,
            op::RESINFO => self.resinfo(i)?,
            // Control flow.
            op::IF => {
                let c = self.cond(&ops[0], i.nz)?;
                let (t, f, merge) = (self.m.id(), self.m.id(), self.m.id());
                self.m.stmt(o::SELECTION_MERGE, &[merge, 0]);
                self.m.stmt(o::BRANCH_CONDITIONAL, &[c, t, f]);
                self.label(t);
                self.cf.push(Cf::If {
                    merge,
                    false_label: f,
                    has_else: false,
                });
            }
            op::ELSE => match self.cf.last_mut() {
                Some(Cf::If {
                    merge,
                    false_label,
                    has_else,
                }) => {
                    let (merge, f) = (*merge, *false_label);
                    *has_else = true;
                    self.branch(merge);
                    self.label(f);
                }
                _ => return Err("else without if".into()),
            },
            op::ENDIF => match self.cf.pop() {
                Some(Cf::If {
                    merge,
                    false_label,
                    has_else,
                }) => {
                    self.branch(merge);
                    if !has_else {
                        self.label(false_label);
                        self.branch(merge);
                    }
                    self.label(merge);
                }
                _ => return Err("endif without if".into()),
            },
            op::LOOP => {
                self.ensure_block();
                let (header, body, cont, merge) = (self.m.id(), self.m.id(), self.m.id(), self.m.id());
                self.branch(header);
                self.label(header);
                self.m.stmt(o::LOOP_MERGE, &[merge, cont, 0]);
                self.m.stmt(o::BRANCH, &[body]);
                self.label(body);
                self.cf.push(Cf::Loop { header, merge, cont });
            }
            op::ENDLOOP => match self.cf.pop() {
                Some(Cf::Loop { header, merge, cont }) => {
                    self.branch(cont);
                    self.label(cont);
                    self.m.stmt(o::BRANCH, &[header]);
                    self.label(merge);
                }
                _ => return Err("endloop without loop".into()),
            },
            op::BREAK => {
                let target = self.break_target().ok_or("break outside a loop")?;
                self.branch(target);
            }
            op::CONTINUE => {
                let (_, cont) = self.loop_targets().ok_or("continue outside a loop")?;
                self.branch(cont);
            }
            op::BREAKC | op::CONTINUEC => {
                let target = if i.op == op::BREAKC {
                    self.break_target().ok_or("breakc outside a loop")?
                } else {
                    self.loop_targets().ok_or("continuec outside a loop")?.1
                };
                let c = self.cond(&ops[0], i.nz)?;
                self.conditional(c, |s| {
                    s.branch(target);
                    Ok(())
                })?;
            }
            19 | 9 | 20 => {
                // emit, cut, emit_then_cut
                if i.op != 9 {
                    self.write_outputs()?;
                    self.m.stmt(218, &[]); // OpEmitVertex
                }
                if i.op != 19 {
                    self.m.stmt(219, &[]); // OpEndPrimitive
                }
            }
            op::RET if self.sh.stage == Stage::Geometry => {
                self.m.stmt(o::RETURN, &[]);
                self.open = false;
            }
            op::RET => {
                self.write_outputs()?;
                self.m.stmt(o::RETURN, &[]);
                self.open = false;
            }
            op::RETC => {
                let c = self.cond(&ops[0], i.nz)?;
                self.conditional(c, |s| {
                    s.write_outputs()?;
                    s.m.stmt(o::RETURN, &[]);
                    s.open = false;
                    Ok(())
                })?;
            }
            op::DISCARD => {
                let c = self.cond(&ops[0], i.nz)?;
                self.conditional(c, |s| {
                    s.m.stmt(o::KILL, &[]);
                    s.open = false;
                    Ok(())
                })?;
            }
            op::SWITCH => {
                let v = self.src(&ops[0], Kind::U)?;
                let u = self.m.u32();
                let selector = self.m.op(o::COMPOSITE_EXTRACT, u, &[v, 0]);
                let merge = self.m.id();
                self.m.stmt(o::SELECTION_MERGE, &[merge, 0]);
                // OpSwitch is written when the cases are known (endswitch).
                let header_at = self.m.body.len();
                self.open = false;
                self.cf.push(Cf::Switch {
                    merge,
                    labels: Vec::new(),
                    selector,
                    header_at,
                    seen_default: false,
                });
            }
            op::CASE | op::DEFAULT => {
                let value = if i.op == op::CASE { Some(ops[0].imm[0]) } else { None };
                let l = self.m.id();
                match self.cf.last_mut() {
                    Some(Cf::Switch {
                        labels, seen_default, ..
                    }) => {
                        labels.push((value, l));
                        if value.is_none() {
                            *seen_default = true;
                        }
                    }
                    _ => return Err("case outside a switch".into()),
                }
                // Fall through from the previous case, if it didn't break.
                self.branch(l);
                self.label(l);
            }
            op::ENDSWITCH => match self.cf.pop() {
                Some(Cf::Switch {
                    merge,
                    labels,
                    selector,
                    header_at,
                    seen_default,
                }) => {
                    self.branch(merge);
                    let default = labels.iter().find(|(v, _)| v.is_none()).map_or(merge, |&(_, l)| l);
                    let _ = seen_default;
                    let mut args = vec![selector, default];
                    for (v, l) in &labels {
                        if let Some(v) = v {
                            args.push(*v);
                            args.push(*l);
                        }
                    }
                    let mut words = Vec::new();
                    emit(&mut words, o::SWITCH, &args);
                    self.m.body.splice(header_at..header_at, words);
                    self.label(merge);
                }
                _ => return Err("endswitch without switch".into()),
            },
            other => return Err(format!("instruction {other} isn't supported yet")),
        }
        Ok(())
    }

    // -------------------------------------------------------------- textures

    fn texture(&self, opnd: &Operand) -> Result<Texture, String> {
        self.textures
            .get(&opnd.imm_index(0))
            .copied()
            .ok_or_else(|| "undeclared texture".into())
    }

    /// Coordinate count for sampling (normalized coordinates plus layer).
    fn coord_count(dim: u32) -> u32 {
        match dim {
            1 | 2 => 1,
            3 | 7 => 2,
            5 | 6 | 8 => 3,
            10 => 4,
            _ => 2,
        }
    }

    fn offset_count(dim: u32) -> u32 {
        match dim {
            2 | 7 => 1,
            5 => 3,
            _ => 2,
        }
    }

    fn take(&mut self, v: u32, kind: Kind, n: u32) -> u32 {
        if n == 4 {
            return v;
        }
        let s = self.m.scalar(kind);
        if n == 1 {
            return self.m.op(o::COMPOSITE_EXTRACT, s, &[v, 0]);
        }
        let t = self.m.vec(s, n);
        let mut a = vec![v, v];
        a.extend(0..n);
        self.m.op(o::VECTOR_SHUFFLE, t, &a)
    }

    /// Texel results as a float-bits `vec4`, through the resource swizzle.
    fn texel_result(&mut self, i: &Inst, value: u32, tex: Texture, res: &Operand, scalar: bool) -> Result<(), String> {
        let mut v = value;
        if scalar {
            v = self.splat(v, tex.kind);
        }
        let v4f = self.m.vec4(Kind::F);
        if tex.kind != Kind::F {
            v = self.m.op(o::BITCAST, v4f, &[v]);
        }
        let sw = res.swizzle.map(|c| c as u32);
        if sw != [0, 1, 2, 3] {
            v = self.m.op(o::VECTOR_SHUFFLE, v4f, &[v, v, sw[0], sw[1], sw[2], sw[3]]);
        }
        self.dst(&i.operands[0], v, Kind::F, i.sat)
    }

    fn sample(&mut self, i: &Inst) -> Result<(), String> {
        let ops = &i.operands;
        let tex = self.texture(&ops[2])?;
        let sampler = *self.samplers.get(&ops[3].imm_index(0)).ok_or("undeclared sampler")?;
        let image = self.m.op(o::LOAD, tex.image_type, &[tex.var]);
        let st = self.m.global(o::TYPE_SAMPLER, &[]);
        let s = self.m.op(o::LOAD, st, &[sampler]);
        let sit = self.m.global(o::TYPE_SAMPLED_IMAGE, &[tex.image_type]);
        let si = self.m.op(o::SAMPLED_IMAGE, sit, &[image, s]);
        let coords = self.src(&ops[1], Kind::F)?;
        let n = Self::coord_count(tex.dim);
        let coords = self.take(coords, Kind::F, n);
        let pixel = self.sh.stage == Stage::Pixel;
        let f = self.m.f32();
        let result_t = self.m.vec4(tex.kind);
        let mut operands_mask = 0u32;
        let mut extra = Vec::new();
        let lod_of = |s: &mut Self, opnd: &Operand| -> Result<u32, String> {
            let v = s.src(opnd, Kind::F)?;
            Ok(s.m.op(o::COMPOSITE_EXTRACT, f, &[v, 0]))
        };
        let (opcode, dref) = match i.op {
            op::SAMPLE if pixel => (o::SAMPLE_IMPLICIT, None),
            op::SAMPLE => {
                operands_mask |= 2;
                extra.push(self.m.cf(0.0));
                (o::SAMPLE_EXPLICIT, None)
            }
            op::SAMPLE_L => {
                operands_mask |= 2;
                extra.push(lod_of(self, &ops[4])?);
                (o::SAMPLE_EXPLICIT, None)
            }
            op::SAMPLE_B => {
                operands_mask |= 1;
                extra.push(lod_of(self, &ops[4])?);
                (if pixel { o::SAMPLE_IMPLICIT } else { o::SAMPLE_EXPLICIT }, None)
            }
            op::SAMPLE_D => {
                operands_mask |= 4;
                let g = Self::offset_count(tex.dim).max(if tex.dim == 6 || tex.dim == 10 { 3 } else { 0 });
                let dx = self.src(&ops[4], Kind::F)?;
                let dy = self.src(&ops[5], Kind::F)?;
                extra.push(self.take(dx, Kind::F, g));
                extra.push(self.take(dy, Kind::F, g));
                (o::SAMPLE_EXPLICIT, None)
            }
            op::SAMPLE_C => {
                let d = lod_of(self, &ops[4])?;
                if pixel {
                    (o::SAMPLE_DREF_IMPLICIT, Some(d))
                } else {
                    operands_mask |= 2;
                    extra.push(self.m.cf(0.0));
                    (o::SAMPLE_DREF_EXPLICIT, Some(d))
                }
            }
            _ => {
                // sample_c_lz
                let d = lod_of(self, &ops[4])?;
                operands_mask |= 2;
                extra.push(self.m.cf(0.0));
                (o::SAMPLE_DREF_EXPLICIT, Some(d))
            }
        };
        if !tex.depth_compare && dref.is_some() {
            return Err("comparison sampling of an undeclared texture".into());
        }
        if let Some(off) = i.offset.filter(|o| *o != [0, 0, 0]) {
            operands_mask |= 8;
            let n = Self::offset_count(tex.dim);
            let it = self.m.i32();
            let c: Vec<u32> = (0..n as usize).map(|k| self.m.ci(off[k])).collect();
            let v = if n == 1 {
                c[0]
            } else {
                let vt = self.m.vec(it, n);
                let mut a = vec![vt];
                a.extend(c);
                self.m.global(o::CONSTANT_COMPOSITE, &a)
            };
            extra.push(v);
        }
        let mut args = vec![si, coords];
        if let Some(d) = dref {
            args.push(d);
        }
        if operands_mask != 0 {
            args.push(operands_mask);
            args.extend(extra);
        }
        let scalar_t = self.m.scalar(tex.kind);
        let value = self
            .m
            .op(opcode, if dref.is_some() { scalar_t } else { result_t }, &args);
        self.texel_result(i, value, tex, &ops[2], dref.is_some())
    }

    fn load_texel(&mut self, i: &Inst) -> Result<(), String> {
        let ops = &i.operands;
        let tex = self.texture(&ops[2])?;
        let image = self.m.op(o::LOAD, tex.image_type, &[tex.var]);
        let addr = self.src(&ops[1], Kind::I)?;
        let n = match tex.dim {
            1 | 2 => 1,
            3 | 7 => 2,
            _ => 3,
        };
        let coords = self.take(addr, Kind::I, n);
        let it = self.m.i32();
        let mut args = vec![image, coords];
        if tex.dim != 1 {
            let lod = self.m.op(o::COMPOSITE_EXTRACT, it, &[addr, 3]);
            // Lod (2), plus ConstOffset (8) for ld's immediate texel offset;
            // operands follow in mask-bit order.
            let offset = i.offset.filter(|o| *o != [0, 0, 0]).map(|off| {
                let n = Self::offset_count(tex.dim);
                let c: Vec<u32> = (0..n as usize).map(|k| self.m.ci(off[k])).collect();
                if n == 1 {
                    c[0]
                } else {
                    let vt = self.m.vec(it, n);
                    let mut a = vec![vt];
                    a.extend(c);
                    self.m.global(o::CONSTANT_COMPOSITE, &a)
                }
            });
            args.push(if offset.is_some() { 2 | 8 } else { 2 });
            args.push(lod);
            args.extend(offset);
        }
        let t = self.m.vec4(tex.kind);
        let value = self.m.op(o::IMAGE_FETCH, t, &args);
        self.texel_result(i, value, tex, &ops[2], false)
    }

    fn resinfo(&mut self, i: &Inst) -> Result<(), String> {
        self.m.cap(50); // ImageQuery
        let ops = &i.operands;
        let tex = self.texture(&ops[2])?;
        let image = self.m.op(o::LOAD, tex.image_type, &[tex.var]);
        let mip = self.src(&ops[1], Kind::I)?;
        let it = self.m.i32();
        let mip = self.m.op(o::COMPOSITE_EXTRACT, it, &[mip, 0]);
        let n = match tex.dim {
            2 => 1,
            3 | 7 | 6 => 2,
            _ => 3,
        };
        let st = self.m.vec(it, n);
        let size = self.m.op(o::QUERY_SIZE_LOD, st, &[image, mip]);
        let levels = self.m.op(o::QUERY_LEVELS, it, &[image]);
        let zero = self.m.ci(0);
        let mut lanes = Vec::new();
        for c in 0..3 {
            lanes.push(if c < n {
                if n == 1 {
                    size
                } else {
                    self.m.op(o::COMPOSITE_EXTRACT, it, &[size, c])
                }
            } else {
                zero
            });
        }
        lanes.push(levels);
        let v4i = self.m.vec4(Kind::I);
        let v = self.m.op(o::COMPOSITE_CONSTRUCT, v4i, &lanes);
        let v4f = self.m.vec4(Kind::F);
        let ret = (i.token >> 11) & 3;
        let mut out = if ret == 2 {
            self.m.op(o::BITCAST, v4f, &[v])
        } else {
            self.m.op(o::S_TO_F, v4f, &[v])
        };
        if ret == 1 {
            let one = self.m.cf4(1.0);
            out = self.m.op(o::F_DIV, v4f, &[one, out]);
        }
        let sw = ops[2].swizzle.map(|c| c as u32);
        if sw != [0, 1, 2, 3] {
            out = self
                .m
                .op(o::VECTOR_SHUFFLE, v4f, &[out, out, sw[0], sw[1], sw[2], sw[3]]);
        }
        self.dst(&ops[0], out, Kind::F, false)
    }
}

fn str_words(s: &str) -> Vec<u32> {
    let mut b = s.as_bytes().to_vec();
    b.push(0);
    while !b.len().is_multiple_of(4) {
        b.push(0);
    }
    b.chunks(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    pub(crate) fn available() -> bool {
        extern "C" {
            fn dlopen(name: *const std::ffi::c_char, flags: i32) -> *mut std::ffi::c_void;
        }
        unsafe { !dlopen(c"libSPIRV-Tools-shared.so".as_ptr(), 2).is_null() }
    }

    /// Validate with SPIRV-Tools when its shared library is installed.
    pub(crate) fn validate(words: &[u32]) -> Result<(), String> {
        extern "C" {
            fn dlopen(name: *const std::ffi::c_char, flags: i32) -> *mut std::ffi::c_void;
            fn dlsym(h: *mut std::ffi::c_void, name: *const std::ffi::c_char) -> *mut std::ffi::c_void;
        }
        unsafe {
            let lib = dlopen(c"libSPIRV-Tools-shared.so".as_ptr(), 2);
            if lib.is_null() {
                eprintln!("(SPIRV-Tools not installed: skipping validation)");
                return Ok(());
            }
            let create: extern "C" fn(i32) -> *mut std::ffi::c_void =
                std::mem::transmute(dlsym(lib, c"spvContextCreate".as_ptr()));
            let validate: extern "C" fn(*mut std::ffi::c_void, *const u32, usize, *mut *mut Diag) -> i32 =
                std::mem::transmute(dlsym(lib, c"spvValidateBinary".as_ptr()));
            #[repr(C)]
            struct Diag {
                line: usize,
                column: usize,
                index: usize,
                error: *const std::ffi::c_char,
                is_text: bool,
            }
            let ctx = create(1); // SPV_ENV_VULKAN_1_0
            let mut diag: *mut Diag = std::ptr::null_mut();
            if validate(ctx, words.as_ptr(), words.len(), &mut diag) == 0 {
                Ok(())
            } else if diag.is_null() {
                Err("invalid SPIR-V".into())
            } else {
                Err(std::ffi::CStr::from_ptr((*diag).error).to_string_lossy().into_owned())
            }
        }
    }
}

#[cfg(test)]
mod translate_tests {
    use super::*;

    fn check(name: &str, bytes: &[u8], stage: Stage) -> Compiled {
        let sh = super::super::dxbc::parse(bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(sh.stage, stage);
        let c = translate(&sh).unwrap_or_else(|e| panic!("{name}: {e}"));
        tests::validate(&c.spirv).unwrap_or_else(|e| panic!("{name}: invalid SPIR-V: {e}"));
        c
    }

    #[test]
    fn validator_rejects_garbage() {
        let sh = super::super::dxbc::parse(include_bytes!("testdata/tri_ps.dxbc")).unwrap();
        let mut c = translate(&sh).unwrap();
        let n = c.spirv.len();
        c.spirv.truncate(n - 3); // cut the function's end off
        let err = tests::validate(&c.spirv);
        assert!(err.is_err() || !tests::available(), "{err:?}");
    }

    #[test]
    fn instance_id_and_load_offsets() {
        DRAW_PARAMETERS.store(true, std::sync::atomic::Ordering::Relaxed);
        let vs = check("inst_vs", include_bytes!("testdata/inst_vs.dxbc"), Stage::Vertex);
        // OpDecorate <id> BuiltIn BaseInstance, and the extension it needs.
        let w = &vs.spirv;
        assert!(w
            .windows(4)
            .any(|x| x[0] == (4 << 16 | 71) && x[2] == 11 && x[3] == 4425));
        let ext = str_words("SPV_KHR_shader_draw_parameters");
        assert!(w.windows(ext.len()).any(|x| x == ext.as_slice()));
        // Load(int3, int2(1, -1)) and SV_Position.w: valid with ConstOffset.
        check("inst_ps", include_bytes!("testdata/inst_ps.dxbc"), Stage::Pixel);
    }

    #[test]
    fn triangle_shaders() {
        let vs = check("tri_vs", include_bytes!("testdata/tri_vs.dxbc"), Stage::Vertex);
        assert_eq!(vs.inputs.len(), 2);
        assert!(vs.bindings.is_empty());
        check("tri_ps", include_bytes!("testdata/tri_ps.dxbc"), Stage::Pixel);
    }

    #[test]
    fn textured_quad_shaders() {
        check("tex_vs", include_bytes!("testdata/tex_vs.dxbc"), Stage::Vertex);
        check("tex_ps", include_bytes!("testdata/tex_ps.dxbc"), Stage::Pixel);
    }

    #[test]
    fn geometry_shader_sprites() {
        check("sprite_vs", include_bytes!("testdata/sprite_vs.dxbc"), Stage::Vertex);
        let gs = check("sprite_gs", include_bytes!("testdata/sprite_gs.dxbc"), Stage::Geometry);
        assert!(gs.bindings.is_empty());
        check("sprite_ps", include_bytes!("testdata/sprite_ps.dxbc"), Stage::Pixel);
        if let Ok(bytes) = std::fs::read(std::env::var("HEMATITE_EXTRA_GS").unwrap_or_default()) {
            check("extra_gs", &bytes, Stage::Geometry);
        }
    }

    #[test]
    fn loops_textures_and_constants() {
        let vs = check("rich_vs", include_bytes!("testdata/rich_vs.dxbc"), Stage::Vertex);
        assert!(vs.bindings.iter().any(|b| b.kind == BindKind::Constants && b.slot == 1));
        let ps = check("rich_ps", include_bytes!("testdata/rich_ps.dxbc"), Stage::Pixel);
        let kinds: Vec<_> = ps.bindings.iter().map(|b| (b.kind, b.binding)).collect();
        assert!(kinds.contains(&(BindKind::Texture, 128 + TEXTURE_BASE + 1)));
        assert!(kinds.contains(&(BindKind::Sampler, 128 + SAMPLER_BASE)));
    }
}

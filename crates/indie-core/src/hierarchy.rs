//! `indie hierarchy`: the elaboration index behind source <-> waveform cross-probing.
//!
//! slang elaborates the design (parameters resolved, generate blocks unrolled, every instance
//! created) and dumps the result as AST JSON (`slang --ast-json`). This module runs that, then
//! turns the dump into a [`HierarchyIndex`]:
//!
//! - **instances**: hierarchical path (`tb.dut.u_mid.u_a`) -> module, instantiation site
//! - **signals**: nets, variables and parameters of each module body, with their declaration
//!   site and every place that drives or reads them
//! - **port connections**, so a driver/load chain can cross module boundaries
//!
//! slang gives one body per distinct (module, parameters) pair and reuses it for every
//! identical instance, so the index stores signals per *body* and expands them over the
//! instances only when asked. Two instances of one module cost no more than one.
//!
//! Why slang's CLI and not slang-server or Yosys: the `slang` executable ships in the OSS CAD
//! Suite, so it runs through the same toolchain and backends as every other tool, with an
//! argument vector and a cancellable process. slang-server (2B) is not in the suite and its
//! custom requests are not a stable interface. Yosys can give instance paths and net
//! declarations (`hierarchy; write_json`, see `schematic.rs`) but has no assignment sites.
//!
//! Like `synth` and `schematic`, slang runs with the project root as working directory and
//! project-relative, '/'-separated paths, which works on every backend.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result};
use indie_exec::{Arg, CancelToken};
use indie_tools::{Diagnostic, Severity};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Workspace;
use crate::run::{EventSink, RunCtx, RunRecord};
pub use crate::schematic::SrcRef;

const HIERARCHY_TIMEOUT: Duration = Duration::from_secs(600);

/// Name of the index inside a run directory.
pub const INDEX_FILE: &str = "hierarchy.json";

/// Bump when the stored shape changes; older files are rebuilt instead of misread.
pub const INDEX_VERSION: u32 = 1;

/// Run directories kept per project; older ones are deleted when a run finishes (the app
/// rebuilds on every save).
const KEEP_RUNS: usize = 4;

// ---- the index ---------------------------------------------------------------------------

/// Where a signal is driven or read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Site {
    pub at: SrcRef,
    /// `assign`, `blocking`, `nonblocking`, `initializer` or `condition` (a read that is not
    /// part of an assignment: an `if`, `case` or event expression).
    pub kind: String,
    /// The enclosing procedure (`always`, `always_ff`, `initial`, ...); absent for `assign`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// Other signals of the same module body involved in the same statement: for a driver the
    /// signals it reads, for a load the signals it writes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Signal {
    /// Name inside the module body; signals in a generate block carry its path (`g[1].x`).
    pub name: String,
    /// `net`, `variable` or `parameter`.
    pub kind: String,
    /// `in`, `out`, `inout` or `ref` for ports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<String>,
    /// slang's rendering of the type (`logic[3:0]`, `reg[7:0]`).
    #[serde(rename = "type")]
    pub ty: String,
    pub decl: SrcRef,
    #[serde(default)]
    pub drivers: Vec<Site>,
    #[serde(default)]
    pub loads: Vec<Site>,
}

/// A port connection of a child instance, as written in the parent body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Conn {
    /// Path of the child instance inside this body (`u_a`, `g[1].c`).
    pub child: String,
    pub port: String,
    /// `in`, `out`, `inout` or `ref`.
    pub direction: String,
    pub at: SrcRef,
    /// Signals of this body the connection expression reads (`in`) or writes (`out`).
    pub signals: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Child {
    /// Instance path inside the body (`u_a`, `g[1].c`, `arr[0]`).
    pub rel: String,
    pub body: usize,
    pub at: SrcRef,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Body {
    pub module: String,
    /// Where the module is declared.
    pub decl: SrcRef,
    pub signals: Vec<Signal>,
    pub children: Vec<Child>,
    pub conns: Vec<Conn>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Instance {
    /// Hierarchical path, the same spelling a waveform uses (`tb.dut.u_mid.u_a`).
    pub path: String,
    pub module: String,
    pub body: usize,
    /// Index of the enclosing instance; `None` for a top.
    pub parent: Option<usize>,
    /// Path inside the parent's body (`u_a`); empty for a top.
    pub rel: String,
    /// The instantiation site (the module declaration for a top).
    pub at: SrcRef,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HierarchyIndex {
    pub version: u32,
    pub tops: Vec<String>,
    pub bodies: Vec<Body>,
    pub instances: Vec<Instance>,
}

// ---- building the index from slang's AST JSON --------------------------------------------

/// Normalises a path slang printed: '/' separators, relative to `root` when inside it.
fn norm_path(root: &Path, file: &str) -> String {
    let f = file.replace('\\', "/");
    let r = root.to_string_lossy().replace('\\', "/");
    let r = r.trim_end_matches('/');
    if !r.is_empty() && f.len() > r.len() + 1 {
        let (head, tail) = f.split_at(r.len());
        if head.eq_ignore_ascii_case(r) && tail.starts_with('/') {
            return tail[1..].to_string();
        }
    }
    f.strip_prefix("./").unwrap_or(&f).to_string()
}

fn as_u32(v: Option<&Value>) -> Option<u32> {
    v.and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
}

/// The leading integer of slang's `"2132108771152 i"` symbol references.
fn addr_of(s: &str) -> Option<u64> {
    s.split_whitespace().next()?.parse().ok()
}

fn name_of(s: &str) -> &str {
    s.split_once(' ').map_or(s, |(_, n)| n)
}

struct Builder<'a> {
    root: &'a Path,
    bodies: Vec<Body>,
    /// InstanceBody address -> body id.
    by_addr: HashMap<u64, usize>,
}

/// A symbol use found while walking, resolved once the whole body's signals are known.
struct Walk<'b> {
    root: &'b Path,
    sig_by_addr: &'b HashMap<u64, usize>,
    sig_by_name: &'b HashMap<String, usize>,
    sigs: &'b mut [Signal],
    conns: &'b mut Vec<Conn>,
}

/// A resolved read or write: signal index plus where it was written in the source.
#[derive(Clone)]
struct Ref {
    sig: usize,
    at: SrcRef,
}

impl Builder<'_> {
    /// Parses an `InstanceBody` (or a reference to one already parsed) and returns its id.
    fn body(&mut self, v: &Value) -> Option<usize> {
        match v {
            Value::String(s) => self.by_addr.get(&addr_of(s)?).copied(),
            Value::Object(o) => {
                let addr = o.get("addr").and_then(Value::as_u64)?;
                if let Some(id) = self.by_addr.get(&addr) {
                    return Some(*id);
                }
                let id = self.bodies.len();
                // Reserve the slot first: nested instances are parsed while this one is open.
                self.bodies.push(Body {
                    module: o.get("name").and_then(Value::as_str).unwrap_or("").into(),
                    decl: self.symbol_loc(v),
                    signals: Vec::new(),
                    children: Vec::new(),
                    conns: Vec::new(),
                });
                self.by_addr.insert(addr, id);
                let members = o.get("members").and_then(Value::as_array);
                let filled = self.fill_body(members.map_or(&[][..], Vec::as_slice));
                self.bodies[id].signals = filled.0;
                self.bodies[id].conns = filled.1;
                self.bodies[id].children = filled.2;
                Some(id)
            }
            _ => None,
        }
    }

    fn symbol_loc(&self, v: &Value) -> SrcRef {
        symbol_loc(self.root, v)
    }

    /// Declares the body's signals, then walks everything that uses them.
    #[allow(clippy::type_complexity)]
    fn fill_body(&mut self, members: &[Value]) -> (Vec<Signal>, Vec<Conn>, Vec<Child>) {
        let mut sigs: Vec<Signal> = Vec::new();
        let mut by_addr: HashMap<u64, usize> = HashMap::new();
        let mut dirs: Vec<(u64, String)> = Vec::new();
        self.declare(members, "", true, &mut sigs, &mut by_addr, &mut dirs);
        for (addr, dir) in dirs {
            if let Some(&i) = by_addr.get(&addr) {
                sigs[i].direction = Some(dir);
            }
        }
        let mut by_name: HashMap<String, usize> = HashMap::new();
        for (i, s) in sigs.iter().enumerate() {
            by_name.entry(s.name.clone()).or_insert(i);
        }
        let mut conns = Vec::new();
        let mut walk = Walk {
            root: self.root,
            sig_by_addr: &by_addr,
            sig_by_name: &by_name,
            sigs: &mut sigs,
            conns: &mut conns,
        };
        let mut instances: Vec<(String, Value)> = Vec::new();
        walk.members(members, "", &mut instances);
        // The connections belong to this body; the child's own body is parsed afterwards.
        for (rel, inst) in &instances {
            walk.connections(rel, inst);
        }
        let mut children = Vec::new();
        for (rel, inst) in instances {
            let at = self.symbol_loc(&inst);
            if let Some(body) = inst.get("body").and_then(|b| self.body(b)) {
                children.push(Child { rel, body, at });
            }
        }
        (sigs, conns, children)
    }

    /// Pass A: nets, variables and parameters, including those inside generate blocks.
    fn declare(
        &self,
        members: &[Value],
        prefix: &str,
        top_level: bool,
        sigs: &mut Vec<Signal>,
        by_addr: &mut HashMap<u64, usize>,
        dirs: &mut Vec<(u64, String)>,
    ) {
        for m in members {
            let kind = m.get("kind").and_then(Value::as_str).unwrap_or("");
            let name = m.get("name").and_then(Value::as_str).unwrap_or("");
            match kind {
                "Net" | "Variable" | "Parameter" => {
                    if name.is_empty() || (kind == "Parameter" && !top_level) {
                        continue;
                    }
                    let Some(addr) = m.get("addr").and_then(Value::as_u64) else {
                        continue;
                    };
                    by_addr.insert(addr, sigs.len());
                    sigs.push(Signal {
                        name: format!("{prefix}{name}"),
                        kind: match kind {
                            "Net" => "net",
                            "Variable" => "variable",
                            _ => "parameter",
                        }
                        .into(),
                        direction: None,
                        ty: m.get("type").and_then(Value::as_str).unwrap_or("").into(),
                        decl: self.symbol_loc(m),
                        drivers: Vec::new(),
                        loads: Vec::new(),
                    });
                }
                "Port" => {
                    let dir = match m.get("direction").and_then(Value::as_str) {
                        Some("In") => "in",
                        Some("Out") => "out",
                        Some("InOut") => "inout",
                        Some("Ref") => "ref",
                        _ => continue,
                    };
                    if let Some(addr) = m
                        .get("internalSymbol")
                        .and_then(Value::as_str)
                        .and_then(addr_of)
                    {
                        dirs.push((addr, dir.into()));
                    }
                }
                "GenerateBlockArray" | "GenerateBlock" => {
                    for (scope, block) in generate_scopes(m, name) {
                        let p = format!("{prefix}{scope}.");
                        if let Some(inner) = block.get("members").and_then(Value::as_array) {
                            self.declare(inner, &p, false, sigs, by_addr, dirs);
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

/// The scopes a generate construct opens: `(name, block)` pairs. A loop gives `g[0]`, `g[1]`,
/// numbered by the genvar's value; a conditional block keeps its name, or slang's `genblkN`.
fn generate_scopes<'v>(m: &'v Value, name: &str) -> Vec<(String, &'v Value)> {
    let kind = m.get("kind").and_then(Value::as_str).unwrap_or("");
    if kind == "GenerateBlock" {
        if m.get("isUninstantiated").and_then(Value::as_bool) == Some(true) {
            return Vec::new();
        }
        let n = if name.is_empty() {
            format!(
                "genblk{}",
                m.get("constructIndex").and_then(Value::as_u64).unwrap_or(0) + 1
            )
        } else {
            name.to_string()
        };
        return vec![(n, m)];
    }
    let array_name = if name.is_empty() {
        format!(
            "genblk{}",
            m.get("constructIndex").and_then(Value::as_u64).unwrap_or(0) + 1
        )
    } else {
        name.to_string()
    };
    let loop_var = m
        .get("loopVariable")
        .and_then(Value::as_str)
        .map(name_of)
        .unwrap_or("");
    let mut out = Vec::new();
    for (pos, block) in m
        .get("members")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .enumerate()
    {
        if block.get("isUninstantiated").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        // The loop variable's value in that iteration is a Parameter member of the block.
        let index = block
            .get("members")
            .and_then(Value::as_array)
            .and_then(|ms| {
                ms.iter().find(|p| {
                    p.get("kind").and_then(Value::as_str) == Some("Parameter")
                        && p.get("name").and_then(Value::as_str) == Some(loop_var)
                })
            })
            .and_then(|p| p.get("value").and_then(Value::as_str))
            .map_or_else(|| pos.to_string(), str::to_string);
        out.push((format!("{array_name}[{index}]"), block));
    }
    out
}

/// `[7:0]` -> 0, `[0:3]` -> 0: slang numbers array elements from the lower bound upwards.
fn range_lower(range: &str) -> i64 {
    let inner = range.trim().trim_start_matches('[').trim_end_matches(']');
    let mut it = inner
        .split(':')
        .filter_map(|s| s.trim().parse::<i64>().ok());
    match (it.next(), it.next()) {
        (Some(a), Some(b)) => a.min(b),
        (Some(a), None) => a,
        _ => 0,
    }
}

fn expr_loc(root: &Path, v: &Value) -> Option<SrcRef> {
    let line = as_u32(v.get("source_line_start"))?;
    let file = v.get("source_file_start").and_then(Value::as_str)?;
    Some(SrcRef {
        file: norm_path(root, file),
        line,
        column: as_u32(v.get("source_column_start")).unwrap_or(1),
        end_line: as_u32(v.get("source_line_end")).unwrap_or(line),
        end_column: as_u32(v.get("source_column_end")).unwrap_or(1),
    })
}

impl<'b> Walk<'b> {
    /// Pass B over a member list: assignments, procedural blocks, initializers, instances.
    fn members(&mut self, members: &[Value], prefix: &str, instances: &mut Vec<(String, Value)>) {
        for m in members {
            let kind = m.get("kind").and_then(Value::as_str).unwrap_or("");
            let name = m.get("name").and_then(Value::as_str).unwrap_or("");
            match kind {
                "Instance" => instances.push((format!("{prefix}{name}"), m.clone())),
                "InstanceArray" => {
                    let lower = range_lower(m.get("range").and_then(Value::as_str).unwrap_or(""));
                    let elems = m.get("members").and_then(Value::as_array);
                    for (k, e) in elems.map_or(&[][..], Vec::as_slice).iter().enumerate() {
                        instances
                            .push((format!("{prefix}{name}[{}]", lower + k as i64), e.clone()));
                    }
                }
                "GenerateBlockArray" | "GenerateBlock" => {
                    for (scope, block) in generate_scopes(m, name) {
                        let p = format!("{prefix}{scope}.");
                        if let Some(inner) = block.get("members").and_then(Value::as_array) {
                            self.members(inner, &p, instances);
                        }
                    }
                }
                "ContinuousAssign" => {
                    if let Some(a) = m.get("assignment") {
                        self.visit(a, "assign", None);
                    }
                }
                "ProceduralBlock" => {
                    let scope = match m.get("procedureKind").and_then(Value::as_str) {
                        Some("Always") => "always",
                        Some("AlwaysComb") => "always_comb",
                        Some("AlwaysLatch") => "always_latch",
                        Some("AlwaysFF") => "always_ff",
                        Some("Initial") => "initial",
                        Some("Final") => "final",
                        _ => "procedure",
                    };
                    if let Some(b) = m.get("body") {
                        self.visit(b, "", Some(scope));
                    }
                }
                "Net" | "Variable" => {
                    // `wire w = a & b;` and `reg r = 0;` drive at the declaration.
                    let Some(init) = m.get("initializer") else {
                        continue;
                    };
                    let Some(addr) = m.get("addr").and_then(Value::as_u64) else {
                        continue;
                    };
                    let Some(&target) = self.sig_by_addr.get(&addr) else {
                        continue;
                    };
                    let reads = self.reads(init, "initializer", None);
                    let at = symbol_loc(self.root, m);
                    self.add_driver(target, at, "initializer", None, &reads);
                }
                _ => {}
            }
        }
    }

    /// Port connections of one child instance (the parent's side of the wires).
    fn connections(&mut self, rel: &str, inst: &Value) {
        let conns = inst.get("connections").and_then(Value::as_array);
        for c in conns.map_or(&[][..], Vec::as_slice) {
            let Some(port) = c.get("port") else { continue };
            let port_name = port.get("name").and_then(Value::as_str).unwrap_or("");
            let Some(expr) = c.get("expr") else { continue };
            let Some(at) = expr_loc(self.root, expr) else {
                continue;
            };
            let kind = expr.get("kind").and_then(Value::as_str).unwrap_or("");
            if kind == "EmptyArgument" {
                continue;
            }
            let (direction, signals) = if kind == "Assignment" {
                // An output: slang models it as `parent_lvalue = <child port>`.
                let mut targets = Vec::new();
                if let Some(left) = expr.get("left") {
                    self.lvalue(left, &mut targets);
                }
                ("out", targets)
            } else {
                let dir = match port.get("direction").and_then(Value::as_str) {
                    Some("InOut") => "inout",
                    Some("Ref") => "ref",
                    _ => "in",
                };
                (dir, self.reads(expr, "port", None))
            };
            let mut names: Vec<String> = Vec::new();
            for r in &signals {
                let n = self.sigs[r.sig].name.clone();
                if !names.contains(&n) {
                    names.push(n);
                }
            }
            self.conns.push(Conn {
                child: rel.to_string(),
                port: port_name.to_string(),
                direction: direction.into(),
                at,
                signals: names,
            });
        }
    }

    /// Generic statement/expression walk. `kind` is the site kind for assignments found
    /// directly (`assign` for continuous ones); inside a procedure it is decided per
    /// assignment from `isNonBlocking`.
    fn visit(&mut self, node: &Value, kind: &str, scope: Option<&str>) {
        match node {
            Value::Array(items) => {
                for i in items {
                    self.visit(i, kind, scope);
                }
            }
            Value::Object(o) => match o.get("kind").and_then(Value::as_str) {
                Some("Assignment") => self.assignment(node, kind, scope),
                Some("NamedValue") => {
                    // A read outside any assignment: a condition, case selector or event.
                    if let Some(r) = self.resolve(node) {
                        self.add_load(r.sig, r.at, "condition", scope, &[]);
                    }
                }
                Some("HierarchicalValue") | Some("EmptyArgument") => {}
                _ => {
                    for (k, v) in o {
                        if matches!(k.as_str(), "type" | "netType" | "constant") {
                            continue;
                        }
                        if v.is_object() || v.is_array() {
                            self.visit(v, kind, scope);
                        }
                    }
                }
            },
            _ => {}
        }
    }

    fn assignment(&mut self, node: &Value, kind: &str, scope: Option<&str>) {
        let site_kind = if !kind.is_empty() {
            kind
        } else if node.get("isNonBlocking").and_then(Value::as_bool) == Some(true) {
            "nonblocking"
        } else {
            "blocking"
        };
        let mut targets = Vec::new();
        if let Some(left) = node.get("left") {
            self.lvalue(left, &mut targets);
        }
        let mut reads = match node.get("right") {
            Some(r) => self.reads(r, site_kind, scope),
            None => Vec::new(),
        };
        // `a += b` reads `a` too.
        if node.get("op").is_some() {
            reads.extend(targets.iter().cloned());
        }
        for t in &targets {
            self.add_driver(t.sig, t.at.clone(), site_kind, scope, &reads);
        }
        for r in &reads {
            self.add_load(r.sig, r.at.clone(), site_kind, scope, &targets);
        }
    }

    /// The signals an assignment target writes. Index and range expressions are reads.
    fn lvalue(&mut self, node: &Value, out: &mut Vec<Ref>) {
        match node.get("kind").and_then(Value::as_str) {
            Some("NamedValue") => {
                if let Some(r) = self.resolve(node) {
                    out.push(r);
                }
            }
            Some("ElementSelect") | Some("RangeSelect") | Some("MemberAccess") => {
                if let Some(v) = node.get("value") {
                    self.lvalue(v, out);
                }
                for k in ["selector", "left", "right"] {
                    if let Some(v) = node.get(k) {
                        for r in self.reads(v, "condition", None) {
                            self.add_load(r.sig, r.at, "condition", None, &[]);
                        }
                    }
                }
            }
            Some("Concatenation") | Some("Streaming") => {
                for key in ["operands", "streams"] {
                    if let Some(ops) = node.get(key).and_then(Value::as_array) {
                        for o in ops {
                            self.lvalue(o, out);
                        }
                    }
                }
            }
            _ => {
                // Unknown target shape: every signal under it counts as written.
                let mut found = Vec::new();
                self.collect(node, &mut found);
                out.extend(found);
            }
        }
    }

    /// Every signal read under `node`, with a nested assignment (an assignment used as an
    /// expression) handled as a statement on its own.
    fn reads(&mut self, node: &Value, kind: &str, scope: Option<&str>) -> Vec<Ref> {
        let mut out = Vec::new();
        self.collect_reads(node, kind, scope, &mut out);
        out
    }

    fn collect_reads(&mut self, node: &Value, kind: &str, scope: Option<&str>, out: &mut Vec<Ref>) {
        match node {
            Value::Array(items) => {
                for i in items {
                    self.collect_reads(i, kind, scope, out);
                }
            }
            Value::Object(o) => match o.get("kind").and_then(Value::as_str) {
                Some("NamedValue") => out.extend(self.resolve(node)),
                Some("HierarchicalValue") => {}
                Some("Assignment") => self.assignment(node, kind, scope),
                _ => {
                    for (k, v) in o {
                        if matches!(k.as_str(), "type" | "netType" | "constant") {
                            continue;
                        }
                        if v.is_object() || v.is_array() {
                            self.collect_reads(v, kind, scope, out);
                        }
                    }
                }
            },
            _ => {}
        }
    }

    fn collect(&self, node: &Value, out: &mut Vec<Ref>) {
        match node {
            Value::Array(items) => {
                for i in items {
                    self.collect(i, out);
                }
            }
            Value::Object(o) => {
                if o.get("kind").and_then(Value::as_str) == Some("NamedValue") {
                    out.extend(self.resolve(node));
                } else {
                    for (k, v) in o {
                        if !matches!(k.as_str(), "type" | "netType" | "constant") {
                            self.collect(v, out);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// A `NamedValue` as a signal of this body (parameters and loop variables are skipped).
    fn resolve(&self, node: &Value) -> Option<Ref> {
        let sym = node.get("symbol").and_then(Value::as_str)?;
        let sig = addr_of(sym)
            .and_then(|a| self.sig_by_addr.get(&a))
            .or_else(|| self.sig_by_name.get(name_of(sym)))
            .copied()?;
        if self.sigs[sig].kind == "parameter" {
            return None;
        }
        let at = expr_loc(self.root, node)?;
        Some(Ref { sig, at })
    }

    fn related(&self, others: &[Ref], except: usize) -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        for o in others {
            if o.sig != except {
                let n = &self.sigs[o.sig].name;
                if !v.contains(n) {
                    v.push(n.clone());
                }
            }
        }
        v
    }

    fn add_driver(
        &mut self,
        sig: usize,
        at: SrcRef,
        kind: &str,
        scope: Option<&str>,
        reads: &[Ref],
    ) {
        let site = Site {
            at,
            kind: kind.into(),
            scope: scope.map(Into::into),
            related: self.related(reads, sig),
        };
        let list = &mut self.sigs[sig].drivers;
        if !list.contains(&site) {
            list.push(site);
        }
    }

    fn add_load(
        &mut self,
        sig: usize,
        at: SrcRef,
        kind: &str,
        scope: Option<&str>,
        writes: &[Ref],
    ) {
        let site = Site {
            at,
            kind: kind.into(),
            scope: scope.map(Into::into),
            related: self.related(writes, sig),
        };
        let list = &mut self.sigs[sig].loads;
        if !list.contains(&site) {
            list.push(site);
        }
    }
}

/// The span of a symbol's name (`source_file`/`source_line`/`source_column` of the dump).
fn symbol_loc(root: &Path, m: &Value) -> SrcRef {
    let file = m.get("source_file").and_then(Value::as_str).unwrap_or("");
    let line = as_u32(m.get("source_line")).unwrap_or(0);
    let column = as_u32(m.get("source_column")).unwrap_or(1);
    let len = m
        .get("name")
        .and_then(Value::as_str)
        .map_or(0, |n| n.chars().count() as u32);
    SrcRef {
        file: norm_path(root, file),
        line,
        column,
        end_line: line,
        end_column: column + len,
    }
}

impl HierarchyIndex {
    /// Builds the index from the JSON of `slang --ast-json ... --ast-json-source-info`.
    /// `root` is the project root, used to make absolute paths project-relative.
    pub fn from_ast(ast: &Value, root: &Path) -> Result<Self> {
        let members = ast
            .get("design")
            .and_then(|d| d.get("members"))
            .and_then(Value::as_array)
            .context("not a slang AST dump: no `design.members`")?;
        let mut b = Builder {
            root,
            bodies: Vec::new(),
            by_addr: HashMap::new(),
        };
        let mut raw: Vec<(String, usize, SrcRef)> = Vec::new();
        for m in members {
            if m.get("kind").and_then(Value::as_str) != Some("Instance") {
                continue;
            }
            let name = m
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let at = b.symbol_loc(m);
            if let Some(body) = m.get("body").and_then(|v| b.body(v)) {
                raw.push((name, body, at));
            }
        }
        anyhow::ensure!(
            !raw.is_empty(),
            "slang elaborated no top-level instance (is `top` a module of the sources?)"
        );
        let mut instances = Vec::new();
        for (name, body, at) in &raw {
            expand(&b.bodies, *body, name, None, "", at.clone(), &mut instances);
        }
        Ok(Self {
            version: INDEX_VERSION,
            tops: raw.iter().map(|r| r.0.clone()).collect(),
            bodies: b.bodies,
            instances,
        })
    }

    pub fn signal_count(&self) -> usize {
        self.instances
            .iter()
            .map(|i| self.bodies[i.body].signals.len())
            .sum()
    }
}

/// Appends `path` and everything below it, depth first.
fn expand(
    bodies: &[Body],
    body: usize,
    path: &str,
    parent: Option<usize>,
    rel: &str,
    at: SrcRef,
    out: &mut Vec<Instance>,
) {
    let me = out.len();
    out.push(Instance {
        path: path.to_string(),
        module: bodies[body].module.clone(),
        body,
        parent,
        rel: rel.to_string(),
        at,
    });
    for c in &bodies[body].children {
        expand(
            bodies,
            c.body,
            &format!("{path}.{}", c.rel),
            Some(me),
            &c.rel,
            c.at.clone(),
            out,
        );
    }
}

// ---- queries -----------------------------------------------------------------------------

/// A signal of one instance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignalHit {
    /// Full hierarchical path, `tb.dut.u_mid.u_a.q`.
    pub path: String,
    pub name: String,
    /// Path of the instance that holds it.
    pub instance: String,
    pub module: String,
    pub kind: String,
    pub direction: Option<String>,
    #[serde(rename = "type")]
    pub ty: String,
    pub decl: SrcRef,
}

/// What the editor knows about the identifier under the cursor.
#[derive(Debug, Clone, Default)]
pub struct FindQuery<'a> {
    /// The identifier (`count`), or a trailing path (`u_a.q`).
    pub name: &'a str,
    /// Project-relative file of the cursor, when known: narrows to signals of the module
    /// being edited.
    pub file: Option<&'a str>,
    pub line: Option<u32>,
}

/// Result of [`HierarchyIndex::find`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FindResult {
    pub hits: Vec<SignalHit>,
    /// False when the file/line narrowing found nothing and the search fell back to every
    /// module (the identifier is not declared where the cursor is).
    pub scoped: bool,
}

/// One end of a driver/load chain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub at: SrcRef,
    /// `assign`, `blocking`, `nonblocking`, `initializer`, `condition` or `port`.
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// For a `port` link, the signal on the other side of the boundary (a child's port seen
    /// from its parent, or the parent's signal seen from a port).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    /// Hierarchical paths of the other signals in the statement (read by a driver, written
    /// by a load). Following them is how a chain is traced.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related: Vec<String>,
    /// The source line, filled in by [`HierarchyIndex::connections`] when it has the root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Connections {
    pub signal: SignalHit,
    pub drivers: Vec<Link>,
    pub loads: Vec<Link>,
}

fn same_file(a: &str, b: &str) -> bool {
    a.replace('\\', "/")
        .eq_ignore_ascii_case(&b.replace('\\', "/"))
}

fn name_matches(sig: &str, wanted: &str) -> bool {
    sig == wanted || sig.ends_with(&format!(".{wanted}"))
}

impl HierarchyIndex {
    fn hit(&self, inst: &Instance, sig: &Signal) -> SignalHit {
        SignalHit {
            path: format!("{}.{}", inst.path, sig.name),
            name: sig.name.clone(),
            instance: inst.path.clone(),
            module: inst.module.clone(),
            kind: sig.kind.clone(),
            direction: sig.direction.clone(),
            ty: sig.ty.clone(),
            decl: sig.decl.clone(),
        }
    }

    /// Every instance's signal that the identifier could mean. A module instantiated twice
    /// gives two hits with different paths. With a file and line, only signals of the module
    /// declared nearest above the cursor are considered.
    pub fn find(&self, q: &FindQuery<'_>) -> FindResult {
        let name = q.name.trim();
        let mut scope_body: Option<Vec<bool>> = None;
        if let Some(file) = q.file {
            let mut keep = vec![false; self.bodies.len()];
            // The module whose declaration is the last one at or above the cursor line.
            let mut best: Option<u32> = None;
            for b in &self.bodies {
                if same_file(&b.decl.file, file) && q.line.is_none_or(|l| b.decl.line <= l) {
                    best = Some(best.map_or(b.decl.line, |x| x.max(b.decl.line)));
                }
            }
            if let Some(line) = best {
                for (i, b) in self.bodies.iter().enumerate() {
                    keep[i] = same_file(&b.decl.file, file) && b.decl.line == line;
                }
            }
            scope_body = Some(keep);
        }
        let collect = |only: Option<&Vec<bool>>| -> Vec<SignalHit> {
            let mut hits = Vec::new();
            for inst in &self.instances {
                if only.is_some_and(|k| !k[inst.body]) {
                    continue;
                }
                for sig in &self.bodies[inst.body].signals {
                    if name_matches(&sig.name, name) {
                        hits.push(self.hit(inst, sig));
                    }
                }
            }
            hits
        };
        let scoped_hits = scope_body.as_ref().map(|k| collect(Some(k)));
        match scoped_hits {
            Some(h) if !h.is_empty() => FindResult {
                hits: h,
                scoped: true,
            },
            _ => FindResult {
                hits: collect(None),
                scoped: scope_body.is_none(),
            },
        }
    }

    /// The signal at a hierarchical path, exactly.
    pub fn signal(&self, path: &str) -> Option<SignalHit> {
        let (inst, sig) = self.locate(path)?;
        Some(self.hit(
            &self.instances[inst],
            &self.bodies[self.instances[inst].body].signals[sig],
        ))
    }

    /// `(instance index, signal index)` of an exact path.
    fn locate(&self, path: &str) -> Option<(usize, usize)> {
        // The instance is the longest instance path that is a proper prefix.
        let mut best: Option<usize> = None;
        for (i, inst) in self.instances.iter().enumerate() {
            let p = &inst.path;
            if path.len() > p.len()
                && path.starts_with(p.as_str())
                && path.as_bytes()[p.len()] == b'.'
                && best.is_none_or(|b| self.instances[b].path.len() < p.len())
            {
                let rest = &path[p.len() + 1..];
                if self.bodies[inst.body]
                    .signals
                    .iter()
                    .any(|s| s.name == rest)
                {
                    best = Some(i);
                }
            }
        }
        let i = best?;
        let rest = &path[self.instances[i].path.len() + 1..];
        let s = self.bodies[self.instances[i].body]
            .signals
            .iter()
            .position(|s| s.name == rest)?;
        Some((i, s))
    }

    /// Resolves a name a waveform used. Surfer and the VCD spell paths from the simulation's
    /// top, which can differ from the index's top (a cocotb run's top is the DUT, a testbench
    /// run's top is the testbench). Tries the path as is, then without leading components,
    /// then as the tail of an index path. A trailing bit range (`q[3:0]`) is ignored.
    pub fn find_path(&self, wave_path: &str) -> Vec<SignalHit> {
        let mut path = wave_path.trim();
        if let Some(i) = path.rfind('[')
            && path.ends_with(']')
            && path[i..].contains(':')
        {
            path = path[..i].trim_end();
        }
        if let Some(h) = self.signal(path) {
            return vec![h];
        }
        let parts: Vec<&str> = path.split('.').collect();
        // Drop leading components of the waveform path (the index is rooted deeper).
        for skip in 1..parts.len() {
            let rest = parts[skip..].join(".");
            let hits = self.index_paths_ending_with(&rest);
            if !hits.is_empty() {
                return hits;
            }
        }
        Vec::new()
    }

    /// Signals whose full path ends with `.tail`; a bare signal name (`only_leaf`) matches
    /// every signal of that name.
    fn index_paths_ending_with(&self, tail: &str) -> Vec<SignalHit> {
        let mut hits = Vec::new();
        for inst in &self.instances {
            for sig in &self.bodies[inst.body].signals {
                let full = format!("{}.{}", inst.path, sig.name);
                if full == tail || full.ends_with(&format!(".{tail}")) {
                    hits.push(self.hit(inst, sig));
                }
            }
        }
        hits
    }

    /// Drivers and loads of the signal at `path`, crossing port connections one level in each
    /// direction. `root` (the project root) lets it attach the source line to each link.
    pub fn connections(&self, path: &str, root: Option<&Path>) -> Option<Connections> {
        let (ii, si) = self.locate(path)?;
        let inst = &self.instances[ii];
        let body = &self.bodies[inst.body];
        let sig = &body.signals[si];
        let abs = |name: &str| format!("{}.{name}", inst.path);
        let mut drivers: Vec<Link> = sig.drivers.iter().map(|s| self.link(s, &abs)).collect();
        let mut loads: Vec<Link> = sig.loads.iter().map(|s| self.link(s, &abs)).collect();

        // The children's ports connected to this signal.
        for c in body.conns.iter().filter(|c| c.signals.contains(&sig.name)) {
            let child_port = format!("{}.{}.{}", inst.path, c.child, c.port);
            let link = Link {
                at: c.at.clone(),
                kind: "port".into(),
                scope: None,
                via: Some(child_port.clone()),
                related: vec![child_port],
                text: None,
            };
            match c.direction.as_str() {
                "out" => drivers.push(link),
                "inout" | "ref" => {
                    drivers.push(link.clone());
                    loads.push(link);
                }
                _ => loads.push(link),
            }
        }

        // If it is a port: what the parent connected it to.
        if let (Some(dir), Some(parent)) = (&sig.direction, inst.parent) {
            let p = &self.instances[parent];
            for c in self.bodies[p.body]
                .conns
                .iter()
                .filter(|c| c.child == inst.rel && c.port == sig.name)
            {
                let outer: Vec<String> = c
                    .signals
                    .iter()
                    .map(|n| format!("{}.{n}", p.path))
                    .collect();
                let link = Link {
                    at: c.at.clone(),
                    kind: "port".into(),
                    scope: None,
                    via: outer.first().cloned(),
                    related: outer,
                    text: None,
                };
                match dir.as_str() {
                    "in" => drivers.push(link),
                    "out" => loads.push(link),
                    _ => {
                        drivers.push(link.clone());
                        loads.push(link);
                    }
                }
            }
        }

        let mut out = Connections {
            signal: self.hit(inst, sig),
            drivers,
            loads,
        };
        if let Some(root) = root {
            let mut cache: HashMap<String, Vec<String>> = HashMap::new();
            for l in out.drivers.iter_mut().chain(out.loads.iter_mut()) {
                l.text = source_line(root, &mut cache, &l.at);
            }
        }
        Some(out)
    }

    fn link(&self, s: &Site, abs: &dyn Fn(&str) -> String) -> Link {
        Link {
            at: s.at.clone(),
            kind: s.kind.clone(),
            scope: s.scope.clone(),
            via: None,
            related: s.related.iter().map(|n| abs(n)).collect(),
            text: None,
        }
    }

    /// Instances as `(path, module)` pairs, for tree views.
    pub fn instance_paths(&self) -> Vec<(&str, &str)> {
        self.instances
            .iter()
            .map(|i| (i.path.as_str(), i.module.as_str()))
            .collect()
    }
}

fn source_line(
    root: &Path,
    cache: &mut HashMap<String, Vec<String>>,
    at: &SrcRef,
) -> Option<String> {
    // Only files inside the project: an absolute path left after `norm_path` is outside it.
    let rel = Path::new(&at.file);
    if rel.is_absolute()
        || rel.components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir | std::path::Component::Prefix(_)
            )
        })
    {
        return None;
    }
    let lines = cache.entry(at.file.clone()).or_insert_with(|| {
        let p = root.join(rel);
        std::fs::read_to_string(p)
            .map(|t| t.lines().map(str::to_string).collect())
            .unwrap_or_default()
    });
    lines
        .get(at.line.checked_sub(1)? as usize)
        .map(|l| l.trim().to_string())
}

// ---- slang's text diagnostics --------------------------------------------------------------

/// Parses `rtl/a.v:3:7: error: message [-Wcode]` lines of slang's output.
pub fn parse_slang_log(log: &str, root: &Path) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    for line in log.lines() {
        let Some((head, message)) = split_diag(line) else {
            continue;
        };
        let (severity, text) = message;
        let mut parts = head.rsplitn(3, ':');
        let (Some(col), Some(row), Some(file)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let (Ok(row), Ok(col)) = (row.parse::<u32>(), col.parse::<u32>()) else {
            continue;
        };
        let p = PathBuf::from(file.replace('\\', "/"));
        let p = if p.is_absolute() { p } else { root.join(p) };
        let (text, code) = match text.rsplit_once(" [-W") {
            Some((t, c)) if c.ends_with(']') => {
                (t.to_string(), Some(c.trim_end_matches(']').to_string()))
            }
            _ => (text.to_string(), None),
        };
        out.push(
            Diagnostic::new(severity, "slang", text)
                .at(p, Some(row), Some(col))
                .with_code(code),
        );
    }
    indie_tools::diag::dedup(out)
}

fn split_diag(line: &str) -> Option<(&str, (Severity, &str))> {
    for (tag, sev) in [
        (": error: ", Severity::Error),
        (": warning: ", Severity::Warning),
        (": note: ", Severity::Note),
    ] {
        if let Some((head, rest)) = line.split_once(tag) {
            return Some((head, (sev, rest)));
        }
    }
    None
}

// ---- the operation -----------------------------------------------------------------------

/// Options of [`Workspace::hierarchy`].
#[derive(Debug, Clone, Default)]
pub struct HierarchyOptions {
    /// Top module. Default: `[sim] top` (the testbench, so paths match a simulation's
    /// waveform), else `[test] toplevel`, else `[project] top`.
    pub top: Option<String>,
}

/// The module slang elaborates from, by the rules in [`HierarchyOptions::top`].
pub fn default_top(ws: &Workspace) -> String {
    let m = &ws.project.manifest;
    if let Some(sim) = &m.sim
        && !sim.top.is_empty()
    {
        return sim.top.clone();
    }
    if let Some(t) = m.test.as_ref().and_then(|t| t.toplevel.clone()) {
        return t;
    }
    m.project.top.clone()
}

fn relative(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .unwrap_or(p)
        .to_string_lossy()
        .replace('\\', "/")
}

pub fn run(
    ws: &Workspace,
    opts: &HierarchyOptions,
    cancel: CancelToken,
    sink: EventSink<'_>,
) -> Result<RunRecord> {
    let mut files = ws.rtl_files()?;
    for f in ws.project.testbench_files()? {
        if !files.contains(&f) {
            files.push(f);
        }
    }
    let slang = ws.toolchain.resolve("slang")?;
    let root = ws.project.root();
    let manifest = &ws.project.manifest;
    let top = opts.top.clone().unwrap_or_else(|| default_top(ws));

    let mut ctx = RunCtx::create(&ws.project.runs_dir(), "hierarchy", cancel, sink)?;
    let dir = ctx.dir.clone();
    let rel = |p: &Path| relative(root, p);
    let ast_path = dir.join("ast.json");

    let mut args: Vec<Arg> = vec![
        "--top".into(),
        top.clone().into(),
        "--ast-json".into(),
        rel(&ast_path).into(),
        "--ast-json-source-info".into(),
        // A missing module should not hide the rest of the design.
        "--ignore-unknown-modules".into(),
        // A testbench with `timescale around RTL without one: simulators warn, slang refuses.
        "--timescale".into(),
        "1ns/1ps".into(),
    ];
    for (k, v) in &manifest.sources.defines {
        args.push(
            if v.is_empty() {
                format!("-D{k}")
            } else {
                format!("-D{k}={v}")
            }
            .into(),
        );
    }
    for d in ws.project.include_dirs() {
        args.push("-I".into());
        args.push(rel(&d).into());
    }
    for f in &files {
        args.push(rel(f).into());
    }
    let out = ctx.exec(&slang, &args, root, HIERARCHY_TIMEOUT)?;
    let log = format!("{}{}", out.stdout, out.stderr);
    ctx.diagnostics = parse_slang_log(&log, root);

    let mut index = None;
    if ast_path.is_file() && !out.cancelled {
        match std::fs::read_to_string(&ast_path)
            .map_err(anyhow::Error::from)
            .and_then(|t| serde_json::from_str::<Value>(&t).map_err(anyhow::Error::from))
            .and_then(|v| HierarchyIndex::from_ast(&v, root))
        {
            Ok(i) => index = Some(i),
            Err(e) => {
                ctx.diagnostics
                    .push(Diagnostic::new(Severity::Error, "indie", format!("{e:#}")))
            }
        }
    }
    // The AST dump is large and the index has what clients need.
    let _ = std::fs::remove_file(&ast_path);
    if let Some(i) = &index {
        let path = dir.join(INDEX_FILE);
        std::fs::write(&path, serde_json::to_string(i)?).context("writing hierarchy.json")?;
        ctx.artifacts.push(path);
        ctx.metrics.insert("top".into(), serde_json::json!(top));
        ctx.metrics
            .insert("instances".into(), serde_json::json!(i.instances.len()));
        ctx.metrics
            .insert("signals".into(), serde_json::json!(i.signal_count()));
    }
    // slang exits non-zero for errors in the design but still writes the dump; an index of a
    // design with errors is kept (clients prefer the latest error-free one).
    let ok = index.is_some() && !ctx.has_errors();
    let summary = match (&index, out.cancelled) {
        (_, true) => "cancelled".to_string(),
        (Some(i), _) if ok => format!(
            "{} instance(s), {} signal(s) under {top}",
            i.instances.len(),
            i.signal_count()
        ),
        (Some(_), _) => format!(
            "design has {} error(s); the index may be incomplete",
            ctx.diagnostics
                .iter()
                .filter(|d| d.severity == Severity::Error)
                .count()
        ),
        _ => format!(
            "slang failed ({} error(s))",
            ctx.diagnostics
                .iter()
                .filter(|d| d.severity == Severity::Error)
                .count()
                .max(1)
        ),
    };
    let record = ctx.finish(ok, summary)?;
    prune(&ws.project.runs_dir().join("hierarchy"), KEEP_RUNS);
    Ok(record)
}

/// Deletes all but the newest `keep` run directories (names are timestamps).
fn prune(base: &Path, keep: usize) {
    let Ok(rd) = std::fs::read_dir(base) else {
        return;
    };
    let mut dirs: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    if dirs.len() > keep {
        for d in &dirs[..dirs.len() - keep] {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}

/// An index read back from a run directory.
#[derive(Debug, Clone)]
pub struct Loaded {
    pub run_dir: PathBuf,
    pub index: HierarchyIndex,
    /// A source file or `indie.toml` changed after the index was built.
    pub stale: bool,
    /// The newest run failed (the design has errors); this is the last good index, with the
    /// failed run's summary.
    pub newer_failure: Option<String>,
}

/// Reads `hierarchy.json` of a run directory (or the file itself).
pub fn load(path: &Path) -> Result<HierarchyIndex> {
    let file = if path.is_dir() {
        path.join(INDEX_FILE)
    } else {
        path.to_path_buf()
    };
    let text =
        std::fs::read_to_string(&file).with_context(|| format!("reading {}", file.display()))?;
    let index: HierarchyIndex = serde_json::from_str(&text)
        .with_context(|| format!("{} is not a hierarchy index", file.display()))?;
    anyhow::ensure!(
        index.version == INDEX_VERSION,
        "{} has index version {}, expected {INDEX_VERSION}; rebuild it with `indie hierarchy`",
        file.display(),
        index.version
    );
    Ok(index)
}

fn newest_source_mtime(project: &indie_project::Project) -> Option<SystemTime> {
    let mut files = project.rtl_files().ok()?;
    files.extend(project.testbench_files().unwrap_or_default());
    files.push(project.root().join(indie_project::MANIFEST_FILE));
    files
        .iter()
        .filter_map(|f| std::fs::metadata(f).and_then(|m| m.modified()).ok())
        .max()
}

/// The newest usable index of `project`, if any run produced one. Needs no toolchain, so
/// clients can answer queries without opening a full [`Workspace`].
pub fn latest_in(project: &indie_project::Project) -> Option<Loaded> {
    let base = project.runs_dir().join("hierarchy");
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(&base)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    dirs.reverse();
    let mut newer_failure: Option<String> = None;
    for (n, dir) in dirs.iter().enumerate() {
        let record: Option<Value> = std::fs::read_to_string(dir.join("run.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok());
        let ok = record
            .as_ref()
            .and_then(|r| r.get("ok"))
            .and_then(Value::as_bool);
        if ok != Some(true) {
            if n == 0 {
                newer_failure = record
                    .as_ref()
                    .and_then(|r| r.get("summary"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .or(Some("the last hierarchy run did not finish".into()));
            }
            continue;
        }
        let Ok(index) = load(dir) else { continue };
        let built = std::fs::metadata(dir.join(INDEX_FILE))
            .and_then(|m| m.modified())
            .ok();
        let stale = match (built, newest_source_mtime(project)) {
            (Some(b), Some(s)) => s > b,
            _ => false,
        };
        return Some(Loaded {
            run_dir: dir.clone(),
            index,
            stale,
            newer_failure,
        });
    }
    None
}

impl Workspace {
    /// Elaborates the design with slang and writes `hierarchy.json` into a new run directory.
    pub fn hierarchy(
        &self,
        opts: &HierarchyOptions,
        cancel: CancelToken,
        sink: EventSink<'_>,
    ) -> Result<RunRecord> {
        run(self, opts, cancel, sink)
    }

    /// The index to answer queries from: the newest good one when it is current, otherwise a
    /// fresh build (`force` always builds). Returns the build's record when one ran; the index
    /// is then the new run's, or the older good one when the design has errors.
    pub fn ensure_hierarchy(
        &self,
        opts: &HierarchyOptions,
        force: bool,
        cancel: CancelToken,
        sink: EventSink<'_>,
    ) -> Result<(Option<Loaded>, Option<RunRecord>)> {
        let want = opts.top.clone().unwrap_or_else(|| default_top(self));
        if !force
            && let Some(l) = self.latest_hierarchy()
            && !l.stale
            && l.newer_failure.is_none()
            && l.index.tops.contains(&want)
        {
            return Ok((Some(l), None));
        }
        let record = run(self, opts, cancel, sink)?;
        Ok((self.latest_hierarchy(), Some(record)))
    }

    /// The newest usable index of this project, if any run produced one.
    pub fn latest_hierarchy(&self) -> Option<Loaded> {
        latest_in(&self.project)
    }
}

/// Counts for the CLI's summary: signals per module name, in alphabetical order.
pub fn module_summary(index: &HierarchyIndex) -> BTreeMap<String, usize> {
    let mut m = BTreeMap::new();
    for i in &index.instances {
        *m.entry(i.module.clone()).or_insert(0) += 1;
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    // Real `slang --ast-json --ast-json-source-info` dumps (slang 12.1.0, Windows, so the paths
    // use backslashes), made from `tests/fixtures/hier/rtl/*.v` and `gen/g.sv`:
    //   slang rtl/*.v --top top --ast-json ast_3level.json --ast-json-source-info
    //   slang gen/g.sv --top gtop --ast-json ast_gen.json --ast-json-source-info
    const AST_3LEVEL: &str = include_str!("../tests/fixtures/hier/ast_3level.json");
    const AST_GEN: &str = include_str!("../tests/fixtures/hier/ast_gen.json");

    fn index(text: &str) -> HierarchyIndex {
        let v: Value = serde_json::from_str(text).unwrap();
        HierarchyIndex::from_ast(&v, Path::new("F:/proj")).unwrap()
    }

    fn paths(i: &HierarchyIndex) -> Vec<&str> {
        i.instances.iter().map(|x| x.path.as_str()).collect()
    }

    fn find<'a>(name: &'a str, file: &'a str, line: u32) -> FindQuery<'a> {
        FindQuery {
            name,
            file: Some(file),
            line: Some(line),
        }
    }

    fn hit_paths(r: &FindResult) -> Vec<&str> {
        r.hits.iter().map(|h| h.path.as_str()).collect()
    }

    #[test]
    fn three_levels_with_two_instances_of_one_module() {
        let i = index(AST_3LEVEL);
        assert_eq!(i.tops, ["top"]);
        assert_eq!(
            paths(&i),
            ["top", "top.u_mid", "top.u_mid.u_a", "top.u_mid.u_b"]
        );
        // slang shares one body between identical instances.
        let a = &i.instances[2];
        let b = &i.instances[3];
        assert_eq!(a.body, b.body);
        assert_eq!(a.module, "leaf");
        assert_eq!(i.bodies.len(), 3);
        // Instantiation sites, with backslashes normalised.
        assert_eq!((a.at.file.as_str(), a.at.line), ("rtl/mid.v", 8));
        assert_eq!((b.at.file.as_str(), b.at.line), ("rtl/mid.v", 9));
        assert_eq!(a.parent, Some(1));
        assert_eq!(a.rel, "u_a");
    }

    #[test]
    fn an_identifier_in_a_twice_instantiated_module_resolves_to_both_instances() {
        let i = index(AST_3LEVEL);
        let r = i.find(&find("q", "rtl/leaf.v", 10));
        assert!(r.scoped);
        assert_eq!(hit_paths(&r), ["top.u_mid.u_a.q", "top.u_mid.u_b.q"]);
        let q = &r.hits[0];
        assert_eq!(
            (q.decl.file.as_str(), q.decl.line, q.decl.column),
            ("rtl/leaf.v", 4, 25)
        );
        assert_eq!(q.kind, "variable");
        assert_eq!(q.direction.as_deref(), Some("out"));
        assert_eq!(q.module, "leaf");
    }

    #[test]
    fn the_file_and_line_pick_the_module_being_edited() {
        let i = index(AST_3LEVEL);
        // `clk` is declared in all four modules; the cursor says which file.
        assert_eq!(
            hit_paths(&i.find(&find("clk", "rtl/top.v", 6))),
            ["top.clk"]
        );
        assert_eq!(
            hit_paths(&i.find(&find("clk", "rtl/mid.v", 9))),
            ["top.u_mid.clk"]
        );
        assert_eq!(
            hit_paths(&i.find(&find("clk", "rtl/leaf.v", 1))),
            ["top.u_mid.u_a.clk", "top.u_mid.u_b.clk"]
        );
        // Without a file: everything.
        let all = i.find(&FindQuery {
            name: "clk",
            ..Default::default()
        });
        assert_eq!(all.hits.len(), 4);
        // A name not declared in the cursor's module falls back to every module.
        let fallback = i.find(&find("sum", "rtl/leaf.v", 5));
        assert!(!fallback.scoped);
        assert_eq!(hit_paths(&fallback), ["top.u_mid.sum"]);
        // Windows spelling of the same file.
        assert_eq!(i.find(&find("clk", "rtl\\TOP.v", 6)).hits.len(), 1);
        assert!(i.find(&find("nope", "rtl/top.v", 1)).hits.is_empty());
    }

    #[test]
    fn drivers_and_loads_of_a_register() {
        let i = index(AST_3LEVEL);
        let c = i.connections("top.u_mid.u_a.q", None).unwrap();
        // `q <= next;` inside `always @(posedge clk)`, leaf.v line 10.
        let d: Vec<_> = c
            .drivers
            .iter()
            .map(|l| (l.kind.as_str(), l.scope.as_deref(), l.at.line))
            .collect();
        assert_eq!(d, [("nonblocking", Some("always"), 10)]);
        assert_eq!(c.drivers[0].related, ["top.u_mid.u_a.next"]);
        // Read by `assign next = q + 1'b1;` (line 7) and by the parent's `.q(a)` connection.
        let l: Vec<_> = c
            .loads
            .iter()
            .map(|l| (l.kind.as_str(), l.at.line))
            .collect();
        assert_eq!(l, [("assign", 7), ("port", 8)]);
        assert_eq!(c.loads[0].related, ["top.u_mid.u_a.next"]);
        assert_eq!(c.loads[1].related, ["top.u_mid.a"]);
        assert_eq!(c.loads[1].at.file, "rtl/mid.v");
    }

    #[test]
    fn the_chain_crosses_ports_in_both_directions() {
        let i = index(AST_3LEVEL);
        // `a` in mid is driven by u_a's output port and read by `sum = a ^ b`.
        let a = i.connections("top.u_mid.a", None).unwrap();
        assert_eq!(a.drivers.len(), 1);
        assert_eq!(a.drivers[0].kind, "port");
        assert_eq!(a.drivers[0].via.as_deref(), Some("top.u_mid.u_a.q"));
        assert_eq!(a.loads.len(), 1);
        assert_eq!(
            (a.loads[0].kind.as_str(), a.loads[0].at.line),
            ("assign", 10)
        );
        assert_eq!(a.loads[0].related, ["top.u_mid.sum"]);

        // u_b's `en` input is driven from the parent by `~en`; inside, `if (en)` reads it.
        let en = i.connections("top.u_mid.u_b.en", None).unwrap();
        assert_eq!(en.drivers.len(), 1);
        assert_eq!(en.drivers[0].kind, "port");
        assert_eq!(en.drivers[0].at.file, "rtl/mid.v");
        assert_eq!(en.drivers[0].at.line, 9);
        assert_eq!(en.drivers[0].related, ["top.u_mid.en"]);
        let kinds: Vec<_> = en
            .loads
            .iter()
            .map(|l| (l.kind.as_str(), l.at.line))
            .collect();
        assert_eq!(kinds, [("condition", 9)]);

        // u_a's `en` is driven by the same parent signal through a different connection.
        let en_a = i.connections("top.u_mid.u_a.en", None).unwrap();
        assert_eq!(en_a.drivers[0].at.line, 8);
        // And the parent's `en` feeds both children.
        let mid_en = i.connections("top.u_mid.en", None).unwrap();
        let vias: Vec<_> = mid_en
            .loads
            .iter()
            .filter_map(|l| l.via.as_deref())
            .collect();
        assert_eq!(vias, ["top.u_mid.u_a.en", "top.u_mid.u_b.en"]);
    }

    #[test]
    fn unknown_paths_have_no_connections() {
        let i = index(AST_3LEVEL);
        assert!(i.connections("top.u_mid.nothing", None).is_none());
        assert!(i.connections("top.u_mid", None).is_none());
        assert!(i.signal("top.u_mid.u_a.q").is_some());
    }

    #[test]
    fn waveform_paths_are_matched_even_when_the_roots_differ() {
        let i = index(AST_3LEVEL);
        let exact = i.find_path("top.u_mid.u_a.q");
        assert_eq!(exact.len(), 1);
        assert_eq!(exact[0].path, "top.u_mid.u_a.q");
        // A bit range from the viewer is ignored.
        assert_eq!(i.find_path("top.u_mid.u_a.q[3:0]").len(), 1);
        // The simulation was rooted one level higher (a testbench around `top`).
        let wave = i.find_path("tb.dut.u_mid.u_b.q");
        assert_eq!(wave.len(), 1);
        assert_eq!(wave[0].path, "top.u_mid.u_b.q");
        // ... or one level lower (a cocotb run rooted at `mid`).
        let low = i.find_path("mid.u_a.q");
        assert_eq!(low.len(), 1);
        assert_eq!(low[0].path, "top.u_mid.u_a.q");
        assert!(i.find_path("tb.nothing.here").is_empty());
    }

    #[test]
    fn generate_blocks_and_instance_arrays_get_the_names_a_simulator_prints() {
        let i = index(AST_GEN);
        let p = paths(&i);
        for want in [
            "gtop",
            "gtop.g[0].c",
            "gtop.g[1].c",
            "gtop.g[2].c",
            "gtop.g[3].c",
            "gtop.arr[0]",
            "gtop.arr[1]",
        ] {
            assert!(p.contains(&want), "{want} missing from {p:?}");
        }
        // All six `inv` instances share one body.
        let inv: Vec<_> = i.instances.iter().filter(|x| x.module == "inv").collect();
        assert_eq!(inv.len(), 6);
        assert!(inv.iter().all(|x| x.body == inv[0].body));

        // `t` is driven by the four generate instances' outputs ...
        let t = i.connections("gtop.t", None).unwrap();
        let vias: Vec<_> = t
            .drivers
            .iter()
            .filter(|l| l.kind == "port")
            .filter_map(|l| l.via.as_deref())
            .collect();
        assert_eq!(
            vias,
            [
                "gtop.g[0].c.y",
                "gtop.g[1].c.y",
                "gtop.g[2].c.y",
                "gtop.g[3].c.y"
            ]
        );
        // ... and read by the case statement and the concatenation in the always_comb block.
        let reads: Vec<_> = t
            .loads
            .iter()
            .filter(|l| l.kind == "blocking")
            .map(|l| l.at.line)
            .collect();
        assert!(reads.len() >= 4, "{reads:?}");
        assert!(
            t.loads
                .iter()
                .all(|l| l.kind != "blocking" || l.scope.as_deref() == Some("always_comb"))
        );
    }

    #[test]
    fn part_selects_and_concatenations_drive_the_whole_signal() {
        let i = index(AST_GEN);
        let q = i.connections("gtop.q", None).unwrap();
        // `q[3:2] = {t[3], t[2]};` in always_comb, and the instance array's outputs `.y(q[1:0])`.
        assert!(
            q.drivers
                .iter()
                .any(|l| l.kind == "blocking" && l.at.line == 19),
            "{:?}",
            q.drivers
        );
        assert!(
            q.drivers
                .iter()
                .any(|l| l.kind == "port" && l.via.as_deref() == Some("gtop.arr[1].y")),
            "{:?}",
            q.drivers
        );
        // `mem[sel] = d`: the index is a read of `sel`, the memory is the target.
        let mem = i.connections("gtop.mem", None).unwrap();
        assert_eq!(mem.drivers.len(), 1);
        let sel = i.connections("gtop.sel", None).unwrap();
        // The case selector (15), `t[sel]` (17) and `mem[sel]` (20) all read it.
        let lines: Vec<_> = sel.loads.iter().map(|l| l.at.line).collect();
        for want in [15, 17, 20] {
            assert!(lines.contains(&want), "line {want} not in {lines:?}");
        }
        // `wire w = d[0] & d[1];` drives at the declaration.
        let w = i.connections("gtop.w", None).unwrap();
        assert_eq!(w.drivers.len(), 1);
        assert_eq!(w.drivers[0].kind, "initializer");
        assert_eq!(w.drivers[0].related, ["gtop.d"]);
    }

    #[test]
    fn the_loop_variable_is_not_a_signal() {
        let i = index(AST_GEN);
        assert!(
            i.signal("gtop.i").is_none(),
            "genvars are elaboration-time only"
        );
        let q = FindQuery {
            name: "i",
            ..Default::default()
        };
        assert!(i.find(&q).hits.is_empty());
    }

    #[test]
    fn the_index_survives_a_round_trip_through_json() {
        let i = index(AST_3LEVEL);
        let text = serde_json::to_string(&i).unwrap();
        let back: HierarchyIndex = serde_json::from_str(&text).unwrap();
        assert_eq!(i, back);
        assert!(text.len() < 40_000, "index grew to {} bytes", text.len());
    }

    #[test]
    fn source_lines_are_attached_when_the_root_is_known() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        std::fs::create_dir_all(dir.join("rtl")).unwrap();
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hier/rtl");
        for f in ["leaf.v", "mid.v", "top.v"] {
            std::fs::copy(src.join(f), dir.join("rtl").join(f)).unwrap();
        }
        let i = index(AST_3LEVEL);
        let c = i.connections("top.u_mid.u_a.q", Some(dir)).unwrap();
        assert_eq!(c.drivers[0].text.as_deref(), Some("q <= next;"));
        assert_eq!(c.loads[0].text.as_deref(), Some("assign next = q + 1'b1;"));
    }

    #[test]
    fn paths_are_made_project_relative() {
        let root = Path::new("F:\\proj");
        assert_eq!(norm_path(root, "rtl\\a.v"), "rtl/a.v");
        assert_eq!(norm_path(root, "F:\\proj\\rtl\\a.v"), "rtl/a.v");
        assert_eq!(norm_path(root, "f:/PROJ/rtl/a.v"), "rtl/a.v");
        assert_eq!(norm_path(root, "./rtl/a.v"), "rtl/a.v");
        assert_eq!(norm_path(root, "G:\\other\\a.v"), "G:/other/a.v");
        assert_eq!(
            norm_path(Path::new("/home/me/p"), "/home/me/p/rtl/a.v"),
            "rtl/a.v"
        );
        // A sibling that only shares a prefix is not inside the project.
        assert_eq!(
            norm_path(Path::new("/home/me/p"), "/home/me/p2/a.v"),
            "/home/me/p2/a.v"
        );
    }

    #[test]
    fn slang_text_diagnostics_become_diagnostics() {
        let log = "\
rtl/leaf.v:7:12: error: use of undeclared identifier 'nxt'
    assign nxt = q + 1'b1;
           ^~~
rtl/leaf.v:2:3: warning: unused variable 'x' [-Wunused-variable]
Build failed: 1 error, 1 warning
";
        let d = parse_slang_log(log, Path::new("/p"));
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].severity, Severity::Error);
        assert_eq!(d[0].file.as_deref(), Some(Path::new("/p/rtl/leaf.v")));
        assert_eq!((d[0].line, d[0].column), (Some(7), Some(12)));
        assert_eq!(d[1].severity, Severity::Warning);
        assert_eq!(d[1].code.as_deref(), Some("unused-variable"));
        assert_eq!(d[1].message, "unused variable 'x'");
    }

    #[test]
    fn a_dump_without_instances_is_an_error() {
        let v: Value = serde_json::json!({"design": {"members": []}});
        let e = HierarchyIndex::from_ast(&v, Path::new("/p")).unwrap_err();
        assert!(e.to_string().contains("no top-level instance"), "{e}");
        let v: Value = serde_json::json!({"nope": 1});
        assert!(HierarchyIndex::from_ast(&v, Path::new("/p")).is_err());
    }
}

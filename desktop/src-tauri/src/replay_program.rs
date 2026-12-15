//! Pure replay VM. No I/O, host bindings, model credentials or live controller.
use rhai::{Engine, Scope, OptimizationLevel};
use serde::Serialize;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) struct Reading {
    pub ms: i64,
    pub tls: bool,
    pub ok: bool,
}

pub(super) type Pair = [Reading; 2];
pub(super) type Frame = [Pair; 9];

#[derive(Default, Clone, Copy, Debug, Serialize, PartialEq, Eq)]
pub(super) struct Stats {
    pub total: u32,
    pub http: u32,
    pub tls: u32,
    pub success_ms: i64,
    pub via_b: u32,
}

impl Stats {
    fn push(&mut self, pair: &Pair, route: usize) {
        let r = pair[route];
        self.total += 1;
        self.via_b += route as u32;
        self.http += u32::from(r.ok);
        self.tls += u32::from(r.tls);
        if r.ok { self.success_ms += r.ms; }
    }

    pub fn rank(&self) -> (u32,u32,i64) { (self.http, self.tls, -self.success_ms) }
}

pub(super) fn controls(frames: &[Frame]) -> [Stats; 2] {
    let mut both = [Stats::default(); 2];
    for pair in frames.iter().flatten() {
        both[0].push(pair, 0);
        both[1].push(pair, 1);
    }
    both
}

#[derive(Default, Clone, Copy)]
struct Memory { last: i64, streak: i64, m0: i64, m1: i64 }

pub(super) struct ResultSet {
    pub train: Stats,
    pub check: Stats,
    pub choices: Vec<u8>,
}

// Reject everything outside an integer-only grammar before the Rhai parser.
// v0..v7 are temporary variable names. Only two bounded integers survive a step.
pub(super) fn allowed(code: &str) -> bool {
    if code.is_empty() || code.len() > 900 || code.contains("//") || code.contains("/*") ||
        code.contains("**") || code.contains("<<") || code.contains(">>") ||
        !code.bytes().all(|c| c.is_ascii_alphanumeric() || b"_ \n\t\r+-*/%<>=!&|(){};".contains(&c)) {
        return false;
    }
    code.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').filter(|w| !w.is_empty()).all(|w| {
        matches!(w, "let" | "if" | "else" | "true" | "false" | "a_ms" | "b_ms" |
            "a_tls" | "b_tls" | "a_ok" | "b_ok" | "tick" | "last" | "streak" | "m0" | "m1" |
            "v0" | "v1" | "v2" | "v3" | "v4" | "v5" | "v6" | "v7") ||
            (w.len() <= 7 && w.bytes().all(|c| c.is_ascii_digit()))
    })
}

pub(super) fn execute(code: &str, frames: &[Frame], split: usize) -> Result<ResultSet, &'static str> {
    if !allowed(code) { return Err("unsupported_syntax"); }
    if split < 2 || split > frames.len() || frames.len() > 48 { return Err("insufficient_data"); }
    let mut engine = Engine::new();
    engine.set_optimization_level(OptimizationLevel::None)
        .set_allow_looping(false).set_allow_shadowing(false)
        .set_max_expr_depths(16, 8).set_max_operations(400).set_max_variables(24);
    let ast = engine.compile(code).map_err(|_| "compile_error")?;
    let mut state = [Memory::default(); 9];
    let mut out = ResultSet { train: Stats::default(), check: Stats::default(), choices: Vec::new() };
    // First frame only seeds the inputs. The validation suffix is not scored
    // or exposed to the optimizer until a single winning script is frozen.
    let mut previous = &frames[0];
    for (tick, current) in frames.iter().enumerate().skip(1) {
        for (i, [a,b]) in previous.iter().enumerate() {
            let mem = &mut state[i];
            let mut scope = Scope::new();
            scope.push_constant("tick", tick as i64)
                .push_constant("a_ms", a.ms).push_constant("b_ms", b.ms)
                .push_constant("a_tls", i64::from(a.tls)).push_constant("b_tls", i64::from(b.tls))
                .push_constant("a_ok", i64::from(a.ok)).push_constant("b_ok", i64::from(b.ok))
                .push_constant("last", mem.last).push_constant("streak", mem.streak)
                .push("m0", mem.m0).push("m1", mem.m1);
            let route = engine.eval_ast_with_scope::<i64>(&mut scope, &ast).map_err(|_| "runtime_error")?;
            if !matches!(route, 0 | 1) { return Err("invalid_route"); }
            let reg = |name| scope.get_value::<i64>(name).filter(|v| (-1_000_000..=1_000_000).contains(v))
                .ok_or("invalid_memory");
            mem.m0 = reg("m0")?;
            mem.m1 = reg("m1")?;
            mem.last = route;
            mem.streak = if current[i][route as usize].ok { 0 } else { mem.streak + 1 };
            if tick < split {
                out.train.push(&current[i], route as usize);
                out.choices.push(route as u8);
            } else {
                out.check.push(&current[i], route as usize);
            }
        }
        previous = current;
    }
    Ok(out)
}

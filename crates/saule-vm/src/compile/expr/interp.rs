//! Interpolated strings: `"${name} has ${hp} HP"`.
//!
//! Every part goes into one register of a run, text as a constant and a
//! value as itself, and one `CONCAT` joins the run. `CONCAT` renders each
//! value as `..` does, a class through its `toString`, so `${x}` shows
//! exactly what `"" .. x` would. A `${value:spec}` is first turned into
//! its text by a call to `String.format` with `"%spec"`, made through a
//! constant rather than the name `String`, which a program may have taken
//! for something else.

use std::ops::Range;

use saule_ast::InterpPart;
use saule_runtime::value::SauleStr;
use saule_runtime::Value;

use super::super::ctx::Compiler;
use super::CompileError;
use crate::op::{Instruction, Op};

impl Compiler<'_> {
    pub(super) fn interpolated_to(
        &mut self,
        parts: &[InterpPart],
        dst: u16,
        span: &Range<usize>,
    ) -> Result<(), CompileError> {
        let m = self.mark();
        let n = u16::try_from(parts.len())
            .map_err(|_| CompileError::unsupported("a string with this many parts", span.clone()))?;
        let base = self.alloc_n(n.max(1), span)?;
        for (i, part) in parts.iter().enumerate() {
            let reg = base + i as u16;
            match part {
                InterpPart::Text(text) => {
                    let k = self.constant(Value::Str(SauleStr::new(text.clone())), span)?;
                    let a = self.reg8(reg, span)?;
                    self.emit(Instruction::abx(Op::LOADK, a, k), span);
                }
                InterpPart::Value { expr, spec: None } => self.expr_to(expr, reg)?,
                InterpPart::Value {
                    expr,
                    spec: Some(spec),
                } => {
                    // `String.format("%spec", value)`, its result in `reg`.
                    let window = self.mark();
                    let call = self.alloc_n(3, &expr.span)?;
                    let fmt = format!("%{}", spec.value);
                    let k = self.constant(Value::Str(SauleStr::new(fmt)), &spec.span)?;
                    let a = self.reg8(call + 1, &spec.span)?;
                    self.emit(Instruction::abx(Op::LOADK, a, k), &spec.span);
                    self.expr_to(expr, call + 2)?;
                    let native = self.constant(saule_runtime::stdlib::string::format_native(), span)?;
                    let a = self.reg8(call, &expr.span)?;
                    // `CALLNAT` takes its arguments from `A+1`, as `CALL` does.
                    self.emit(Instruction::abc(Op::CALLNAT, a, 3, 2), &expr.span);
                    self.emit(Instruction::ax_of(Op::EXTRAARG, u32::from(native)), &expr.span);
                    self.move_result(call, reg, &expr.span)?;
                    self.free_to(window);
                }
            }
        }
        let a = self.reg8(dst, span)?;
        let b = self.reg8(base, span)?;
        let c = self.reg8(base + n.max(1) - 1, span)?;
        if parts.is_empty() {
            // Not produced by the parser, which makes a plain string of a
            // literal with no `${…}`; kept total for anything else.
            let k = self.constant(Value::Str(SauleStr::new(String::new())), span)?;
            self.emit(Instruction::abx(Op::LOADK, b, k), span);
        }
        self.emit(Instruction::abc(Op::CONCAT, a, b, c), span);
        self.free_to(m);
        Ok(())
    }
}

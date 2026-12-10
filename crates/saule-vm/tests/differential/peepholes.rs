//! Emission peepholes: these assert the *disassembly*, not just engine agreement.

use crate::harness::*;

// -- Phase 5: emission peepholes ------------------------------------------
//
// These assert the *emitted code*, not just agreement. A peephole that
// silently stops firing is invisible to every differential test in this
// file - the program still runs and still agrees, just slower - so the
// disassembly is the only thing that can catch a regression.

/// A newline, so an assertion message can start the listing on its own line.
/// Named because `{NL}` reads better inside these format strings than an
/// escape does next to the Saule source they also contain.
const NL: &str = "
";

/// The disassembly of `src`, for asserting on what was emitted.
fn listing(src: &str) -> String {
    let module = front_end(src);
    let chunk = saule_vm::compile(&module, "peephole.sau", src).expect("compiles");
    saule_vm::disasm::chunk(&chunk)
}

/// Whether `listing` emits `op` anywhere.
///
/// Token-wise, never `contains`: a `CLOSURE` line carries a `; proto[N]`
/// comment and every mnemonic is a substring of some other one - `LTI` is
/// inside `JLTI`, which is the exact pair this file needs to tell apart.
fn emits(listing: &str, op: &str) -> bool {
    listing
        .lines()
        .any(|l| l.split_whitespace().nth(1) == Some(op))
}

/// The lines of one proto, by the name in its header.
///
/// Split on a line start, for the same reason: `; proto[1] <lambda>` is a
/// comment on an instruction of proto 0, and splitting on the bare text
/// truncates the proto that mentions it.
fn proto<'a>(listing: &'a str, name: &str) -> &'a str {
    listing
        .split(
            "
proto[",
        )
        .find(|p| p.lines().next().is_some_and(|h| h.contains(name)))
        .unwrap_or_else(|| {
            panic!(
                "no proto named `{name}` in:
{listing}"
            )
        })
}

#[test]
fn a_comparison_feeding_an_if_becomes_a_fused_branch() {
    // `LTI` + `TEST` + `JMP` collapses to `JLTI` + `JMP`: the boolean is
    // never materialised. `--profile-bytecode` counted the `LTI TEST` pair
    // 1,028,457 times in `fib` before this.
    let l = listing(
        "fn f(n: integer) -> integer\n\
         \x20 if n < 2 then\n\
         \x20   return 0\n\
         \x20 end\n\
         \x20 return 1\n\
         end\n\
         f(3)",
    );
    // `2` is a literal, so this now goes one further than the fused branch
    // this test was written for: `JLTII` takes the immediate as well, and
    // the `LOADI` that materialised it is gone too. `JLTI` itself is
    // asserted by `every_ordering_operator_has_a_fused_form`, which
    // compares two locals and so has no immediate to fold.
    assert!(
        emits(&l, "JLTII"),
        "expected a fused immediate branch:{NL}{l}"
    );
    assert!(
        !emits(&l, "LTI"),
        "the materialising form is still emitted:{NL}{l}"
    );
    assert!(
        !emits(&l, "TEST"),
        "the boolean is still being tested:{NL}{l}"
    );
    // No `LOADI` assertion here: `return 0` and `return 1` legitimately load
    // literals of their own, and `emits` reads the whole listing. That the
    // comparison's own `LOADI` is gone is what
    // `every_ordering_operator_has_an_immediate_form` checks.
}

#[test]
fn every_ordering_operator_has_a_fused_form() {
    for (op, want) in [
        ("<", "JLTI"),
        ("<=", "JLEI"),
        (">", "JGTI"),
        (">=", "JGEI"),
        ("==", "JEQI"),
        ("!=", "JNEI"),
    ] {
        let src = format!(
            "local a: integer = 1{NL}local b: integer = 2{NL}\
             local r: integer = 0{NL}if a {op} b then{NL} r = 1{NL}end{NL}r"
        );
        let l = listing(&src);
        assert!(emits(&l, want), "`{op}` did not fuse to {want}:{NL}{l}");
        must_agree(&src);
    }
}

#[test]
fn an_unproved_equality_keeps_the_materialising_form() {
    // `EQV` + `TEST` is what makes an `Op*` overload work: `equals` is
    // resolved against the left operand's class, and a fused `JEQI` would
    // compare two instances as integers. The fused forms are gated on a
    // proved numeric kind precisely so this shape never reaches them.
    let l = listing(
        "local a: any = 1{NL}local r: integer = 0{NL}if a == 1 then{NL} r = 1{NL}end{NL}r"
            .replace("{NL}", NL)
            .as_str(),
    );
    assert!(!emits(&l, "JEQI"), "an unproved `==` must not fuse:{NL}{l}");
}

#[test]
fn an_operand_already_in_a_register_is_not_copied() {
    // `MOVE` is the most-executed opcode in every benchmark, and most of
    // them were a parameter copied into a temporary to be an operand.
    let l = listing(
        "fn sub1(n: integer) -> integer\n\
         \x20 return n - 1\n\
         end\n\
         sub1(3)",
    );
    let body = proto(&l, "sub1");
    assert!(
        !emits(body, "MOVE"),
        "`n - 1` copied `n` out of its own register:{NL}{body}"
    );
}

#[test]
fn a_field_access_reads_its_receiver_in_place() {
    let l = listing(
        "class P\n\
         \x20 y: integer = 0\n\
         \x20 fn init(y: integer)\n\
         \x20   self.y = y\n\
         \x20 end\n\
         \x20 fn getY() -> integer\n\
         \x20   return self.y\n\
         \x20 end\n\
         end\n\
         P(3).getY()",
    );
    let body = proto(&l, "P.getY");
    assert!(
        !emits(body, "MOVE"),
        "`self.y` copied `self` out of register 0:{NL}{body}"
    );
}

#[test]
fn a_returned_local_is_still_copied_before_the_frame_pops() {
    // The one place an in-place read is **wrong**, and it is not obvious:
    // `pop_frame` calls `close_upvalues(frame.base)` before moving the
    // results out, and closing does `mem::replace(slot, Value::Nil)`. A
    // `RET1` naming a captured register therefore reads the nil that
    // closing left behind. Whether the register is captured is not even
    // settled when the `return` is compiled - a lambda *below* it can
    // capture it - so the copy stays unconditionally.
    //
    // `a_closure_writes_through_to_its_captured_variable` is what caught
    // this; this test says why the `MOVE` is still there, so nobody
    // "optimises" it away twice.
    let l = listing(
        "fn run() -> integer\n\
         \x20 local n: integer = 0\n\
         \x20 local bump = fn() -> nil\n\
         \x20   n = n + 1\n\
         \x20 end\n\
         \x20 bump()\n\
         \x20 return n\n\
         end\n\
         run()",
    );
    let body = proto(&l, "run(");
    assert!(
        emits(body, "MOVE"),
        "a captured local must be copied before `RET1`:{NL}{body}"
    );
    must_agree(
        "fn run() -> integer\n\
         \x20 local n: integer = 0\n\
         \x20 local bump = fn() -> nil\n\
         \x20   n = n + 1\n\
         \x20 end\n\
         \x20 bump()\n\
         \x20 bump()\n\
         \x20 return n\n\
         end\n\
         run()",
    );
}

#[test]
fn an_in_place_operand_still_sees_the_value_the_oracle_sees() {
    // The hazard in-place reads have to avoid: a captured local is an
    // *open* upvalue pointing at this frame's register, so a closure called
    // between the read and the use would write through it. The purity rule
    // is what rules this out - a call is not pure, so `n + f()` copies `n`
    // first, exactly as the tree-walker evaluates left before right.
    must_agree(
        "fn run() -> integer\n\
         \x20 local n: integer = 1\n\
         \x20 local bump = fn() -> integer\n\
         \x20   n = 100\n\
         \x20   return 10\n\
         \x20 end\n\
         \x20 return n + bump()\n\
         end\n\
         run()",
    );
}

#[test]
fn concat_operands_stay_adjacent() {
    // `CONCAT` is n-ary over a register *range*, so its operands must be
    // consecutive temporaries. Reusing a local's register in place would
    // break the range rather than shorten it, which is why `..` is excluded
    // by name from the in-place rule.
    must_agree(
        "local a: string = \"x\"\n\
         local b: string = \"y\"\n\
         a .. b",
    );
}

// -- Phase 5, slice 2 ------------------------------------------------------

#[test]
fn a_small_integer_literal_folds_into_the_instruction() {
    // `ADDII` / `SUBII` / `MULII` take a signed 8-bit immediate and had
    // never been emitted either. `loop_arith`'s `s + i * 2 - 1` spent two of
    // its six instructions materialising `2` and `1` into registers.
    for (src, want) in [
        ("x + 1", "ADDII"),
        ("x - 1", "SUBII"),
        ("x * 2", "MULII"),
        // `Add` and `Mul` commute, so the literal folds from either side.
        ("1 + x", "ADDII"),
        ("2 * x", "MULII"),
    ] {
        // A *parameter*, not a local: `local x = 7` emits a `LOADI` of its
        // own initializer, which would make the "no literal was
        // materialised" assertion pass or fail for the wrong reason.
        let program = format!("fn f(x: integer) -> integer{NL} return {src}{NL}end{NL}f(7)");
        let l = listing(&program);
        let body = proto(&l, "f(");
        assert!(
            emits(body, want),
            "`{src}` did not fold to {want}:{NL}{body}"
        );
        assert!(
            !emits(body, "LOADI"),
            "`{src}` still materialised the literal:{NL}{body}"
        );
        must_agree(&program);
    }
}

#[test]
fn subtraction_does_not_fold_a_left_hand_literal() {
    // `SUBII` is `R[B] - sext(C)`, and `1 - x` is not `x - 1`. The
    // commutative fold must not reach it.
    let program = format!("local x: integer = 7{NL}local r: integer = 1 - x{NL}r");
    let l = listing(&program);
    assert!(
        !emits(&l, "SUBII"),
        "`1 - x` folded as if it commuted:{NL}{l}"
    );
    must_agree(&program);
}

#[test]
fn a_literal_too_large_for_the_immediate_keeps_the_register_form() {
    // `sext(C)` is 8 bits. Truncating a larger literal into it would be a
    // silently wrong answer, which is the one outcome worse than a slow one.
    for v in ["128", "-129", "1000000"] {
        let program = format!("local x: integer = 7{NL}local r: integer = x + {v}{NL}r");
        let l = listing(&program);
        assert!(!emits(&l, "ADDII"), "`x + {v}` folded into 8 bits:{NL}{l}");
        must_agree(&program);
    }
    // The boundaries themselves do fold.
    for v in ["127", "-128"] {
        let program = format!("local x: integer = 7{NL}local r: integer = x + {v}{NL}r");
        must_agree(&program);
    }
}

#[test]
fn float_arithmetic_has_no_immediate_form() {
    let program = format!("local x: float = 7.0{NL}local r: float = x + 1.0{NL}r");
    let l = listing(&program);
    assert!(
        !emits(&l, "ADDII"),
        "a float folded into an integer immediate:{NL}{l}"
    );
    must_agree(&program);
}

#[test]
fn arithmetic_over_pure_operands_is_itself_pure() {
    // `s + i * 2` reads `s` in place because `i * 2` cannot run user code:
    // both its operands are proved integers, so it is a typed opcode rather
    // than `ARITHX`. This is `loop_arith`'s inner loop and nothing else.
    let program = format!(
        "local s: integer = 0{NL}local i: integer = 3{NL}\
         local r: integer = s + i * 2 - 1{NL}r"
    );
    let l = listing(&program);
    assert!(
        !emits(&l, "MOVE"),
        "a pure arithmetic operand still copied:{NL}{l}"
    );
    must_agree(&program);
}

#[test]
fn an_unproved_operand_is_not_treated_as_pure() {
    // Without a proved numeric kind the operator compiles to `ARITHX`,
    // which calls `ops::binary` - and that dispatches an `Op*` overload,
    // i.e. user code, in the middle of what the purity rule promises runs
    // none. It must also not fold a literal into an immediate, because
    // `ADDII` is an integer instruction and `a` here need not be one.
    let program = format!("local a: any = 7{NL}local r: any = a + 1{NL}tostring(r)");
    let l = listing(&program);
    assert!(
        !emits(&l, "ADDII"),
        "an unproved `+` folded an immediate:{NL}{l}"
    );
    assert!(emits(&l, "ARITHX"), "expected the dynamic form:{NL}{l}");
    must_agree(&program);
}

#[test]
fn an_if_with_no_else_does_not_end_in_a_jump_to_the_next_instruction() {
    // §17's fourth peephole. The loop that emitted these carried a comment
    // saying "only worth a jump to the end when something follows" and
    // emitted one unconditionally.
    let program = format!(
        "local x: integer = 1{NL}local r: integer = 0{NL}\
         if x < 2 then{NL} r = 1{NL}end{NL}r"
    );
    let l = listing(&program);
    let jumps = l
        .lines()
        .filter(|line| line.split_whitespace().nth(1) == Some("JMP"))
        .count();
    assert_eq!(jumps, 1, "expected only the branch's own jump:{NL}{l}");
    must_agree(&program);
}

#[test]
fn a_conditional_return_still_gets_a_terminating_ret() {
    // **The bug dropping that jump caused**, and it is not obvious. A proto
    // gets a synthesized `RET0` when control can reach the end of its code
    // array, and `pop_function` tested that with "is the last instruction a
    // return". Those are different questions: a forward jump patched to
    // `code.len()` lands one *past* the last instruction. While every `if`
    // arm ended in an unconditional jump the two coincided; the moment they
    // stopped, `fn f() if c then return a end end` ran off the end of the
    // proto with `ran off the end of ... - proto has no terminating RET`.
    //
    // Caught by `run_examples_diff.sh` on `json_usage`, not by any fixture:
    // the shape needs a function whose *last* statement is a conditional
    // return, which is ordinary in real code and absent from small tests.
    // `FuncCtx::max_patch_target` is the fix.
    must_agree(
        "fn pick(n: integer) -> integer?
           if n > 0 then
             return 1
           end
         end
         local a: integer = pick(5) ?? 0
         local b: integer = pick(-5) ?? 0
         a * 10 + b",
    );
}

#[test]
fn a_cast_and_an_index_read_their_operands_in_place() {
    // `sort`'s comparator, `(a as integer)! < (b as integer)!` on untyped
    // lambda parameters: 46% of that benchmark is `CASTCHK` + `UNWRAPNIL`,
    // and every one of them was preceded by a `MOVE`.
    // `table<any>`, so the comparator's parameters really are `any` and the
    // casts are doing work. Written as `table<integer>` this produced the
    // same code back when a lambda handed to a native got no expected type
    // and its parameters fell back to `any` whatever the receiver held. Now
    // that they infer, that source is a redundant cast and is rejected.
    let l = listing(
        "local t: table<any> = {3, 1, 2}\n\
         Table.sort(t, (a, b) => (a as integer)! < (b as integer)!)\n\
         tostring((t[1] as integer) ?? 0) .. \",\" .. tostring((t[3] as integer) ?? 0)",
    );
    let body = proto(&l, "<lambda>");
    assert!(
        !emits(body, "MOVE"),
        "the comparator still copies its parameters:{NL}{body}"
    );
    must_agree(
        "local t: table<any> = {3, 1, 2}\n\
         Table.sort(t, (a, b) => (a as integer)! < (b as integer)!)\n\
         tostring((t[1] as integer) ?? 0) .. \",\" .. tostring((t[3] as integer) ?? 0)",
    );
}

// -- §16 superinstructions -------------------------------------------------

#[test]
fn a_cast_that_is_immediately_unwrapped_becomes_one_instruction() {
    // The first superinstruction in this instruction set, and the only
    // candidate a profile has ever supported: `--profile-bytecode` counts
    // `CASTCHK UNWRAPNIL` as an adjacent pair 6,665,964 times in
    // `benchmarks/sau/sort.sau` — 46% of the program between the two halves.
    let l = listing(
        "local t: table<any> = {3, 1, 2}\n\
         Table.sort(t, (a, b) => (a as integer)! < (b as integer)!)\n\
         tostring((t[1] as integer) ?? 0) .. \",\" .. tostring((t[3] as integer) ?? 0)",
    );
    let body = proto(&l, "<lambda>");
    assert!(
        emits(body, "CASTUNWRAP"),
        "the pair did not fuse:{NL}{body}"
    );
    assert!(
        !emits(body, "CASTCHK"),
        "the cast is still separate:{NL}{body}"
    );
    assert!(
        !emits(body, "UNWRAPNIL"),
        "the unwrap is still separate:{NL}{body}"
    );
}

#[test]
fn a_cast_without_an_unwrap_keeps_the_nil_yielding_form() {
    // `x as T` on its own must not raise: the static type is `T?` and the
    // caller is expected to handle the nil. Fusing unconditionally would
    // turn every failed cast in the language into an error.
    let program = "local x: any = \"no\"\nlocal r: integer? = x as integer\nr ?? -1";
    let l = listing(program);
    assert!(
        emits(&l, "CASTCHK"),
        "expected the nil-yielding form:{NL}{l}"
    );
    assert!(
        !emits(&l, "CASTUNWRAP"),
        "a bare cast fused into the raising form:{NL}{l}"
    );
    must_agree(program);
}

#[test]
fn an_unwrap_that_is_not_a_cast_keeps_its_own_opcode() {
    let program = "local x: integer? = 7\nx!";
    let l = listing(program);
    assert!(emits(&l, "UNWRAPNIL"), "expected a plain unwrap:{NL}{l}");
    assert!(
        !emits(&l, "CASTUNWRAP"),
        "a plain unwrap fused with nothing:{NL}{l}"
    );
    must_agree(program);
}

#[test]
fn a_fused_cast_raises_exactly_where_the_pair_did() {
    // The failure path is `UNWRAPNIL`'s, not a new one, and the span it
    // reports is the `!`'s — which is the span `UNWRAPNIL` carried. Both
    // halves matter: a cast that *succeeds* must still yield the value, and
    // one that fails must raise rather than yield nil.
    must_agree(
        "local ok: any = 7\n\
         local good: integer = (ok as integer)!\n\
         local caught: string = \"none\"\n\
         try\n\
         \x20 local bad: any = \"not a number\"\n\
         \x20 local n: integer = (bad as integer)!\n\
         \x20 caught = \"unreachable \" .. n\n\
         catch e: any\n\
         \x20 caught = \"raised\"\n\
         end\n\
         good .. \"/\" .. caught",
    );
}

#[test]
fn a_fused_cast_still_walks_the_type_it_was_given() {
    // `CASTUNWRAP` calls the same `eval::expr::cast::cast` `CASTCHK` does,
    // so the deep cases come along: a `table<integer>` is checked
    // elementwise and a class cast walks the inheritance chain. Reusing the
    // oracle's function is what makes that true by construction rather than
    // by care.
    must_agree(
        "local t: any = {1, 2, 3}\n\
         local nums: table<integer> = (t as table<integer>)!\n\
         nums[1] + nums[3]",
    );
    must_agree(
        "class Animal\n\
         \x20 name: string = \"a\"\n\
         end\n\
         class Dog extends Animal\n\
         end\n\
         local d: any = Dog()\n\
         local a: Animal = (d as Animal)!\n\
         a.name",
    );
}

// -- Phase 5, slice 3: immediate compares and the peephole pass -------------

#[test]
fn every_ordering_operator_has_an_immediate_form() {
    // The comparison counterpart of `a_small_integer_literal_folds_into_the_
    // instruction`. `fib`'s `n < 2` runs once per call and spent an
    // instruction and a register materialising the `2`.
    for (op, want) in [
        ("<", "JLTII"),
        ("<=", "JLEII"),
        (">", "JGTII"),
        (">=", "JGEII"),
        ("==", "JEQII"),
        ("!=", "JNEII"),
    ] {
        let src = format!(
            "local a: integer = 1{NL}\
             local r: integer = 0{NL}if a {op} 2 then{NL} r = 1{NL}end{NL}r"
        );
        let l = listing(&src);
        assert!(emits(&l, want), "`{op} 2` did not fold to {want}:{NL}{l}");
        must_agree(&src);
    }
}

#[test]
fn a_literal_on_the_left_mirrors_the_comparison() {
    // `2 < a` is `a > 2`, so it folds against the *right* operand with the
    // mirrored opcode rather than needing a second family of "immediate on
    // the left" instructions. Getting the mirror backwards inverts the
    // branch and is invisible in the listing, which is what `must_agree` is
    // here for.
    for (op, want) in [
        ("<", "JGTII"),
        ("<=", "JGEII"),
        (">", "JLTII"),
        (">=", "JLEII"),
        ("==", "JEQII"),
        ("!=", "JNEII"),
    ] {
        let src = format!(
            "local a: integer = 1{NL}\
             local r: integer = 0{NL}if 2 {op} a then{NL} r = 1{NL}end{NL}r"
        );
        let l = listing(&src);
        assert!(
            emits(&l, want),
            "`2 {op} a` did not mirror to {want}:{NL}{l}"
        );
        must_agree(&src);
    }
}

#[test]
fn a_literal_too_wide_for_a_byte_keeps_the_register_form() {
    // `sext(C)` is an `i64`, so truncating a wider literal would compare
    // against a different number - a wrong answer, which this project
    // treats as worse than a slow one. Both ends of the range, and one past
    // each.
    for (lit, want) in [
        ("127", "JLTII"),
        ("128", "JLTI"),
        ("-128", "JLTII"),
        ("-129", "JLTI"),
        ("1000", "JLTI"),
    ] {
        let src = format!(
            "local a: integer = 1{NL}\
             local r: integer = 0{NL}if a < {lit} then{NL} r = 1{NL}end{NL}r"
        );
        let l = listing(&src);
        assert!(emits(&l, want), "`a < {lit}` should emit {want}:{NL}{l}");
        must_agree(&src);
    }
}

#[test]
fn an_unproved_comparison_does_not_fold_a_literal() {
    // The immediate forms read their register as an `i64`. An `any` operand
    // may be an instance with a `compare` overload, and the gate is the
    // same proved-numeric-kind test the register forms use.
    let src =
        format!("local a: any = 1{NL}local r: integer = 0{NL}if a < 2 then{NL} r = 1{NL}end{NL}r");
    let l = listing(&src);
    assert!(!emits(&l, "JLTII"), "an unproved `<` must not fold:{NL}{l}");
    must_agree(&src);
}

#[test]
fn a_float_comparison_does_not_fold_a_literal() {
    // There is no float immediate, for the same reason `ADDF` has none: the
    // operand is a byte.
    let src = format!(
        "local a: float = 1.0{NL}local r: integer = 0{NL}\
         if a < 2.0 then{NL} r = 1{NL}end{NL}r"
    );
    let l = listing(&src);
    assert!(
        emits(&l, "JLTF"),
        "a float compare should still fuse:{NL}{l}"
    );
    assert!(
        !emits(&l, "JLTII"),
        "a float folded into an integer immediate:{NL}{l}"
    );
    must_agree(&src);
}

#[test]
fn a_returned_local_is_not_copied_when_the_frame_cannot_capture() {
    // The peephole's reason to exist: the `MOVE` and the `RET1` are emitted
    // by different parts of the compiler, and neither can see the other's
    // operand at the time it is written.
    //
    // And it is a *pass* rather than an emission rule precisely because of
    // what `a_returned_local_is_still_copied_before_the_frame_pops`
    // documents: whether a register is captured is not settled when the
    // `return` is compiled, since a lambda below it can still capture it.
    // By the time the body is finished, every `CLOSURE` it will ever hold
    // has been emitted, so the question finally has an answer.
    const SRC: &str = "fn pick(n: integer) -> integer\n\
         \x20 local out: integer = n + 1\n\
         \x20 return out\n\
         end\n\
         pick(3)";
    let l = listing(SRC);
    let body = proto(&l, "pick(");
    assert!(
        !emits(body, "MOVE"),
        "the return copy survived the peephole:{NL}{body}"
    );
    must_agree(SRC);
}

#[test]
fn the_peephole_relocates_the_jumps_it_moves() {
    // Deleting a word renumbers every instruction after it, and a jump
    // displacement is *relative*: a deletion between a jump and its target
    // has to shorten it. `fib`'s own shape is the case - the `JMP` over the
    // early return jumps across the `MOVE` this pass removes - and an
    // unrelocated displacement lands one instruction late, inside the code
    // it was meant to skip.
    must_agree(
        "fn fib(n: integer) -> integer\n\
         \x20 if n < 2 then\n\
         \x20   return n\n\
         \x20 end\n\
         \x20 return fib(n - 1) + fib(n - 2)\n\
         end\n\
         fib(12)",
    );
    // Backward as well as forward: a loop's back edge crosses whatever the
    // pass removed inside the body.
    must_agree(
        "fn count(n: integer) -> integer\n\
         \x20 local s: integer = 0\n\
         \x20 for i: integer = 1, n do\n\
         \x20   if i > 2 then\n\
         \x20     s = s + i\n\
         \x20   end\n\
         \x20 end\n\
         \x20 return s\n\
         end\n\
         count(10)",
    );
}

#[test]
fn the_peephole_relocates_a_match_jump_table() {
    // `SWITCH` targets live in the **chunk**, shared by every function in
    // the module, and they are absolute instruction indices into the proto
    // that emitted them. So the pass relocates the tables this function
    // owns and leaves a sibling's numbering alone - a table renumbered
    // against the wrong body jumps into the middle of an arm.
    must_agree(
        "enum Color\n\
         \x20 Red\n\
         \x20 Green\n\
         \x20 Blue\n\
         end\n\
         fn name(c: Color) -> string\n\
         \x20 local out: string = match c\n\
         \x20   case Color.Red then \"r\"\n\
         \x20   case Color.Green then \"g\"\n\
         \x20   case Color.Blue then \"b\"\n\
         \x20 end\n\
         \x20 return out\n\
         end\n\
         fn other(n: integer) -> integer\n\
         \x20 local m: integer = n + 1\n\
         \x20 return m\n\
         end\n\
         name(Color.Green) .. other(1)",
    );
}

#[test]
fn the_peephole_relocates_a_handler_range() {
    // A `try` body is a pc *range* plus a catch entry, all three absolute.
    // A deletion inside the body that did not move `pc_end` would leave a
    // throw at the end of the body outside the handler meant to catch it.
    must_agree(
        "fn risky(n: integer) -> string\n\
         \x20 local out: string = \"none\"\n\
         \x20 try\n\
         \x20   local m: integer = n + 1\n\
         \x20   if m > 2 then\n\
         \x20     throw Error(\"too big\")\n\
         \x20   end\n\
         \x20   out = \"ok\"\n\
         \x20 catch e: any\n\
         \x20   out = \"caught\"\n\
         \x20 end\n\
         \x20 return out\n\
         end\n\
         risky(5) .. risky(0)",
    );
}

#[test]
fn a_fault_after_a_peephole_still_blames_the_right_line() {
    // The line table names instructions by index too, and it is the only
    // one whose breakage is invisible to a passing program: the answer is
    // right and the error message points at the wrong source. `must_agree`
    // compares error *text*, so a shifted span fails here.
    must_agree(
        "fn get(t: table<integer>, i: integer) -> integer\n\
         \x20 local v: integer = t[i]!\n\
         \x20 return v\n\
         end\n\
         local t: table<integer> = {1, 2}\n\
         get(t, 5)",
    );
}

// -- Phase 5, slice 4: JEQK, and `and` in branch position -------------------

#[test]
fn an_equality_against_a_constant_becomes_a_fused_branch() {
    // `JEQK` had been in the instruction set since Phase 1, was checked by
    // the verifier, had a verifier test of its own — and nothing ever
    // emitted one. `if c == "{"` compiled to `LOADK` + `EQV` + `TEST` +
    // `JMP`: four words to ask one question, and `json` asked it six
    // million times.
    let src = format!(
        "local c: string = \"x\"{NL}local r: integer = 0{NL}\
         if c == \"{{\" then{NL} r = 1{NL}end{NL}r"
    );
    let l = listing(&src);
    assert!(emits(&l, "JEQK"), "a constant `==` did not fuse:{NL}{l}");
    assert!(
        !emits(&l, "EQV"),
        "the materialising form is still emitted:{NL}{l}"
    );
    assert!(
        !emits(&l, "TEST"),
        "the boolean is still being tested:{NL}{l}"
    );
    must_agree(&src);
}

#[test]
fn a_constant_equality_folds_from_either_side() {
    // `==` commutes and `JEQK` reads `R[A] == K[C]`, so the constant folds
    // from the left with no mirrored opcode — unlike the ordering
    // comparisons, which need one.
    let src = format!(
        "local c: string = \"x\"{NL}local r: integer = 0{NL}\
         if \"x\" == c then{NL} r = 1{NL}end{NL}r"
    );
    let l = listing(&src);
    assert!(
        emits(&l, "JEQK"),
        "a left-hand constant did not fold:{NL}{l}"
    );
    must_agree(&src);
}

#[test]
fn an_inequality_against_a_constant_keeps_the_materialising_form() {
    // `JEQK` skips *on equality* and has no `!=` counterpart, so inverting
    // it would need a second jump to undo the skip — three words where the
    // materialising path takes four. Not worth a second opcode until a
    // profile asks for one.
    let src = format!(
        "local c: string = \"x\"{NL}local r: integer = 0{NL}\
         if c != \"y\" then{NL} r = 1{NL}end{NL}r"
    );
    let l = listing(&src);
    assert!(
        !emits(&l, "JEQK"),
        "`!=` must not fuse to an equality:{NL}{l}"
    );
    must_agree(&src);
}

#[test]
fn a_class_receiver_compared_to_a_constant_matches_the_materialising_form() {
    // `constant_compare_jump` carries an `equals`-overload guard copied
    // from `binary_to`, and today that guard **cannot fire** — which is
    // worth pinning rather than leaving to be rediscovered.
    //
    // `saule-typeck` rejects `Money == 2` outright (`DisjointEquality`),
    // so a class-typed operand never meets a literal of another type. And
    // an *optional* class type does not resolve through `class_of_expr`,
    // so `m == nil` dispatches no overload here — and none in `binary_to`
    // either, which asks the same question. Both therefore fall back to
    // `Value`'s own equality, which is exactly what makes substituting
    // `JEQK` for `EQV` sound rather than merely plausible.
    //
    // If `class_of_expr` ever learns about optionals, this is where the
    // guard has to be looked at again.
    must_agree(
        "class Money\n\
         \x20 cents: integer = 0\n\
         \x20 fn init(cents: integer)\n\
         \x20   self.cents = cents\n\
         \x20 end\n\
         \x20 fn equals(other: any) -> boolean\n\
         \x20   return true\n\
         \x20 end\n\
         end\n\
         local m: Money? = Money(1)\n\
         local r: integer = 0\n\
         if m == nil then\n\
         \x20 r = 1\n\
         end\n\
         r",
    );
}

#[test]
fn an_and_in_branch_position_tests_each_conjunct() {
    // `and` compiled as an *expression* materialises a value through
    // `TESTSET` and the branch then tests that — and a comparison inside it
    // never reached `fused_compare_jump` at all, because that only saw the
    // top-level expression. `--profile-bytecode` counted the resulting
    // `LEI TEST` pair 4,541,139 times in `json`, 4.1% of the program.
    let src = format!(
        "local a: integer = 1{NL}local b: integer = 2{NL}local r: integer = 0{NL}\
         if a <= b and b <= 9 then{NL} r = 1{NL}end{NL}r"
    );
    let l = listing(&src);
    assert!(emits(&l, "JLEI"), "the first conjunct did not fuse:{NL}{l}");
    assert!(
        emits(&l, "JLEII"),
        "the second conjunct did not fuse:{NL}{l}"
    );
    assert!(
        !emits(&l, "TESTSET"),
        "the `and` still materialises:{NL}{l}"
    );
    assert!(
        !emits(&l, "LEI"),
        "a conjunct still materialises a bool:{NL}{l}"
    );
    must_agree(&src);
}

#[test]
fn an_and_still_short_circuits_its_right_hand_side() {
    // The jump out of the left conjunct is emitted *before* the right
    // one's code, so a false left leaves without evaluating the right. A
    // side effect on the right is what makes that observable rather than
    // merely faster, and the oracle evaluates it the same way.
    must_agree(
        "local calls: integer = 0\n\
         fn bump() -> boolean\n\
         \x20 calls = calls + 1\n\
         \x20 return true\n\
         end\n\
         local r: integer = 0\n\
         if false and bump() then\n\
         \x20 r = 1\n\
         end\n\
         if true and bump() then\n\
         \x20 r = 2\n\
         end\n\
         r .. \"/\" .. calls",
    );
}

#[test]
fn a_chain_of_ands_leaves_from_every_conjunct() {
    // `a and b and c` parses as `(a and b) and c`, so the split recurses
    // and all three tests jump to the same false target. Each arm is
    // exercised in turn, because a mispatched label shows up as one
    // specific conjunct being skipped.
    must_agree(
        "fn check(a: integer, b: integer, c: integer) -> string\n\
         \x20 if a > 0 and b > 0 and c > 0 then\n\
         \x20   return \"all\"\n\
         \x20 end\n\
         \x20 return \"no\"\n\
         end\n\
         check(1, 1, 1) .. check(0, 1, 1) .. check(1, 0, 1) .. check(1, 1, 0)",
    );
}

#[test]
fn an_and_in_a_while_condition_still_leaves_the_loop() {
    // `while` patches the condition's jumps *after* the back edge, so a
    // second conjunct's label has to survive being patched later than the
    // first. This is `json`'s own scanner shape.
    must_agree(
        "local s: string = \"aaab\"\n\
         local pos: integer = 1\n\
         local n: integer = 4\n\
         while pos <= n and String.sub(s, pos, pos) == \"a\" do\n\
         \x20 pos = pos + 1\n\
         end\n\
         pos",
    );
}

#[test]
fn an_and_as_a_value_still_materialises() {
    // Only *branch* position is split. `and` is still an expression that
    // yields a value everywhere else, and Saule's yields the operand rather
    // than a boolean — so this is not a shape the split may quietly change.
    must_agree(
        "local a: any = 0\n\
         local b: any = \"kept\"\n\
         local x: any = a and b\n\
         local y: any = b and a\n\
         tostring(x) .. \"/\" .. tostring(y)",
    );
}

#[test]
fn an_or_in_branch_position_jumps_from_its_left_side() {
    // `a or b` as a condition is two tests and no value: the left one
    // leaves for the body when it holds, and only then is the right one
    // asked. As a value it was `TESTSET` and a second test of the result,
    // and a comparison on either side never reached its fused form.
    //
    // The left side is the *opposite* comparison, whose jump is taken when
    // it fails — that is, when `a > 0` holds. Sound for integers, which is
    // what these are; the float case has a test of its own below.
    let src = "fn check(a: integer, b: integer) -> string\n\
         \x20 if a > 0 or b > 0 then\n\
         \x20   return \"some\"\n\
         \x20 end\n\
         \x20 return \"none\"\n\
         end\n\
         check(1, 0) .. check(0, 1) .. check(0, 0) .. check(1, 1)";
    let l = listing(src);
    let check = proto(&l, "check");
    assert!(
        emits(check, "JLEII"),
        "the left side is not the opposite comparison:{NL}{l}"
    );
    assert!(emits(check, "JGTII"), "the right side did not fuse:{NL}{l}");
    assert!(
        !emits(check, "TESTSET"),
        "the `or` still materialises:{NL}{l}"
    );
    assert!(!emits(check, "TEST"), "the `or` is still tested:{NL}{l}");
    must_agree(src);
}

#[test]
fn an_or_still_short_circuits_its_right_hand_side() {
    // The jump out of a true left side is emitted before the right side's
    // code, so the right side is not evaluated. `bump` is what makes that
    // observable: it runs for the `false or` and not for the `true or`.
    must_agree(
        "local calls: integer = 0\n\
         fn bump() -> boolean\n\
         \x20 calls = calls + 1\n\
         \x20 return true\n\
         end\n\
         local r: integer = 0\n\
         if true or bump() then\n\
         \x20 r = r + 1\n\
         end\n\
         if false or bump() then\n\
         \x20 r = r + 10\n\
         end\n\
         r .. \"/\" .. calls",
    );
}

#[test]
fn an_or_over_floats_does_not_ask_the_opposite_comparison() {
    // `not (a < b)` is not `a >= b` when either is NaN: both comparisons
    // are false. So a float on the left of an `or` keeps the comparison it
    // was written with — `JLTF`, then a jump of its own for when it holds —
    // and every one of these is false for a NaN, with or without an `or`.
    let src = "fn low(x: float, also: boolean) -> integer\n\
         \x20 if x < 1.0 or also then\n\
         \x20   return 1\n\
         \x20 end\n\
         \x20 return 0\n\
         end\n\
         fn high(x: float, also: boolean) -> integer\n\
         \x20 if x >= 1.0 or also then\n\
         \x20   return 1\n\
         \x20 end\n\
         \x20 return 0\n\
         end\n\
         local zero: float = 0.0\n\
         local nan: float = zero / zero\n\
         low(nan, false) .. \"\" .. high(nan, false) .. low(nan, true) .. high(nan, true) \
         .. low(0.5, false) .. high(0.5, false) .. low(2.0, false) .. high(2.0, false)";
    let l = listing(src);
    assert!(
        emits(proto(&l, "low"), "JLTF"),
        "`x < 1.0` is not the comparison written:{NL}{l}"
    );
    assert!(
        !emits(proto(&l, "low"), "JGEF"),
        "`x < 1.0` became its opposite, which a NaN tells apart:{NL}{l}"
    );
    must_agree(src);
}

#[test]
fn an_or_whose_right_side_is_a_constant_test_fuses_it() {
    // `benchmarks/sau/wordfreq.sau`'s scan, which is what asked for the
    // split: a flag, or a character against a literal. The flag is tested
    // where it is, and the character by `JEQK` — as a value the pair was
    // `MOVE` `TEST` `JMP` `LOADK` `EQV` `TEST` `JMP`.
    let src = "local doc: string = \"ab cd e\"\n\
         local n: integer = String.len(doc)\n\
         local words: integer = 0\n\
         local start: integer = 1\n\
         local i: integer = 1\n\
         while i <= n + 1 do\n\
         \x20 local atEnd: boolean = i > n\n\
         \x20 if atEnd or String.sub(doc, i, i) == \" \" then\n\
         \x20   if i > start then\n\
         \x20     words = words + 1\n\
         \x20   end\n\
         \x20   start = i + 1\n\
         \x20 end\n\
         \x20 i = i + 1\n\
         end\n\
         words";
    let l = listing(src);
    assert!(emits(&l, "JEQK"), "the literal test did not fuse:{NL}{l}");
    assert!(!emits(&l, "EQV"), "a boolean is still materialised:{NL}{l}");
    assert!(!emits(&l, "TESTSET"), "the `or` is still a value:{NL}{l}");
    must_agree(src);
}

#[test]
fn ands_and_ors_nest_in_branch_position() {
    // Each shape over all eight inputs, as a row of 1s and 0s. A label
    // patched to the wrong place shows as one input of one shape taking
    // the other branch: an `and` inside an `or` sends its false jumps to
    // the next disjunct and not out of the condition, and an `or` inside
    // an `and` sends its true jumps to the next conjunct and not to the
    // body.
    must_agree(
        "fn bit(v: boolean) -> string\n\
         \x20 if v then\n\
         \x20   return \"1\"\n\
         \x20 end\n\
         \x20 return \"0\"\n\
         end\n\
         fn row(a: boolean, b: boolean, c: boolean) -> string\n\
         \x20 local out: string = \"\"\n\
         \x20 if (a and b) or c then out = out .. \"1\" else out = out .. \"0\" end\n\
         \x20 if a or (b and c) then out = out .. \"1\" else out = out .. \"0\" end\n\
         \x20 if (a or b) and c then out = out .. \"1\" else out = out .. \"0\" end\n\
         \x20 if a and (b or c) then out = out .. \"1\" else out = out .. \"0\" end\n\
         \x20 if a or b or c then out = out .. \"1\" else out = out .. \"0\" end\n\
         \x20 return out\n\
         end\n\
         local all: string = \"\"\n\
         for i: integer = 0, 1 do\n\
         \x20 for j: integer = 0, 1 do\n\
         \x20   for k: integer = 0, 1 do\n\
         \x20     local a: boolean = i == 1\n\
         \x20     local b: boolean = j == 1\n\
         \x20     local c: boolean = k == 1\n\
         \x20     all = all .. bit(a) .. bit(b) .. bit(c) .. \"=\" .. row(a, b, c) .. \" \"\n\
         \x20   end\n\
         \x20 end\n\
         end\n\
         all",
    );
}

#[test]
fn an_or_in_a_while_condition_and_a_guard_still_leaves_them() {
    // The two other places a condition is compiled: a `while`, which
    // patches the false jumps after its back edge, and a `match` guard,
    // whose false jumps go to the next arm.
    must_agree(
        "local i: integer = 0\n\
         local j: integer = 0\n\
         while i < 3 or j < 5 do\n\
         \x20 i = i + 1\n\
         \x20 j = j + 2\n\
         end\n\
         enum Shape\n\
         \x20 Line(n: integer)\n\
         end\n\
         fn kind(s: Shape) -> string\n\
         \x20 return match s\n\
         \x20   case Shape.Line(n) when n < 0 or n > 9 then \"out\"\n\
         \x20   case _ then \"in\"\n\
         \x20 end\n\
         end\n\
         i .. \"/\" .. j .. \"/\" .. kind(Shape.Line(-1)) .. kind(Shape.Line(5)) .. kind(Shape.Line(10))",
    );
}

#[test]
fn a_tested_local_is_read_where_it_is() {
    // `if hit then` copied `hit` into a temporary to test it. The `TEST`
    // reads the register the comparison wrote: no `MOVE` between them.
    let src = "fn less(a: integer, b: integer) -> integer\n\
         \x20 local hit: boolean = a < b\n\
         \x20 if hit then\n\
         \x20   return 1\n\
         \x20 end\n\
         \x20 return 0\n\
         end\n\
         less(1, 2) .. \"\" .. less(2, 1)";
    let l = listing(src);
    let ops: Vec<&str> = proto(&l, "less")
        .lines()
        .filter_map(|line| line.split_whitespace().nth(1))
        .collect();
    let at = ops
        .iter()
        .position(|op| *op == "LTI")
        .unwrap_or_else(|| panic!("no `LTI`:{NL}{l}"));
    assert_eq!(
        ops[at + 1],
        "TEST",
        "the flag is not tested where the comparison put it:{NL}{l}"
    );
    must_agree(src);
}

#[test]
fn a_table_insert_statement_is_an_append() {
    // `Table.insert(t, v)` with nothing wanted back is the push itself.
    // The call it replaces allocated a list of one `nil` per element.
    let src = "local t: integer[] = {}\n\
         for i: integer = 1, 5 do\n\
         \x20 Table.insert(t, i * i)\n\
         end\n\
         #t .. \"/\" .. t[1]! .. \"/\" .. t[5]!";
    let l = listing(src);
    assert!(emits(&l, "APPEND"), "the insert is still a call:{NL}{l}");
    assert!(!emits(&l, "CALLNAT"), "something is still called:{NL}{l}");
    must_agree(src);
}

#[test]
fn a_table_insert_that_is_not_a_plain_append_stays_a_call() {
    // A position makes it an insert; a table the compiler has not proved
    // one leaves the call to report what it was given.
    for src in [
        "local t: integer[] = {1, 2}\n\
         Table.insert(t, 9, 1)\n\
         t[1]! .. \"/\" .. #t",
        "local t: any = {1, 2}\n\
         Table.insert(t, 9)\n\
         #(t as integer[])",
    ] {
        let l = listing(src);
        assert!(!emits(&l, "APPEND"), "this is not a plain append:{NL}{l}");
        assert!(emits(&l, "CALLNAT"), "the call is gone:{NL}{l}");
        must_agree(src);
    }
}

#[test]
fn an_append_reads_its_table_before_its_value_is_worked_out() {
    // A call's arguments are evaluated left to right, so the table is the
    // one `t` names *before* `swap()` runs, and `swap` pointing `t` at
    // another table does not move the push. The value here is a call, so
    // the table is copied to a temporary first and not read in place.
    must_agree(
        "local a: integer[] = {}\n\
         local b: integer[] = {}\n\
         local t: integer[] = a\n\
         fn swap() -> integer\n\
         \x20 t = b\n\
         \x20 return 7\n\
         end\n\
         Table.insert(t, swap())\n\
         #a .. \"/\" .. #b",
    );
}

#[test]
fn an_unwrap_of_a_local_gives_what_it_holds_or_stops() {
    // `x!` on a local tests it where it is and copies it by its kind. An
    // integer, a float, a boolean, a string and a table each come through
    // as themselves, the table as the same table and not a copy of it;
    // the local is left holding what it held; and `nil` stops the program
    // at the `!`.
    let src = "fn pick(n: integer) -> integer?\n\
         \x20 if n > 0 then\n\
         \x20   return n\n\
         \x20 end\n\
         \x20 return nil\n\
         end\n\
         local i: integer? = pick(41)\n\
         local f: float? = 2.5\n\
         local b: boolean? = false\n\
         local s: string? = \"text\"\n\
         local t: integer[]? = {1, 2}\n\
         local same: integer[] = t!\n\
         Table.insert(same, 3)\n\
         local once: integer = i! + 1\n\
         local twice: integer = i! + i!\n\
         once .. \"/\" .. twice .. \"/\" .. f! .. \"/\" .. tostring(b!) .. \"/\" .. s! .. s! \
         .. \"/\" .. #t! .. \"/\" .. pick(7)!";
    let l = listing(src);
    assert!(emits(&l, "UNWRAPNIL"), "nothing is unwrapped:{NL}{l}");
    must_agree(src);

    let stops = "fn pick(n: integer) -> integer?\n\
         \x20 if n > 0 then\n\
         \x20   return n\n\
         \x20 end\n\
         \x20 return nil\n\
         end\n\
         local i: integer? = pick(0)\n\
         i! + 1";
    assert!(emits(&listing(stops), "UNWRAPNIL"));
    must_agree(stops);
}

#[test]
fn the_bytes_functions_a_scanner_calls_answer_as_before() {
    // `Bytes.byte`, `Bytes.len`, `Bytes.indexOf` and `Bytes.sub` through
    // the VM's call of them: a frame scanner in small, with a byte past
    // the end, a search that finds nothing, one from past the end, and
    // a slice counted from the back.
    must_agree(
        "local buf: bytes = Bytes.fromString(\"FRab-FRcd-FRef-\")\n\
         local mark: bytes = Bytes.fromString(\"FR\")\n\
         local sum: integer = 0\n\
         for i: integer = 1, Bytes.len(buf) + 2 do\n\
         \x20 sum = sum + (Bytes.byte(buf, i) ?? 255)\n\
         end\n\
         local frames: string = \"\"\n\
         local at: integer? = Bytes.indexOf(buf, mark, 1)\n\
         while at != nil do\n\
         \x20 frames = frames .. at! .. \":\" .. Bytes.toHex(Bytes.sub(buf, at! + 2, at! + 3)) .. \" \"\n\
         \x20 at = Bytes.indexOf(buf, mark, at! + 1)\n\
         end\n\
         local none: integer? = Bytes.indexOf(buf, Bytes.fromString(\"zz\"), 1)\n\
         local past: integer? = Bytes.indexOf(buf, mark, 99)\n\
         sum .. \"/\" .. frames .. \"/\" .. (none ?? -1) .. \"/\" .. (past ?? -1) \
         .. \"/\" .. Bytes.toHex(Bytes.sub(buf, -3, -1)) .. \"/\" .. Bytes.len(Bytes.sub(buf, 9, 2))",
    );
}

#[test]
fn a_natives_result_lands_as_the_kind_it_is() {
    // The three string functions with a shorter way in, and what each can
    // answer: an integer, a string of one character, a longer one, the
    // empty one, and `nil`. Each result is stored by its kind.
    must_agree(
        "local s: string = \"hello\"\n\
         local none: integer? = String.byte(s, 9)\n\
         String.len(s) .. \"/\" .. String.sub(s, 2, 2) .. \"/\" .. String.sub(s, 2, 4) \
         .. \"/\" .. String.sub(s, 4, 2) .. \"/\" .. String.sub(s, -3, -1) \
         .. \"/\" .. (String.byte(s, 1) ?? 0) .. \"/\" .. (none ?? -1) \
         .. \"/\" .. String.len(\"\u{e9}t\u{e9}\") .. \"/\" .. String.sub(\"\u{e9}t\u{e9}\", 2, 3)",
    );
}

#[test]
fn a_nil_comparison_feeding_an_if_becomes_a_nil_branch() {
    // `nil` has no numeric kind, so neither side of `x != nil` reaches the
    // fused numeric branches, and `constant_compare_jump` takes `==` only.
    // `!=` therefore materialised a boolean: `EQV` + `NOT` + `TEST` + `JMP`,
    // four words to ask whether a register holds nil. `--profile-bytecode`
    // on `nullsafe` counted `EQV`, `NOT` and `TEST` at 216,000 each of
    // 5,088,042 instructions — about an eighth of the program, all of it
    // one `!= nil`.
    for (op, want) in [("==", "JNIL"), ("!=", "JNOTNIL")] {
        let src = format!(
            "local x: integer? = 3{NL}local r: integer = 0{NL}\
             if x {op} nil then{NL} r = 1{NL}end{NL}r"
        );
        let l = listing(&src);
        assert!(emits(&l, want), "`{op} nil` did not fuse to {want}:{NL}{l}");
        assert!(
            !emits(&l, "EQV"),
            "`{op} nil` still materialises a boolean:{NL}{l}"
        );
        assert!(!emits(&l, "NOT"), "`{op} nil` still negates:{NL}{l}");
        assert!(!emits(&l, "TEST"), "`{op} nil` still tests:{NL}{l}");
        must_agree(&src);
    }
}

#[test]
fn a_nil_comparison_folds_from_either_side() {
    // `==` and `!=` commute, so the literal folds whichever side it is on
    // and there is no mirrored opcode.
    let src = format!(
        "local x: integer? = 3{NL}local r: integer = 0{NL}\
         if nil != x then{NL} r = 1{NL}end{NL}r"
    );
    let l = listing(&src);
    assert!(
        emits(&l, "JNOTNIL"),
        "a literal on the left did not fold:{NL}{l}"
    );
    must_agree(&src);
}

/// Two classes and a nullable link between them — the fixture the field
/// force-unwrap tests below walk.
const LINKED: &str = "class Leaf\n\
\x20 v: integer?\n\
\x20 fn init(v: integer?)\n    self.v = v\n  end\n\
end\n\
class Node\n\
\x20 next: Leaf?\n\
\x20 label: string? = \"tail\"\n\
\x20 fn init(n: Leaf?)\n    self.next = n\n  end\n\
end\n";

#[test]
fn a_force_unwrapped_field_read_fuses() {
    // `GETF` + `UNWRAPNIL` collapses to `GETFU`. The saving is not the
    // dispatch but the copy: `UNWRAPNIL` cloned the value out of one
    // register and into another, which for an instance is a reference-count
    // increment on the way in and a decrement on the old occupant's way
    // out. `--profile-bytecode` on `nullsafe` counted `GETF UNWRAPNIL` as
    // the **top adjacent pair**, 288,000 of 5,088,042 instructions.
    //
    // One link at a time: two or more in a row are one `GETPATH` instead,
    // which `a_chain_of_field_reads_is_one_getpath` covers.
    let src =
        format!("{LINKED}local n: Node = Node(Leaf(42)){NL}local leaf: Leaf = n.next!{NL}leaf.v!");
    let l = listing(&src);
    assert!(emits(&l, "GETFU"), "the field unwrap did not fuse:{NL}{l}");
    assert!(
        !emits(&l, "UNWRAPNIL"),
        "the separate unwrap is still emitted:{NL}{l}"
    );
    must_agree(&src);
}

#[test]
fn a_force_unwrapped_static_read_keeps_the_separate_unwrap() {
    // Only the instance-**field** form fuses. A static read reaches its
    // member through `GETSTAT`, which has no unwrapping form and no
    // measured pair asking for one, so it keeps `UNWRAPNIL` — and this is
    // the assertion that fails if `member_read` ever starts reporting a
    // fusion it did not perform, which would drop the nil test entirely.
    let src = format!("class Holder{NL}\x20 static total: integer? = 99{NL}end{NL}Holder.total!");
    let l = listing(&src);
    assert!(emits(&l, "GETSTAT"), "expected a static read:{NL}{l}");
    assert!(
        emits(&l, "UNWRAPNIL"),
        "a static read must keep its own unwrap:{NL}{l}"
    );
    assert!(
        !emits(&l, "GETFU"),
        "a static read must not fuse as a field:{NL}{l}"
    );
    must_agree(&src);
}

/// A generic class, a subclass of it, and an interface over it — every
/// shape whose receiver the type table records as `Type::Generic`.
const GENERIC: &str = r#"
interface Holder<T>
  fn get() -> T
end

class Box<T> implements Holder<T>
  item: T
  count: integer

  fn init(v: T)
    self.item = v
    self.count = 0
  end

  fn get() -> T
    self.count = self.count + 1
    return self.item
  end

  fn put(v: T)
    self.item = v
  end
end

class Tagged<T> extends Box<T>
  fn init(v: T)
    self.super(v)
  end

  fn get() -> T
    self.count = self.count + 10
    return self.item
  end
end
"#;

#[test]
fn a_generic_receiver_dispatches_through_the_vtable() {
    // `Box<integer>` used to prove no class at all: the compiler only
    // recognised a receiver typed `Type::Named`, so every method call on an
    // instance of a generic class was a `CALLMX` — a name probe and a
    // re-entrant call — and every field access a `GETFX`. That was a
    // quarter of the `generic` benchmark. Type arguments are erased before
    // layouts are built, so the head name is the layout, and the call is
    // the same `CALLM` a non-generic class gets.
    let src = format!(
        r#"{GENERIC}
local b: Box<integer> = Box(5)
b.put(b.get() + 1)
b.item = b.item * 10
b.count + b.item"#
    );
    let l = listing(&src);
    assert!(
        emits(&l, "CALLM"),
        "the method call is not a vtable call:{NL}{l}"
    );
    assert!(
        emits(&l, "GETF"),
        "the field read is not a slot read:{NL}{l}"
    );
    assert!(
        emits(&l, "SETF"),
        "the field write is not a slot write:{NL}{l}"
    );
    for dynamic in ["CALLMX", "GETFX", "SETFX"] {
        assert!(
            !emits(&l, dynamic),
            "a generic receiver still took the dynamic path ({dynamic}):{NL}{l}"
        );
    }
    must_agree(&src);
}

#[test]
fn a_generic_subclass_still_dispatches_virtually() {
    // The vtable call has to land on the *override* when the static type
    // is the generic parent and the instance is the generic subclass — the
    // prefix invariant (§8.3) is what makes the parent's slot correct, and
    // erasure is what makes it the same slot for every `T`.
    let src = format!(
        r#"{GENERIC}
local t: Tagged<integer> = Tagged(3)
local b: Box<integer> = t
local first: integer = b.get()
first * 100 + b.count"#
    );
    assert!(!emits(&listing(&src), "CALLMX"));
    must_agree(&src);
}

#[test]
fn a_generic_interface_receiver_dispatches_through_the_itable() {
    let src = format!(
        r#"{GENERIC}
local h: Holder<string> = Box("seven")
h.get()"#
    );
    let l = listing(&src);
    assert!(
        emits(&l, "CALLIF"),
        "the interface call is not an itable call:{NL}{l}"
    );
    assert!(
        !emits(&l, "CALLMX"),
        "the interface call went dynamic:{NL}{l}"
    );
    must_agree(&src);
}

#[test]
fn a_chain_of_field_reads_is_one_getpath() {
    // `nullsafe`'s three hot expressions: a safe chain, a safe chain into a
    // table, and an unwrapping chain. Each used to be a `GETF` per link,
    // with a `JNOTNIL`/`JMP`/`JMP`/`LOADNIL` diamond around every `?.`.
    let src = "class Inner\n  v: integer?\n  fn init(v: integer?)\n    self.v = v\n  end\nend\n\
class Mid\n  inner: Inner?\n  tags: table<integer>?\n  fn init(inner: Inner?, tags: table<integer>?)\n    self.inner = inner\n    self.tags = tags\n  end\nend\n\
class Outer\n  mid: Mid?\n  fn init(mid: Mid?)\n    self.mid = mid\n  end\n\
\x20 fn a() -> integer\n    return self.mid?.inner?.v ?? -1\n  end\n\
\x20 fn b() -> integer\n    return self.mid?.tags?[1] ?? 0\n  end\n\
\x20 fn c() -> integer\n    return self.mid!.inner!.v!\n  end\nend\n";
    let l = listing(src);
    for f in ["Outer.a", "Outer.b", "Outer.c"] {
        let body = proto(&l, f);
        assert!(
            emits(body, "GETPATH"),
            "{f} reads its chain link by link:{NL}{body}"
        );
        for gone in ["GETF", "GETFU", "JMP", "LOADNIL", "NEGI"] {
            assert!(!emits(body, gone), "{f} still emits {gone}:{NL}{body}");
        }
    }
    // The fallback is one load the test skips, not a jump around it.
    assert!(proto(&l, "Outer.a").contains("-1"), "`-1` was not folded");
}

#[test]
fn a_match_arm_reads_its_payload_fields_directly() {
    let src = "enum Event\n  Click(x: integer, y: integer),\n  Key(code: integer)\nend\n\
fn handle(e: Event) -> integer\n  return match e\n    case Event.Click(x, y) then x + y\n    case Event.Key(c) when c > 100 then c\n    case Event.Key(c) then 0\n  end\nend\n";
    let l = listing(src);
    let body = proto(&l, "handle");
    assert!(
        emits(body, "GETPAY"),
        "payload fields are not read directly:{NL}{body}"
    );
    for gone in ["UNWRAP", "GETARR", "TEST", "LTI"] {
        assert!(
            !emits(body, gone),
            "the match still emits {gone}:{NL}{body}"
        );
    }
    // The parameter is matched where it is, not copied first.
    assert!(
        !body.lines().any(|l| {
            let w: Vec<&str> = l.split_whitespace().collect();
            w.get(1) == Some(&"MOVE") && w.get(3) == Some(&"0")
        }),
        "the scrutinee was copied:{NL}{body}"
    );
}

#[test]
fn a_tiny_lambda_through_a_local_is_compiled_in_place() {
    let src = "fn run() -> integer\n  local add: fn(integer, integer) -> integer = (a, b) => a + b\n  local s: integer = 0\n  for i: integer = 1, 10 do\n    s = add(s, i)\n  end\n  local g: fn(integer) -> integer = fn(a: integer) -> integer\n    return a\n  end\n  local r: integer = g(s)\n  return r\nend\n";
    let l = listing(src);
    let body = proto(&l, "run");
    assert!(
        emits(body, "CALLK"),
        "`g` is not called as its proto:{NL}{body}"
    );
    assert!(
        !emits(body, "CALL"),
        "a lambda local is still called as a value:{NL}{body}"
    );
    assert_eq!(
        body.lines()
            .filter(|l| l.split_whitespace().nth(1) == Some("CALLK"))
            .count(),
        1,
        "`add` was called rather than inlined:{NL}{body}"
    );
}

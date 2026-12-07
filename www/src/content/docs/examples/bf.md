---
title: "Brainfuck Interpreter"
description: "An interpreter for another language, with a prompt: type a program and it runs, on a tape kept from one line to the next. With a file name it runs the file."
sidebar:
  order: 7
  badge:
    text: "Intermediate"
    variant: note
---

<!-- Generated from examples/bf by `npm run sync-docs`. Edit the example, not this file. -->

An interpreter for another language, with a prompt: type a program and it runs, on a tape kept from one line to the next. With a file name it runs the file.

[Browse this example on GitHub](https://github.com/lauriszz123/saule-examples/tree/main/bf)

## Run it

```sh
git clone https://github.com/lauriszz123/saule-examples.git
cd saule-examples/bf
saule run
```

Then type at the prompt. `help` lists what it understands.

## A session

```text
BRAINFUCK  (type help)
bf> help
  Type Brainfuck and it runs:  + - < > . , [ ]
  The tape is kept from one line to the next.
  hello          run a hello world
  load <file>    run a file: try `load test.bf`
  tape           the cells around the pointer
  reset          clear the tape
  quit           leave
bf> +++
0 0 0 0 [3] 0 0 0 0
bf> tape
0 0 0 0 [3] 0 0 0 0
bf> >++++[<++++++++>-]<.
#
0 0 0 0 [35] 0 0 0 0
bf> tape
0 0 0 0 [35] 0 0 0 0
bf> reset
0 0 0 0 [0] 0 0 0 0
bf> ++[>++<
…
```

## What it shows

- An enum of instructions, some with data: `Add(by)`, `JumpIfZero(target)`
- A constructor that can fail, by throwing a `BfError`, which extends `Error`
- A nested `match`, on a pair of values
- Private methods: `local fn`
- A sparse table: a cell that was never written reads as 0 through `??`

## The source

In reading order. `src/main.sau` is last: it is the prompt, and the program is in the files before it.

### `src/program.sau`

```saule title="src/program.sau"
-- Turning Brainfuck source into instructions.
--
-- The eight commands are read once, up front. Runs of `+ -` and of `< >`
-- become one instruction with a count, and each bracket learns where its
-- partner is, so running a program is a flat loop with nothing to search
-- for.

-- What is wrong with a program, or with running it. An `Error` like any
-- other that is thrown; a class of its own so the prompt can catch it.
export class BfError extends Error
end

export enum Op
  Add(by: integer),
  Move(by: integer),
  Print,
  Read,
  JumpIfZero(target: integer),
  JumpIfNonZero(target: integer)
end

export class Program
  ops: Op[]

  -- Throws a `BfError` for a bracket with no partner, naming the column.
  fn init(source: string)
    self.ops = {}
    local open: integer[] = {}
    local columns: integer[] = {}

    for ch, col in String.iter(source) do
      match ch
        case "+" then self.push(Op.Add(1))
        case "-" then self.push(Op.Add(-1))
        case ">" then self.push(Op.Move(1))
        case "<" then self.push(Op.Move(-1))
        case "." then Table.insert(self.ops, Op.Print)
        case "," then Table.insert(self.ops, Op.Read)

        case "[" then

          -- Where it jumps to is not known yet: filled in at the `]`.
          Table.insert(self.ops, Op.JumpIfZero(0))
          Table.insert(open, #self.ops)
          Table.insert(columns, col)

        case "]" then
          local partner: integer? = Table.remove(open)
          Table.remove(columns)
          if partner == nil then
            throw BfError("the `]` at column " .. col .. " has no `[`")
          end
          Table.insert(self.ops, Op.JumpIfNonZero(partner))
          self.ops[partner] = Op.JumpIfZero(#self.ops)

        -- Anything else is a comment.
        case _ then nil
      end
    end

    if #columns > 0 then
      throw BfError("the `[` at column " .. columns[#columns] .. " is never closed")
    end
  end

  -- Add an instruction, merging it into the one before when both are the
  -- same kind: `+++` is one `Add(3)`.
  local fn push(op: Op)
    local last: Op? = self.ops[#self.ops]
    if last != nil then
      local merged: Op? = Program.merge(last, op)
      if merged != nil then
        self.ops[#self.ops] = merged
        return
      end
    end
    Table.insert(self.ops, op)
  end

  -- A `match` on a pair: both have to be the same variant to merge.
  static fn merge(a: Op, b: Op) -> Op?
    return match a
      case Op.Add(x) then match b
        case Op.Add(y) then Op.Add(x + y)
        case _ then nil
      end
      case Op.Move(x) then match b
        case Op.Move(y) then Op.Move(x + y)
        case _ then nil
      end
      case _ then nil
    end
  end
end
```

### `src/machine.sau`

```saule title="src/machine.sau"
from "program" import Program, Op, BfError

-- The tape and the pointer. They outlive a program: at the prompt, each
-- line carries on from where the last one left the machine.
export class Machine
  pointer: integer = 0
  steps: integer = 0
  local tape: table<integer, integer>
  local pending: string = ""
  local at: integer = 1

  fn init()
    self.tape = {}
  end

  fn reset()
    self.tape = {}
    self.pointer = 0
    self.steps = 0
  end

  -- A cell nobody has written reads as 0: the tape is a map with only the
  -- cells that were touched in it.
  fn cell(i: integer) -> integer
    return self.tape[i] ?? 0
  end

  -- Run a program, writing what it prints as it goes. Stops with a
  -- `BfError` after `limit` instructions, so a loop that never ends gives
  -- the prompt back.
  fn run(program: Program, limit: integer = 5000000)
    local ops: Op[] = program.ops
    local ip: integer = 1
    local count: integer = #ops
    local budget: integer = limit

    while ip <= count do
      budget -= 1
      if budget < 0 then
        throw BfError("still running after " .. limit .. " steps, so it was stopped")
      end

      match ops[ip]
        case Op.Add(by) then
          -- `%` keeps the sign of the left side, so -1 % 256 is -1. Adding
          -- 256 first makes it a cell value again.
          self.tape[self.pointer] = ((self.cell(self.pointer) + by) % 256 + 256) % 256

        case Op.Move(by) then
          self.pointer += by
        case Op.Print then Io.write(String.char(self.cell(self.pointer)))
        case Op.Read then
          self.tape[self.pointer] = self.readByte()

        case Op.JumpIfZero(target) then
          if self.cell(self.pointer) == 0 then
            ip = target
          end

        case Op.JumpIfNonZero(target) then
          if self.cell(self.pointer) != 0 then
            ip = target
          end
      end

      ip += 1
    end

    self.steps += limit - budget
  end

  -- `,` takes one byte of what was typed. Input comes a line at a time and
  -- is handed out a byte at a time; when there is no more, `,` reads 0.
  local fn readByte() -> integer
    if self.at > #self.pending then
      local line: string? = Io.read("L")
      if line == nil then
        return 0
      end
      self.pending = line
      self.at = 1
    end

    local byte: integer = String.byte(self.pending, self.at) ?? 0
    self.at += 1
    return byte
  end

  -- The cells around the pointer, with the pointer's own in brackets.
  fn show(span: integer = 4) -> string
    local cells: string[] = {}
    for i: integer = self.pointer - span, self.pointer + span do
      if i == self.pointer then
        Table.insert(cells, "[" .. self.cell(i) .. "]")
      else
        Table.insert(cells, tostring(self.cell(i)))
      end
    end
    return String.join(" ", cells)
  end
end
```

### `src/main.sau`

```saule title="src/main.sau"
from "program" import Program, BfError
from "machine" import Machine

class Main
  static local hello: string = "++++++++[>++++[>++>+++>+++>+<<<<-]>+>+>->>+[<]<-]>>.>---.+++++++..+++.>>.<-.<.+++.------.--------.>>+.>++."

  static fn ask(prompt: string) -> string?
    Io.write(prompt)
    local line: string? = Io.read("l")
    if line == nil then
      println("")
    end
    return line
  end

  static fn help()
    println("  Type Brainfuck and it runs:  + - < > . , [ ]")
    println("  The tape is kept from one line to the next.")
    println("  hello          run a hello world")
    println("  load <file>    run a file: try `load test.bf`")
    println("  tape           the cells around the pointer")
    println("  reset          clear the tape")
    println("  quit           leave")
  end

  -- Compile and run, and report what goes wrong instead of ending.
  static fn run(machine: Machine, source: string)
    try
      machine.run(Program(source))
    catch e: BfError
      println("error: " .. e.message)
    end
  end

  static fn read(path: string) -> string?
    local file: File? = Io.open(path, IoMode.Read)
    if file == nil then
      return nil
    end
    local source: string? = file.read("a")
    file.close()
    return source
  end

  static fn prompt()
    println("BRAINFUCK  (type help)")

    local machine = Machine()

    while true do
      local typed: string? = Main.ask("bf> ")
      if typed == nil then
        break
      end

      local line: string = String.trim(typed)
      local words: string[] = String.split(line, " ")

      match words[1] ?? ""
        case "" then
          continue
        case "quit" then
          break
        case "exit" then
          break
        case "help" then Main.help()
        case "tape" then println(machine.show())

        case "reset" then
          machine.reset()
          println(machine.show())

        case "hello" then
          Main.run(machine, Main.hello)
          println("")

        case "load" then
          local path: string = words[2] ?? ""
          local source: string? = Main.read(path)
          if source == nil then
            println("Cannot read \"" .. path .. "\".")
          else
            Main.run(machine, source)
            println("")
          end

        case _ then
          Main.run(machine, line)

          -- Whatever the program printed has no newline of its own.

          if String.contains(line, ".") then
            println("")
          end
          println(machine.show())
      end
    end
  end

  static fn main()
    local args: string[] = Os.args()
    local path: string? = args[1]

    -- With a file name, run it and stop. With none, open the prompt.
    if path == nil then
      Main.prompt()
      return
    end

    local source: string? = Main.read(path)
    if source == nil then
      println("Cannot read \"" .. path .. "\".")
      Os.exit(1)
    else
      Main.run(Machine(), source)
    end
  end
end
```

### `saule.config`

```
name: "bf"
version: "0.1.0"
entry: "src/main.sau"
src_dirs: ["src"]
min_saule_version: "26.35"
```

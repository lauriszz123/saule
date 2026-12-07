---
title: "Calculator"
description: "Arithmetic with the usual precedence, variables and functions, at a prompt. A lexer, a recursive-descent parser and an evaluator, and a mistake in a line is an error message, not the end of the program."
sidebar:
  order: 4
  badge:
    text: "Intermediate"
    variant: note
---

<!-- Generated from examples/calculator by `npm run sync-docs`. Edit the example, not this file. -->

Arithmetic with the usual precedence, variables and functions, at a prompt. A lexer, a recursive-descent parser and an evaluator, and a mistake in a line is an error message, not the end of the program.

[Browse this example on GitHub](https://github.com/lauriszz123/saule-examples/tree/main/calculator)

## Run it

```sh
git clone https://github.com/lauriszz123/saule-examples.git
cd saule-examples/calculator
saule run
```

Then type at the prompt. `help` lists what it understands.

## A session

```text
CALCULATOR  (type help)
> help
  2 + 3 * 4          arithmetic: + - * / % ^ and ( )
  x = sqrt(2)        a variable, used in later lines
  ans * 2            `ans` is the last answer
  sqrt abs sin cos tan ln floor ceil round min max
  vars               list the variables
  quit               leave
> 2 + 3 * 4
= 14
> (2 + 3) * 4
= 20
> 2 ^ 3 ^ 2
= 512
> -ans / 64
= -8
> r = 2.5
= 2.5
> area = pi * r ^ 2
= 19.634954
> sqrt(area / pi)
= 2.5
> max(3, 9, 4) % 4
= 1
> 1 / 3
= 0.333333
> 10 / (5 - 5)
error: division by zero
> 2 +
error: the expression stops too soon
> hypot(3, 4)
error: there is no function "hypot"
> width * 2
error: "width" has no value yet
> pi = 3
error: "pi" is a constant
> (1 + 2
error: a "(" is never closed
> vars
  ans = 0.333333
  area = 19.634954
  e = 2.718282
  pi = 3.141593
  r = 2.5
…
```

## What it shows

- A recursive enum: an expression is a tree of `Expr`
- `match` that takes a value apart and must cover every case
- An error of the program's own: `class CalcError extends Error`, thrown and caught by its name
- A checked cast out of a string: `text as float` is `nil` when it is not a number
- A table read that may find nothing, kept as a `float?` and dealt with

## The source

In reading order. `src/main.sau` is last: it is the prompt, and the program is in the files before it.

### `src/errors.sau`

```saule title="src/errors.sau"
-- What goes wrong in a calculation.
--
-- It extends `Error`, as everything that is thrown does, and adds nothing:
-- the message and the constructor are `Error`'s. Being a class of its own
-- is the point. The prompt catches exactly this, and a mistake in the
-- calculator itself is not mistaken for a mistake in what was typed.
export class CalcError extends Error
end
```

### `src/lexer.sau`

```saule title="src/lexer.sau"
from "errors" import CalcError

-- The pieces a line is cut into. A variant carries what it needs and no
-- more: a number has a value, a parenthesis has nothing.
export enum Token
  Num(value: float),
  Name(text: string),
  Op(symbol: string),
  LParen,
  RParen,
  Comma,
  Equals,
  End
end

export class Lexer
  static fn isDigit(c: string) -> boolean
    return String.match(c, "^[%d.]$") != nil
  end

  static fn isLetter(c: string) -> boolean
    return String.match(c, "^[%a_]$") != nil
  end

  -- Cut `line` into tokens, ending in `Token.End`.
  static fn tokens(line: string) -> Token[]
    local out: Token[] = {}
    local i: integer = 1
    local n: integer = #line

    while i <= n do
      local c: string = String.sub(line, i, i)

      if c == " " or c == "\t" then
        i += 1
      elseif Lexer.isDigit(c) then
        local start: integer = i
        while i <= n and Lexer.isDigit(String.sub(line, i, i)) do
          i += 1
        end
        local text: string = String.sub(line, start, i - 1)
        -- A cast out of a string is checked: `nil` when it is not a number.
        local value: float? = text as float
        if value == nil then
          throw CalcError("\"" .. text .. "\" is not a number")
        end
        Table.insert(out, Token.Num(value))
      elseif Lexer.isLetter(c) then
        local start: integer = i
        while i <= n and String.match(String.sub(line, i, i), "^[%w_]$") != nil do
          i += 1
        end
        Table.insert(out, Token.Name(String.sub(line, start, i - 1)))
      else
        Table.insert(out, Lexer.symbol(c))
        i += 1
      end
    end

    Table.insert(out, Token.End)
    return out
  end

  static fn symbol(c: string) -> Token
    match c
      case "(" then
        return Token.LParen
      case ")" then
        return Token.RParen
      case "," then
        return Token.Comma
      case "=" then
        return Token.Equals
      case _ then
        if String.contains("+-*/%^", c) then
          return Token.Op(c)
        end
        throw CalcError("unexpected \"" .. c .. "\"")
    end
    return Token.End
  end
end
```

### `src/parser.sau`

```saule title="src/parser.sau"
from "errors" import CalcError
from "lexer" import Token, Lexer

-- An expression, as a tree. The enum is recursive: a `Bin` holds two more
-- expressions, and a `Call` a table of them.
export enum Expr
  Num(value: float),
  Var(name: string),
  Neg(inner: Expr),
  Bin(op: string, left: Expr, right: Expr),
  Call(name: string, args: Expr[])
end

-- A line is either an expression or `name = expression`.
export enum Statement
  Show(expr: Expr),
  Assign(name: string, expr: Expr)
end

-- Recursive descent, one method per level of precedence:
--
--   sum     = product (("+" | "-") product)*
--   product = unary (("*" | "/" | "%") unary)*
--   unary   = "-" unary | power
--   power   = primary ("^" unary)?
--   primary = number | name | name "(" args ")" | "(" sum ")"
export class Parser
  local tokens: Token[]
  local at: integer = 1

  fn init(line: string)
    self.tokens = Lexer.tokens(line)
  end

  fn peek() -> Token
    return self.tokens[self.at] ?? Token.End
  end

  fn next() -> Token
    local token: Token = self.peek()
    self.at += 1
    return token
  end

  -- Whether the next token is the operator `symbol`; consumed if it is.
  fn takeOp(symbol: string) -> boolean
    match self.peek()
      case Token.Op(s) when s == symbol then
        self.at += 1
        return true
      case _ then
        return false
    end
    return false
  end

  fn statement() -> Statement
    -- `name =` at the start of the line is an assignment.
    local first: Token = self.tokens[1] ?? Token.End
    local second: Token = self.tokens[2] ?? Token.End

    local stmt: Statement = match first
      case Token.Name(name) when second == Token.Equals then self.assignment(name)
      case _ then Statement.Show(self.sum())
    end

    match self.peek()
      case Token.End then
        return stmt
      case Token.RParen then
        throw CalcError("there is a \")\" with no \"(\"")
      case _ then
        throw CalcError("that does not read as one expression")
    end
    return stmt
  end

  fn assignment(name: string) -> Statement
    self.at = 3
    return Statement.Assign(name, self.sum())
  end

  fn sum() -> Expr
    local left: Expr = self.product()
    while true do
      if self.takeOp("+") then
        left = Expr.Bin("+", left, self.product())
      elseif self.takeOp("-") then
        left = Expr.Bin("-", left, self.product())
      else
        return left
      end
    end
    return left
  end

  fn product() -> Expr
    local left: Expr = self.unary()
    while true do
      if self.takeOp("*") then
        left = Expr.Bin("*", left, self.unary())
      elseif self.takeOp("/") then
        left = Expr.Bin("/", left, self.unary())
      elseif self.takeOp("%") then
        left = Expr.Bin("%", left, self.unary())
      else
        return left
      end
    end
    return left
  end

  fn unary() -> Expr
    if self.takeOp("-") then
      return Expr.Neg(self.unary())
    end
    return self.power()
  end

  fn power() -> Expr
    local base: Expr = self.primary()
    if self.takeOp("^") then
      -- Right-associative: 2 ^ 3 ^ 2 is 2 ^ 9.
      return Expr.Bin("^", base, self.unary())
    end
    return base
  end

  fn primary() -> Expr
    match self.next()
      case Token.Num(value) then
        return Expr.Num(value)

      case Token.Name(name) then
        if self.peek() == Token.LParen then
          self.at += 1
          return Expr.Call(name, self.arguments())
        end
        return Expr.Var(name)

      case Token.LParen then
        local inner: Expr = self.sum()
        if self.next() != Token.RParen then
          throw CalcError("a \"(\" is never closed")
        end
        return inner

      case Token.End then
        throw CalcError("the expression stops too soon")
      case _ then
        throw CalcError("a number, a name or \"(\" was expected")
    end
    throw CalcError("the expression stops too soon")
  end

  -- What is between the parentheses of a call, already past the "(".
  fn arguments() -> Expr[]
    local args: Expr[] = {}
    if self.peek() == Token.RParen then
      self.at += 1
      return args
    end

    while true do
      Table.insert(args, self.sum())
      match self.next()
        case Token.Comma then
          continue
        case Token.RParen then
          return args
        case _ then
          throw CalcError("\",\" or \")\" was expected in the arguments")
      end
    end
    return args
  end
end
```

### `src/machine.sau`

```saule title="src/machine.sau"
from "errors" import CalcError
from "parser" import Expr, Statement, Parser

-- Evaluates statements and remembers the variables between them.
export class Machine
  static local functions: string[] = {
    "sqrt",
    "abs",
    "sin",
    "cos",
    "tan",
    "ln",
    "floor",
    "ceil",
    "round",
  }

  local vars: table<string, float>

  fn init()
    self.vars = {pi: Math.pi, e: Math.exp(1.0)}
  end

  -- Run one line. The answer is also kept as `ans`.
  fn run(line: string) -> float
    local value: float = match Parser(line).statement()
      case Statement.Show(expr) then self.eval(expr)
      case Statement.Assign(name, expr) then self.assign(name, self.eval(expr))
    end
    self.vars["ans"] = value
    return value
  end

  fn assign(name: string, value: float) -> float
    if name == "pi" or name == "e" then
      throw CalcError("\"" .. name .. "\" is a constant")
    end
    self.vars[name] = value
    return value
  end

  -- One arm per kind of expression. Leave one out and this does not compile.
  fn eval(expr: Expr) -> float
    return match expr
      case Expr.Num(value) then value
      case Expr.Var(name) then self.lookup(name)
      case Expr.Neg(inner) then -self.eval(inner)
      case Expr.Bin(op, left, right) then Machine.apply(op, self.eval(left), self.eval(right))
      case Expr.Call(name, args) then Machine.call(name, Iter.map(args, a => self.eval(a)))
    end
  end

  fn lookup(name: string) -> float
    -- A name that was never assigned has no entry. `??` would give a
    -- default; here a missing one is the user's mistake, so say so.
    local value: float? = self.vars[name]
    if value == nil then
      throw CalcError("\"" .. name .. "\" has no value yet")
    end
    return value
  end

  static fn apply(op: string, a: float, b: float) -> float
    match op
      case "+" then
        return a + b
      case "-" then
        return a - b
      case "*" then
        return a * b
      case "^" then
        return a ^ b
      case "/" then
        if b == 0.0 then
          throw CalcError("division by zero")
        end
        return a / b
      case "%" then
        if b == 0.0 then
          throw CalcError("remainder of a division by zero")
        end
        return Math.fmod(a, b)
      case _ then
        throw CalcError("unknown operator \"" .. op .. "\"")
    end
    return 0.0
  end

  static fn call(name: string, args: float[]) -> float
    -- `min` and `max` take any number of arguments; the rest take one.
    if name == "min" or name == "max" then
      if #args == 0 then
        throw CalcError(name .. "() needs at least one argument")
      end
      local best: float = args[1]
      for value in args do
        if name == "min" then
          best = Math.min(best, value)
        else
          best = Math.max(best, value)
        end
      end
      return best
    end

    if not Table.contains(Machine.functions, name) then
      throw CalcError("there is no function \"" .. name .. "\"")
    end
    if #args != 1 then
      throw CalcError(name .. "() takes one argument, not " .. #args)
    end
    local x: float = args[1]

    match name
      case "sqrt" then
        if x < 0.0 then
          throw CalcError("sqrt of a negative number")
        end
        return Math.sqrt(x)
      case "abs" then
        return Math.abs(x)
      case "sin" then
        return Math.sin(x)
      case "cos" then
        return Math.cos(x)
      case "tan" then
        return Math.tan(x)
      case "ln" then
        return Math.log(x)
      case "floor" then
        return Math.floor(x) as float
      case "ceil" then
        return Math.ceil(x) as float
      case "round" then
        return Math.round(x) as float
      case _ then
        throw CalcError("there is no function \"" .. name .. "\"")
    end
    return 0.0
  end

  -- The variables, by name, for the `vars` command.
  fn names() -> string[]
    local names: string[] = Table.keys(self.vars)
    Table.sort(names, (a, b) => a < b)
    return names
  end

  fn value(name: string) -> float
    return self.vars[name] ?? 0.0
  end
end
```

### `src/main.sau`

```saule title="src/main.sau"
from "errors" import CalcError
from "machine" import Machine

class Main
  static fn ask(prompt: string) -> string?
    Io.write(prompt)
    local line: string? = Io.read("l")
    if line == nil then
      println("")
    end
    return line
  end

  -- 6 and not 6.0; 0.333333 and not 0.3333333333333333.
  static fn show(value: float) -> string
    if value == Math.floor(value) as float and Math.abs(value) < 1e15 then
      return tostring(Math.floor(value))
    end
    return tostring(Math.round(value * 1e6) as float / 1e6)
  end

  static fn help()
    println("  2 + 3 * 4          arithmetic: + - * / % ^ and ( )")
    println("  x = sqrt(2)        a variable, used in later lines")
    println("  ans * 2            `ans` is the last answer")
    println("  sqrt abs sin cos tan ln floor ceil round min max")
    println("  vars               list the variables")
    println("  quit               leave")
  end

  static fn main()
    println("CALCULATOR  (type help)")

    local machine = Machine()

    while true do
      local typed: string? = Main.ask("> ")
      if typed == nil then
        break
      end

      local line: string = String.trim(typed)
      if line == "" then
        continue
      end

      match line
        case "quit" then
          break
        case "exit" then
          break
        case "help" then Main.help()

        case "vars" then
          for name in machine.names() do
            println("  " .. name .. " = " .. Main.show(machine.value(name)))
          end

        case _ then

          -- A mistake in one line is reported, and the prompt comes back.
          try
            println("= " .. Main.show(machine.run(line)))
          catch e: CalcError
            println("error: " .. e.message)
          end
      end
    end
  end
end
```

### `saule.config`

```
name: "calculator"
version: "0.1.0"
entry: "src/main.sau"
src_dirs: ["src"]
min_saule_version: "26.35"
```

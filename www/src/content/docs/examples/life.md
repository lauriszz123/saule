---
title: "Game of Life"
description: "Conway's Game of Life on a board that wraps at the edges: drop patterns on it, step it, or let it play. A row of the board is one integer and a cell is one bit."
sidebar:
  order: 5
  badge:
    text: "Intermediate"
    variant: note
---

<!-- Generated from examples/life by `npm run sync-docs`. Edit the example, not this file. -->

Conway's Game of Life on a board that wraps at the edges: drop patterns on it, step it, or let it play. A row of the board is one integer and a cell is one bit.

[Browse this example on GitHub](https://github.com/lauriszz123/saule-examples/tree/main/life)

## Run it

```sh
git clone https://github.com/lauriszz123/saule-examples.git
cd saule-examples/life
saule run
```

Then type at the prompt. `help` lists what it understands.

## A session

```text
LIFE  (type help)
+--------------------------------+
|                                |
|  #                             |
|   #                            |
| ###                            |
|                                |
|                                |
|                                |
|                                |
|                                |
|                                |
|                                |
|                                |
+--------------------------------+
generation 0, 5 alive
> help
  <pattern> [x y]   drop a pattern: beacon, blinker, glider, rpentomino, spaceship, toad
  step [n]          advance n generations (default 1)
  play [n]          animate n generations (default 40)
  toggle x y        flip one cell
  random [seed]     fill a quarter of the board at random
  clear             empty the board
  quit              leave
> step
+--------------------------------+
|                                |
|                                |
| # #                            |
|  ##                            |
|  #                             |
|                                |
|                                |
|                                |
|                                |
|                                |
|                                |
|                                |
+--------------------------------+
generation 1, 5 alive
> step 3
+--------------------------------+
…
```

## What it shows

- The bitwise operators, doing what they are for
- `OpToString`: `println(board)` draws it
- A map from a name to an array of strings, read as a `string[]?`
- `!` where a missing value would be a bug in the program itself

## The source

In reading order. `src/main.sau` is last: it is the prompt, and the program is in the files before it.

### `src/board.sau`

```saule title="src/board.sau"
-- Conway's Game of Life on a board that wraps round at the edges.
--
-- A row is one integer, a cell is one bit of it: bit `x` of `rows[y]` is
-- the cell at column `x`. That is what the bitwise operators are for:
--
--   (row >> x) & 1      read a cell
--   row | (1 << x)      set it
--   row & ~(1 << x)     clear it
--   row ~ (1 << x)      flip it (infix `~` is xor)
export class Board implements OpToString
  width: integer
  height: integer
  generation: integer = 0
  local rows: integer[]

  fn init(width: integer = 32, height: integer = 12)
    self.width = width
    self.height = height
    self.rows = {}
    for y: integer = 1, height do
      Table.insert(self.rows, 0)
    end
  end

  -- Columns and rows are counted from 0, and wrap: column -1 is the last.
  fn isAlive(x: integer, y: integer) -> boolean
    local col: integer = (x % self.width + self.width) % self.width
    local row: integer = (y % self.height + self.height) % self.height
    return (self.rows[row + 1] >> col) & 1 == 1
  end

  fn set(x: integer, y: integer, alive: boolean)
    if x < 0 or x >= self.width or y < 0 or y >= self.height then
      return
    end
    local bit: integer = 1 << x
    if alive then
      self.rows[y + 1] = self.rows[y + 1] | bit
    else
      self.rows[y + 1] = self.rows[y + 1] & ~bit
    end
  end

  fn toggle(x: integer, y: integer)
    if x < 0 or x >= self.width or y < 0 or y >= self.height then
      return
    end
    self.rows[y + 1] = self.rows[y + 1] ~ (1 << x)
  end

  fn clear()
    for y: integer = 1, self.height do
      self.rows[y] = 0
    end
    self.generation = 0
  end

  fn neighbours(x: integer, y: integer) -> integer
    local count: integer = 0
    for dy: integer = -1, 1 do
      for dx: integer = -1, 1 do
        if (dx != 0 or dy != 0) and self.isAlive(x + dx, y + dy) then
          count += 1
        end
      end
    end
    return count
  end

  -- One generation. The next board is built whole and then swapped in, so
  -- every cell is judged by the board as it was.
  fn step()
    local next: integer[] = {}
    for y: integer = 0, self.height - 1 do
      local row: integer = 0
      for x: integer = 0, self.width - 1 do
        local n: integer = self.neighbours(x, y)
        if n == 3 or (n == 2 and self.isAlive(x, y)) then
          row = row | (1 << x)
        end
      end
      Table.insert(next, row)
    end
    self.rows = next
    self.generation += 1
  end

  -- How many cells are alive: the set bits of every row.
  fn population() -> integer
    local total: integer = 0
    for row in self.rows do
      local bits: integer = row
      while bits != 0 do
        bits = bits & (bits - 1)  -- clears the lowest set bit
        total += 1
      end
    end
    return total
  end

  -- Lay a pattern down with its top-left corner at (x, y). A pattern is
  -- text: `#` is a live cell, anything else is not.
  fn stamp(pattern: string[], x: integer, y: integer)
    for dy, line in pattern do
      for dx: integer = 1, #line do
        if String.sub(line, dx, dx) == "#" then
          self.set(x + dx - 1, y + dy - 1, true)
        end
      end
    end
  end

  -- `println(board)` and `..` use this.
  fn toString() -> string
    local lines: string[] = {}
    Table.insert(lines, "+" .. String.rep("-", self.width) .. "+")
    for y: integer = 0, self.height - 1 do
      local cells: string[] = {}
      for x: integer = 0, self.width - 1 do
        if self.isAlive(x, y) then
          Table.insert(cells, "#")
        else
          Table.insert(cells, " ")
        end
      end
      Table.insert(lines, "|" .. Table.concat(cells) .. "|")
    end
    Table.insert(lines, "+" .. String.rep("-", self.width) .. "+")
    return Table.concat(lines, "\n")
  end
end
```

### `src/patterns.sau`

```saule title="src/patterns.sau"
-- Patterns to drop on the board, by name.
export class Patterns
  static local all: table<string, string[]> = {
    glider: {
      ".#.",
      "..#",
      "###",
    },
    blinker: {"###"},
    toad: {
      ".###",
      "###.",
    },
    beacon: {
      "##..",
      "##..",
      "..##",
      "..##",
    },
    rpentomino: {
      ".##",
      "##.",
      ".#.",
    },
    spaceship: {
      ".#..#",
      "#....",
      "#...#",
      "####.",
    },
  }

  -- `nil` when there is no pattern of that name.
  static fn find(name: string) -> string[]?
    return Patterns.all[name]
  end

  static fn names() -> string[]
    local names: string[] = Table.keys(Patterns.all)
    Table.sort(names, (a, b) => a < b)
    return names
  end
end
```

### `src/main.sau`

```saule title="src/main.sau"
from "board" import Board
from "patterns" import Patterns

class Main
  static fn ask(prompt: string) -> string?
    Io.write(prompt)
    local line: string? = Io.read("l")
    if line == nil then
      println("")
    end
    return line
  end

  static fn help()
    println("  <pattern> [x y]   drop a pattern: " .. String.join(", ", Patterns.names()))
    println("  step [n]          advance n generations (default 1)")
    println("  play [n]          animate n generations (default 40)")
    println("  toggle x y        flip one cell")
    println("  random [seed]     fill a quarter of the board at random")
    println("  clear             empty the board")
    println("  quit              leave")
  end

  static fn show(board: Board)
    println(board)
    println("generation " .. board.generation .. ", " .. board.population() .. " alive")
  end

  -- The word at `i` as a number, or `fallback` when it is missing or is
  -- not one. `words[i]` may not be there, and the cast may fail: both are
  -- a `nil`, and `??` answers for both.
  static fn number(words: string[], i: integer, fallback: integer) -> integer
    local word: string? = words[i]
    if word == nil then
      return fallback
    end
    return (word as integer) ?? fallback
  end

  static fn main()
    println("LIFE  (type help)")

    local board = Board()
    board.stamp(Patterns.find("glider")!, 1, 1)
    Main.show(board)

    while true do
      local typed: string? = Main.ask("> ")
      if typed == nil then
        break
      end

      local words: string[] = Iter.filter(String.split(String.trim(typed), " "), w => w != "")
      local command: string = String.lower(words[1] ?? "")

      match command
        case "" then
          continue
        case "quit" then
          break
        case "exit" then
          break
        case "help" then Main.help()

        case "step" then
          for i: integer = 1, Main.number(words, 2, 1) do
            board.step()
          end
          Main.show(board)

        case "play" then
          for i: integer = 1, Main.number(words, 2, 40) do
            board.step()
            -- Clear the screen and go back to the top-left corner.
            Io.write("\x1b[2J\x1b[H")
            Main.show(board)
            Os.sleep(0.08)
          end

        case "toggle" then
          board.toggle(Main.number(words, 2, -1), Main.number(words, 3, -1))
          Main.show(board)

        case "random" then
          Math.randomseed(Main.number(words, 2, Os.time()))
          board.clear()
          for i: integer = 1, board.width * board.height / 4 do
            board.set(Math.random(board.width) - 1, Math.random(board.height) - 1, true)
          end
          Main.show(board)

        case "clear" then
          board.clear()
          Main.show(board)

        case _ then
          local pattern: string[]? = Patterns.find(command)
          if pattern == nil then
            println("No command or pattern \"" .. command .. "\". Type help.")
          else
            board.stamp(
              pattern,
              Main.number(words, 2, board.width / 2),
              Main.number(words, 3, board.height / 2)
            )
            Main.show(board)
          end
      end
    end
  end
end
```

### `saule.config`

```
name: "life"
version: "0.1.0"
entry: "src/main.sau"
src_dirs: ["src"]
min_saule_version: "26.34"
```

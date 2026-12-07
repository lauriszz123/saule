---
title: "Hangman"
description: "Guess a word a letter at a time, against the program or a friend. Three short files: the round, the drawing, and the prompt."
sidebar:
  order: 2
  badge:
    text: "Simple"
    variant: success
---

<!-- Generated from examples/hangman by `npm run sync-docs`. Edit the example, not this file. -->

Guess a word a letter at a time, against the program or a friend. Three short files: the round, the drawing, and the prompt.

[Browse this example on GitHub](https://github.com/lauriszz123/saule-examples/tree/main/hangman)

## Run it

```sh
git clone https://github.com/lauriszz123/saule-examples.git
cd saule-examples/hangman
saule run
```

Then type at the prompt. `help` lists what it understands.

## A session

```text
HANGMAN

Press Enter for a random word, or type a secret word for a friend to guess.
word> saule

  +---+
  |   |
      |
      |
      |
      |
=========

  _ _ _ _ _
letter> e
Yes.

  +---+
  |   |
      |
      |
      |
      |
=========

  _ _ _ _ e
letter> a
Yes.

  +---+
  |   |
      |
      |
      |
      |
=========

  _ a _ _ e
letter> a
Already tried that one.
…
```

## What it shows

- Classes with private fields (`local`) and a default argument
- An enum as the answer to a question: `Hit(times)`, `Miss`, `Repeat`, `NotALetter`
- `match` with a guard: `case Guess.Hit(times) when times > 1`
- An array is `string[]` and a map is `table<string, boolean>`: the map is a set, where a missing entry counts as `false`
- `Io.read` is a `string?`: running out of input is one of the cases

## The source

In reading order. `src/main.sau` is last: it is the prompt, and the program is in the files before it.

### `src/game.sau`

```saule title="src/game.sau"
-- One round of hangman: the secret word, what has been guessed, and how many
-- wrong guesses are left.

export enum Guess
  Hit(times: integer),
  Miss,
  Repeat,
  NotALetter
end

export class Game
  local word: string
  local letters: string[]
  local tried: table<string, boolean>
  local wrong: string[]
  local lives: integer

  fn init(word: string, lives: integer = 6)
    self.word = String.lower(word)
    self.letters = {}
    self.tried = {}
    self.wrong = {}
    self.lives = lives

    for i: integer = 1, #self.word do
      Table.insert(self.letters, String.sub(self.word, i, i))
    end
  end

  -- Try one letter, and say what came of it. The caller decides what to
  -- print: an enum with a payload carries everything it needs to know.
  fn guess(input: string) -> Guess
    local letter: string = String.lower(String.trim(input))

    if #letter != 1 or String.match(letter, "^%a$") == nil then
      return Guess.NotALetter
    end

    -- A table of booleans is a set. A letter that was never tried has no
    -- entry, and in a condition that reads as `false`.
    if self.tried[letter] then
      return Guess.Repeat
    end
    self.tried[letter] = true

    local times: integer = Iter.count(self.letters, l => l == letter)
    if times == 0 then
      Table.insert(self.wrong, letter)
      self.lives -= 1
      return Guess.Miss
    end
    return Guess.Hit(times)
  end

  -- The word as the player sees it: `s _ u l _`.
  fn shown() -> string
    local parts: string[] = {}
    for letter in self.letters do
      if self.tried[letter] then
        Table.insert(parts, letter)
      else
        Table.insert(parts, "_")
      end
    end
    return String.join(" ", parts)
  end

  fn missed() -> string
    return String.join(" ", self.wrong)
  end

  fn livesLeft() -> integer
    return self.lives
  end

  fn isWon() -> boolean
    return Iter.all(self.letters, l => self.tried[l] ?? false)
  end

  fn isLost() -> boolean
    return self.lives <= 0
  end

  fn answer() -> string
    return self.word
  end
end
```

### `src/gallows.sau`

```saule title="src/gallows.sau"
-- The drawing, one stage per wrong guess.

export class Gallows
  static local stages: string[][] = {
    {"  +---+", "  |   |", "      |", "      |", "      |", "      |", "========="},
    {"  +---+", "  |   |", "  O   |", "      |", "      |", "      |", "========="},
    {"  +---+", "  |   |", "  O   |", "  |   |", "      |", "      |", "========="},
    {"  +---+", "  |   |", "  O   |", " /|   |", "      |", "      |", "========="},
    {"  +---+", "  |   |", "  O   |", " /|\\  |", "      |", "      |", "========="},
    {"  +---+", "  |   |", "  O   |", " /|\\  |", " /    |", "      |", "========="},
    {"  +---+", "  |   |", "  O   |", " /|\\  |", " / \\  |", "      |", "========="},
  }

  -- `wrong` guesses so far, from 0 to 6.
  static fn draw(wrong: integer)
    local stage: string[] = Gallows.stages[Math.clamp(wrong, 0, 6) + 1]
    for line in stage do
      println(line)
    end
  end
end
```

### `src/main.sau`

```saule title="src/main.sau"
from "game" import Game, Guess
from "gallows" import Gallows

class Main
  static local words: string[] = {
    "saule",
    "lua",
    "table",
    "closure",
    "coroutine",
    "integer",
    "nullable",
    "interface",
    "generic",
    "pattern",
    "compiler",
    "bytecode",
    "variable",
  }

  -- A line from the player, or `nil` when there is no more input.
  static fn ask(prompt: string) -> string?
    Io.write(prompt)
    local line: string? = Io.read("l")
    if line == nil then
      println("")
    end
    return line
  end

  static fn pickWord() -> string?
    println("Press Enter for a random word, or type a secret word for a friend to guess.")
    local typed: string? = Main.ask("word> ")
    if typed == nil then
      return nil
    end

    local word: string = String.trim(typed)
    if word == "" then
      Math.randomseed(Os.time())
      return Main.words[Math.random(#Main.words)]
    end
    if String.match(word, "^%a+$") == nil then
      println("Letters only, so a random word it is.")
      return Main.words[Math.random(#Main.words)]
    end
    return word
  end

  -- Returns `false` when the input ran out before the round was over.
  static fn play(game: Game) -> boolean
    while not game.isWon() and not game.isLost() do
      println("")
      Gallows.draw(6 - game.livesLeft())
      println("")
      println("  " .. game.shown())
      if game.missed() != "" then
        println("  missed: " .. game.missed())
      end

      local input: string? = Main.ask("letter> ")
      if input == nil then
        return false
      end

      match game.guess(input)
        case Guess.Hit(times) when times > 1 then println("Yes, " .. times .. " of them.")
        case Guess.Hit(_) then println("Yes.")
        case Guess.Miss then println("No. " .. game.livesLeft() .. " left.")
        case Guess.Repeat then println("Already tried that one.")
        case Guess.NotALetter then println("One letter at a time.")
      end
    end

    println("")
    Gallows.draw(6 - game.livesLeft())
    println("")
    if game.isWon() then
      println("  " .. game.shown())
      println("Saved. The word was \"" .. game.answer() .. "\".")
    else
      println("Hanged. The word was \"" .. game.answer() .. "\".")
    end
    return true
  end

  static fn main()
    println("HANGMAN")
    println("")

    local wins: integer = 0
    local rounds: integer = 0

    while true do
      local word: string? = Main.pickWord()
      if word == nil then
        break
      end

      local game = Game(word)
      if not Main.play(game) then
        break
      end
      rounds += 1
      if game.isWon() then
        wins += 1
      end

      println("")
      local again: string = String.lower(String.trim(Main.ask("again? (y/n) ") ?? "n"))
      if again != "y" and again != "yes" then
        break
      end
      println("")
    end

    println("Won " .. wins .. " of " .. rounds .. ".")
  end
end
```

### `saule.config`

```
name: "hangman"
version: "0.1.0"
entry: "src/main.sau"
src_dirs: ["src"]
min_saule_version: "26.34"
```

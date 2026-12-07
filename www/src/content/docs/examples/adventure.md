---
title: "Text Adventure"
description: "Five rooms, a locked gate, a dark cellar and a chest to reach. The words typed become a Command, and one exhaustive match runs the game."
sidebar:
  order: 3
  badge:
    text: "Simple"
    variant: success
---

<!-- Generated from examples/adventure by `npm run sync-docs`. Edit the example, not this file. -->

Five rooms, a locked gate, a dark cellar and a chest to reach. The words typed become a `Command`, and one exhaustive `match` runs the game.

[Browse this example on GitHub](https://github.com/lauriszz123/saule-examples/tree/main/adventure)

## Run it

```sh
git clone https://github.com/lauriszz123/saule-examples.git
cd saule-examples/adventure
saule run
```

Then type at the prompt. `help` lists what it understands.

## A session

```text
THE VAULT
You wake in a cell. Somewhere in this keep is a chest with your name on it.
(type help)

A stone cell
Damp walls, a cot, and a door hanging off one hinge to the north.
There is a spoon here.
Ways out: north.

> help
  look                 describe where you are
  north, south, east, west, up, down   move (or n, s, e, w, u, d)
  take <thing>         pick something up
  drop <thing>         put it down
  use <thing>          use something you carry, or something here
  examine <thing>      look at it closely
  inventory            what you are carrying
  quit                 give up

> take the spoon
Taken.

> north
The guard hall
A long hall. A desk stands by the wall. Stairs lead down, and an iron gate bars the east.
There is a lamp here.
Ways out: down, east, south.

> east
The iron gate is locked.

> examine desk
A guard's desk. A note is carved into it: "key is with the wine".

> take lamp
Taken.

> down
It is pitch dark. You can feel stairs going up.

> take key
You grope about in the dark and find nothing.

> light lamp
The lamp is lit.
The cellar
…
```

## What it shows

- An enum for what the player meant, each variant with what it needs: `Go(direction)`, `Take(what)`
- One exhaustive `match` that runs the game: a new command does not compile until it is handled
- An interface with two implementations
- `Room?`, `Item?`, `string?`: every lookup that can miss says so, and is handled where it is read
- Named arguments: `Room("The cellar", "…", dark: true)`

## The source

In reading order. `src/main.sau` is last: it is the prompt, and the program is in the files before it.

### `src/commands.sau`

```saule title="src/commands.sau"
export enum Direction
  North = "north",
  South = "south",
  East = "east",
  West = "west",
  Up = "up",
  Down = "down"
end

-- What the player meant, once the words are understood. Each variant
-- carries what it needs: `Go` a direction, `Take` the name of a thing.
export enum Command
  Go(direction: Direction),
  Take(what: string),
  Drop(what: string),
  Use(what: string),
  Examine(what: string),
  Look,
  Inventory,
  Help,
  Quit,
  Unknown(words: string)
end

export class Parser
  -- Words that carry no meaning: "take the lamp" is "take lamp".
  static local filler: string[] = {"the", "a", "an", "to", "at", "on", "with"}

  -- "north" and "n" are the same direction; `nil` when it is not one.
  static fn direction(word: string) -> Direction?
    return match word
      case "north" then Direction.North
      case "n" then Direction.North
      case "south" then Direction.South
      case "s" then Direction.South
      case "east" then Direction.East
      case "e" then Direction.East
      case "west" then Direction.West
      case "w" then Direction.West
      case "up" then Direction.Up
      case "u" then Direction.Up
      case "down" then Direction.Down
      case "d" then Direction.Down
      case _ then nil
    end
  end

  static fn parse(line: string) -> Command
    local words: string[] = Iter.filter(
      String.split(String.lower(String.trim(line)), " "),
      w => w != "" and not Table.contains(Parser.filler, w)
    )

    local verb: string = words[1] ?? ""
    local rest: string = String.join(" ", Table.slice(words, 2))

    -- A direction on its own is a move: "n" is "go north".
    local direction: Direction? = Parser.direction(verb)
    if direction != nil then
      return Command.Go(direction)
    end

    match verb
      case "go" then
        return Parser.go(rest)
      case "walk" then
        return Parser.go(rest)
      case "take" then
        return Command.Take(rest)
      case "get" then
        return Command.Take(rest)
      case "drop" then
        return Command.Drop(rest)
      case "use" then
        return Command.Use(rest)
      case "light" then
        return Command.Use(rest)
      case "unlock" then
        return Command.Use("key")
      case "examine" then
        return Command.Examine(rest)
      case "x" then
        return Command.Examine(rest)
      case "read" then
        return Command.Examine(rest)
      case "look" then
        if rest == "" then
          return Command.Look
        end
        return Command.Examine(rest)
      case "l" then
        return Command.Look
      case "inventory" then
        return Command.Inventory
      case "i" then
        return Command.Inventory
      case "help" then
        return Command.Help
      case "quit" then
        return Command.Quit
      case "exit" then
        return Command.Quit
      case _ then
        return Command.Unknown(String.trim(line))
    end
    return Command.Unknown(String.trim(line))
  end

  static fn go(where: string) -> Command
    local direction: Direction? = Parser.direction(where)
    if direction == nil then
      return Command.Unknown("go " .. where)
    end
    return Command.Go(direction)
  end
end
```

### `src/world.sau`

```saule title="src/world.sau"
from "commands" import Direction

-- Anything that can be looked at.
export interface Describable
  fn describe() -> string
end

export class Item implements Describable
  name: string
  local text: string
  portable: boolean

  fn init(name: string, text: string, portable: boolean = true)
    self.name = name
    self.text = text
    self.portable = portable
  end

  fn describe() -> string
    return self.text
  end
end

export class Room implements Describable
  name: string
  local text: string
  dark: boolean
  items: Item[]
  -- Where each way out leads. A direction with no entry is a wall.
  local exits: table<string, Room>
  -- Ways out that are shut, and what the room says about each.
  local locks: table<string, string>

  fn init(name: string, text: string, dark: boolean = false)
    self.name = name
    self.text = text
    self.dark = dark
    self.items = {}
    self.exits = {}
    self.locks = {}
  end

  -- A way out of this room, and the way back from the other.
  fn connect(direction: Direction, back: Direction, other: Room)
    self.exits[direction.value] = other
    other.exits[back.value] = self
  end

  fn lock(direction: Direction, reason: string)
    self.locks[direction.value] = reason
  end

  fn unlock(direction: Direction) -> boolean
    if self.locks[direction.value] == nil then
      return false
    end
    -- Rebuilt without the entry: there is no way to take one key out of a
    -- map, and a map this small is cheap to copy.
    local kept: table<string, string> = {}
    for way, reason in self.locks do
      if way != direction.value then
        kept[way] = reason
      end
    end
    self.locks = kept
    return true
  end

  -- Why that way is shut, or `nil` when it is open.
  fn lockOn(direction: Direction) -> string?
    return self.locks[direction.value]
  end

  fn exit(direction: Direction) -> Room?
    return self.exits[direction.value]
  end

  fn exitNames() -> string
    local names: string[] = Table.keys(self.exits)
    Table.sort(names, (a, b) => a < b)
    return String.join(", ", names)
  end

  fn find(name: string) -> Item?
    return Iter.find(self.items, item => item.name == name)
  end

  fn add(item: Item)
    Table.insert(self.items, item)
  end

  fn remove(item: Item)
    local at: integer? = Table.indexOf(self.items, item)
    if at != nil then
      Table.remove(self.items, at)
    end
  end

  fn describe() -> string
    local lines: string[] = {self.name, self.text}
    for item in self.items do
      if item.portable then
        Table.insert(lines, "There is a " .. item.name .. " here.")
      end
    end
    Table.insert(lines, "Ways out: " .. self.exitNames() .. ".")
    return String.join("\n", lines)
  end
end

export class World
  start: Room
  vault: Room

  fn init()
    local cell = Room(
      "A stone cell",
      "Damp walls, a cot, and a door hanging off one hinge to the north."
    )
    local hall = Room(
      "The guard hall",
      "A long hall. A desk stands by the wall. Stairs lead down, and an iron gate bars the east."
    )
    local cellar = Room("The cellar", "Barrels, cobwebs, and a smell of old wine.", dark: true)
    local yard = Room(
      "The yard",
      "Open sky at last. A well sits in the middle, and the vault door is set in the north wall."
    )
    local vault = Room("The vault", "Shelves of ledgers, and one small chest that is yours.")

    cell.connect(Direction.North, Direction.South, hall)
    hall.connect(Direction.Down, Direction.Up, cellar)
    hall.connect(Direction.East, Direction.West, yard)
    yard.connect(Direction.North, Direction.South, vault)

    hall.lock(Direction.East, "The iron gate is locked.")
    yard.lock(Direction.North, "The vault door has no handle, only a slot the size of a coin.")

    cell.add(Item("spoon", "A bent spoon. Somebody tried to dig with it."))
    hall.add(Item("lamp", "An oil lamp, still half full."))
    hall.add(
      Item(
        "desk",
        "A guard's desk. A note is carved into it: \"key is with the wine\".",
        portable: false
      )
    )
    cellar.add(Item("key", "A heavy iron key."))
    cellar.add(Item("barrels", "Empty, all of them.", portable: false))
    yard.add(
      Item(
        "well",
        "Something glints at the bottom. The bucket still works: you could use it.",
        portable: false
      )
    )
    vault.add(Item("chest", "Your own chest, exactly as you left it.", portable: false))

    self.start = cell
    self.vault = vault
  end
end
```

### `src/game.sau`

```saule title="src/game.sau"
from "commands" import Command, Direction
from "world" import World, Room, Item

export class Game
  local world: World
  local here: Room
  local carrying: Item[]
  local lampLit: boolean = false
  moves: integer = 0
  won: boolean = false

  fn init()
    self.world = World()
    self.here = self.world.start
    self.carrying = {}
  end

  fn has(name: string) -> boolean
    return Iter.any(self.carrying, item => item.name == name)
  end

  fn canSee() -> boolean
    return not self.here.dark or self.lampLit
  end

  fn look() -> string
    if not self.canSee() then
      return "It is pitch dark. You can feel stairs going up."
    end
    return self.here.describe()
  end

  -- Do one thing and say what happened. Every command is an arm here, and
  -- the compiler refuses the `match` if one is missing.
  fn run(command: Command) -> string
    self.moves += 1

    return match command
      case Command.Look then self.look()
      case Command.Go(direction) then self.go(direction)
      case Command.Take(what) then self.take(what)
      case Command.Drop(what) then self.drop(what)
      case Command.Use(what) then self.use(what)
      case Command.Examine(what) then self.examine(what)
      case Command.Inventory then self.inventory()
      case Command.Help then Game.help()
      case Command.Quit then "Goodbye."
      case Command.Unknown(words) then "You are not sure how to \"" .. words .. "\". Try help."
    end
  end

  fn go(direction: Direction) -> string
    local shut: string? = self.here.lockOn(direction)
    if shut != nil then
      return shut
    end

    local next: Room? = self.here.exit(direction)
    if next == nil then
      return "There is no way " .. direction.value .. "."
    end

    self.here = next
    if next == self.world.vault then
      self.won = true
    end
    return self.look()
  end

  fn take(what: string) -> string
    if what == "" then
      return "Take what?"
    end
    if not self.canSee() then
      return "You grope about in the dark and find nothing."
    end

    local item: Item? = self.here.find(what)
    if item == nil then
      return "There is no " .. what .. " here."
    end
    if not item.portable then
      return "The " .. item.name .. " stays where it is."
    end

    self.here.remove(item)
    Table.insert(self.carrying, item)
    return "Taken."
  end

  fn drop(what: string) -> string
    local item: Item? = Iter.find(self.carrying, i => i.name == what)
    if item == nil then
      return "You are not carrying that."
    end

    Table.remove(self.carrying, Table.indexOf(self.carrying, item) ?? 1)
    self.here.add(item)
    if item.name == "lamp" then
      self.lampLit = false
    end
    return "Dropped."
  end

  fn use(what: string) -> string
    match what
      case "lamp" then
        if not self.has("lamp") then
          return "You have no lamp."
        end
        self.lampLit = true
        return "The lamp is lit.\n" .. self.look()

      case "key" then
        if not self.has("key") then
          return "You have no key."
        end
        if self.here.unlock(Direction.East) then
          return "The key turns, and the gate swings open."
        end
        return "There is nothing here to unlock."

      case "well" then
        if self.here.find("well") == nil then
          return "There is no well here."
        end
        if self.has("coin") then
          return "The bucket comes up empty."
        end
        Table.insert(self.carrying, Item("coin", "A silver coin, wet from the well."))
        return "You wind the bucket up. In it lies a silver coin, and you take it."

      case "coin" then
        if not self.has("coin") then
          return "You have no coin."
        end
        if self.here.unlock(Direction.North) then
          return "The coin drops into the slot. Something heavy slides aside."
        end
        return "There is nowhere here to put a coin."

      case "" then
        return "Use what?"
      case _ then
        return "Nothing happens."
    end
    return "Nothing happens."
  end

  fn examine(what: string) -> string
    if not self.canSee() then
      return "It is too dark to see."
    end

    local item: Item? = Iter.find(self.carrying, i => i.name == what) ?? self.here.find(what)
    if item == nil then
      return "You see no " .. what .. "."
    end
    return item.describe()
  end

  fn inventory() -> string
    if #self.carrying == 0 then
      return "You are carrying nothing."
    end
    return "You are carrying: " .. String.join(", ", Iter.map(self.carrying, item => item.name)) .. "."
  end

  static fn help() -> string
    return String.join(
      "\n",
      {
        "  look                 describe where you are",
        "  north, south, east, west, up, down   move (or n, s, e, w, u, d)",
        "  take <thing>         pick something up",
        "  drop <thing>         put it down",
        "  use <thing>          use something you carry, or something here",
        "  examine <thing>      look at it closely",
        "  inventory            what you are carrying",
        "  quit                 give up",
      }
    )
  end
end
```

### `src/main.sau`

```saule title="src/main.sau"
from "commands" import Command, Parser
from "game" import Game

class Main
  static fn ask(prompt: string) -> string?
    Io.write(prompt)
    local line: string? = Io.read("l")
    if line == nil then
      println("")
    end
    return line
  end

  static fn main()
    println("THE VAULT")
    println("You wake in a cell. Somewhere in this keep is a chest with your name on it.")
    println("(type help)")
    println("")

    local game = Game()
    println(game.look())

    while not game.won do
      println("")
      local typed: string? = Main.ask("> ")
      if typed == nil then
        return
      end
      if String.trim(typed) == "" then
        continue
      end

      local command: Command = Parser.parse(typed)
      println(game.run(command))

      if command == Command.Quit then
        return
      end
    end

    println("")
    println("You open the chest. Everything is there. You made it in " .. game.moves .. " moves.")
  end
end
```

### `saule.config`

```
name: "adventure"
version: "0.1.0"
entry: "src/main.sau"
src_dirs: ["src"]
min_saule_version: "26.34"
```

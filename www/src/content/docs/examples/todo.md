---
title: "Todo List"
description: "A todo list at a prompt, saved to a JSON file after every change. It depends on a JSON library written in Saule, and draws its list with trailing blocks."
sidebar:
  order: 6
  badge:
    text: "Intermediate"
    variant: note
---

<!-- Generated from examples/todo by `npm run sync-docs`. Edit the example, not this file. -->

A todo list at a prompt, saved to a JSON file after every change. It depends on a JSON library written in Saule, and draws its list with trailing blocks.

[Browse this example on GitHub](https://github.com/lauriszz123/saule-examples/tree/main/todo)

## Run it

```sh
git clone https://github.com/lauriszz123/saule-examples.git
cd saule-examples/todo
saule run
```

Then type at the prompt. `help` lists what it understands.

## A session

```text
TODO  (type help)
+- Todo -----------------------------------+
| nothing yet: add water the plants        |
+------------------------------------------+
| 0 open, 0 done                           |
+------------------------------------------+
> clear
+- Todo -----------------------------------+
| nothing yet: add water the plants        |
+------------------------------------------+
| 0 open, 0 done                           |
+------------------------------------------+
> help
  add <what> [!high|!low]   a new task; `add ring the bank !high`
  done <n>                  tick task n off
  undo <n>                  untick it
  remove <n>                delete it
  tidy                      delete everything that is done
  clear                     delete everything
  list                      show the list again
  quit                      leave
  The list is kept in todo.json and saved after every change.
> add water the plants
+- Todo -----------------------------------+
|  1 [ ] water the plants                  |
+------------------------------------------+
| 1 open, 0 done                           |
+------------------------------------------+
> add ring the bank !high
+- Todo -----------------------------------+
|  1 [ ] ring the bank !                   |
|  2 [ ] water the plants                  |
+------------------------------------------+
| 2 open, 0 done                           |
+------------------------------------------+
> add sort the bookshelf !low
+- Todo -----------------------------------+
|  1 [ ] ring the bank !                   |
|  2 [ ] water the plants                  |
|  3 [ ] sort the bookshelf ~              |
+------------------------------------------+
| 3 open, 0 done                           |
+------------------------------------------+
> add
…
```

## What it shows

- A dependency on another project, named in `saule.config`
- Reading untyped data safely: every value out of the JSON is cast with `as` and checked
- Files: `Io.open` answers a `File?`
- Catching a library's own error: `catch e: JsonError`
- Trailing blocks: `Panel(title: "Todo") do … end` passes the block as the last argument
- `Iter.sortBy`, `Iter.filter` and `Iter.count` with lambdas

## The source

In reading order. `src/main.sau` is last: it is the prompt, and the program is in the files before it.

### `src/task.sau`

```saule title="src/task.sau"
export enum Priority
  Low = "low",
  Normal = "normal",
  High = "high"
end

export class Task
  title: string
  priority: Priority
  done: boolean = false

  fn init(title: string, priority: Priority = Priority.Normal)
    self.title = title
    self.priority = priority
  end

  -- Where the task goes in the list: high first, then normal, then low,
  -- and whatever is done after all of those.
  fn rank() -> integer
    if self.done then
      return 4
    end
    return match self.priority
      case Priority.High then 1
      case Priority.Normal then 2
      case Priority.Low then 3
    end
  end

  static fn priorityNamed(name: string) -> Priority?
    return match String.lower(name)
      case "low" then Priority.Low
      case "normal" then Priority.Normal
      case "high" then Priority.High
      case _ then nil
    end
  end
end
```

### `src/store.sau`

```saule title="src/store.sau"
from "json" import Json, JsonError
from "task" import Task, Priority

-- The list, and the file it is kept in.
--
-- `json` is a library written in Saule, named in `saule.config` as a
-- dependency. Decoded JSON is of type `any`: every value taken out of it is
-- cast with `as`, which answers `nil` when the value is not what was asked
-- for, and text that is not JSON at all is a `JsonError` to catch. A file
-- someone edited by hand is refused, not half-loaded.
export class Store
  path: string
  local tasks: Task[]

  fn init(path: string)
    self.path = path
    self.tasks = {}
  end

  -- `false` when the file is there and cannot be understood.
  fn load() -> boolean
    if not Os.exists(self.path) then
      return true
    end

    local file: File? = Io.open(self.path, IoMode.Read)
    if file == nil then
      return false
    end
    local source: string = file.read() ?? ""
    file.close()

    -- Text that is not JSON at all is the library's own error to throw.
    local decoded: any? = nil
    try
      decoded = Json.decode(source)
    catch e: JsonError
      return false
    end

    local rows = decoded as any[]
    if rows == nil then
      return false
    end

    local loaded: Task[] = {}
    for row in rows do
      if row is not table then
        return false
      end

      local title = row.title as string
      if title == nil then
        return false
      end
      local done = row.done as boolean
      if done == nil then
        return false
      end
      local level = row.priority as string
      if level == nil then
        return false
      end

      local task = Task(title, Task.priorityNamed(level) ?? Priority.Normal)
      task.done = done
      Table.insert(loaded, task)
    end

    self.tasks = loaded
    return true
  end

  fn save() -> boolean
    local rows: table = {}
    for task in self.tasks do
      Table.insert(rows, {title: task.title, done: task.done, priority: task.priority.value})
    end

    local file: File? = Io.open(self.path, IoMode.Write)
    if file == nil then
      return false
    end
    file.write(Json.encode(rows))
    file.close()
    return true
  end

  fn add(task: Task)
    Table.insert(self.tasks, task)
  end

  -- The task numbered `n` in the list as it is shown, or `nil`.
  fn get(n: integer) -> Task?
    return self.sorted()[n]
  end

  fn remove(task: Task)
    local at: integer? = Table.indexOf(self.tasks, task)
    if at != nil then
      Table.remove(self.tasks, at)
    end
  end

  -- Drops the finished tasks and says how many there were.
  fn clearDone() -> integer
    local before: integer = #self.tasks
    self.tasks = Iter.filter(self.tasks, t => not t.done)
    return before - #self.tasks
  end

  fn clear()
    self.tasks = {}
  end

  -- Open tasks first, by priority; finished ones last. `Iter.sortBy` is
  -- stable, so tasks of equal rank stay in the order they were added.
  fn sorted() -> Task[]
    return Iter.sortBy(self.tasks, t => t.rank())
  end

  fn count() -> integer
    return #self.tasks
  end

  fn open() -> integer
    return Iter.count(self.tasks, t => not t.done)
  end
end
```

### `src/ui.sau`

```saule title="src/ui.sau"
-- A few boxes drawn with text, written so that a screen reads as its layout:
--
--     Screen() do
--       Panel(title: "Today") do
--         Line("write the report")
--         Rule()
--         Line("2 open")
--       end
--     end
--
-- A `do … end` after a call is a **trailing block**: it is passed as the
-- call's last argument, a function. So `Panel(title: "Today") do … end` is
-- `Panel(title: "Today", fn() … end)`, and a container is a class whose
-- constructor takes its children as a function and calls it.

export class Screen
  -- The lines drawn so far. A container takes back the lines its children
  -- added and puts its own in their place.
  static lines: string[] = {}

  fn init(body: fn() -> nil)
    Screen.lines = {}
    body()
    for line in Screen.lines do
      println(line)
    end
  end

  static fn add(line: string)
    Table.insert(Screen.lines, line)
  end

  -- Run `body` and hand back only the lines it added.
  static fn collect(body: fn() -> nil) -> string[]
    local start: integer = #Screen.lines
    body()
    local added: string[] = Table.slice(Screen.lines, start + 1)
    Screen.lines = Table.slice(Screen.lines, 1, start)
    return added
  end
end

export class Line
  fn init(text: string)
    Screen.add(text)
  end
end

-- A line as wide as the panel it is in.
export class Rule
  fn init()
    Screen.add("\x00rule")
  end
end

export class Panel
  fn init(title: string, width: integer = 40, body: fn() -> nil)
    local kids: string[] = Screen.collect(body)

    local inner: integer = Math.max(width, #title + 2)
    for kid in kids do
      inner = Math.max(inner, #kid)
    end

    Screen.add("+- " .. title .. " " .. String.rep("-", inner - #title - 1) .. "+")
    for kid in kids do
      if kid == "\x00rule" then
        Screen.add("+" .. String.rep("-", inner + 2) .. "+")
      else
        Screen.add("| " .. String.padEnd(kid, inner) .. " |")
      end
    end
    Screen.add("+" .. String.rep("-", inner + 2) .. "+")
  end
end
```

### `src/main.sau`

```saule title="src/main.sau"
from "task" import Task, Priority
from "store" import Store
from "ui" import Screen, Panel, Line, Rule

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
    println("  add <what> [!high|!low]   a new task; `add ring the bank !high`")
    println("  done <n>                  tick task n off")
    println("  undo <n>                  untick it")
    println("  remove <n>                delete it")
    println("  tidy                      delete everything that is done")
    println("  clear                     delete everything")
    println("  list                      show the list again")
    println("  quit                      leave")
    println("  The list is kept in todo.json and saved after every change.")
  end

  static fn show(store: Store)
    Screen() do
      Panel(title: "Todo") do
        if store.count() == 0 then
          Line("nothing yet: add water the plants")
        end

        for n, task in store.sorted() do
          local box: string = "[ ]"
          if task.done then
            box = "[x]"
          end
          local flag: string = match task.priority
            case Priority.High then " !"
            case Priority.Low then " ~"
            case Priority.Normal then ""
          end
          Line(String.padStart(tostring(n), 2) .. " " .. box .. " " .. task.title .. flag)
        end

        Rule()
        Line(store.open() .. " open, " .. (store.count() - store.open()) .. " done")
      end
    end
  end

  -- "ring the bank !high" is a title and a priority.
  static fn parseTask(words: string[]) -> Task?
    local priority: Priority = Priority.Normal
    local title: string[] = {}

    for i, word in words do
      if i == 1 then
        continue
      end
      if String.starts(word, "!") then
        local named: Priority? = Task.priorityNamed(String.sub(word, 2))
        if named == nil then
          println("A priority is !high, !normal or !low.")
          return nil
        end
        priority = named
      else
        Table.insert(title, word)
      end
    end

    if #title == 0 then
      println("Add what?")
      return nil
    end
    return Task(String.join(" ", title), priority)
  end

  -- The task a command names by its number, or `nil` with a message.
  static fn pick(store: Store, words: string[]) -> Task?
    local n: integer? = (words[2] ?? "") as integer
    if n == nil then
      println("Which one? Give its number.")
      return nil
    end

    local task: Task? = store.get(n)
    if task == nil then
      println("There is no task " .. n .. ".")
    end
    return task
  end

  static fn main()
    local store = Store(Os.args()[1] ?? "todo.json")
    if not store.load() then
      println(store.path .. " is not a todo list. Move it away, or name another file:")
      println("  saule run -- other.json")
      return
    end

    println("TODO  (type help)")
    Main.show(store)

    while true do
      local typed: string? = Main.ask("> ")
      if typed == nil then
        break
      end

      local words: string[] = Iter.filter(String.split(String.trim(typed), " "), w => w != "")
      local changed: boolean = false

      match String.lower(words[1] ?? "")
        case "" then
          continue
        case "quit" then
          break
        case "exit" then
          break
        case "help" then Main.help()
        case "list" then Main.show(store)

        case "add" then
          local task: Task? = Main.parseTask(words)
          if task != nil then
            store.add(task)
            changed = true
          end

        case "done" then
          local task: Task? = Main.pick(store, words)
          if task != nil then
            task.done = true
            changed = true
          end

        case "undo" then
          local task: Task? = Main.pick(store, words)
          if task != nil then
            task.done = false
            changed = true
          end

        case "remove" then
          local task: Task? = Main.pick(store, words)
          if task != nil then
            store.remove(task)
            changed = true
          end

        case "tidy" then
          println("Removed " .. store.clearDone() .. " finished.")
          changed = true

        case "clear" then
          store.clear()
          changed = true

        case other then println("No command \"" .. other .. "\". Type help.")
      end

      if changed then
        if not store.save() then
          println("Could not write " .. store.path .. ".")
        end
        Main.show(store)
      end
    end
  end
end
```

### `saule.config`

```
name: "todo"
version: "0.1.0"
entry: "src/main.sau"
src_dirs: ["src"]
dependencies: ["../json"]
min_saule_version: "26.35"
```

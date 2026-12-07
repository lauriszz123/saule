---
title: "Coroutine Scheduler"
description: "Start a few tasks and step them by hand. Each task is a coroutine, and the scheduler gives every live one a turn per tick. One of the jobs fails on purpose, and takes nothing else with it."
sidebar:
  order: 9
  badge:
    text: "Advanced"
    variant: caution
---

<!-- Generated from examples/scheduler by `npm run sync-docs`. Edit the example, not this file. -->

Start a few tasks and step them by hand. Each task is a coroutine, and the scheduler gives every live one a turn per tick. One of the jobs fails on purpose, and takes nothing else with it.

[Browse this example on GitHub](https://github.com/lauriszz123/saule-examples/tree/main/scheduler)

## Run it

```sh
git clone https://github.com/lauriszz123/saule-examples.git
cd saule-examples/scheduler
saule run
```

Then type at the prompt. `help` lists what it understands.

## A session

```text
SCHEDULER  (type help)
> help
  spawn <job> [n]   start a task: count, fib, primes, collatz, crash
  tick [n]          give every live task one turn, n times over (default 1)
  run               tick until every task is over
  tasks             list the tasks
  kill <id>         drop a task
  quit              leave
> tick
Nothing to run.
> spawn fib 4
Started #1 fib. It has not run yet: type tick.
> spawn count 2
Started #2 count. It has not run yet: type tick.
> tick
  tick 1   #1 fib      fib(1) = 1
  tick 1   #2 count    1 of 2
> spawn crash 1
Started #3 crash. It has not run yet: type tick.
> spawn primes 5
Started #4 primes. It has not run yet: type tick.
> tick 2
  tick 2   #1 fib      fib(2) = 1
  tick 2   #2 count    2 of 2
  tick 2   #3 crash    working, 0 to go
  tick 2   #4 primes   prime 1 is 2
  tick 3   #1 fib      fib(3) = 2
  tick 3   #2 count    finished after 2 turns
  tick 3   #3 crash    FAILED: ran out of luck
  tick 3   #4 primes   prime 2 is 3
> tasks
  #1 fib      waiting  3 turns
  #2 count    over     2 turns
  #3 crash    over     1 turns
  #4 primes   waiting  2 turns
> spawn collatz 6
Started #5 collatz. It has not run yet: type tick.
> kill 4
Dropped #4 primes.
> run
  tick 4   #1 fib      fib(4) = 3
  tick 4   #5 collatz  6
  tick 5   #1 fib      finished after 4 turns
  tick 5   #5 collatz  3
…
```

## What it shows

- Coroutines: a function that stops at `co.yield(v)` and carries on at the next `resume()`
- `Coroutine<T>` and `Yielder<T>` as ordinary types
- A `for` loop over a coroutine, and a generator that never ends
- A failure inside a task ends that task and no other
- Functions that return functions, closing over their arguments

## The source

In reading order. `src/main.sau` is last: it is the prompt, and the program is in the files before it.

### `src/scheduler.sau`

```saule title="src/scheduler.sau"
-- Cooperative multitasking on coroutines.
--
-- A coroutine is a function that can stop in the middle (`co.yield(v)`) and
-- be picked up again where it stopped (`job.resume()`). Nothing runs in
-- parallel: a task has the whole program to itself until it yields, so
-- there is nothing to lock. The scheduler never learns what a task does.
-- It resumes each one in turn and reports what came back.

export enum Outcome
  Yielded(note: string),
  Finished,
  Failed(reason: string)
end

export class Task
  id: integer
  name: string
  steps: integer = 0
  local job: Coroutine<string>

  fn init(id: integer, name: string, job: Coroutine<string>)
    self.id = id
    self.name = name
    self.job = job
  end

  fn isDone() -> boolean
    return self.job.isDone()
  end

  -- Run the task until it next yields.
  fn step() -> Outcome
    local note: string? = self.job.resume()
    if note != nil then
      self.steps += 1
      return Outcome.Yielded(note)
    end

    -- `nil` means the task is over. `error()` tells finishing from
    -- failing: a task that fails ends, and takes nothing else with it.
    local reason: string? = self.job.error()
    if reason != nil then
      return Outcome.Failed(reason)
    end
    return Outcome.Finished
  end
end

export class Scheduler
  tick: integer = 0
  local tasks: Task[]
  local nextId: integer = 1

  fn init()
    self.tasks = {}
  end

  -- The parameter type is the whole contract: a function that is handed a
  -- `Yielder<string>`. The caller passes a function and never sees a
  -- coroutine.
  fn spawn(name: string, body: fn(Yielder<string>) -> nil) -> Task
    local task = Task(self.nextId, name, Coroutine.create(body))
    self.nextId += 1
    Table.insert(self.tasks, task)
    return task
  end

  fn alive() -> Task[]
    return Iter.filter(self.tasks, t => not t.isDone())
  end

  fn all() -> Task[]
    return self.tasks
  end

  fn find(id: integer) -> Task?
    return Iter.find(self.tasks, t => t.id == id)
  end

  -- Round-robin: every live task gets one turn. `report` is called with
  -- each task and what its turn came to.
  fn runTick(report: fn(Task, Outcome) -> nil) -> integer
    local live: Task[] = self.alive()
    if #live == 0 then
      return 0
    end

    self.tick += 1
    for task in live do
      report(task, task.step())
    end
    return #live
  end

  fn forget(task: Task)
    local at: integer? = Table.indexOf(self.tasks, task)
    if at != nil then
      Table.remove(self.tasks, at)
    end
  end
end
```

### `src/jobs.sau`

```saule title="src/jobs.sau"
-- The jobs a task can be given. Each is a function that makes the body of
-- a coroutine: a `fn(Yielder<string>) -> nil` that closes over its
-- arguments.

export class Jobs
  static fn names() -> string[]
    return {"count", "fib", "primes", "collatz", "crash"}
  end

  -- `nil` when there is no job of that name.
  static fn make(name: string, n: integer) -> (fn(Yielder<string>) -> nil)?
    return match name
      case "count" then Jobs.count(n)
      case "fib" then Jobs.fib(n)
      case "primes" then Jobs.primes(n)
      case "collatz" then Jobs.collatz(n)
      case "crash" then Jobs.crash(n)
      case _ then nil
    end
  end

  -- 1, 2, 3 … n, one per turn.
  static fn count(n: integer) -> fn(Yielder<string>) -> nil
    return fn(co: Yielder<string>)
      for i: integer = 1, n do
        co.yield(i .. " of " .. n)
      end
    end
  end

  -- The first n Fibonacci numbers. The two locals live across every yield:
  -- the function is paused, not restarted.
  static fn fib(n: integer) -> fn(Yielder<string>) -> nil
    return fn(co: Yielder<string>)
      local a: integer = 0
      local b: integer = 1
      for i: integer = 1, n do
        co.yield("fib(" .. i .. ") = " .. b)
        a, b = b, a + b
      end
    end
  end

  -- The first n primes, from a coroutine inside the coroutine: `numbers`
  -- generates candidates for ever, and the `for` loop pulls them one at a
  -- time. A generator that never ends is fine when nobody asks for the end.
  static fn primes(n: integer) -> fn(Yielder<string>) -> nil
    return fn(co: Yielder<string>)
      local numbers = Coroutine.create(fn(inner: Yielder<integer>)
        local candidate: integer = 2
        while true do
          inner.yield(candidate)
          candidate += 1
        end
      end)

      local found: integer[] = {}
      for candidate in numbers do
        if Iter.all(found, p => candidate % p != 0) then
          Table.insert(found, candidate)
          co.yield("prime " .. #found .. " is " .. candidate)
          if #found >= n then
            break
          end
        end
      end
    end
  end

  -- Halve it if even, triple it and add one if odd, until it reaches 1.
  -- Nobody knows in advance how many turns that takes.
  static fn collatz(start: integer) -> fn(Yielder<string>) -> nil
    return fn(co: Yielder<string>)
      local n: integer = Math.max(start, 1)
      while n != 1 do
        co.yield(tostring(n))
        if n % 2 == 0 then
          n = n / 2
        else
          n = 3 * n + 1
        end
      end
      co.yield("1, and that is the end of it")
    end
  end

  -- Works for a few turns and then fails. The failure ends this task and
  -- no other.
  static fn crash(after: integer) -> fn(Yielder<string>) -> nil
    return fn(co: Yielder<string>)
      for i: integer = 1, after do
        co.yield("working, " .. (after - i) .. " to go")
      end
      error("ran out of luck")
    end
  end
end
```

### `src/main.sau`

```saule title="src/main.sau"
from "scheduler" import Scheduler, Task, Outcome
from "jobs" import Jobs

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
    println("  spawn <job> [n]   start a task: " .. String.join(", ", Jobs.names()))
    println("  tick [n]          give every live task one turn, n times over (default 1)")
    println("  run               tick until every task is over")
    println("  tasks             list the tasks")
    println("  kill <id>         drop a task")
    println("  quit              leave")
  end

  static fn report(tick: integer, task: Task, outcome: Outcome)
    local what: string = match outcome
      case Outcome.Yielded(note) then note
      case Outcome.Finished then "finished after " .. task.steps .. " turns"
      case Outcome.Failed(reason) then "FAILED: " .. reason
    end
    println(String.format("  tick %-3d #%d %-8s %s", tick, task.id, task.name, what))
  end

  static fn tick(scheduler: Scheduler) -> boolean
    local ran: integer = scheduler.runTick(
      (task, outcome) => Main.report(scheduler.tick, task, outcome)
    )
    return ran > 0
  end

  static fn number(words: string[], i: integer, fallback: integer) -> integer
    local word: string? = words[i]
    if word == nil then
      return fallback
    end
    return (word as integer) ?? fallback
  end

  static fn main()
    println("SCHEDULER  (type help)")

    local scheduler = Scheduler()

    while true do
      local typed: string? = Main.ask("> ")
      if typed == nil then
        break
      end

      local words: string[] = Iter.filter(String.split(String.trim(typed), " "), w => w != "")

      match String.lower(words[1] ?? "")
        case "" then
          continue
        case "quit" then
          break
        case "exit" then
          break
        case "help" then Main.help()

        case "spawn" then
          local name: string = String.lower(words[2] ?? "")
          local job = Jobs.make(name, Main.number(words, 3, 5))
          if job == nil then
            println("A job is one of: " .. String.join(", ", Jobs.names()) .. ".")
          else
            local task: Task = scheduler.spawn(name, job)
            println(
              "Started #" .. task.id .. " " .. task.name .. ". It has not run yet: type tick."
            )
          end

        case "tick" then
          for i: integer = 1, Main.number(words, 2, 1) do
            if not Main.tick(scheduler) then
              println("Nothing to run.")
              break
            end
          end

        case "run" then
          if #scheduler.alive() == 0 then
            println("Nothing to run.")
          end

          -- A task that never ends would keep this going for ever, so there
          -- is a limit.

          local turns: integer = 0
          while turns < 200 and Main.tick(scheduler) do
            turns += 1
          end
          if #scheduler.alive() > 0 then
            println("Stopped after 200 ticks with " .. #scheduler.alive() .. " still going.")
          end

        case "tasks" then
          if #scheduler.all() == 0 then
            println("  none: try `spawn fib 6`")
          end
          for task in scheduler.all() do
            local state: string = "waiting"
            if task.isDone() then
              state = "over"
            end
            println(
              String.format("  #%d %-8s %-8s %d turns", task.id, task.name, state, task.steps)
            )
          end

        case "kill" then
          local task: Task? = scheduler.find(Main.number(words, 2, 0))
          if task == nil then
            println("There is no such task.")
          else
            scheduler.forget(task)
            println("Dropped #" .. task.id .. " " .. task.name .. ".")
          end

        case other then println("No command \"" .. other .. "\". Type help.")
      end
    end
  end
end
```

### `saule.config`

```
name: "scheduler"
version: "0.1.0"
entry: "src/main.sau"
src_dirs: ["src"]
min_saule_version: "26.34"
```

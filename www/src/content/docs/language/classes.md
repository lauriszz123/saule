---
title: "Classes"
description: "Each class lives in its own .sau file. Fields are declared at the top, followed by an fn init method (the constructor) and the rest of the methods."
sidebar:
  order: 6
---

<!-- Generated from LANGUAGE.md by `npm run sync-docs`. Edit that file, not this one. -->

### Declaring a Class

Each class lives in its own `.sau` file. Fields are declared at the top, followed by an `fn init` method (the constructor) and the rest of the methods.

```saule
export class Player
    local name: string
    local health: integer
    local speed: float

    static maxHealth: integer = 100

    fn init(name: string, health: integer, speed: float)
        self.name = name
        self.health = health
        self.speed = speed
    end

    fn greet()
        print("Hi, I am " .. self.name)
    end

    fn damage(amount: integer)
        self.health = self.health - amount
    end

    fn isAlive() -> boolean
        return self.health > 0
    end

    local fn secret()
        print("This is private")
    end

    static fn getMaxHealth() -> integer
        return maxHealth
    end
end
```

`fn init` is the **only** constructor — there is no `constructor` keyword.

### Instantiation

Call the class as if it were a function:

```saule
class Player
    name: string = ""
    health: integer = 0
    score: integer = 0

    fn init(name: string, health: integer, score: integer)
        self.name = name
        self.health = health
        self.score = score
    end

    fn greet()
        println("Hi, I am " .. self.name)
    end
end

local p: Player = Player("Arthur", 100, 5)

p.greet()                       -- Hi, I am Arthur
```

### Implicit `self`

Inside a method body, `self` is always in scope if it is a non `static` and in an **instance method** (and `init`), so `self` is the instance.

In addition, every class member — static fields, static methods, instance methods — is reachable by its **bare name** from inside any method of the same class. Local variables and parameters can shadow them, which is the wanted behaviour.

```saule
class Counter
    local count: integer = 0

    static local cap: integer = 10

    fn tick()
        if self.count >= cap then
            return
        end

        self.count = self.count + 1
        self.report()
    end

    fn report()
        print("Count is " .. self.count)
    end
end
```

### Access Modifiers

| Syntax                          | Access                       |
| ------------------------------- | ---------------------------- |
| `name: string`                  | public field                 |
| `local name: string`            | private field                |
| `fn method()`                   | public method                |
| `local fn method()`             | private method               |
| `static field: T = value`       | class-level, shared, public  |
| `static local field: T = value` | class-level, shared, private |

### Field Initialization

The rule for [locals](/saule/language/variables/#nullable-without-initializer) holds for fields too: a non-nullable field is never allowed to start out `nil`. Every field must therefore get its value from one of three places — a default in the declaration, an assignment in `init`, or a `?` on its type:

```saule
class Player
    local name: string = "anon"     -- ok: default
    local level: integer            -- ok: `init` assigns it
    local clan: string?             -- ok: nullable, starts nil

    fn init(level: integer)
        self.level = level
    end
end
```

Leave all three off and the field is reported at compile time:

```saule
class Player
    local level: integer            -- ERROR: never initialized
end
```

That covers a class with no `init` at all (there is nowhere to assign the field) as well as an `init` that forgets one.

Static fields are stricter — nothing runs before the first read of a static, so `init` is not an option and the value has to be in the declaration:

```saule
class Board
    static local scores: table<integer> = {}    -- ok
    static local pending: table<integer>?       -- ok, starts nil
    static local totals: table<integer>         -- ERROR: never initialized
end
```

### Constant Fields

A field declared `const` is set by its default or by `self.field = ...` in its own class's `init`, and never after. `init` may set it on any path, and more than once; everywhere else a write is a compile error:

```saule
class Player
    const id: integer
    const tags: table<string> = {}
    static const maxHealth: integer = 100

    fn init(id: integer)
        self.id = id                -- ok: in `init`
    end

    fn rename(id: integer)
        self.id = id                -- ERROR: cannot assign to constant field `Player.id`
        Table.insert(self.tags, "renamed")  -- ok: only the field is constant
    end
end

local p = Player(1)
p.id = 2                            -- ERROR
Player.maxHealth = 50               -- ERROR: cannot assign to static constant
```

`const` combines with `static` and `local` in any order. A `static const` has no `init` to set it, so its value is in its declaration. Inside `init` the one write allowed is to `self`'s own field, directly — not from a lambda written there, which can run after the object is built, not on another object of the class, and not from a subclass's `init`, which runs after its parent's has set the field. A subclass may redeclare an inherited `const` field with a new default, but only as `const`: a redeclared field is the same field.

### Static Members

Static fields and methods belong to the class itself, not to instances. They are accessed via the class name from the outside, or by bare name (or `self.name` in a `static fn`) from inside:

```saule
class Player
    static maxHealth: integer = 100

    static fn getMaxHealth() -> integer
        return Player.maxHealth
    end
end

println(Player.maxHealth)       -- 100
println(Player.getMaxHealth())  -- 100
```

Static fields are shared across all instances. Modifying them affects the class globally:

```saule
class Player
    static maxHealth: integer = 100
end

Player.maxHealth = 200
println(Player.maxHealth)       -- 200
```

Only the word `static` makes a field shared. Every other field, public or
`local`, with a default or without, belongs to each instance: its default
runs at construction, and it is writable like any other field. Whether the
class has an `init` changes nothing about that.

```saule
class Counter
    n: integer = 0                  -- one per instance
    local built: integer = 0        -- private, and still one per instance
    static local total: integer = 0 -- one, shared by every Counter
end

local a: Counter = Counter()
local b: Counter = Counter()
a.n = 5                             -- ok; `b.n` is still 0
```

A class used as a small module keeps its shared state in `static local`
fields, reachable by bare name from its static methods:

```saule
class Person
    name: string = ""

    fn init(name: string)
        self.name = name
    end

    fn introduce()
        println("I am " .. self.name)
    end
end

class Main
    static local lauris: Person = Person("Laurynas")

    static fn main()
        lauris.introduce()     -- `lauris` resolves via the class
    end
end

Main.main()                    -- I am Laurynas
```

Before 26.34, a class with **no** `fn init` promoted its private defaulted
fields to statics. Code that relied on that sharing needs `static local`.

### Inheritance

Use `extends` to inherit from another class. Call the parent's `init` with `self.super(...)` from inside `init`:

```saule
export class Entity
    name: string

    fn init(name: string)
        self.name = name
    end

    fn getName() -> string
        return self.name
    end
end

export class Player extends Entity
    local health: integer
    local speed: float

    fn init(name: string, health: integer, speed: float)
        self.super(name)

        self.health = health
        self.speed = speed
    end

    fn greet()
        print("Hi, I am " .. self.getName())
    end
end
```

Rules:

- A class can only extend **one** parent
- Private members from the parent are **not accessible** in the child
- Public and static members are inherited

### Overriding

Redeclaring an inherited method overrides it. The override has to be usable
everywhere the parent's version was, because a caller holding the parent type
cannot know which one it will get. The checker enforces:

- **Same parameter count and types.** Widening or renaming the shape of the
  call is a compile error.
- **A return type the parent's callers accept.** Narrowing is fine — an
  override may return a _subclass_ of what the parent declared. Returning
  something unrelated is a compile error.
- **Instance stays instance, static stays static.**

```saule
class Base
    fn get() -> integer
        return 1
    end
end

class Derived extends Base
    fn get() -> string        -- ERROR: the parent returns `integer`
        return "oops"
    end
end
```

`fn init` is exempt — constructors aren't dispatched through a parent
reference, so a subclass constructor may take whatever parameters it needs
and forward what the parent wants via `self.super(...)`.

Inside an instance method, use `self.super.method(...)` to call the nearest
ancestor's implementation of `method` on the same instance. This bypasses the
current override. Private ancestor methods are not accessible this way.

If a method wasn't meant to override anything, give it a different name.

### Generic Classes

A class takes type parameters after its name, and they are in scope for every field, method signature and body inside it:

```saule
class Box<T>
    value: T

    fn init(value: T)
        self.value = value
    end

    fn get() -> T
        return self.value
    end
end

local ints: Box<integer> = Box(5)
local n: integer = ints.get()       -- `T` is `integer` here

local words: Box<string> = Box("hi")
local s: string = words.get()       -- and `string` here
```

The argument is **inferred from the constructor** when it is not written, so `local b = Box(5)` gives a `Box<integer>` and `b.get() + 1` type-checks. Several parameters bind independently, each from the position it appears in:

```saule
class Pair<A, B>
    left: A
    right: B

    fn init(left: A, right: B)
        self.left = left
        self.right = right
    end

    fn first() -> A
        return self.left
    end
end

local p = Pair(7, "seven")          -- Pair<integer, string>
local n: integer = p.first()
```

Type arguments are **invariant**, the same rule [table elements](/saule/language/tables/#element-types-are-invariant) follow and for the same reason: a `Box<string>` accepted into a `Box<integer>` slot would be an alias through which the wrong type could be written back.

```saule
class Box<T>
    local value: T
    fn init(value: T)
        self.value = value
    end
end

local b: Box<integer> = Box("no")   -- ERROR: Box<string> is not Box<integer>
```

```saule
class Box<T>
    local value: T
    fn init(value: T)
        self.value = value
    end
end

local c: Box<integer, string> = Box(1)  -- ERROR: `Box` expects 1 type argument
```

Naming the class **without** its arguments means "some instantiation, unknown which", and is accepted against any of them:

```saule
class Box<T>
    local value: T

    fn init(value: T)
        self.value = value
    end

    fn get() -> T
        return self.value
    end
end

local any: Box = Box(1)             -- ok
local back: Box<integer> = any      -- ok
println(back.get())                 -- 1
```

Like a function's, a class's type parameters are erased at runtime — they constrain the program, they don't reach it.

---

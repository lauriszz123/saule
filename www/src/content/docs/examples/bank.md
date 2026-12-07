---
title: "Bank"
description: "Three kinds of account, money that cannot lose a cent, and a bank that refuses what it should. Money is a class that adds, compares and prints like a number."
sidebar:
  order: 8
  badge:
    text: "Advanced"
    variant: caution
---

<!-- Generated from examples/bank by `npm run sync-docs`. Edit the example, not this file. -->

Three kinds of account, money that cannot lose a cent, and a bank that refuses what it should. `Money` is a class that adds, compares and prints like a number.

[Browse this example on GitHub](https://github.com/lauriszz123/saule-examples/tree/main/bank)

## Run it

```sh
git clone https://github.com/lauriszz123/saule-examples.git
cd saule-examples/bank
saule run
```

Then type at the prompt. `help` lists what it understands.

## A session

```text
BANK  (type help)
> help
  open <name> [savings|checking]   open an account
  deposit <name> <amount>          pay money in
  withdraw <name> <amount>         take money out
  transfer <from> <to> <amount>    move money between accounts
  history <name>                   the last few movements
  accounts                         every account and the total
  month                            end the month: interest and fees
  quit                             leave
> accounts
  no accounts yet: try `open ada savings`
> open ada savings
Opened a savings account for ada.
> open grace checking
Opened a checking account for grace.
> open linus
Opened a plain account for linus.
> deposit ada 1200
ada has $1200.00.
> deposit grace 80.50
grace has $80.50.
> withdraw grace 150
grace has -$69.50.
> withdraw grace 500
grace cannot take out $500.00: only $30.50 is available.
  That is $469.50 short.
> transfer ada linus 250.25
Moved $250.25 from ada to linus.
> transfer ada alan 10
There is no account for "alan".
> deposit linus lots
Refused: "lots" is not an amount: write 12 or 12.50.
> open ada
Refused: ada already has an account.
> withdraw ada 100
ada has $849.75.
> withdraw ada 100
ada has $749.75.
> withdraw ada 100
Refused: a savings account allows three withdrawals a month.
> withdraw ada 100
Refused: a savings account allows three withdrawals a month.
> accounts
  ada       savings   $749.75
  grace     checking  -$69.50
  linus     plain     $250.25
  total               $930.50
…
```

## What it shows

- Operator overloading: each operator is an interface, `OpAdd`, `OpCompare`, `OpToString`
- `Assignable`: `local fee: Money = 5` builds a `Money` from a whole number
- Inheritance and overriding: `Savings` and `Checking` extend `Account`
- A generic class, `History<T>`, and `Iterable` for `for … in`
- `OpIndex`: `bank["ada"]` finds the account or throws
- A family of errors under `Error`, and a `catch` clause for each, the narrow ones first

## The source

In reading order. `src/main.sau` is last: it is the prompt, and the program is in the files before it.

### `src/money.sau`

```saule title="src/money.sau"
-- An amount of money, kept in cents so that it is always exact.
--
-- Each interface in the `implements` list turns on one piece of syntax:
--
--   OpAdd, OpSub     a + b, a - b
--   OpNeg            -a
--   OpEq             a == b, a != b
--   OpCompare        a < b, a <= b, a > b, a >= b
--   OpToString       tostring(a), println(a), a .. "text"
--   Assignable       local fee: Money = 5
export class Money implements OpAdd<Money, Money>, OpSub<Money, Money>, OpNeg<Money>, OpEq<Money>, OpCompare<Money>, OpToString, Assignable<integer>
  local cents: integer

  fn init(cents: integer)
    self.cents = cents
  end

  -- `local fee: Money = 5` runs this: a whole number of units, where a
  -- `Money` is expected, becomes one.
  static fn of(units: integer) -> Money
    return Money(units * 100)
  end

  -- "12", "12.5" and "12.50" are amounts. Anything else is `nil`, and the
  -- return type makes the caller deal with that.
  static fn parse(text: string) -> Money?
    local parts: string[]? = String.match(text, "^(%d+)%.?(%d?%d?)$")
    if parts == nil then
      return nil
    end

    local units: integer = (parts[1] as integer) ?? 0
    local fraction: string = String.padEnd(parts[2] ?? "", 2, "0")
    return Money(units * 100 + ((fraction as integer) ?? 0))
  end

  fn add(other: Money) -> Money
    return Money(self.cents + other.cents)
  end

  fn sub(other: Money) -> Money
    return Money(self.cents - other.cents)
  end

  fn neg() -> Money
    return Money(-self.cents)
  end

  fn equals(other: Money) -> boolean
    return self.cents == other.cents
  end

  -- Negative when this is the smaller, zero when equal, positive otherwise.
  fn compare(other: Money) -> integer
    return self.cents - other.cents
  end

  -- A share of the amount, rounded to the cent: `balance.percent(1.5)`.
  fn percent(rate: float) -> Money
    return Money(Math.round(self.cents as float * rate / 100.0))
  end

  fn isZero() -> boolean
    return self.cents == 0
  end

  fn toString() -> string
    local sign: string = ""
    if self.cents < 0 then
      sign = "-"
    end
    local abs: integer = Math.abs(self.cents)
    return sign .. "$" .. (abs / 100) .. "." .. String.padStart(tostring(abs % 100), 2, "0")
  end
end
```

### `src/errors.sau`

```saule title="src/errors.sau"
from "money" import Money

-- What the bank refuses. Each is a class of its own that extends `Error`,
-- so a `catch` can take one kind and leave the others, or take `Error` and
-- have them all. The message is what a person reads; the fields are for
-- the program.

export class InsufficientFunds extends Error
  owner: string
  wanted: Money
  available: Money

  fn init(owner: string, wanted: Money, available: Money)
    self.super(owner .. " cannot take out " .. wanted .. ": only " .. available .. " is available")
    self.owner = owner
    self.wanted = wanted
    self.available = available
  end
end

export class NoSuchAccount extends Error
  name: string

  fn init(name: string)
    self.super("there is no account for \"" .. name .. "\"")
    self.name = name
  end
end

-- Nothing to add to an `Error` but its name: the constructor is inherited.
export class Refused extends Error
end
```

### `src/history.sau`

```saule title="src/history.sau"
-- The last few of anything, oldest first. `T` is filled in where it is
-- used: an account keeps a `History<string>`.
--
-- Implementing `Iterable<T>` is what lets `for line in history do` work.
export class History<T> implements Iterable<T>
  local items: T[]
  local limit: integer

  fn init(limit: integer = 8)
    self.items = {}
    self.limit = limit
  end

  fn add(item: T)
    Table.insert(self.items, item)
    if #self.items > self.limit then
      Table.remove(self.items, 1)
    end
  end

  fn count() -> integer
    return #self.items
  end

  -- A function that hands out the next item each time it is called, and
  -- `nil` when there are no more. The closure keeps its own place.
  fn iter() -> fn() -> T?
    local i: integer = 0
    return fn() -> T?
      i += 1
      return self.items[i]
    end
  end
end
```

### `src/account.sau`

```saule title="src/account.sau"
from "money" import Money
from "errors" import InsufficientFunds, Refused
from "history" import History

-- What every kind of account can do at the end of a month.
export interface MonthEnd
  fn monthEnd() -> string?
end

-- A plain account: money in, money out, never below zero.
export class Account implements MonthEnd
  owner: string
  balance: Money
  history: History<string>

  fn init(owner: string)
    self.owner = owner
    self.balance = Money(0)
    self.history = History()
  end

  fn kind() -> string
    return "plain"
  end

  -- The least the balance may be. A subclass that allows an overdraft
  -- overrides this, and `withdraw` below needs no change.
  fn floor() -> Money
    return Money(0)
  end

  fn deposit(amount: Money)
    self.balance = self.balance + amount
    self.history.add("+" .. amount .. "  balance " .. self.balance)
  end

  fn withdraw(amount: Money)
    local available: Money = self.balance - self.floor()
    if amount > available then
      throw InsufficientFunds(self.owner, amount, available)
    end
    self.balance = self.balance - amount
    self.history.add("-" .. amount .. "  balance " .. self.balance)
  end

  -- Nothing happens to a plain account at the end of a month.
  fn monthEnd() -> string?
    return nil
  end

  fn describe() -> string
    return String.padEnd(self.owner, 10) .. String.padEnd(self.kind(), 10) .. self.balance
  end
end

-- Earns interest, and allows only three withdrawals a month.
export class Savings extends Account
  local rate: float
  local withdrawals: integer = 0

  fn init(owner: string, rate: float = 1.5)
    self.super(owner)
    self.rate = rate
  end

  fn kind() -> string
    return "savings"
  end

  fn withdraw(amount: Money)
    if self.withdrawals >= 3 then
      throw Refused("a savings account allows three withdrawals a month")
    end

    local available: Money = self.balance
    if amount > available then
      throw InsufficientFunds(self.owner, amount, available)
    end
    self.balance = self.balance - amount
    self.withdrawals += 1
    self.history.add("-" .. amount .. "  balance " .. self.balance)
  end

  fn monthEnd() -> string?
    self.withdrawals = 0
    local interest: Money = self.balance.percent(self.rate)
    if interest.isZero() then
      return nil
    end
    self.deposit(interest)
    return self.owner .. " earns " .. interest .. " interest"
  end
end

-- May go below zero, down to a limit, and pays a fee for a month spent there.
export class Checking extends Account
  local overdraft: Money

  -- A caller may pass a whole number for the limit: a parameter of type
  -- `Money` converts it, as `Checking(name, 100)` in `bank.sau` does.
  fn init(owner: string, overdraft: Money)
    self.super(owner)
    self.overdraft = overdraft
  end

  fn kind() -> string
    return "checking"
  end

  fn floor() -> Money
    return -self.overdraft
  end

  fn monthEnd() -> string?
    local zero: Money = 0
    if self.balance >= zero then
      return nil
    end
    local fee: Money = 5
    self.balance = self.balance - fee
    self.history.add("-" .. fee .. "  overdraft fee, balance " .. self.balance)
    return self.owner .. " pays a " .. fee .. " overdraft fee"
  end
end
```

### `src/bank.sau`

```saule title="src/bank.sau"
from "money" import Money
from "account" import Account, Savings, Checking
from "errors" import NoSuchAccount, Refused

-- The accounts, by owner.
--
-- `OpIndex` makes `bank["ada"]` a lookup that either finds the account or
-- throws: the caller never holds a `nil`. `Iterable` makes `for account in
-- bank` go through them in the order they were opened.
export class Bank implements OpIndex<string, Account>, Iterable<Account>
  local accounts: table<string, Account>
  local order: string[]

  fn init()
    self.accounts = {}
    self.order = {}
  end

  fn index(name: string) -> Account
    local account: Account? = self.accounts[name]
    if account == nil then
      throw NoSuchAccount(name)
    end
    return account
  end

  fn open(name: string, kind: string) -> Account
    if self.accounts[name] != nil then
      throw Refused(name .. " already has an account")
    end

    -- All three are an `Account` to everything outside this function.
    local account: Account = Account(name)
    if kind == "savings" then
      account = Savings(name)
    elseif kind == "checking" then
      account = Checking(name, 100)
    elseif kind != "plain" then
      throw Refused("an account is plain, savings or checking, not \"" .. kind .. "\"")
    end

    self.accounts[name] = account
    Table.insert(self.order, name)
    return account
  end

  -- Both halves or neither: the money is taken first, and taking it is the
  -- half that can fail.
  fn transfer(payer: string, payee: string, amount: Money)
    local source: Account = self[payer]
    local target: Account = self[payee]
    if payer == payee then
      throw Refused("that is the same account")
    end
    source.withdraw(amount)
    target.deposit(amount)
  end

  fn total() -> Money
    local sum: Money = 0
    for account in self do
      sum = sum + account.balance
    end
    return sum
  end

  fn count() -> integer
    return #self.order
  end

  fn iter() -> fn() -> Account?
    local i: integer = 0
    return fn() -> Account?
      i += 1
      local name: string? = self.order[i]
      if name == nil then
        return nil
      end
      return self.accounts[name]
    end
  end
end
```

### `src/main.sau`

```saule title="src/main.sau"
from "money" import Money
from "bank" import Bank
from "account" import Account
from "errors" import InsufficientFunds, NoSuchAccount, Refused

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
    println("  open <name> [savings|checking]   open an account")
    println("  deposit <name> <amount>          pay money in")
    println("  withdraw <name> <amount>         take money out")
    println("  transfer <from> <to> <amount>    move money between accounts")
    println("  history <name>                   the last few movements")
    println("  accounts                         every account and the total")
    println("  month                            end the month: interest and fees")
    println("  quit                             leave")
  end

  -- The word at `i`, which has to be there.
  static fn word(words: string[], i: integer, what: string) -> string
    local word: string? = words[i]
    if word == nil then
      throw Refused("missing " .. what)
    end
    return word
  end

  static fn amount(words: string[], i: integer) -> Money
    local text: string = Main.word(words, i, "the amount")
    local money: Money? = Money.parse(text)
    if money == nil then
      throw Refused("\"" .. text .. "\" is not an amount: write 12 or 12.50")
    end
    if money.isZero() then
      throw Refused("the amount has to be more than nothing")
    end
    return money
  end

  static fn run(bank: Bank, words: string[])
    match String.lower(words[1] ?? "")
      case "help" then Main.help()

      case "open" then
        local account: Account = bank.open(
          Main.word(words, 2, "the name"),
          String.lower(words[3] ?? "plain")
        )
        println("Opened a " .. account.kind() .. " account for " .. account.owner .. ".")

      case "deposit" then
        local account: Account = bank[Main.word(words, 2, "the name")]
        account.deposit(Main.amount(words, 3))
        println(account.owner .. " has " .. account.balance .. ".")

      case "withdraw" then
        local account: Account = bank[Main.word(words, 2, "the name")]
        account.withdraw(Main.amount(words, 3))
        println(account.owner .. " has " .. account.balance .. ".")

      case "transfer" then
        local payer: string = Main.word(words, 2, "who it is from")
        local payee: string = Main.word(words, 3, "who it is to")
        local sum: Money = Main.amount(words, 4)
        bank.transfer(payer, payee, sum)
        println("Moved " .. sum .. " from " .. payer .. " to " .. payee .. ".")

      case "history" then
        local account: Account = bank[Main.word(words, 2, "the name")]
        if account.history.count() == 0 then
          println("  nothing yet")
        end
        for line in account.history do
          println("  " .. line)
        end

      case "accounts" then
        if bank.count() == 0 then
          println("  no accounts yet: try `open ada savings`")
          return
        end
        for account in bank do
          println("  " .. account.describe())
        end
        println("  " .. String.padEnd("total", 20) .. bank.total())

      case "month" then
        local quiet: boolean = true
        for account in bank do
          local note: string? = account.monthEnd()
          if note != nil then
            println("  " .. note)
            quiet = false
          end
        end
        if quiet then
          println("  nothing to report")
        end

      case other then println("No command \"" .. other .. "\". Type help.")
    end
  end

  static fn main()
    println("BANK  (type help)")

    local bank = Bank()
    local refused: integer = 0

    while true do
      local typed: string? = Main.ask("> ")
      if typed == nil then
        break
      end

      local words: string[] = Iter.filter(String.split(String.trim(typed), " "), w => w != "")
      if #words == 0 then
        continue
      end
      if words[1] == "quit" or words[1] == "exit" then
        break
      end

      -- The clauses are tried in order, the narrow ones first. Whatever
      -- happens, the command either ran whole or changed nothing.
      try
        Main.run(bank, words)
      catch e: InsufficientFunds
        -- An error is an object: this one says how much was asked for and
        -- how much there is, so the reply can work out the difference.
        println(e.message .. ".")
        println("  That is " .. (e.wanted - e.available) .. " short.")
        refused += 1
      catch e: NoSuchAccount
        println("There is no account for \"" .. e.name .. "\".")
        refused += 1
      catch e: Refused
        println("Refused: " .. e.message .. ".")
        refused += 1
      catch e: Error
        -- Everything else is an `Error` too, a mistake in this program
        -- included: the prompt says so and carries on.
        println("Something went wrong: " .. e.message .. ".")
      end
    end

    println(
      bank.count() .. " accounts holding " .. bank.total() .. "; " .. refused .. " commands refused."
    )
  end
end
```

### `saule.config`

```
name: "bank"
version: "0.1.0"
entry: "src/main.sau"
src_dirs: ["src"]
min_saule_version: "26.35"
```

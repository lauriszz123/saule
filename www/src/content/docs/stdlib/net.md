---
title: "Net"
description: "TCP and UDP sockets, host name lookup, and tasks: functions that take turns on one thread, so one program can serve many connections at once without…"
---

<!-- Generated from DOCS.md by `npm run sync-docs`. Edit that file, not this one. -->

TCP and UDP sockets, host name lookup, and **tasks**: functions that take
turns on one thread, so one program can serve many connections at once
without threads or callbacks.

Every call reads like a blocking one. Outside a task it *is* one: `read`
waits until something arrives. Inside a task it waits too, but while it does
the other tasks run. Nothing is marked `async`, and the same function works
in both places.

```saule
local server = Net.listen("127.0.0.1", 8080)
Net.spawn(fn()
  while true do
    local client = server.accept()
    Net.spawn(fn()
      local line = client.readLine()
      while line != nil do
        client.write("you said: " .. line .. "\n")
        line = client.readLine()
      end
      client.close()
    end)
  end
end)
Net.run()
```

Available on Linux, macOS and Windows. TLS is not built in yet.

### Tasks

<div class="api-list">
<details class="api-entry" id="net-spawn">
<summary><code class="api-sig"><span class="sig-fn">Net.spawn</span><span class="sig-punct">(</span><span class="sig-param">body</span><span class="sig-punct">:</span> <span class="sig-punct">(</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


Adds a task: `body` runs when `Net.run` gets to it. A task can spawn more,
and they run in the same `Net.run`.

`body` must be a Saule function, since a built-in one cannot be suspended.


</details>
</div>

<div class="api-list">
<details class="api-entry" id="net-run">
<summary><code class="api-sig"><span class="sig-fn">Net.run</span><span class="sig-punct">(</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


Runs the tasks until every one has finished, including those spawned along
the way. Each round resumes, in the order they were spawned, every task
that can go on. A task runs until it finishes or reaches a `Net` call that
has to wait. When none can go on, `run` waits for the first socket to be
ready or the nearest timeout.

**A task that fails does not stop the others.** Its error is printed to
stderr as `a task failed: …`, and the rest carry on. Catch inside the task
to handle it yourself.

Calling `Net.run` from inside a task fails with a `RuntimeError`: spawn
instead.


</details>
</div>

<div class="api-list">
<details class="api-entry" id="net-sleep">
<summary><code class="api-sig"><span class="sig-fn">Net.sleep</span><span class="sig-punct">(</span><span class="sig-param">seconds</span><span class="sig-punct">:</span> <span class="sig-type">float</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-kw">nil</span></code></summary>


In a task, lets the others run for `seconds`. Elsewhere, waits like
`Os.sleep`. `Net.sleep(0)` gives the other tasks one turn.

```saule
for name in {"a", "b"} do
  Net.spawn(fn()
    for i = 1, 2 do
      println(name .. i)
      Net.sleep(0)
    end
  end)
end
Net.run()   -- a1, b1, a2, b2
```

**What can't wait in a task.** A `Net` call made inside a callback, such as
the function given to `Iter.map` or `Table.sort`, cannot hand the turn to
the other tasks. It waits where it is, and holds them up until it returns.
Make socket calls from the task's own body.


</details>
</div>

### TCP

<div class="api-list">
<details class="api-entry" id="net-connect">
<summary><code class="api-sig"><span class="sig-fn">Net.connect</span><span class="sig-punct">(</span><span class="sig-param">host</span><span class="sig-punct">:</span> <span class="sig-type">string</span><span class="sig-punct">,</span> <span class="sig-param">port</span><span class="sig-punct">:</span> <span class="sig-type">integer</span><span class="sig-punct">,</span> <span class="sig-param">timeout</span><span class="sig-punct">:</span> <span class="sig-type">float</span><span class="sig-punct">?</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-type">TcpStream</span></code></summary>


A connection to `host`, which may be a name or an address. Each address the
name resolves to is tried in turn, until one accepts. With `timeout`, it
gives up after that many seconds.


</details>
</div>

<div class="api-list">
<details class="api-entry" id="net-listen">
<summary><code class="api-sig"><span class="sig-fn">Net.listen</span><span class="sig-punct">(</span><span class="sig-param">host</span><span class="sig-punct">:</span> <span class="sig-type">string</span><span class="sig-punct">,</span> <span class="sig-param">port</span><span class="sig-punct">:</span> <span class="sig-type">integer</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-type">TcpListener</span></code></summary>


A listener on `host`'s first address. Use `"0.0.0.0"` for every IPv4
interface and `"127.0.0.1"` for this machine only. Port `0` takes a free
port; `port()` tells you which.

| `TcpListener` method | |
|---|---|
| `l.accept() -> TcpStream` | the next connection, waiting for one |
| `l.port() -> integer` | the port it listens on |
| `l.close()` | stops listening |

| `TcpStream` method | |
|---|---|
| `s.read(max: integer?) -> bytes?` | what has arrived, up to `max` bytes (64 KiB by default), waiting until something has; `nil` once the other side has finished |
| `s.readLine() -> string?` | the next line, without its `\n` or `\r\n`; the last, unterminated line as it is; then `nil` |
| `s.readAll() -> bytes` | everything until the other side finishes |
| `s.write(data: bytes)` | all of `data`, which may also be a `string`, waiting while the other side catches up |
| `s.setTimeout(seconds: float?)` | how long one read or write may wait; `nil` (the default) waits for as long as it takes |
| `s.peer() -> string` | the other side's address, as `"127.0.0.1:52114"` |
| `s.port() -> integer` | this side's port |
| `s.close()` | closes the connection |

TCP is a stream, not a series of messages: two `write`s can arrive as one
`read`, and one `write` as two. Use `readLine`, or your own framing, to find
where a message ends.


</details>
</div>

### UDP

<div class="api-list">
<details class="api-entry" id="net-udp">
<summary><code class="api-sig"><span class="sig-fn">Net.udp</span><span class="sig-punct">(</span><span class="sig-param">host</span><span class="sig-punct">:</span> <span class="sig-type">string</span><span class="sig-punct">?</span><span class="sig-punct">,</span> <span class="sig-param">port</span><span class="sig-punct">:</span> <span class="sig-type">integer</span><span class="sig-punct">?</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-type">UdpSocket</span></code></summary>


A socket bound to `host` and `port`. With neither, it is bound to a free
port on every IPv4 interface, which suits a client.

| `UdpSocket` method | |
|---|---|
| `u.sendTo(data: bytes, host: string, port: integer)` | one datagram; `data` may also be a `string` |
| `u.receive(max: integer?) -> (bytes, string, integer)` | the next datagram, and the address and port it came from; past `max` bytes (64 KiB by default) the rest of it is dropped |
| `u.setTimeout(seconds: float?)` | how long one `receive` or `sendTo` may wait |
| `u.port() -> integer` | the port it is bound to |
| `u.close()` | closes it |

Each datagram is sent and received whole, or not at all. UDP does not say
whether one arrived.

```saule
local a = Net.udp("127.0.0.1", 0)
local b = Net.udp("127.0.0.1", 0)
a.sendTo("ping", "127.0.0.1", b.port())
local data, host, port = b.receive()
println(Bytes.toString(data))   -- ping
```


</details>
</div>

### Names

<div class="api-list">
<details class="api-entry" id="net-resolve">
<summary><code class="api-sig"><span class="sig-fn">Net.resolve</span><span class="sig-punct">(</span><span class="sig-param">host</span><span class="sig-punct">:</span> <span class="sig-type">string</span><span class="sig-punct">)</span> <span class="sig-arrow">-&gt;</span> <span class="sig-type">table</span><span class="sig-punct">&lt;</span><span class="sig-type">string</span><span class="sig-punct">&gt;</span></code></summary>


The addresses `host` resolves to, IPv4 and IPv6, each once. The lookup
asks the operating system, and blocks even inside a task.


</details>
</div>

### `NetError`

Every `Net` failure is a `NetError`: a [`RuntimeError`](/saule/stdlib/prelude-always-in-scope/#runtimeerror) with
a `kind` that a program can decide on.

| `kind` | when |
|---|---|
| `"refused"` | nothing is listening there |
| `"timeout"` | the timeout passed first |
| `"notFound"` | the host name has no address |
| `"reset"` | the other side dropped the connection |
| `"closed"` | the socket was closed by this program |
| `"addressInUse"` | the port is taken |
| `"other"` | anything else; `message` says what |

```saule
try
  local conn = Net.connect("127.0.0.1", 9, 2.0)
  conn.close()
catch e: NetError
  if e.kind == "refused" then
    println("nobody is listening")
  else
    println(e.message)
  end
end
```

`catch e: RuntimeError` and `catch e: Error` catch it too. Narrow with
`e is NetError` to read `kind`. Passing a wrong argument, such as a negative
timeout, is a plain `RuntimeError`: that is a mistake in the program, not
something the network did.

---

//! `Net` — TCP, UDP and name lookup, with tasks that wait without blocking.
//!
//! ```saule
//! local conn = Net.connect("example.com", 80)
//! conn.write("GET / HTTP/1.0\r\nHost: example.com\r\n\r\n")
//! local reply = conn.readAll()
//! conn.close()
//! ```
//!
//! Outside a task every call waits for its answer, as a file read does. Inside
//! a task — a function `Net.spawn` was given, run by `Net.run` — a call that
//! has to wait parks the task instead ([`crate::park`]), and the others run
//! until its socket is ready. One server then serves many clients on one
//! thread, written as straight-line code:
//!
//! ```saule
//! local server = Net.listen("127.0.0.1", 8080)
//! Net.spawn(fn()
//!   while true do
//!     local client = server.accept()
//!     Net.spawn(fn()
//!       client.write(client.readLine() ?? "")
//!       client.close()
//!     end)
//!   end
//! end)
//! Net.run()
//! ```
//!
//! Statics: `connect`, `listen`, `udp`, `resolve`, `spawn`, `run`, `sleep`.
//! Values: `TcpStream` ([`tcp`]), `TcpListener`, `UdpSocket` ([`udp`]).
//!
//! A failure is a `NetError`: a `RuntimeError` with a `kind` saying what
//! went wrong in a word a program can test — see [`kind_of`]. Name lookup
//! (`getaddrinfo`) waits even in a task; nothing else does.

pub(crate) mod poller;
mod task;
mod tcp;
mod udp;

use std::cell::RefCell;
use std::ffi::c_void;
use std::io;
use std::net::{SocketAddr, ToSocketAddrs};
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::fxhash::fxmap;
use crate::native_packages::NativePackage;
use crate::park::{self, Interest, Resumed, Wait};
use crate::prelude::Prelude;
use crate::value::{
    ClassObject, ForeignClass, ForeignObject, NativeClosure, SauleBytes, SauleStr, TableObject,
    Value,
};

/// The import name the package's classes carry.
const PACKAGE: &str = "#net";

/// A static of `Net`, or a method of one of its classes.
type Native = fn(&[Value]) -> Result<Vec<Value>, String>;

/// The class a failure arrives as.
pub const NET_ERROR: &str = "NetError";

/// Auto-prelude'd, as `Os` is: sockets are a facility of the language's
/// runtime, which a package written in Saule builds HTTP and the rest on.
pub static NET_PACKAGE: NativePackage = NativePackage {
    name: "net",
    version: saule_version::VERSION,
    install,
    exports: &["Net", NET_ERROR],
    register_sigs,
    builtins: net_builtins,
    auto_prelude: true,
};

/// `NetError`, as a program would declare it. The VM makes the class the
/// first time one is thrown, below the program's own `RuntimeError`.
pub const NET_ERROR_SOURCE: &str = "\
--- A failure of a `Net` call: a connection refused, a timeout, a host
--- that cannot be found. It extends `RuntimeError`, so `catch e:
--- RuntimeError` takes it too.
class NetError extends RuntimeError
  --- What went wrong, in one word: `\"refused\"`, `\"timeout\"`,
  --- `\"notFound\"`, `\"reset\"`, `\"closed\"`, `\"addressInUse\"` or
  --- `\"other\"`.
  kind: string
end
";

/// `NetError` as the checker sees it, read off [`NET_ERROR_SOURCE`].
fn net_builtins() -> saule_semantic::builtins::Builtins {
    let tokens = saule_lexer::Lexer::new(NET_ERROR_SOURCE)
        .tokenize()
        .expect("NetError lexes");
    let module = saule_parser::parse(tokens).expect("NetError parses");
    let (classes, ..) = saule_semantic::registry::build_registry(&module);
    saule_semantic::builtins::Builtins {
        classes,
        ..Default::default()
    }
}

pub fn install(env: &Rc<RefCell<Prelude>>) {
    let mut statics = fxmap();
    let mut def = |name: &'static str, func: Native| {
        statics.insert(
            name.rsplit('.').next().expect("a name").to_string(),
            native(name, func),
        );
    };
    def("Net.connect", tcp::connect);
    def("Net.listen", tcp::listen);
    def("Net.udp", udp::bind);
    def("Net.resolve", resolve);
    def("Net.spawn", task::spawn);
    def("Net.run", task::run);
    def("Net.sleep", task::sleep);
    let class = ClassObject {
        interfaces: Vec::new(),
        name: "Net".to_string(),
        parent: None,
        layout: Default::default(),
        methods: Default::default(),
        static_fields: RefCell::new(statics.into_iter().collect()),
        slot_statics: None,
        static_methods: Default::default(),
    };
    env.borrow_mut()
        .define("Net".to_string(), Value::Class(Rc::new(class)));
}

/// Register native signatures for the typechecker.
pub fn register_sigs() {
    use crate::stdlib::sigs::{
        register, register_module, register_overloads, t_function, t_named, t_nullable, t_table,
    };
    let s = || t_named("string");
    let i = || t_named("integer");
    let f = || t_named("float");
    let b = || t_named("bytes");
    let nil = || t_named("nil");
    let stream = || t_named("TcpStream");

    register_module("TcpStream");
    register_module("TcpListener");
    register_module("UdpSocket");

    register_overloads(
        "Net.connect",
        vec![
            (vec![s(), i()], vec![stream()]),
            (vec![s(), i(), i()], vec![stream()]),
            (vec![s(), i(), f()], vec![stream()]),
        ],
    );
    register("Net.listen", vec![s(), i()], vec![t_named("TcpListener")]);
    register_overloads(
        "Net.udp",
        vec![
            (vec![], vec![t_named("UdpSocket")]),
            (vec![s(), i()], vec![t_named("UdpSocket")]),
        ],
    );
    register("Net.resolve", vec![s()], vec![t_table(s())]);
    register("Net.spawn", vec![t_function(vec![], nil())], vec![nil()]);
    register("Net.run", vec![], vec![nil()]);
    register_overloads(
        "Net.sleep",
        vec![(vec![i()], vec![nil()]), (vec![f()], vec![nil()])],
    );

    // A count of bytes, or none for "whatever has arrived".
    register_overloads(
        "TcpStream.read",
        vec![
            (vec![], vec![t_nullable(b())]),
            (vec![i()], vec![t_nullable(b())]),
        ],
    );
    register("TcpStream.readLine", vec![], vec![t_nullable(s())]);
    register("TcpStream.readAll", vec![], vec![b()]);
    register_overloads(
        "TcpStream.write",
        vec![(vec![s()], vec![nil()]), (vec![b()], vec![nil()])],
    );
    // Seconds, or `nil` for no timeout.
    let timeout_forms = || {
        vec![
            (vec![t_nullable(i())], vec![nil()]),
            (vec![t_nullable(f())], vec![nil()]),
        ]
    };
    register_overloads("TcpStream.setTimeout", timeout_forms());
    register("TcpStream.close", vec![], vec![nil()]);
    register("TcpStream.peer", vec![], vec![s()]);
    register("TcpStream.port", vec![], vec![i()]);

    register("TcpListener.accept", vec![], vec![stream()]);
    register("TcpListener.close", vec![], vec![nil()]);
    register("TcpListener.port", vec![], vec![i()]);

    register_overloads(
        "UdpSocket.sendTo",
        vec![
            (vec![s(), s(), i()], vec![nil()]),
            (vec![b(), s(), i()], vec![nil()]),
        ],
    );
    register_overloads(
        "UdpSocket.receive",
        vec![
            (vec![], vec![b(), s(), i()]),
            (vec![i()], vec![b(), s(), i()]),
        ],
    );
    register_overloads("UdpSocket.setTimeout", timeout_forms());
    register("UdpSocket.close", vec![], vec![nil()]);
    register("UdpSocket.port", vec![], vec![i()]);
}

// ── Failures ────────────────────────────────────────────────────────────────

/// A failure of kind `kind` saying `message`, to arrive as a `NetError`.
fn fail(kind: &'static str, message: String) -> String {
    crate::call::fail_as(NET_ERROR, message, vec![("kind", Value::Str(kind.into()))])
}

/// The `kind` of a `NetError` for an operating-system failure.
fn kind_of(e: &io::Error) -> &'static str {
    use io::ErrorKind as K;
    match e.kind() {
        K::ConnectionRefused => "refused",
        K::TimedOut | K::WouldBlock => "timeout",
        K::ConnectionReset | K::ConnectionAborted | K::BrokenPipe | K::UnexpectedEof => "reset",
        K::AddrInUse => "addressInUse",
        K::NotFound | K::AddrNotAvailable => "notFound",
        K::NotConnected => "closed",
        _ => "other",
    }
}

/// What went wrong, in words, without the operating system's error number.
fn describe(e: &io::Error) -> String {
    use io::ErrorKind as K;
    match e.kind() {
        K::ConnectionRefused => "the connection was refused".into(),
        K::TimedOut | K::WouldBlock => "timed out".into(),
        K::ConnectionReset | K::ConnectionAborted => "the connection was reset".into(),
        K::BrokenPipe => "the other side has closed the connection".into(),
        K::AddrInUse => "the address is already in use".into(),
        K::AddrNotAvailable => "the address is not available here".into(),
        K::NotConnected => "the connection is closed".into(),
        _ => {
            let text = e.to_string();
            match text.find(" (os error") {
                Some(at) => text[..at].to_string(),
                None => text,
            }
        }
    }
}

/// `what` failed with `e`.
fn io_fail(what: &str, e: &io::Error) -> String {
    fail(kind_of(e), format!("{what}: {}", describe(e)))
}

fn timed_out(what: &str) -> String {
    fail("timeout", format!("{what}: timed out"))
}

fn closed(what: &str) -> String {
    fail("closed", format!("{what}: the socket is closed"))
}

// ── Waiting ─────────────────────────────────────────────────────────────────

/// Run `op` on the socket registered as `token` until it does something,
/// waiting for it to be ready in direction `interest` each time it has
/// nothing to do: in a task by parking, elsewhere where the call is.
///
/// `timeout` bounds each wait. `resumed` is what the call was handed as it
/// was made again after a park; the wait it parked for keeps its deadline.
fn io_op<T>(
    what: &str,
    token: usize,
    interest: Interest,
    timeout: Option<Duration>,
    resumed: &mut Resumed,
    mut op: impl FnMut() -> io::Result<T>,
) -> Result<T, String> {
    let deadline = resumed
        .state::<Instant>()
        .or_else(|| timeout.map(|t| Instant::now() + t));
    let mut late = std::mem::take(&mut resumed.timed_out);
    loop {
        match op() {
            Ok(v) => return Ok(v),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                poller::clear(token, interest);
                if late {
                    return Err(timed_out(what));
                }
                let wait = Wait {
                    io: Some((token, interest)),
                    deadline,
                    state: deadline.map(|d| Box::new(d) as Box<dyn std::any::Any>),
                };
                if park::can_park() {
                    return Err(park::request(wait));
                }
                late = !poller::wait(&wait);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(io_fail(what, &e)),
        }
    }
}

// ── Arguments ───────────────────────────────────────────────────────────────

fn native(name: &'static str, func: Native) -> Value {
    Value::NativeClosure(Rc::new(NativeClosure {
        name,
        func: Box::new(func),
        param_names: Vec::new(),
    }))
}

/// Argument `i` (0-based, as the caller counts) as a string.
fn string_arg(name: &str, args: &[Value], i: usize) -> Result<String, String> {
    match args.get(i) {
        Some(Value::Str(s)) => Ok(s.as_str().to_string()),
        Some(other) => Err(super::wrong_arg(name, i, "a `string`", other)),
        None => Err(super::missing_arg(name, i)),
    }
}

fn port_arg(name: &str, args: &[Value], i: usize) -> Result<u16, String> {
    match args.get(i) {
        Some(Value::Int(n)) if (0..=65535).contains(n) => Ok(*n as u16),
        Some(other) => Err(super::wrong_arg(
            name,
            i,
            "a port, an `integer` from 0 to 65535",
            other,
        )),
        None => Err(super::missing_arg(name, i)),
    }
}

/// A number of seconds, or `nil` for none.
fn seconds_arg(name: &str, args: &[Value], i: usize) -> Result<Option<Duration>, String> {
    let secs = match args.get(i) {
        None | Some(Value::Nil) => return Ok(None),
        Some(Value::Int(n)) if *n >= 0 => *n as f64,
        Some(Value::Float(x)) if *x >= 0.0 && x.is_finite() => *x,
        Some(other) => {
            return Err(super::wrong_arg(
                name,
                i,
                "a number of seconds, 0 or more",
                other,
            ));
        }
    };
    Ok(Some(Duration::from_secs_f64(secs)))
}

/// A largest number of bytes to read; with none, as many as have arrived.
fn max_arg(name: &str, args: &[Value], i: usize) -> Result<usize, String> {
    match args.get(i) {
        None | Some(Value::Nil) => Ok(64 * 1024),
        Some(Value::Int(n)) if *n > 0 => Ok(*n as usize),
        Some(other) => Err(super::wrong_arg(name, i, "a positive `integer`", other)),
    }
}

/// What to send: a string's bytes, or bytes.
fn data_arg(name: &str, args: &[Value], i: usize) -> Result<Vec<u8>, String> {
    match args.get(i) {
        Some(Value::Str(s)) => Ok(s.as_str().as_bytes().to_vec()),
        Some(Value::Bytes(b)) => Ok(b.as_slice().to_vec()),
        Some(other) => Err(super::wrong_arg(name, i, "a `string` or `bytes`", other)),
        None => Err(super::missing_arg(name, i)),
    }
}

fn str_value(s: impl Into<String>) -> Value {
    Value::Str(SauleStr::new(s.into()))
}

fn bytes_value(b: Vec<u8>) -> Value {
    Value::Bytes(SauleBytes::new(b))
}

// ── Names ───────────────────────────────────────────────────────────────────

/// The addresses `host` names, for `port`. Waits for the lookup, even in a
/// task.
fn lookup(what: &str, host: &str, port: u16) -> Result<Vec<SocketAddr>, String> {
    let addrs: Vec<SocketAddr> = match (host, port).to_socket_addrs() {
        Ok(addrs) => addrs.collect(),
        Err(_) => Vec::new(),
    };
    if addrs.is_empty() {
        return Err(fail(
            "notFound",
            format!("{what}: cannot find the host `{host}`"),
        ));
    }
    Ok(addrs)
}

/// `Net.resolve(host)`: the addresses a name has, each once.
fn resolve(args: &[Value]) -> Result<Vec<Value>, String> {
    let host = string_arg("Net.resolve", args, 0)?;
    let mut seen: Vec<String> = Vec::new();
    for addr in lookup("Net.resolve", &host, 0)? {
        let ip = addr.ip().to_string();
        if !seen.contains(&ip) {
            seen.push(ip);
        }
    }
    let items = seen.into_iter().map(str_value).collect();
    Ok(vec![Value::Table(Rc::new(RefCell::new(
        TableObject::from_array(items),
    )))])
}

// ── Objects ─────────────────────────────────────────────────────────────────

/// A class of this package's objects, with `methods`.
fn class(name: &str, methods: &[(&'static str, Native)]) -> Rc<ForeignClass> {
    let mut map = fxmap();
    for (method, func) in methods {
        let full: &'static str = Box::leak(format!("{name}.{method}").into_boxed_str());
        map.insert((*method).to_string(), native(full, *func));
    }
    Rc::new(ForeignClass {
        name: name.to_string(),
        package: Rc::from(PACKAGE),
        methods: map,
        getters: fxmap(),
        setters: fxmap(),
    })
}

unsafe extern "C" fn release<T>(ptr: *mut c_void) {
    // SAFETY: `ptr` came from `Box::into_raw` in `object::<T>`, and a
    // `ForeignObject` releases its pointer exactly once.
    drop(unsafe { Box::from_raw(ptr.cast::<RefCell<T>>()) });
}

/// `value` as an object of `class`.
fn object<T: 'static>(class: Rc<ForeignClass>, value: T) -> Value {
    let ptr = Box::into_raw(Box::new(RefCell::new(value))).cast::<c_void>();
    // SAFETY: a fresh `Box<RefCell<T>>` this object now owns; `release::<T>`
    // frees it as one.
    let obj = unsafe { ForeignObject::adopt(ptr, class, release::<T>) };
    Value::Foreign(Rc::new(obj))
}

/// Run `f` on the `T` behind the object of class `class` in `args[0]`.
fn with<T: 'static, R>(
    args: &[Value],
    class: &str,
    func: &str,
    f: impl FnOnce(&mut T) -> Result<R, String>,
) -> Result<R, String> {
    let Some(Value::Foreign(obj)) = args.first() else {
        return Err(format!("`{func}` is called on a `{class}`"));
    };
    if &*obj.class.package != PACKAGE || obj.class.name != class {
        return Err(format!("`{func}` is called on a `{class}`"));
    }
    // SAFETY: every object of this package's class `class` was made by
    // `object::<T>` for this `T`, alive as long as `obj` is.
    let cell = unsafe { &*obj.ptr().cast::<RefCell<T>>() };
    let mut value = cell
        .try_borrow_mut()
        .map_err(|_| format!("`{func}`: the socket is already in use"))?;
    f(&mut value)
}

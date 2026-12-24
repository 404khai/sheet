//! Code mode: two tools, `search` and `execute`, in place of the whole catalog. The model
//! writes JavaScript against `sheet.<tool>(args)`, so the schemas it never needs are never
//! loaded. Each call goes through the same dispatch as a direct one.
//!
//! The script runs in a child process with no files, network or database: parsing deeply
//! nested source or a huge allocation aborts an interpreter, and a long built-in call cannot
//! be interrupted, so only a process can be stopped without taking the server with it.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::ops::ControlFlow;
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant};

use boa_engine::ast::scope::Scope;
use boa_engine::ast::visitor::Visitor;
use boa_engine::ast::{Declaration, Statement, StatementListItem, expression::Identifier};
use boa_engine::builtins::promise::{OperationType, Promise, PromiseState};
use boa_engine::context::{ContextBuilder, HostHooks};
use boa_engine::interner::Sym;
use boa_engine::object::builtins::JsPromise;
use boa_engine::parser::Parser;
use boa_engine::{Context, JsArgs, JsError, JsObject, JsResult, JsValue, NativeFunction, Script, Source, js_string};
use serde_json::{Value, json};

use crate::tools::{CONTENT_KEY, Company, Ctx, ToolError};

/// The argument that makes this program a script worker.
pub(crate) const WORKER: &str = "--code-worker";
/// How long a script may compute, not counting the time its calls take.
const TIME: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(20);
const MEMORY_KB: u64 = 512 * 1024;
const LOOPS: u64 = 1_000_000;
const RECURSION: usize = 256;
const CALLS: usize = 100;
/// The most text a script may hand back, so one broad read cannot flood the context.
const RESULT_BYTES: usize = 48 * 1024;
/// Held back from that for the note about pictures left out.
const NOTE_BYTES: usize = 256;
/// The most of an operation name, which a script can make up, that a failure repeats.
const NAME_BYTES: usize = 64;
const IMAGES: usize = 4;
/// The most of what a script logs that comes back with its result.
const LOG_BYTES: usize = 4 * 1024;

/// What every script starts with: `console`, and the step that runs what the code evaluated
/// to, so a function is called and a promise is waited for. Each line logged is sent out as it
/// happens, so a script that is stopped still shows how far it got.
const RUNTIME: &str = r#"
globalThis.console = (() => {
  const send = __log;
  let size = 0;
  const show = (v) => { try { return typeof v === 'string' ? v : JSON.stringify(v) ?? String(v); } catch { return String(v); } };
  const log = (...values) => {
    if (size > LOG_LIMIT) return;
    const line = values.map(show).join(' ').slice(0, LOG_LIMIT + 1);
    size += line.length + 1;
    send(line);
  };
  return { log, info: log, warn: log, error: log, debug: log };
})();
globalThis.__finish = async (value) => {
  let result = await value;
  if (typeof result === 'function') result = await result(globalThis.sheet ?? globalThis.tools);
  return JSON.stringify(result ?? null) ?? 'null';
};
"#;

pub(crate) fn tools(all: &Value) -> Value {
    let names: Vec<_> = all.as_array().into_iter().flatten().filter_map(|t| t["name"].as_str()).collect();
    let code = |description: &str| json!({ "type": "object", "properties": { "code": { "type": "string", "description": description } }, "required": ["code"] });
    json!([
        {
            "name": "search",
            "description": format!("Look up Sheet operations before using them. Your JavaScript sees `tools`: [{{name, description, inputSchema, annotations}}]. Operations: {}.", names.join(", ")),
            "inputSchema": code("Function body, e.g. return tools.filter(t => ['writeHtml','createFrame'].includes(t.name))"),
            "annotations": { "readOnlyHint": true },
        },
        {
            "name": "execute",
            "description": "Run JavaScript that calls Sheet operations as sheet.<name>(args). Write a function body or an async arrow function. Calls finish immediately (await is optional) and throw on failure. Chain them and return only what you need; console.log comes back too. Preview and screenshot images are attached automatically.",
            "inputSchema": code("Function body, e.g. const d = sheet.createDesign({name:'Demo'}); return sheet.writeHtml({designId:d.id, html:'<div>Hi</div>', preview:'final'})"),
            "annotations": { "destructiveHint": true },
        },
    ])
}

fn read_line() -> Option<Value> {
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line).ok().filter(|n| *n > 0)?;
    serde_json::from_str(&line).ok()
}

fn write_line(value: &Value) -> Option<()> {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{value}").and_then(|_| out.flush()).ok()
}

fn host_log(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let line = args.get_or_undefined(0).to_string(context)?.to_std_string_escaped();
    // Nothing waits for an answer; a closed pipe means the server has given up on the script.
    let _ = write_line(&json!({ "log": cut(line, LOG_BYTES) }));
    Ok(JsValue::undefined())
}

fn host_call(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let name = args.get_or_undefined(0).to_string(context)?.to_std_string_escaped();
    let input = args.get_or_undefined(1).to_string(context)?.to_std_string_escaped();
    let reply = write_line(&json!({ "call": name, "args": input })).and_then(|()| read_line());
    Ok(reply.map_or_else(JsValue::undefined, |r| js_string!(r.to_string().as_str()).into()))
}

/// Promises that were rejected with nothing to catch them.
#[derive(Default)]
struct Rejections(RefCell<Vec<JsObject>>);

impl HostHooks for Rejections {
    fn promise_rejection_tracker(&self, promise: &JsObject<Promise>, operation: OperationType, _: &mut Context) {
        let promise: JsObject = promise.clone().upcast();
        match operation {
            OperationType::Reject => self.0.borrow_mut().push(promise),
            OperationType::Handle => self.0.borrow_mut().retain(|p| !JsObject::equals(p, &promise)),
        }
    }
}

/// Whether `await` was read as a name, which is what `await (x)` becomes outside an async function.
struct AwaitName;

impl<'ast> Visitor<'ast> for AwaitName {
    type BreakTy = ();

    fn visit_identifier(&mut self, node: &'ast Identifier) -> ControlFlow<()> {
        if node.sym() == Sym::AWAIT { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
    }
}

/// The name of the function, when declaring it is all the statements do.
fn only_function(statements: &[StatementListItem]) -> Option<Sym> {
    let mut only = None;
    for item in statements {
        let name = match item {
            StatementListItem::Statement(s) if matches!(**s, Statement::Empty) => continue,
            StatementListItem::Declaration(d) => match &**d {
                Declaration::FunctionDeclaration(f) => f.name().sym(),
                Declaration::AsyncFunctionDeclaration(f) => f.name().sym(),
                _ => return None,
            },
            StatementListItem::Statement(_) => return None,
        };
        if only.replace(name).is_some() { return None; }
    }
    only
}

/// A script may be one expression or function, statements whose last value is the result,
/// or a body that uses `return` or `await`. The parser says which, not the spelling.
fn compile(body: &str, context: &mut Context) -> Result<Script, String> {
    let expression = format!("(async () => (\n{body}\n))()");
    if let Ok(script) = Script::parse(Source::from_bytes(&expression), None, context) {
        return Ok(script);
    }
    let statements = Parser::new(Source::from_bytes(body)).parse_script(&Scope::new_global(), context.interner_mut()).ok()
        .filter(|script| AwaitName.visit_script(script).is_continue());
    let source = match statements {
        Some(script) => match only_function(script.statements().statements()) {
            // `function main() {};` only declares: hand it back to be called, keeping its
            // name local so that it cannot replace `sheet` or `tools`.
            Some(name) => format!("(() => {{\n{body}\n;return {} }})()", context.interner().resolve_expect(name)),
            None => body.to_owned(),
        },
        // Not an arrow, so that the body has its own `arguments`.
        None => format!("(async function () {{\n{body}\n}})()"),
    };
    Script::parse(Source::from_bytes(&source), None, context).map_err(|e| e.to_string())
}

fn run(context: &mut Context, rejections: &Rejections, body: &str) -> Result<String, String> {
    let value = compile(body, context)?.evaluate(context).map_err(|e| e.to_string())?;
    let finish = context.global_object().get(js_string!("__finish"), context).map_err(|e| e.to_string())?;
    let finish = finish.as_callable().ok_or("the script replaced __finish")?;
    let result = finish.call(&JsValue::undefined(), &[value], context).map_err(|e| e.to_string())?;
    let result = result.as_object().ok_or("the script replaced __finish")?;
    let result = JsPromise::from_object(result.clone()).map_err(|e| e.to_string())?;
    // A chain of promises that never ends is stopped by the parent's time limit.
    context.run_jobs().map_err(|e| e.to_string())?;
    let thrown = |reason: JsValue| JsError::from_opaque(reason).to_string();
    let value = match result.state() {
        PromiseState::Fulfilled(value) => value,
        PromiseState::Rejected(reason) => return Err(thrown(reason)),
        PromiseState::Pending => return Err("the script is waiting on a promise that never settles".into()),
    };
    // An async callback that failed, as in `forEach`, must not pass for success.
    let unhandled = rejections.0.borrow().first().cloned().and_then(|p| JsPromise::from_object(p).ok());
    if let Some(PromiseState::Rejected(reason)) = unhandled.map(|p| p.state()) {
        return Err(format!("a promise failed and nothing caught it: {}", thrown(reason)));
    }
    Ok(value.as_string().map_or_else(|| "null".into(), |s| s.to_std_string_escaped()))
}

fn evaluate(prelude: &str, body: &str) -> Result<String, String> {
    let rejections = Rc::new(Rejections::default());
    let mut context = ContextBuilder::new().host_hooks(rejections.clone()).build().map_err(|e| e.to_string())?;
    let limits = context.runtime_limits_mut();
    limits.set_loop_iteration_limit(LOOPS);
    limits.set_recursion_limit(RECURSION);
    context.register_global_builtin_callable(js_string!("__call"), 2, NativeFunction::from_fn_ptr(host_call)).map_err(|e| e.to_string())?;
    context.register_global_builtin_callable(js_string!("__log"), 1, NativeFunction::from_fn_ptr(host_log)).map_err(|e| e.to_string())?;
    let runtime = RUNTIME.replace("LOG_LIMIT", &LOG_BYTES.to_string());
    for source in [runtime.as_str(), prelude] {
        context.eval(Source::from_bytes(source)).map_err(|e| e.to_string())?;
    }
    run(&mut context, &rejections, body)
}

/// The child's side: one script from stdin, its calls, logs and result on stdout.
pub(crate) fn worker() -> i32 {
    let Some(job) = read_line() else { return 1 };
    let done = match evaluate(job["prelude"].as_str().unwrap_or(""), job["body"].as_str().unwrap_or("")) {
        Ok(value) => json!({ "done": value }),
        Err(error) => json!({ "error": error }),
    };
    i32::from(write_line(&done).is_none())
}

/// Resident memory of the worker. Windows has no cheap way to ask, so only time limits it there.
fn memory_kb(pid: u32) -> Option<u64> {
    if cfg!(target_os = "linux") {
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
        status.lines().find_map(|l| l.strip_prefix("VmRSS:"))?.split_whitespace().next()?.parse().ok()
    } else if cfg!(unix) {
        let out = Command::new("ps").args(["-o", "rss=", "-p", &pid.to_string()]).output().ok()?;
        String::from_utf8_lossy(&out.stdout).trim().parse().ok()
    } else {
        None
    }
}

struct Worker(Child);

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Adds what a worker logged to `logs`, up to the limit.
fn keep_log(logs: &mut String, message: &Value) {
    let Some(line) = message["log"].as_str() else { return };
    if logs.len() > LOG_BYTES { return }
    if !logs.is_empty() { logs.push('\n'); }
    logs.push_str(line);
    if logs.len() > LOG_BYTES { *logs = cut(std::mem::take(logs), LOG_BYTES); }
}

/// Runs `body` in a worker and serves its calls here, where `call` can borrow the request.
fn run_script(prelude: String, body: String, logs: &mut String, mut call: impl FnMut(&str, &str) -> String) -> Result<String, String> {
    let start_error = |e: std::io::Error| format!("the script engine could not start ({e})");
    // On Linux this still names the running program after an update replaced its file.
    let program = if cfg!(target_os = "linux") { "/proc/self/exe".into() } else { std::env::current_exe().map_err(start_error)? };
    // Both `sheet-mcp` and the app (`sheet mcp`) reach the server's arguments this way.
    let mut worker = Worker(Command::new(program).args(["mcp", WORKER]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(start_error)?);
    let pid = worker.0.id();
    let (Some(mut input), Some(output)) = (worker.0.stdin.take(), worker.0.stdout.take()) else {
        return Err("the script engine could not start".into());
    };
    // Bounded, so a script that logs without end waits for the server rather than filling it.
    let (lines, inbox) = sync_channel(64);
    std::thread::spawn(move || {
        for line in BufReader::new(output).lines() {
            let Ok(line) = line else { break };
            if lines.send(line).is_err() { break }
        }
    });
    writeln!(input, "{}", json!({ "prelude": prelude, "body": body })).map_err(start_error)?;
    let (start, mut serving, mut checked) = (Instant::now(), Duration::ZERO, Instant::now());
    loop {
        let message = inbox.recv_timeout(POLL);
        let mut stopped = None;
        if start.elapsed().saturating_sub(serving) > TIME {
            stopped = Some("the script ran too long");
        } else if checked.elapsed() >= POLL {
            checked = Instant::now();
            if memory_kb(pid).is_some_and(|kb| kb > MEMORY_KB) {
                stopped = Some("the script used too much memory");
            }
        }
        if let Some(reason) = stopped {
            // Keep what was logged and already received. Calls still waiting are not run.
            for line in message.into_iter().chain(inbox.try_iter()) {
                if let Ok(message) = serde_json::from_str(&line) { keep_log(logs, &message); }
            }
            return Err(reason.into());
        }
        let line = match message {
            Ok(line) => line,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Err("the script engine crashed: the code is nested too deeply or needs too much memory".into()),
        };
        let message: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
        if let Some(name) = message["call"].as_str() {
            let served = Instant::now();
            let reply = call(name, message["args"].as_str().unwrap_or("{}"));
            serving += served.elapsed();
            writeln!(input, "{reply}").map_err(|e| e.to_string())?;
        } else if let Some(value) = message["done"].as_str() {
            return Ok(value.to_owned());
        } else if message.get("log").is_some() {
            keep_log(logs, &message);
        } else {
            return Err(message["error"].as_str().unwrap_or("the script failed").to_owned());
        }
    }
}

/// The value, then as many labelled pictures as the text limit leaves room for, then what
/// was logged in whatever room is left.
fn content(value: String, logs: &str, attached: Vec<Value>, mut dropped: usize) -> Value {
    let limit = RESULT_BYTES - NOTE_BYTES;
    let text = if value.len() > limit {
        format!("The result is {} bytes, over the {limit} byte limit. Every call already ran. Return fewer fields, or read with rootId, nodeIds or a query.", value.len())
    } else {
        value
    };
    let mut left = limit - text.len();
    let mut blocks = vec![json!({ "type": "text", "text": text })];
    // A label comes just before its picture, and the two are kept or left out together.
    let mut label: Option<Value> = None;
    let mut keep = |label: Option<Value>, picture: Option<Value>, blocks: &mut Vec<Value>| {
        let size = label.as_ref().and_then(|l| l["text"].as_str()).map_or(0, str::len);
        if size > left {
            dropped += usize::from(picture.is_some());
            return;
        }
        left -= size;
        blocks.extend(label.into_iter().chain(picture));
    };
    for block in attached {
        if block["type"] == "image" {
            keep(label.take(), Some(block), &mut blocks);
        } else if let Some(earlier) = label.replace(block) {
            keep(Some(earlier), None, &mut blocks);
        }
    }
    keep(label, None, &mut blocks);
    // Logs are left out when what remains is next to nothing.
    if !logs.is_empty() && left >= NOTE_BYTES {
        blocks.insert(1, json!({ "type": "text", "text": cut(format!("Console:\n{logs}"), left) }));
    }
    if dropped > 0 {
        blocks.push(json!({ "type": "text", "text": format!("{dropped} more images were left out; a script attaches at most {IMAGES}, with labels inside the text limit.") }));
    }
    json!({ CONTENT_KEY: blocks })
}

/// Error text is the script's to choose, so it is held to the same limit as a value.
fn cut(mut text: String, limit: usize) -> String {
    const MARK: &str = " … (cut off)";
    if text.len() > limit {
        let mut end = limit.saturating_sub(MARK.len());
        while !text.is_char_boundary(end) { end -= 1; }
        text.truncate(end);
        text.push_str(MARK);
    }
    text
}

/// An error and what was logged before it, within `limit`.
fn failure(error: String, logs: &str, limit: usize) -> String {
    let logs = if logs.is_empty() { String::new() } else { format!("\nConsole:\n{logs}") };
    cut(error, limit.saturating_sub(logs.len())) + &logs
}

fn script(args: &Value) -> Result<&str, ToolError> {
    crate::tools::str_arg(args, "code")
}

pub(crate) fn search(all: &Value, args: &Value) -> Result<Value, ToolError> {
    let prelude = format!("globalThis.tools = {all};");
    let mut logs = String::new();
    let value = run_script(prelude, script(args)?.to_owned(), &mut logs, |_, _| String::new()).map_err(|e| ToolError(failure(e, &logs, RESULT_BYTES)))?;
    Ok(content(value, &logs, Vec::new(), 0))
}

impl crate::Shared {
    pub(super) fn execute_code(&self, ctx: &Ctx<'_>, all: &Value, args: &Value) -> (Result<Value, ToolError>, Option<String>) {
        let body = match script(args) {
            Ok(body) => body.to_owned(),
            Err(e) => return (Err(e), None),
        };
        let names: Vec<_> = all.as_array().into_iter().flatten().filter_map(|t| t["name"].as_str()).collect();
        let prelude = format!(
            "globalThis.sheet = {{}}; for (const name of {}) sheet[name] = (args) => {{ const r = JSON.parse(__call(name, JSON.stringify(args ?? {{}}))); if (r.error !== undefined) throw new Error(name + ': ' + r.error); return r.value; }};",
            json!(names)
        );
        let (mut attached, mut ran, mut pictures, mut dropped) = (Vec::new(), Vec::new(), 0, 0);
        let mut companies = BTreeMap::<String, Company>::new();
        let mut logs = String::new();
        let result = run_script(prelude, body, &mut logs, |name, input| {
            if ran.len() >= CALLS {
                return json!({ "error": format!("a script may make {CALLS} calls; split the work.") }).to_string();
            }
            let input: Value = serde_json::from_str(input).unwrap_or_default();
            let (out, company) = self.call_tool(ctx, name, &input);
            // The latest roster describes each design now; every crossing is kept.
            if let Some(mut company) = company {
                if let Some(earlier) = companies.remove(&company.design) {
                    let mut crossed = earlier.crossed;
                    crossed.extend(company.crossed.into_iter().filter(|c| !crossed.contains(c)).collect::<Vec<_>>());
                    company.crossed = crossed;
                }
                companies.insert(company.design.clone(), company);
            }
            ran.push(format!("{} {}", cut(name.to_owned(), NAME_BYTES), if out.is_ok() { "ran" } else { "failed" }));
            match out {
                Ok(mut value) => {
                    if let Some(Value::Array(blocks)) = value.get_mut(CONTENT_KEY).map(Value::take) {
                        value = Value::Null;
                        // The first text is the record; later ones label the pictures.
                        for block in blocks {
                            if block["type"] == "image" {
                                if pictures < IMAGES { attached.push(block); pictures += 1; } else { dropped += 1; }
                            } else if let Some(text) = block["text"].as_str() {
                                if value.is_null() {
                                    value = serde_json::from_str(text).unwrap_or_else(|_| json!(text));
                                } else if pictures < IMAGES {
                                    attached.push(block);
                                }
                            }
                        }
                    }
                    json!({ "value": value }).to_string()
                }
                Err(e) => json!({ "error": e.0 }).to_string(),
            }
        });
        let result = result.map(|mut value| {
            // Say so, or an agent may take code that did nothing for work that was done.
            if value == "null" && ran.is_empty() && logs.is_empty() {
                value = "The script returned nothing and no operation ran.".into();
            }
            content(value, &logs, attached, dropped)
        }).map_err(|e| {
            // Calls before the failure stay committed; say so, or a retry repeats them.
            let done = if ran.is_empty() { "No operation ran.".into() } else { format!("Already run, not rolled back: {}.", ran.join(", ")) };
            ToolError(format!("{}\n{done}", failure(e, &logs, RESULT_BYTES.saturating_sub(done.len() + 1))))
        });
        let many = companies.len() > 1;
        let note: Vec<_> = companies.iter().map(|(design, c)| if many { format!("Design {design}. {c}") } else { c.to_string() }).collect();
        (result, (!note.is_empty()).then(|| note.join("\n")))
    }
}
